use std::{
    collections::BTreeMap,
    os::windows::ffi::OsStrExt,
    path::{Path, PathBuf},
};

use windows::{
    Win32::{
        Foundation::{CloseHandle, HWND, LPARAM, PROPERTYKEY},
        Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute},
        System::{
            Com::{
                CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
                CoTaskMemFree, CoUninitialize, IBindCtx, IPersistFile, STGM_READ,
            },
            Threading::{
                OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
                QueryFullProcessImageNameW,
            },
        },
        UI::{
            Shell::{
                IShellItem2, IShellLinkW, SHCreateItemFromParsingName, SHGetNameFromIDList,
                SIGDN_FILESYSPATH, SLGP_RAWPATH, ShellLink,
            },
            WindowsAndMessaging::*,
        },
    },
    core::{BOOL, GUID, Interface, PCWSTR, PWSTR},
};

use crate::{Result, desktop::Action, stage::Identity};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    Open,
    Minimized,
}

#[derive(Clone, PartialEq, Eq)]
pub struct Target {
    pub hwnd: HWND,
    pub title: String,
    identity: Identity,
}

impl Target {
    pub(crate) fn verified(hwnd: HWND, title: String) -> Option<Self> {
        Some(Self {
            hwnd,
            title,
            identity: Identity::of(hwnd)?,
        })
    }

    pub(crate) fn current(&self) -> bool {
        unsafe {
            IsWindow(Some(self.hwnd)).as_bool() && Identity::of(self.hwnd) == Some(self.identity)
        }
    }
}

fn class(hwnd: HWND) -> String {
    let mut wide = [0u16; 128];
    let used = unsafe { GetClassNameW(hwnd, &mut wide) };
    String::from_utf16_lossy(&wide[..used.max(0) as usize])
}

fn process_path(hwnd: HWND) -> Option<PathBuf> {
    let mut pid = 0;
    unsafe {
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
    }
    image_path(pid)
}

fn image_path(pid: u32) -> Option<PathBuf> {
    unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut wide = [0u16; 2048];
        let mut length = wide.len() as u32;
        let reply = QueryFullProcessImageNameW(
            process,
            PROCESS_NAME_WIN32,
            PWSTR(wide.as_mut_ptr()),
            &mut length,
        );
        let _ = CloseHandle(process);
        reply.ok()?;
        let path = String::from_utf16_lossy(&wide[..length as usize]);
        Some(PathBuf::from(path))
    }
}

#[derive(Clone, PartialEq, Eq)]
pub struct RunningApp {
    pub path: PathBuf,
    pub label: String,
    pub windows: Vec<Target>,
}

pub fn running() -> Vec<RunningApp> {
    #[derive(Default)]
    struct Scan {
        paths: BTreeMap<u32, Option<PathBuf>>,
        apps: BTreeMap<String, RunningApp>,
    }
    unsafe extern "system" fn visit(window: HWND, data: LPARAM) -> BOOL {
        let scan = unsafe { &mut *(data.0 as *mut Scan) };
        let Some(title) = visible_title(window) else {
            return BOOL(1);
        };
        let Some(target) = Target::verified(window, title) else {
            return BOOL(1);
        };
        let mut pid = target.identity.process;
        let window_class = class(window);
        if pid == std::process::id()
            || matches!(
                window_class.as_str(),
                "Progman"
                    | "WorkerW"
                    | "Shell_TrayWnd"
                    | "Shell_SecondaryTrayWnd"
                    | "RainmeterMeterWindow"
            )
        {
            return BOOL(1);
        }
        if window_class == "ApplicationFrameWindow" {
            let Some(application) = framed_app_pid(window, pid) else {
                return BOOL(1);
            };
            pid = application;
        }
        let Some(path) = scan
            .paths
            .entry(pid)
            .or_insert_with(|| image_path(pid))
            .as_ref()
        else {
            return BOOL(1);
        };
        let stem = path
            .file_stem()
            .and_then(|name| name.to_str())
            .unwrap_or("");
        let name = stem.to_ascii_lowercase();
        if name.is_empty()
            || matches!(
                name.as_str(),
                "liquiddesktop"
                    | "rainmeter"
                    | "nexus"
                    | "prismglass-desktop"
                    | "prismglass-companion"
            )
        {
            return BOOL(1);
        }
        let key = path.to_string_lossy().to_lowercase();
        let entry = scan.apps.entry(key).or_insert_with(|| RunningApp {
            path: path.clone(),
            label: if name == "explorer" {
                "文件资源管理器".into()
            } else {
                stem.into()
            },
            windows: Vec::new(),
        });
        entry.windows.push(target);
        BOOL(1)
    }

    let mut scan = Scan::default();
    unsafe {
        let _ = EnumWindows(Some(visit), LPARAM((&mut scan as *mut Scan) as isize));
    }
    scan.apps
        .into_values()
        .map(|mut group| {
            group.windows.sort_by_key(|window| window.hwnd.0 as usize);
            group
        })
        .collect()
}

