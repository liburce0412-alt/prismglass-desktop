use std::time::{Duration, Instant};

use windows::{
    Win32::{
        Foundation::{HWND, LPARAM, RECT},
        Graphics::Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTONULL, MONITORINFO, MonitorFromWindow},
        UI::{
            Shell::{SHELLFLAGSTATE, SHGetSettings, SSF_HIDEICONS},
            WindowsAndMessaging::*,
        },
    },
    core::{BOOL, PCWSTR, w},
};

use crate::{Result, stage::Identity, window_recovery::Recovery};

pub const TOGGLE: usize = 25;
const DEF_VIEW: PCWSTR = w!("SHELLDLL_DefView");
const LIST: PCWSTR = w!("SysListView32");

fn class_is(hwnd: HWND, class: &str) -> bool {
    let mut text = [0u16; 32];
    let length = unsafe { GetClassNameW(hwnd, &mut text) };
    length > 0 && String::from_utf16_lossy(&text[..length as usize]).eq_ignore_ascii_case(class)
}

fn shell_process() -> Option<u32> {
    let mut process = 0;
    let shell = unsafe { GetShellWindow() };
    if shell.is_invalid() {
        return None;
    }
    unsafe { GetWindowThreadProcessId(shell, Some(&mut process)) };
    (process != 0).then_some(process)
}

fn shell_root(root: HWND, expected: u32) -> bool {
    let mut process = 0;
    unsafe { GetWindowThreadProcessId(root, Some(&mut process)) };
    process == expected && (class_is(root, "Progman") || class_is(root, "WorkerW"))
}

pub fn is_icon_layer(window: HWND) -> bool {
    let Some(shell) = shell_process() else {
        return false;
    };
    let Ok(view) = (unsafe { GetParent(window) }) else {
        return false;
    };
    let Ok(root) = (unsafe { GetParent(view) }) else {
        return false;
    };
    let mut process = 0;
    unsafe { GetWindowThreadProcessId(window, Some(&mut process)) };
    process == shell
        && shell_root(root, shell)
        && class_is(view, "SHELLDLL_DefView")
        && class_is(window, "SysListView32")
}

