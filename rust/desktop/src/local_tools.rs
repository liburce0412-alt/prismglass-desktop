use crate::{
    Result,
    appearance::menu,
    desktop::{choose_file, save_json},
    recognition_job::Cancel,
};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde_json::{Value, json};
use std::{
    fs,
    io::{BufRead, BufReader, Read, Write},
    os::windows::{io::AsRawHandle, process::CommandExt},
    path::{Path, PathBuf},
    process::{ChildStdin, ChildStdout, Command, Stdio},
    sync::mpsc::{self, Receiver, TryRecvError},
    thread,
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use windows::{
    Win32::{
        Foundation::{CloseHandle, HANDLE, HWND, RECT},
        System::{
            JobObjects::*,
            Threading::CREATE_NO_WINDOW,
        },
        UI::{
            Shell::ShellExecuteW,
            WindowsAndMessaging::*,
        },
    },
    core::{PCWSTR, w},
};

#[path = "gallery.rs"]
mod wallpaper_gallery;
pub use wallpaper_gallery::open as gallery;

pub fn shell(owner: HWND, uri: &str) -> Result<()> {
    let wide: Vec<_> = uri.encode_utf16().chain([0]).collect();
    let code = unsafe {
        ShellExecuteW(
            Some(owner),
            w!("open"),
            PCWSTR(wide.as_ptr()),
            None,
            None,
            SW_SHOWNORMAL,
        )
    }
    .0 as isize;
    if code <= 32 {
        return Err(format!("Windows 无法打开入口（{code}）").into());
    }
    Ok(())
}

struct Job(HANDLE);
impl Drop for Job {
    fn drop(&mut self) {
        let _ = unsafe { CloseHandle(self.0) };
    }
}

fn worker(
    command: &mut Command,
    time: Duration,
    cancellation: Option<&Cancel>,
    pipes: impl FnOnce(ChildStdin, ChildStdout) -> Result<Value> + Send + 'static,
) -> Result<Value> {
    if let Some(token) = cancellation {
        token.check()?;
    }
    let job = Job(unsafe { CreateJobObjectW(None, None)? });
    let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
    limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
    unsafe {
        SetInformationJobObject(
            job.0,
            JobObjectExtendedLimitInformation,
            (&raw const limits).cast(),
            size_of_val(&limits) as u32,
        )?;
    }
    let mut child = command
        .creation_flags(CREATE_NO_WINDOW.0)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    if let Err(e) = unsafe { AssignProcessToJobObject(job.0, HANDLE(child.as_raw_handle())) } {
        let _ = child.kill();
        let _ = child.wait();
        return Err(e.into());
    }
    let input = child.stdin.take().ok_or("无法连接本机工具")?;
    let output = child.stdout.take().ok_or("无法读取本机工具")?;
    let (tx, rx) = mpsc::sync_channel(1);
    thread::Builder::new()
        .name("PrismGlass local tool pipe".into())
        .spawn(move || {
            let _ = tx.send(pipes(input, output).map_err(|e| e.to_string()));
        })?;
    let answer = match cancellation {
        Some(token) => token.wait(&rx, time).map_err(|error| error.to_string()),
        None => rx.recv_timeout(time).map_err(|_| "本机工具超时或已退出".into()),
    };
    // Each invocation owns a fresh job; cancellation cannot terminate any
    // process launched by another request. Release the child before replying.
    drop(job);
    let _ = child.wait();
    answer?.map_err(Into::into)
}

fn cli() -> Result<PathBuf> {
    let app = std::env::var_os("APPDATA").map(PathBuf::from);
    let user = std::env::var_os("USERPROFILE").map(PathBuf::from);
    let paths=[app.map(|p|p.join("npm/node_modules/@openai/codex/node_modules/@openai/codex-win32-x64/vendor/x86_64-pc-windows-msvc/bin/codex.exe")),user.map(|p|p.join(".local/bin/codex.exe"))];
    paths
        .into_iter()
        .flatten()
        .find(|p| p.is_file())
        .ok_or_else(|| "未找到官方 Codex CLI，请检查本机安装".into())
}
fn response(reader: &mut BufReader<ChildStdout>, id: u8) -> Result<Value> {
    for _ in 0..64 {
        let mut line = Vec::new();
        let n = Read::by_ref(reader)
            .take(262145)
            .read_until(b'\n', &mut line)?;
        if n == 0 || n > 262144 {
            return Err("本机 Codex 响应为空或过大".into());
        }
        let value: Value = serde_json::from_slice(&line)?;
        if value["id"] == id {
            return value
                .get("result")
                .cloned()
                .ok_or_else(|| "本机 Codex 未返回额度，请检查登录状态".into());
        }
    }
    Err("未收到匹配的 Codex 响应".into())
}
fn quota_summary(value: &Value) -> Result<Value> {
    let bucket = value
        .pointer("/rateLimitsByLimitId/codex")
        .filter(|v| v.is_object())
        .unwrap_or(&value["rateLimits"]);
    let mut out = json!({});
    for raw in [&bucket["primary"], &bucket["secondary"]] {
        let (Some(used), Some(minutes)) = (
            raw["usedPercent"].as_f64(),
            raw["windowDurationMins"].as_u64(),
        ) else {
            continue;
        };
        let key = match minutes {
            10080 => "week",
            1..=10079 => "short",
            _ => continue,
        };
        if used.is_finite() {
            out[key] = json!((100. - used).clamp(0., 100.).round() as u64);
            if key == "short" {
                out["shortMinutes"] = json!(minutes);
            }
            if let Some(reset) = raw["resetsAt"].as_u64() {
                out[format!("{key}Reset")] = json!(reset);
            }
        }
    }
    if out.as_object().is_none_or(|o| o.is_empty()) {
        return Err("当前账户没有可读的周或短期额度".into());
    }
    Ok(out)
}
fn read_quota(root: &Path) -> Result<Value> {
    let mut command = Command::new(cli()?);
    command.arg("app-server");
    let data = worker(
        &mut command,
        Duration::from_secs(12),
        None,
        |mut input, output| {
            let mut reader = BufReader::new(output);
            writeln!(
                input,
                "{}",
                json!({"id":1,"method":"initialize","params":{"clientInfo":{"name":"prismglass-desktop","version":env!("CARGO_PKG_VERSION")},"capabilities":{"experimentalApi":true}}})
            )?;
            input.flush()?;
            response(&mut reader, 1)?;
            writeln!(input, "{}", json!({"method":"initialized","params":{}}))?;
            writeln!(
                input,
                "{}",
                json!({"id":2,"method":"account/rateLimits/read","params":{}})
            )?;
            input.flush()?;
            quota_summary(&response(&mut reader, 2)?)
        },
    )?;
    let mut cached = data.clone();
    cached["at"] = json!(SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs());
    save_json(&root.join("quota-cache.json"), &cached)?;
    Ok(data)
}
pub(crate) fn npu_config(root: &Path) -> Result<(PathBuf, PathBuf)> {
    let bytes = fs::read(root.join("npu.json")).map_err(|_| "请先选择本机已配置的 NPU 运行环境")?;
    let value: Value = serde_json::from_slice(&bytes)?;
    let python = PathBuf::from(value["python"].as_str().ok_or("缺少 Python 路径")?);
    let models = PathBuf::from(value["root"].as_str().ok_or("缺少模型目录")?);
    if !python.is_absolute()
        || !python.is_file()
        || !python
            .file_name()
            .is_some_and(|n| n.eq_ignore_ascii_case("python.exe"))
        || !models.is_absolute()
        || !["ocr-det.onnx", "ocr-rec.onnx"]
            .iter()
            .all(|f| models.join("models").join(f).is_file())
    {
        return Err("NPU 环境需要 python.exe 和两份 OCR 模型".into());
    }
    Ok((python, models))
}
pub(crate) fn recognize(python: PathBuf, models: PathBuf, image: Vec<u8>) -> Result<Value> {
    recognize_with_cancel(python, models, image, None)
}

pub(crate) fn recognize_with_cancel(
    python: PathBuf,
    models: PathBuf,
    image: Vec<u8>,
    token: Option<&Cancel>,
) -> Result<Value> {
    if image.len() > 16 * 1024 * 1024 {
        return Err("识别图片超过 16 MiB".into());
    }
    let mut cmd = Command::new(python);
    cmd.args([
        "-I",
        "-X",
        "utf8",
        "-c",
        include_str!("../../../tools/PrismNpu/main.py"),
        "--root",
    ])
    .arg(models);
    let data = worker(
        &mut cmd,
        Duration::from_secs(30),
        token,
        move |mut input, output| {
            serde_json::to_writer(&mut input, &json!({"image":STANDARD.encode(image)}))?;
            drop(input);
            let mut body = Vec::new();
            output.take(262145).read_to_end(&mut body)?;
            if body.len() > 262144 {
                return Err("NPU 输出过大".into());
            }
            Ok(serde_json::from_slice(&body)?)
        },
    )?;
    if data["ok"] != true || data["device"] != "NPU" {
        return Err(data["message"]
            .as_str()
            .unwrap_or("NPU 识别失败")
            .chars()
            .take(220)
            .collect::<String>()
            .into());
    }
    let text = data["text"]
        .as_str()
        .filter(|t| t.chars().count() <= 32000)
        .ok_or("NPU 文字输出无效")?;
    Ok(json!(text))
}

pub struct LocalTools {
    pub quota: String,
    pub quota_info: String,
    next_quota: Option<std::time::Instant>,
    pending: Option<(bool, Receiver<std::result::Result<Value, String>>)>,
}
impl Default for LocalTools {
    fn default() -> Self {
        Self {
            quota: "—".into(),
            quota_info: "点击读取已登录 Codex 账户的额度".into(),
            next_quota: None,
            pending: None,
        }
    }
}
impl LocalTools {
    fn start(
        &mut self,
        quota: bool,
        op: impl FnOnce() -> Result<Value> + Send + 'static,
    ) -> Result<()> {
        if self.pending.is_some() {
            return Err("本机工具正在运行".into());
        }
        let (tx, rx) = mpsc::sync_channel(1);
        thread::Builder::new()
            .name("PrismGlass local tools".into())
            .spawn(move || {
                let _ = tx.send(op().map_err(|e| e.to_string()));
            })?;
        self.pending = Some((quota, rx));
        Ok(())
    }
    pub fn request_quota(&mut self, root: &Path) -> Result<()> {
        let root = root.to_owned();
        self.start(true, move || read_quota(&root))?;
        self.next_quota = Some(std::time::Instant::now() + Duration::from_secs(180));
        self.quota_info = "正在读取本机账户额度…".into();
        Ok(())
    }
    pub fn refresh_open_quota(&mut self, root: &Path, now: std::time::Instant) {
        if self.pending.is_none() && self.next_quota.is_some_and(|due| now >= due) {
            if let Err(error) = self.request_quota(root) {
                self.next_quota = Some(now + Duration::from_secs(180));
                self.quota_info = error.to_string();
            }
        }
    }
    pub fn restore(root: &Path) -> Self {
        let mut s = Self::default();
        if let Ok(bytes) = fs::read(root.join("quota-cache.json"))
            && bytes.len() < 4096
            && let Ok(v) = serde_json::from_slice::<Value>(&bytes)
            && v["at"].as_u64().is_some()
        {
            s.apply_quota(&v, "上次记录");
        }
        s
    }
    fn apply_quota(&mut self, v: &Value, source: &str) {
        let label = |key: &str| {
            v[key]
                .as_u64()
                .filter(|n| *n <= 100)
                .map_or_else(|| "—".to_owned(), |n| format!("{n}%"))
        };
        self.quota = label("week");
        self.quota_info = format!(
            "{}  ·  周剩余 {}  ·  短期 {}",
            source,
            self.quota,
            label("short")
        );
    }
    pub fn poll(&mut self) -> Option<String> {
        let (quota, rx) = self.pending.as_ref()?;
        let result = match rx.try_recv() {
            Ok(v) => v,
            Err(TryRecvError::Empty) => return None,
            Err(TryRecvError::Disconnected) => Err("本机工具已退出".into()),
        };
        let is_quota = *quota;
        self.pending = None;
        if is_quota {
            match result {
                Ok(v) => self.apply_quota(&v, "刚刚读取"),
                Err(message) => self.quota_info = message,
            }
            None
        } else {
            let text = match result {
                Ok(v) => v
                    .as_str()
                    .filter(|s| !s.is_empty())
                    .unwrap_or("未识别到文字")
                    .to_owned(),
                Err(e) => e,
            };
            Some(text)
        }
    }
    pub fn open(
        &mut self,
        owner: HWND,
        root: &Path,
        bounds: RECT,
        preferences: Option<HWND>,
    ) -> Result<()> {
        match menu(
            owner,
            &[
                ("读取 Codex 额度", false),
                ("用本机 NPU 提取此屏文字", false),
                ("识别选择的图片…", false),
                ("选择 NPU 运行环境…", false),
            ],
        )? {
            Some(0) => self.request_quota(root),
            Some(1) | Some(2) if self.pending.is_some() => Err("本机工具正在运行".into()),
            Some(i @ (1 | 2)) => {
                let (python, models) = npu_config(root)?;
                let image = if i == 1 {
                    let visible = preferences.filter(|h| unsafe { IsWindowVisible(*h).as_bool() });
                    if let Some(h) = visible {
                        unsafe {
                            let _ = ShowWindow(h, SW_HIDE);
                            let _ = windows::Win32::Graphics::Dwm::DwmFlush();
                        }
                    }
                    let image = prismglass_shelf::capture_region(bounds);
                    if let Some(h) = visible {
                        unsafe {
                            let _ = ShowWindow(h, SW_SHOWNOACTIVATE);
                        }
                    }
                    let mut bytes = Vec::new();
                    image?.write_png(&mut bytes)?;
                    bytes
                } else {
                    let Some(file) = choose_file(
                        owner,
                        w!("图片\0*.png;*.jpg;*.jpeg;*.bmp\0"),
                        w!("选择要在本机识别的图片"),
                    )?
                    else {
                        return Ok(());
                    };
                    let mut bytes = Vec::new();
                    fs::File::open(file)?
                        .take(16 * 1024 * 1024 + 1)
                        .read_to_end(&mut bytes)?;
                    bytes
                };
                self.start(false, move || recognize(python, models, image))
            }
            Some(3) => {
                let Some(python) = choose_file(
                    owner,
                    w!("Python 解释器\0python.exe\0"),
                    w!("选择已安装 NPU 环境中的 python.exe"),
                )?
                else {
                    return Ok(());
                };
                let inferred = python
                    .parent()
                    .and_then(Path::parent)
                    .and_then(Path::parent)
                    .ok_or("无法定位 NPU 模型目录")?;
                let Some(fields) = crate::dock_settings_ui::edit_fields(
                    owner,
                    "本机 NPU 运行环境",
                    &[("模型根目录", inferred.to_string_lossy().into_owned())],
                )?
                else {
                    return Ok(());
                };
                let models = PathBuf::from(fields[0].trim());
                if !python
                    .file_name()
                    .is_some_and(|n| n.eq_ignore_ascii_case("python.exe"))
                    || !models.is_absolute()
                    || !["ocr-det.onnx", "ocr-rec.onnx"]
                        .iter()
                        .all(|n| models.join("models").join(n).is_file())
                {
                    return Err("请选择有效的解释器与含 models 的运行目录".into());
                }
                save_json(
                    &root.join("npu.json"),
                    &json!({"python":python,"root":models}),
                )
            }
            _ => Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn synthetic_ocr_child() -> Result<()> {
        let Some(directory) = std::env::var_os("PRISMGLASS_TEST_OCR_CHILD_DIR") else {
            return Ok(());
        };
        let directory = PathBuf::from(directory).canonicalize()?;
        let temp = std::env::temp_dir().canonicalize()?;
        assert_eq!(directory.parent(), Some(temp.as_path()));
        assert!(directory.file_name().unwrap().to_string_lossy().starts_with("prism-ocr-cancel-"));
        match std::env::var("PRISMGLASS_TEST_OCR_CHILD_MODE")?.as_str() {
            "wait" => {
                fs::File::options().write(true).create_new(true).open(directory.join("started"))?;
                thread::sleep(Duration::from_secs(8));
                fs::File::options().write(true).create_new(true).open(directory.join("escaped"))?;
            }
            "return" => println!("synthetic-ocr-fresh-result"),
            _ => return Err("Unknown isolated child fixture mode".into()),
        }
        Ok(())
    }

    #[test]
    fn cancel_owned_ocr_child_and_retry_with_a_new_job() -> Result<()> {
        let fixture = tempfile::Builder::new().prefix("prism-ocr-cancel-").tempdir()?;
        let root = fixture.path();
        let exe = std::env::current_exe()?;
        let child = |mode| {
            let mut command = Command::new(&exe);
            let test_module = module_path!().split_once("::").unwrap().1;
            command.args(["--exact", &format!("{test_module}::synthetic_ocr_child"), "--nocapture"])
                .env("PRISMGLASS_TEST_OCR_CHILD_DIR", root)
                .env("PRISMGLASS_TEST_OCR_CHILD_MODE", mode);
            command
        };
        let cancel = Cancel::default();
        let ready = root.join("started");
        let signal = cancel.clone();
        let watcher = thread::spawn(move || {
            let start = std::time::Instant::now();
            while !ready.is_file() && start.elapsed() < Duration::from_secs(12) {
                thread::sleep(Duration::from_millis(5));
            }
            assert!(ready.is_file(), "synthetic process did not start");
            let at = std::time::Instant::now();
            signal.request();
            at
        });
        let read = |input: ChildStdin, output: ChildStdout| -> Result<Value> {
            drop(input);
            let mut buffer = String::new();
            output.take(32_768).read_to_string(&mut buffer)?;
            Ok(json!(buffer))
        };
        let stopped = worker(&mut child("wait"), Duration::from_secs(15), Some(&cancel), read);
        let canceled_at = watcher.join().expect("watch fixture start");
        assert!(canceled_at.elapsed() < Duration::from_secs(3));
        assert!(stopped.unwrap_err().to_string().contains("已取消识别"));
        assert!(!root.join("escaped").exists());
        let clean = Cancel::default();
        let answer = worker(&mut child("return"), Duration::from_secs(12), Some(&clean), read)?;
        assert!(answer.as_str().unwrap().contains("synthetic-ocr-fresh-result"));
        Ok(())
    }

    #[test]
    fn account_windows_are_separate_and_unknown_is_not_full() {
        let data = json!({"rateLimitsByLimitId":{"codex":{"primary":{"usedPercent":32,"windowDurationMins":300,"resetsAt":123},"secondary":{"usedPercent":5,"windowDurationMins":10080,"resetsAt":456}}}});
        assert_eq!(quota_summary(&data).unwrap(), json!({"week":95,"short":68,"shortMinutes":300,"weekReset":456,"shortReset":123}));
        assert!(quota_summary(&json!({"rateLimits":{}})).is_err());
    }
    #[test]
    fn quota_cache_loads_without_contacting_sources() {
        let dir = tempfile::tempdir().unwrap();
        save_json(
            &dir.path().join("quota-cache.json"),
            &json!({"week":23,"at":100}),
        )
        .unwrap();
        let cache = LocalTools::restore(dir.path());
        assert_eq!(cache.quota, "23%");
        assert!(cache.quota_info.contains("上次记录"));
    }

    #[test]
    #[ignore = "requires explicitly configured local NPU and a synthetic text image"]
    fn real_npu_reads_a_controlled_image() {
        let model_root = PathBuf::from(std::env::var_os("PRISMGLASS_NPU_TEST_RUNTIME").unwrap());
        let png = fs::read(std::env::var_os("PRISMGLASS_NPU_TEST_PNG").unwrap()).unwrap();
        let result =
            recognize(model_root.join("venv/Scripts/python.exe"), model_root, png).unwrap();
        assert!(
            result
                .as_str()
                .unwrap()
                .to_ascii_uppercase()
                .contains("PRISMGLASS"),
            "synthetic title not recognized"
        );
    }
}