fn framed_app_pid(frame: HWND, host: u32) -> Option<u32> {
    struct Worker {
        host: u32,
        app: Option<u32>,
        ambiguous: bool,
    }
    unsafe extern "system" fn visit(child: HWND, data: LPARAM) -> BOOL {
        let context = unsafe { &mut *(data.0 as *mut Worker) };
        if class(child) != "Windows.UI.Core.CoreWindow" {
            return BOOL(1);
        }
        let mut pid = 0;
        unsafe {
            GetWindowThreadProcessId(child, Some(&mut pid));
        }
        if pid != 0 && pid != context.host {
            if context.app.is_some_and(|previous| previous != pid) {
                context.ambiguous = true;
                return BOOL(0);
            }
            context.app = Some(pid);
        }
        BOOL(1)
    }
    let mut worker = Worker {
        host,
        app: None,
        ambiguous: false,
    };
    unsafe {
        let _ = EnumChildWindows(
            Some(frame),
            Some(visit),
            LPARAM((&mut worker as *mut Worker) as isize),
        );
    }
    if worker.ambiguous { None } else { worker.app }
}

fn visible_title(hwnd: HWND) -> Option<String> {
    unsafe {
        let style = WINDOW_EX_STYLE(GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32);
        if !IsWindowVisible(hwnd).as_bool()
            || GetWindow(hwnd, GW_OWNER).is_ok()
            || style.contains(WS_EX_TOOLWINDOW)
            || style.contains(WS_EX_NOACTIVATE)
        {
            return None;
        }
        let mut cloaked = 0u32;
        let _ = DwmGetWindowAttribute(hwnd, DWMWA_CLOAKED, (&mut cloaked as *mut u32).cast(), 4);
        if cloaked != 0 {
            return None;
        }
        let mut title = [0u16; 256];
        let used = GetWindowTextW(hwnd, &mut title);
        (used > 0).then(|| String::from_utf16_lossy(&title[..used as usize]))
    }
}

pub(crate) fn process_name(hwnd: HWND) -> Option<String> {
    Some(
        process_path(hwnd)?
            .file_name()?
            .to_str()?
            .to_ascii_lowercase(),
    )
}

pub(crate) fn shortcut_target(path: &Path) -> Option<(PathBuf, String)> {
    const TARGET_PARSING_PATH: PROPERTYKEY = PROPERTYKEY {
        fmtid: GUID::from_u128(0xb9b4b3fc_2b51_4a42_b5d8_324146afcf25),
        pid: 2,
    };
    let name: Vec<_> = path.as_os_str().encode_wide().chain([0]).collect();
    unsafe {
        let initialized = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        if !initialized.is_ok() && initialized.0 as u32 != 0x80010106 {
            return None;
        }
        let result = (|| {
            let link: IShellLinkW =
                CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).ok()?;
            link.cast::<IPersistFile>()
                .ok()?
                .Load(PCWSTR(name.as_ptr()), STGM_READ)
                .ok()?;
            let mut target = vec![0u16; 32768];
            let mut arguments = vec![0u16; 32768];
            link.GetArguments(&mut arguments).ok()?;
            let local =
                |path: &Path| path.is_absolute() && !path.to_string_lossy().starts_with(r"\\");
            let direct = [0, SLGP_RAWPATH.0 as u32].into_iter().find_map(|flags| {
                target.fill(0);
                link.GetPath(&mut target, std::ptr::null_mut(), flags)
                    .ok()?;
                let path = PathBuf::from(String::from_utf16_lossy(
                    &target[..target.iter().position(|&c| c == 0)?],
                ));
                local(&path).then_some(path)
            });
            let path = direct
                .clone()
                .filter(|path| path.exists())
                .or_else(|| {
                    let item: IShellItem2 =
                        SHCreateItemFromParsingName(PCWSTR(name.as_ptr()), None::<&IBindCtx>)
                            .ok()?;
                    let field = item.GetString(&TARGET_PARSING_PATH).ok()?;
                    if field.is_null() {
                        return None;
                    }
                    let resolved = field.to_string().ok().map(PathBuf::from);
                    CoTaskMemFree(Some(field.0.cast()));
                    resolved.filter(|path| local(path))
                })
                .or_else(|| {
                    let id = link.GetIDList().ok()?;
                    if id.is_null() {
                        return None;
                    }
                    let name = SHGetNameFromIDList(id, SIGDN_FILESYSPATH);
                    CoTaskMemFree(Some(id.cast()));
                    let name = name.ok()?;
                    let path = name.to_string().ok().map(PathBuf::from);
                    CoTaskMemFree(Some(name.0.cast()));
                    path.filter(|path| local(path))
                })
                .or(direct)?;
            let arguments =
                String::from_utf16_lossy(&arguments[..arguments.iter().position(|&c| c == 0)?]);
            Some((path, arguments))
        })();
        if initialized.is_ok() {
            CoUninitialize();
        }
        result
    }
}

