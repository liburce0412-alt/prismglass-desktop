use super::*;
use crate::{appearance, local_tools, recognition_job::{Outcome, RecognitionJob}, updates};
use std::{
    ffi::OsString,
    fs,
    os::windows::ffi::OsStringExt,
    path::{Path, PathBuf},
    sync::mpsc,
    thread,
};
use windows::{
    Win32::{
        Foundation::{GlobalFree, HANDLE},
        Graphics::Dwm::DwmFlush,
        System::{
            Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, CoTaskMemFree, IPersistFile},
            DataExchange::{CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData},
            Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock},
            Ole::CF_UNICODETEXT,
            Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS},
            Registry::{HKEY_CURRENT_USER, RRF_RT_REG_BINARY, RegGetValueW},
        },
        UI::{
            Input::KeyboardAndMouse::{
                HOT_KEY_MODIFIERS, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, MOD_SHIFT, RegisterHotKey,
                UnregisterHotKey, VK_F1, VK_SPACE,
            },
            Shell::{
                FOLDERID_LocalAppData, FOLDERID_Startup, IShellLinkW, KF_FLAG_DEFAULT,
                SHGetKnownFolderPath, ShellLink,
            },
        },
    },
    core::{GUID, Interface},
};

const KEY_A: i32 = 0x1850;
const KEY_B: i32 = 0x1851;
const START_LINK: &str = "PrismGlass 美化桌面.lnk";

pub(crate) fn is_launcher_hotkey(id: usize) -> bool {
    [KEY_A as usize, KEY_B as usize].contains(&id)
}

fn shortcut(value: &str) -> Result<(HOT_KEY_MODIFIERS, u32)> {
    let mut parts = value.split('+');
    let key = parts.next_back().ok_or("快捷键无效")?;
    let mut modifiers = MOD_NOREPEAT;
    for part in parts {
        let flag = match part {
            "Ctrl" => MOD_CONTROL,
            "Shift" => MOD_SHIFT,
            "Alt" => MOD_ALT,
            _ => return Err("快捷键含有不支持的修饰键".into()),
        };
        if (modifiers.0 & flag.0) != 0 {
            return Err("请勿重复设置修饰键".into());
        }
        modifiers |= flag;
    }
    if modifiers == MOD_NOREPEAT {
        return Err("请包含 Ctrl、Alt 或 Shift".into());
    }
    let vk = match key {
        "Space" => VK_SPACE.0.into(),
        s if s.len() == 1 && s.as_bytes()[0].is_ascii_alphanumeric() => {
            u32::from(s.as_bytes()[0].to_ascii_uppercase())
        }
        s if s.starts_with('F') => {
            let f = s[1..]
                .parse::<u32>()
                .ok()
                .filter(|n| (1..=12).contains(n))
                .ok_or("请选择 F1 至 F12")?;
            u32::from(VK_F1.0) + f - 1
        }
        _ => return Err("请选择字母、数字、空格或 F1 至 F12".into()),
    };
    Ok((modifiers, vk))
}

#[derive(Default)]
pub(crate) struct Hotkey {
    pub current: String,
    pub error: String,
    active: Option<(HWND, i32)>,
}

impl Hotkey {
    pub(super) fn bind(&mut self, owner: HWND, value: &str) -> Result<()> {
        if self.current == value && self.active.is_some() {
            self.error.clear();
            return Ok(());
        }
        let next = if !value.is_empty() {
            let (modifiers, key) = shortcut(value)?;
            let id = if self.active.is_some_and(|(_, id)| id == KEY_A) {
                KEY_B
            } else {
                KEY_A
            };
            if unsafe { RegisterHotKey(Some(owner), id, modifiers, key) }.is_err() {
                self.error = format!("{value} 已被占用，请换一个组合键");
                return Err(self.error.clone().into());
            }
            Some((owner, id))
        } else {
            None
        };
        // Keep the previous binding alive until registration of its replacement succeeds.
        if let Some((window, id)) = self.active {
            if let Err(error) = unsafe { UnregisterHotKey(Some(window), id) } {
                if let Some((owner, key)) = next {
                    let _ = unsafe { UnregisterHotKey(Some(owner), key) };
                }
                return Err(error.into());
            }
        }
        self.active = next;
        self.current = value.to_owned();
        self.error.clear();
        Ok(())
    }
}

