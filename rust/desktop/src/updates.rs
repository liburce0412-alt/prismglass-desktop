use std::{
    os::windows::process::CommandExt,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::mpsc::{self, Receiver, TryRecvError},
    thread,
};

use windows::{
    Win32::{
        Foundation::{HWND, LPARAM, WPARAM},
        System::Threading::CREATE_NO_WINDOW,
        UI::WindowsAndMessaging::*,
    },
    core::{PCWSTR, w},
};

use crate::Result;

pub const STATUS: usize = 30;
pub const CHECK: usize = 31;
pub const COMPLETE: u32 = WM_APP + 38;

const VERSION: &str = env!("CARGO_PKG_VERSION");
const BUILD: Option<&str> = option_env!("PRISMGLASS_BUILD_ID");
type Response = std::result::Result<String, String>;

pub fn append_menu(menu: HMENU) -> Result<()> {
    unsafe {
        AppendMenuW(menu, MF_STRING, STATUS, w!("桌面版版本与更新状态…"))?;
        AppendMenuW(menu, MF_STRING, CHECK, w!("检查桌面版更新…"))?;
    }
    Ok(())
}

pub(crate) fn launcher() -> Option<PathBuf> {
    let build = BUILD?;
    let executable = std::env::current_exe().ok()?;
    let installed_build = executable.parent()?;
    let versions = installed_build.parent()?;
    let expected_build = format!("{VERSION}-{build}");
    if versions.file_name()?.to_str()? != "versions"
        || installed_build.file_name()?.to_str()? != expected_build
    {
        return None;
    }
    let root = versions.parent()?;
    let launcher = root.join("prismglass-desktop-launcher.exe");
    (root.join("seed.json").is_file() && launcher.is_file()).then_some(launcher)
}

fn run(launcher: &Path, argument: &str) -> Result<String> {
    launch_command(launcher, &[argument])
}

pub(crate) fn launch_command(launcher: &Path, arguments: &[&str]) -> Result<String> {
    let output = Command::new(launcher)
        .args(arguments)
        .creation_flags(CREATE_NO_WINDOW.0)
        .stdin(Stdio::null())
        .output()?;
    if !output.status.success() {
        let message = String::from_utf8_lossy(&output.stderr);
        return Err(if message.trim().is_empty() {
            format!("桌面版启动器返回 {}", output.status).into()
        } else {
            message.trim().to_owned().into()
        });
    }
    Ok(String::from_utf8(output.stdout)?)
}

fn details(launcher: &Path, check: bool) -> Result<String> {
    let checked = if check {
        run(launcher, "--check-updates")?
    } else {
        String::new()
    };
    let staged = checked.lines().any(|line| line == "staged=true");
    let available = checked
        .lines()
        .find_map(|line| line.strip_prefix("available="));
    let status: serde_json::Value = serde_json::from_str(&run(launcher, "--update-status")?)?;
    let active = status["active"]["version"]
        .as_str()
        .ok_or("更新状态缺少版本")?;
    let build = status["active"]["build"]
        .as_str()
        .ok_or("更新状态缺少构建号")?;
    let automatic = match status["automatic"].as_bool() {
        Some(true) => "自动检查已开启",
        Some(false) => "自动检查已关闭",
        None => return Err("更新状态缺少自动检查设置".into()),
    };
    let mut lines = vec![format!("桌面版 {active} · 构建 {build}"), automatic.into()];
    if let Some(pending) = status["pending"]["version"].as_str() {
        let label = if staged {
            "已下载更新"
        } else {
            "待启用更新"
        };
        lines.push(format!("{label} {pending} · 下次启动时试用"));
    } else if let Some(version) = available {
        lines.push(format!(
            "发现版本 {version}，未暂存。可在“检查更新”开启自动更新后重试。"
        ));
    } else if check {
        lines.push("检查完成，当前无待启用更新".into());
    }
    if let Some(previous) = status["previous"]["version"].as_str() {
        lines.push(format!("上一个版本 {previous}"));
    }
    if let Some(failed) = status["failed"]["version"].as_str() {
        lines.push(format!("上次试用失败 {failed}"));
    }
    Ok(lines.join("\n"))
}

fn notice(owner: HWND, result: Response) {
    let (message, icon) = match result {
        Ok(text) => (text, MB_ICONINFORMATION),
        Err(error) => (error, MB_ICONERROR),
    };
    let text: Vec<_> = message.encode_utf16().chain([0]).collect();
    unsafe {
        MessageBoxW(
            Some(owner),
            PCWSTR(text.as_ptr()),
            w!("PrismGlass 桌面版更新"),
            MB_OK | icon,
        );
    }
}

#[derive(Default)]
pub struct Updates {
    pending: Option<Receiver<Response>>,
}

impl Updates {
    pub fn request(&mut self, owner: HWND, check: bool) -> Result<()> {
        if self.pending.is_some() {
            notice(owner, Ok("上一次请求正在处理".into()));
            return Ok(());
        }
        let Some(launcher) = launcher() else {
            notice(
                owner,
                Ok(format!(
                    "桌面版 {VERSION} · 构建 {}\n独立更新器可从正式安装目录使用。",
                    BUILD.unwrap_or("development")
                )),
            );
            return Ok(());
        };
        let (send, receive) = mpsc::sync_channel(1);
        let notify = owner.0 as usize;
        thread::Builder::new()
            .name("PrismGlass desktop updates".into())
            .spawn(move || {
                let _ = send.send(details(&launcher, check).map_err(|error| error.to_string()));
                let _ = unsafe {
                    PostMessageW(Some(HWND(notify as _)), COMPLETE, WPARAM(0), LPARAM(0))
                };
            })?;
        self.pending = Some(receive);
        Ok(())
    }

    pub fn finish(&mut self, owner: HWND) {
        let Some(pending) = self.pending.as_ref() else {
            return;
        };
        let result = match pending.try_recv() {
            Ok(result) => result,
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => Err("无法读取更新结果".into()),
        };
        self.pending = None;
        notice(owner, result);
    }
}