pub(crate) fn owns(action: Action, hwnd: HWND) -> bool {
    // Explorer's other shell windows and the framework host have distinct roles.
    let class_name = class(hwnd);
    match action {
        Action::Explorer => {
            matches!(class_name.as_str(), "CabinetWClass" | "ExploreWClass")
                && process_name(hwnd).as_deref() == Some("explorer.exe")
        }
        Action::Notepad => process_name(hwnd).as_deref() == Some("notepad.exe"),
        Action::Calculator if class_name == "ApplicationFrameWindow" => {
            let mut calculator = false;
            unsafe {
                let _ = EnumChildWindows(
                    Some(hwnd),
                    Some(calculator_child),
                    LPARAM((&mut calculator as *mut bool) as isize),
                );
            }
            calculator
        }
        Action::Calculator => is_calculator(hwnd),
        _ => false,
    }
}

fn is_calculator(hwnd: HWND) -> bool {
    matches!(
        process_name(hwnd).as_deref(),
        Some("calculatorapp.exe" | "calculator.exe" | "calc.exe")
    )
}

unsafe extern "system" fn calculator_child(hwnd: HWND, data: LPARAM) -> BOOL {
    if is_calculator(hwnd) {
        unsafe {
            *(data.0 as *mut bool) = true;
        }
        BOOL(0)
    } else {
        BOOL(1)
    }
}

struct Query {
    action: Action,
    path: Option<PathBuf>,
    matches: Vec<Target>,
}

unsafe extern "system" fn find(hwnd: HWND, data: LPARAM) -> BOOL {
    unsafe {
        let query = &mut *(data.0 as *mut Query);
        if !IsWindowVisible(hwnd).as_bool() || GetWindow(hwnd, GW_OWNER).is_ok() {
            return BOOL(1);
        }
        let mut cloaked = 0u32;
        let _ = DwmGetWindowAttribute(hwnd, DWMWA_CLOAKED, (&mut cloaked as *mut u32).cast(), 4);
        if cloaked != 0 {
            return BOOL(1);
        }
        let mut title = [0u16; 256];
        let used = GetWindowTextW(hwnd, &mut title);
        if used <= 0 {
            return BOOL(1);
        }
        let matches = match &query.path {
            Some(path) => process_path(hwnd).is_some_and(|live| {
                live.to_string_lossy()
                    .eq_ignore_ascii_case(&path.to_string_lossy())
            }),
            None => owns(query.action, hwnd),
        };
        if matches {
            if let Some(target) =
                Target::verified(hwnd, String::from_utf16_lossy(&title[..used as usize]))
            {
                query.matches.push(target);
            }
        }
        BOOL(1)
    }
}

pub fn windows(action: Action) -> Vec<Target> {
    app_windows(action, None)
}

pub(crate) fn shortcut_executable(shortcut: &Path) -> Option<PathBuf> {
    let (path, arguments) = shortcut_target(shortcut)?;
    (arguments.trim().is_empty()
        && path
            .extension()
            .is_some_and(|name| name.eq_ignore_ascii_case("exe")))
    .then_some(path)
}

pub fn shortcut_windows(shortcut: &Path) -> Vec<Target> {
    shortcut_executable(shortcut).map_or_else(Vec::new, |path| {
        app_windows(Action::Shortcut(0), Some(path))
    })
}

pub fn shortcut_owns(shortcut: &Path, hwnd: HWND) -> bool {
    shortcut_executable(shortcut).is_some_and(|path| {
        process_path(hwnd).is_some_and(|live| {
            live.to_string_lossy()
                .eq_ignore_ascii_case(&path.to_string_lossy())
        })
    })
}

fn app_windows(action: Action, path: Option<PathBuf>) -> Vec<Target> {
    let mut query = Query {
        action,
        path,
        matches: Vec::new(),
    };
    unsafe {
        let _ = EnumWindows(Some(find), LPARAM((&mut query as *mut Query) as isize));
    }
    query.matches
}

pub fn activate_window(target: &Target, toggle: bool) -> Result<Outcome> {
    let window = target.hwnd;
    unsafe {
        if !target.current() {
            return Err("所选应用窗口已经关闭".into());
        }
        if toggle && GetForegroundWindow() == window {
            ShowWindowAsync(window, SW_MINIMIZE).ok()?;
            return Ok(Outcome::Minimized);
        }
        if IsIconic(window).as_bool() {
            ShowWindowAsync(window, SW_RESTORE).ok()?;
        }
        if !SetForegroundWindow(window).as_bool() {
            let _ = FlashWindowEx(&FLASHWINFO {
                cbSize: size_of::<FLASHWINFO>() as u32,
                hwnd: window,
                dwFlags: FLASHW_TRAY,
                uCount: 2,
                dwTimeout: 0,
            });
            return Err("Windows 未允许切换焦点，请点任务栏中闪动的应用".into());
        }
    }
    Ok(Outcome::Open)
}