impl Drop for Hotkey {
    fn drop(&mut self) {
        if let Some((owner, id)) = self.active.take() {
            let _ = unsafe { UnregisterHotKey(Some(owner), id) };
        }
    }
}

impl Host<'_> {
    pub(in crate::host) fn register_launcher_hotkey(&mut self) {
        let key = self.appearance.data["hotkey"]
            .as_str()
            .unwrap_or("Ctrl+Alt+Space");
        if let Err(error) = self.launcher_hotkey.bind(self.owner.0, key) {
            self.launcher_hotkey.error = error.to_string();
        }
    }
}

pub(crate) fn pause_for_power(data: &Value) -> bool {
    if data["manualPaused"] == true
        || (data["pauseOnRemote"] != false && unsafe { GetSystemMetrics(SM_REMOTESESSION) } != 0)
    {
        return true;
    }
    let mut state = SYSTEM_POWER_STATUS::default();
    unsafe { GetSystemPowerStatus(&mut state) }.is_ok()
        && ((data["pauseOnBattery"] == true && state.ACLineStatus == 0)
            || (data["pauseOnPowerSaver"] != false && state.SystemStatusFlag != 0))
}

fn folder(id: &GUID) -> Result<PathBuf> {
    unsafe {
        let ptr = SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None)?;
        let path = PathBuf::from(OsString::from_wide(ptr.as_wide()));
        CoTaskMemFree(Some(ptr.0.cast()));
        Ok(path)
    }
}

pub(super) fn companion() -> Option<PathBuf> {
    let root = folder(&FOLDERID_LocalAppData)
        .ok()?
        .join(r"Programs\PrismGlassCompanion");
    let file = root.join("prismglass-companion-launcher.exe");
    (file.is_file() && root.join("seed.json").is_file()).then_some(file)
}

fn startup_disabled() -> bool {
    let mut value = [0u8; 64];
    let mut length = value.len() as u32;
    unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!(r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\StartupFolder"),
            &HSTRING::from(START_LINK),
            RRF_RT_REG_BINARY,
            None,
            Some(value.as_mut_ptr().cast()),
            Some(&mut length),
        )
    }
    .is_ok()
        && length >= 4
        && matches!(value[0], 3 | 7)
}