fn shell_hides_icons() -> bool {
    let mut flags = SHELLFLAGSTATE::default();
    unsafe {
        SHGetSettings(&mut flags, SSF_HIDEICONS.0);
    }
    // SHELLFLAGSTATE::fHideIcons is bit 12 in the public Windows SDK structure.
    flags._bitfield & (1 << 12) != 0
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ShellLayer {
    Icons,
    Taskbar,
}

impl ShellLayer {
    pub fn reveal(self, window: HWND) -> bool {
        let applicable = match self {
            Self::Icons => is_icon_layer(window) && !shell_hides_icons(),
            Self::Taskbar => shell_process().is_some_and(|shell| is_taskbar(window, shell)),
        };
        // A queued hide can still be pending on Explorer's thread during immediate shutdown.
        !applicable || unsafe { ShowWindowAsync(window, SW_SHOWNA).as_bool() }
    }
}

fn is_taskbar(window: HWND, shell: u32) -> bool {
    let mut process = 0;
    unsafe { GetWindowThreadProcessId(window, Some(&mut process)) };
    process == shell
        && (class_is(window, "Shell_TrayWnd") || class_is(window, "Shell_SecondaryTrayWnd"))
}

pub fn is_shell_surface(window: HWND) -> bool {
    shell_process().is_some_and(|shell| shell_root(window, shell) || is_taskbar(window, shell))
}

fn taskbars(shell: u32) -> Vec<(HWND, RECT)> {
    struct Search {
        shell: u32,
        found: Vec<(HWND, RECT)>,
    }
    unsafe extern "system" fn visit(window: HWND, data: LPARAM) -> BOOL {
        let search = unsafe { &mut *(data.0 as *mut Search) };
        if is_taskbar(window, search.shell) {
            let monitor = unsafe { MonitorFromWindow(window, MONITOR_DEFAULTTONULL) };
            let mut info = MONITORINFO {
                cbSize: size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            if !monitor.is_invalid() && unsafe { GetMonitorInfoW(monitor, &mut info).as_bool() } {
                search.found.push((window, info.rcMonitor));
            }
        }
        BOOL(1)
    }
    let mut search = Search {
        shell,
        found: Vec::new(),
    };
    unsafe {
        let _ = EnumWindows(Some(visit), LPARAM(&mut search as *mut Search as isize));
    }
    search.found
}

fn tray_flyout_visible(shell: u32) -> bool {
    [
        w!("TopLevelWindowForOverflowXamlIsland"),
        w!("NotifyIconOverflowWindow"),
    ]
    .into_iter()
    .any(|class| {
        let Ok(window) = (unsafe { FindWindowW(class, PCWSTR::null()) }) else {
            return false;
        };
        let mut process = 0;
        unsafe { GetWindowThreadProcessId(window, Some(&mut process)) };
        process == shell && unsafe { IsWindowVisible(window).as_bool() }
    })
}

fn visible_target() -> Option<(HWND, Identity)> {
    struct Search {
        shell: u32,
        found: Option<HWND>,
        ambiguous: bool,
    }
    unsafe extern "system" fn visit(root: HWND, data: LPARAM) -> BOOL {
        let state = unsafe { &mut *(data.0 as *mut Search) };
        if !shell_root(root, state.shell) {
            return BOOL(1);
        }
        unsafe {
            let Ok(view) = FindWindowExW(Some(root), None, DEF_VIEW, PCWSTR::null()) else {
                return BOOL(1);
            };
            let Ok(list) = FindWindowExW(Some(view), None, LIST, PCWSTR::null()) else {
                return BOOL(1);
            };
            if IsWindowVisible(list).as_bool() {
                if state.found.replace(list).is_some() {
                    state.ambiguous = true;
                    return BOOL(0);
                }
            }
        }
        BOOL(1)
    }
    let mut search = Search {
        shell: shell_process()?,
        found: None,
        ambiguous: false,
    };
    if shell_hides_icons() {
        return None;
    }
    unsafe {
        let _ = EnumWindows(Some(visit), LPARAM((&mut search as *mut Search) as isize));
    }
    if search.ambiguous {
        return None;
    }
    let window = search.found?;
    if !is_icon_layer(window) {
        return None;
    }
    Some((window, Identity::of(window)?))
}

pub struct DesktopIcons {
    target: Option<(HWND, Identity)>,
    bars: Vec<(HWND, Identity)>,
    show_icons: bool,
    next_poll: Option<Instant>,
    tray_grace: Option<Instant>,
    last_error: Option<String>,
    recovery: Recovery,
}

impl DesktopIcons {
    pub fn new(recovery: Recovery) -> Self {
        Self {
            target: None,
            bars: Vec::new(),
            show_icons: false,
            next_poll: None,
            tray_grace: None,
            last_error: None,
            recovery,
        }
    }

    pub fn temporary_hide(&self) -> bool {
        self.target.is_some_and(|(window, identity)| {
            self.recovery.owns(window, identity) && is_icon_layer(window)
        })
    }

    pub fn toggle(&mut self) -> Result<()> {
        if self.temporary_hide() {
            self.restore_icons()?;
            self.show_icons = true;
            return Ok(());
        }
        let (window, identity) =
            visible_target().ok_or("当前没有可接管的 Explorer 桌面图标层。")?;
        self.hide(window, identity, ShellLayer::Icons)?;
        self.show_icons = false;
        Ok(())
    }

    fn hide(&mut self, window: HWND, identity: Identity, layer: ShellLayer) -> Result<()> {
        self.recovery.shell(window, identity, layer)?;
        if !unsafe { ShowWindowAsync(window, SW_HIDE).as_bool() } {
            self.recovery.release(window, identity);
            return Err("Explorer 暂时无法收起桌面组件。".into());
        }
        match layer {
            ShellLayer::Icons => self.target = Some((window, identity)),
            ShellLayer::Taskbar => self.bars.push((window, identity)),
        }
        Ok(())
    }

    fn restore_icons(&mut self) -> Result<()> {
        let Some((window, identity)) = self.target else {
            return Ok(());
        };
        if self.recovery.owns(window, identity) {
            if !ShellLayer::Icons.reveal(window) {
                return Err("Explorer 暂时无法恢复桌面图标。".into());
            }
            self.recovery.release(window, identity);
        }
        self.target = None;
        Ok(())
    }

    fn retain_bars(&mut self, keep: impl Fn(HWND) -> bool) {
        self.bars.retain(|&(window, identity)| {
            if !self.recovery.owns(window, identity) {
                return false;
            }
            if keep(window) || !ShellLayer::Taskbar.reveal(window) {
                return true;
            }
            self.recovery.release(window, identity);
            false
        });
    }

    pub fn reveal_tray(&mut self, now: Instant) {
        self.retain_bars(|window| !class_is(window, "Shell_TrayWnd"));
        self.tray_grace = Some(now + Duration::from_secs(3));
    }

    pub fn invalidate(&mut self) {
        self.next_poll = None;
    }

    pub fn due(&self, now: Instant) -> bool {
        self.next_poll.is_none_or(|deadline| now >= deadline)
    }

    pub fn sync(
        &mut self,
        now: Instant,
        cover_icons: bool,
        dock_displays: impl Iterator<Item = RECT>,
    ) {
        self.next_poll = Some(now + Duration::from_secs(1));
        let Some(shell) = shell_process() else {
            return;
        };
        let mut error = None;
        if cover_icons && !self.show_icons {
            if !self.temporary_hide() {
                self.target = None;
                if let Some((window, identity)) = visible_target() {
                    error = self.hide(window, identity, ShellLayer::Icons).err();
                }
            }
        } else if !cover_icons {
            error = self.restore_icons().err();
        }
        let dock_displays = dock_displays.collect::<Vec<_>>();
        let tray_open = self
            .tray_grace
            .is_some_and(|expires| now < expires || tray_flyout_visible(shell));
        if !tray_open {
            self.tray_grace = None;
        }
        let replaced: Vec<_> = taskbars(shell)
            .into_iter()
            .filter(|(window, bounds)| {
                dock_displays.contains(bounds) && !(tray_open && class_is(*window, "Shell_TrayWnd"))
            })
            .map(|(window, _)| window)
            .collect();
        self.retain_bars(|window| replaced.contains(&window));
        for window in replaced {
            if !unsafe { IsWindowVisible(window).as_bool() } {
                continue;
            }
            if self.bars.iter().any(|&(bar, _)| bar == window) {
                unsafe {
                    let _ = ShowWindowAsync(window, SW_HIDE);
                }
            } else if let Some(identity) = Identity::of(window) {
                if let Err(failure) = self.hide(window, identity, ShellLayer::Taskbar) {
                    error = Some(failure);
                }
            }
        }
        let message = error.map(|error| error.to_string());
        if self.last_error != message
            && let Some(message) = &message
        {
            eprintln!("Explorer 桌面组件将重试 · {message}");
        }
        self.last_error = message;
    }
}

impl Drop for DesktopIcons {
    fn drop(&mut self) {
        let _ = self.restore_icons();
        self.retain_bars(|_| false);
    }
}