fn startup_link(launcher: &Path, path: &Path, enabled: Option<bool>) -> Result<Value> {
    let existing = path.try_exists()?;
    if existing {
        let (current, args) =
            crate::apps::shortcut_target(path).ok_or("无法核对已有的启动项，已保留原文件")?;
        if !args.trim().is_empty()
            || !current
                .to_string_lossy()
                .trim_start_matches(r"\\?\")
                .eq_ignore_ascii_case(launcher.to_string_lossy().trim_start_matches(r"\\?\"))
        {
            return Err("同名启动项指向其他程序，已保留原文件".into());
        }
    }
    match (existing, enabled) {
        (true, Some(false)) => fs::remove_file(path)?,
        (false, Some(true)) => unsafe {
            let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
            let dir = launcher.parent().ok_or("无法定位桌面版启动器")?;
            link.SetPath(&HSTRING::from(launcher.as_os_str()))?;
            link.SetWorkingDirectory(&HSTRING::from(dir.as_os_str()))?;
            link.SetDescription(w!("PrismGlass 美化桌面"))?;
            link.SetIconLocation(&HSTRING::from(dir.join("PrismGlass.ico").as_os_str()), 0)?;
            let temp = tempfile::Builder::new()
                .suffix(".lnk")
                .tempfile_in(path.parent().ok_or("找不到启动目录")?)?
                .into_temp_path();
            link.cast::<IPersistFile>()?
                .Save(&HSTRING::from(temp.as_os_str()), true)?;
            temp.persist_noclobber(path)?;
        },
        _ => {}
    }
    let registered = path.try_exists()?;
    let disabled = registered && startup_disabled();
    Ok(
        json!({"enabled":registered&&!disabled,"registered":registered,"systemDisabled":disabled,"error":""}),
    )
}

fn startup(enabled: Option<bool>) -> Value {
    let result = (|| -> Result<Value> {
        let launcher = updates::launcher().ok_or("使用安装版桌面后可设置开机自启。")?;
        startup_link(
            &launcher,
            &folder(&FOLDERID_Startup)?.join(START_LINK),
            enabled,
        )
    })();
    result.unwrap_or_else(
        |error| json!({"error":error.to_string(),"enabled":false,"registered":false}),
    )
}

pub(crate) fn clipboard(owner: HWND, text: &str) -> Result<()> {
    if text.is_empty() {
        return Err("没有可复制的文字".into());
    }
    let data: Vec<u16> = text.encode_utf16().chain([0]).collect();
    unsafe {
        let block = GlobalAlloc(GMEM_MOVEABLE, data.len() * 2)?;
        let result = (|| -> Result<()> {
            let buffer = GlobalLock(block).cast::<u16>();
            if buffer.is_null() {
                return Err(windows::core::Error::from_win32().into());
            }
            std::ptr::copy_nonoverlapping(data.as_ptr(), buffer, data.len());
            let _ = GlobalUnlock(block);
            OpenClipboard(Some(owner))?;
            let write = EmptyClipboard()
                .and_then(|_| SetClipboardData(u32::from(CF_UNICODETEXT.0), Some(HANDLE(block.0))));
            let _ = CloseClipboard();
            write?;
            Ok(())
        })();
        if result.is_err() {
            let _ = GlobalFree(Some(block));
        }
        result
    }
}

type Reply = std::result::Result<Value, String>;
type Pending = Option<mpsc::Receiver<Reply>>;

#[derive(Default)]
pub(super) struct Recognition {
    job: RecognitionJob<Reply>,
    text: String,
}

impl Recognition {
    pub(super) fn clear(&mut self) {
        self.job.cancel();
        self.text.clear();
    }

    fn clear_from_ui(&mut self, browser: &Browser) -> Result<()> {
        self.clear();
        self.send(browser, if self.job.busy() { "正在取消…" } else { "已清除" }, false)
    }

    fn capture(&mut self, host: &Host<'_>, index: usize, browser: &Browser) -> Result<()> {
        if self.job.busy() {
            return self.send(browser, if self.job.canceling() { "正在取消…" } else { "正在识别…" }, false);
        }
        let (python, models) = local_tools::npu_config(&host.data_root)?;
        self.text.clear();
        unsafe {
            let _ = ShowWindow(browser.hwnd, SW_HIDE);
            let _ = DwmFlush();
        }
        let image = prismglass_shelf::capture_region(host.screens[index].display.bounds);
        browser.reveal();
        let image = image?;
        self.job.start(move |cancel| {
            let result = (|| -> Result<Value> {
                cancel.check()?;
                let mut data = Vec::new();
                image.write_png(&mut data)?;
                local_tools::recognize_with_cancel(python, models, data, Some(&cancel))
            })();
            result.map_err(|e| e.to_string())
        })?;
        Ok(())
    }

    fn send(&self, browser: &Browser, message: &str, error: bool) -> Result<()> {
        browser.send(json!({"type":"npu-result","text":self.text,"error":error,"message":message,
            "busy":self.job.busy(),"canceling":self.job.canceling()}))
    }

    pub(super) fn poll(&mut self, browser: &Browser) -> Result<()> {
        let Some(outcome) = self.job.poll() else { return Ok(()) };
        match outcome {
            Outcome::Finished(Ok(value)) => {
                self.text = value.as_str().unwrap_or("").to_owned();
                self.send(
                    browser,
                    if self.text.is_empty() {
                        "未识别到文字"
                    } else {
                        "识别结果只保留在当前窗口。"
                    },
                    false,
                )
            }
            Outcome::Finished(Err(error)) => self.send(browser, &error, true),
            Outcome::Canceled => self.send(browser, "已取消", false),
            Outcome::WorkerStopped => self.send(browser, "本机识别进程已退出", true),
        }
    }
}

#[derive(Default)]
pub(super) struct UpdateStatus {
    pending: Pending,
    automatic: bool,
}

impl UpdateStatus {
    fn send(&self, browser: &Browser, state: &str, message: &str, latest: &str) -> Result<()> {
        browser.send(json!({"type":"updates","value":{
            "current":env!("CARGO_PKG_VERSION"),"automaticSupported":updates::launcher().is_some(),
            "automaticEnabled":self.automatic,"state":state,"message":message,"latest":latest
        }}))
    }

    fn request(&mut self, browser: &Browser, check: bool, automatic: Option<bool>) -> Result<()> {
        let Some(launcher) = updates::launcher() else {
            return self.send(
                browser,
                "idle",
                "请通过独立桌面启动器打开，以检查和应用更新。",
                "",
            );
        };
        // Never discard a user's revocation just because an older network
        // operation is busy. Persist this local-only launcher setting in message
        // order, then replace the old response; the download watcher cancels it.
        if let Some(on) = automatic {
            if let Err(error) = updates::launch_command(
                &launcher,
                &["--automatic-updates", if on { "on" } else { "off" }],
            ) {
                return self.send(browser, "error", &error.to_string(), "");
            }
            self.automatic = on;
            self.pending = None;
        } else if self.pending.is_some() {
            return self.send(browser, "checking", "正在读取更新状态…", "");
        }
        let check = check || automatic == Some(true);
        if check {
            self.send(browser, "checking", "正在检查独立桌面更新…", "")?;
        }
        let (tx, rx) = mpsc::sync_channel(1);
        thread::Builder::new()
            .name("PrismGlass desktop update status".into())
            .spawn(move || {
                let result = (|| -> Result<Value> {
                    let checked = if check {
                        updates::launch_command(&launcher, &["--check-updates"])?
                    } else {
                        String::new()
                    };
                    let mut value: Value = serde_json::from_str(&updates::launch_command(
                        &launcher,
                        &["--update-status"],
                    )?)?;
                    value["checked"] = json!(check);
                    value["available"] =
                        json!(checked.lines().find_map(|s| s.strip_prefix("available=")));
                    Ok(value)
                })();
                let _ = tx.send(result.map_err(|e| e.to_string()));
            })?;
        self.pending = Some(rx);
        Ok(())
    }

    pub(super) fn poll(&mut self, browser: &Browser) -> Result<()> {
        let Some(rx) = self.pending.as_ref() else {
            return Ok(());
        };
        let result = match rx.try_recv() {
            Ok(result) => result,
            Err(mpsc::TryRecvError::Empty) => return Ok(()),
            Err(_) => Err("更新器未返回状态".into()),
        };
        self.pending = None;
        let value = match result {
            Ok(v) => v,
            Err(error) => return self.send(browser, "error", &error, ""),
        };
        self.automatic = value["automatic"] == true;
        if let Some(latest) = value["pending"]["version"].as_str() {
            return self.send(
                browser,
                if self.automatic {
                    "ready"
                } else {
                    "installer-ready"
                },
                if self.automatic {
                    "新版已通过校验，将在下次启动时试用。"
                } else {
                    "已手动安装此版本，将在下次启动时试用；自动更新仍关闭。"
                },
                latest,
            );
        }
        if let Some(latest) = value["available"].as_str() {
            return self.send(
                browser,
                "available",
                "发现新版本，尚未暂存。可开启自动更新后重新检查。",
                latest,
            );
        }
        if value["checked"] == true {
            self.send(
                browser,
                "current",
                "检查完成，当前无待启用更新。",
                value["active"]["version"].as_str().unwrap_or(""),
            )
        } else {
            self.send(browser, "idle", "点击检查独立桌面的最新版本。", "")
        }
    }
}

impl Workspace {
    fn npu_status(&self, host: &Host<'_>) -> Result<()> {
        let status = match local_tools::npu_config(&host.data_root) {
            Ok(_) => {
                json!({"available":true,"error":false,"message":"使用本机 NPU 识别，结果只保留在当前窗口。"})
            }
            Err(error) => json!({"available":false,"error":false,"message":error.to_string()}),
        };
        self.browser
            .send(json!({"type":"npu-status","value":status}))
    }

    pub(super) fn publish_system(&mut self, host: &Host<'_>) -> Result<()> {
        self.browser
            .send(json!({"type":"startup","value":startup(None)}))?;
        self.npu_status(host)?;
        self.updates.request(&self.browser, false, None)
    }

    pub(super) fn system_action(
        &mut self,
        host: &mut Host<'_>,
        index: usize,
        action: &str,
        msg: &Value,
    ) -> Result<()> {
        let owner = self.browser.hwnd;
        match action {
            "startup" | "startup-read" => {
                let enabled = (action == "startup")
                    .then(|| msg["enabled"].as_bool().ok_or("启动开关无效"))
                    .transpose()?;
                self.browser
                    .send(json!({"type":"startup","value":startup(enabled)}))?;
            }
            "system" => match msg["command"].as_str() {
                Some("windows-settings") => local_tools::shell(owner, "ms-settings:")?,
                Some("startup-settings") => local_tools::shell(owner, "ms-settings:startupapps")?,
                Some("cursor-settings") => {
                    let cmd = match appearance::menu(
                        owner,
                        &[
                            ("指针样式和大小", false),
                            ("指针拖尾", false),
                            ("Windows 鼠标设置", false),
                        ],
                    )? {
                        Some(0) => appearance::POINTER,
                        Some(1) => appearance::CURSOR,
                        Some(2) => return local_tools::shell(owner, "ms-settings:mousetouchpad"),
                        _ => return Ok(()),
                    };
                    host.settings_owner = Some(owner);
                    let result = host.command(index, cmd);
                    host.settings_owner = None;
                    result?;
                }
                _ => return Err("未知系统操作".into()),
            },
            "updates-check" => self.updates.request(&self.browser, true, None)?,
            "updates-auto" => self.updates.request(
                &self.browser,
                false,
                Some(msg["enabled"].as_bool().ok_or("自动更新开关无效")?),
            )?,
            "companion-open" => {
                let launcher = companion().ok_or("请先安装独立的伴随屏应用")?;
                local_tools::shell(owner, &launcher.to_string_lossy())?;
            }
            "npu-read" => self.npu_status(host)?,
            "npu-clear" => self.recognition.clear_from_ui(&self.browser)?,
            "npu-copy" => match clipboard(owner, &self.recognition.text) {
                Ok(()) => self.recognition.send(&self.browser, "已复制", false)?,
                Err(error) => self
                    .recognition
                    .send(&self.browser, &error.to_string(), true)?,
            },
            "npu-capture"
                if self.section == "npu"
                    && !self.apps
                    && self.open
                    && host.display_awake
                    && on_input_desktop() =>
            {
                if let Err(error) = self.recognition.capture(host, index, &self.browser) {
                    self.recognition
                        .send(&self.browser, &error.to_string(), true)?;
                }
            }
            _ => {}
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn keyboard_shortcut_contract() {
        assert_eq!(shortcut("Ctrl+Alt+Space").unwrap().1, u32::from(VK_SPACE.0));
        assert_eq!(shortcut("Shift+F12").unwrap().1, u32::from(VK_F1.0) + 11);
        assert_eq!(shortcut("Ctrl+1").unwrap().1, u32::from(b'1'));
        for invalid in [
            "Alt",
            "Alt+",
            "Alt+F0",
            "Ctrl+Ctrl+T",
            "F1",
            "Win+Shift+S",
            "Shift+❄",
        ] {
            assert!(shortcut(invalid).is_err());
        }
    }
    #[test]
    fn startup_preserves_unrelated_shortcuts() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let _apartment = crate::app_center::library::Apartment::enter();
        let path = temp.path().join(START_LINK);
        let exe = std::env::current_exe()?;
        assert_eq!(startup_link(&exe, &path, Some(true))?["registered"], true);
        assert!(startup_link(&temp.path().join("another.exe"), &path, Some(false)).is_err());
        assert!(path.is_file());
        assert_eq!(startup_link(&exe, &path, Some(false))?["registered"], false);
        assert!(!path.exists());
        Ok(())
    }
}
