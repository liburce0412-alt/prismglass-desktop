#[cfg(test)]
use std::{io::Write, thread, time::Duration};
#[cfg(test)]
use windows::Win32::Foundation::ERROR_ACCESS_DENIED;
use std::{
    ffi::OsString,
    fs,
    path::{Path, PathBuf},
    process::{Child, Command},
    rc::Rc,
};

use std::os::windows::ffi::{OsStrExt, OsStringExt};
use windows::{
    Win32::{
        Foundation::HWND,
        Graphics::Gdi::{
            DISPLAY_DEVICEW, EnumDisplayDevicesW, GetMonitorInfoW, HMONITOR,
            MONITOR_DEFAULTTONEAREST, MONITORINFOEXW, MonitorFromWindow,
        },
        System::SystemInformation::{GetLocalTime, GetSystemDirectoryW, GetWindowsDirectoryW},
        UI::{
            Controls::Dialogs::{
                CommDlgExtendedError, GetOpenFileNameW, OFN_FILEMUSTEXIST, OFN_NOCHANGEDIR,
                OFN_PATHMUSTEXIST, OPENFILENAMEW,
            },
            Shell::{SHQUERYRBINFO, SHQueryRecycleBinW, ShellExecuteW},
            WindowsAndMessaging::SW_SHOWNORMAL,
        },
    },
    core::{PCWSTR, PWSTR, w},
};

use crate::{
    Result,
    apps::{self, RunningApp, Target},
    dock::{Edge, Layout, Rect, Slot},
};

pub use crate::settings_file::save_json;
pub(super) use crate::settings_file::save_bytes;
#[cfg(test)]
use crate::settings_file::persist_json;

pub use crate::monitor_preferences::stable_key;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Action {
    AppCenter,
    Explorer,
    Notepad,
    Calculator,
    Replay,
    Theme,
    Settings,
    Shortcut(usize),
    Running(usize),
    Recycle,
    More,
}

impl Action {
    pub const ALL: [Self; 7] = [
        Self::AppCenter,
        Self::Explorer,
        Self::Notepad,
        Self::Calculator,
        Self::Replay,
        Self::Theme,
        Self::Settings,
    ];

    pub fn key(self) -> &'static str {
        match self {
            Self::AppCenter => "app-center",
            Self::Explorer => "explorer",
            Self::Notepad => "notepad",
            Self::Calculator => "calculator",
            Self::Replay => "replay",
            Self::Theme => "theme",
            Self::Settings => "settings",
            Self::Shortcut(_) => "shortcut",
            Self::Running(_) => "running",
            Self::Recycle => "recycle",
            Self::More => "more",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::AppCenter => "应用中心",
            Self::Explorer => "文件资源管理器",
            Self::Notepad => "记事本",
            Self::Calculator => "计算器",
            Self::Replay => "重播开场",
            Self::Theme => "切换主题",
            Self::Settings => "Dock 设置",
            Self::Shortcut(_) => "快捷方式",
            Self::Running(_) => "运行中的应用",
            Self::Recycle => "回收站",
            Self::More => "更多运行窗口",
        }
    }

    pub fn glyph(self) -> &'static str {
        match self {
            Self::AppCenter => "\u{E71D}",
            Self::Explorer => "\u{E8B7}",
            Self::Notepad => "\u{E70F}",
            Self::Calculator => "\u{E8EF}",
            Self::Replay => "\u{E72C}",
            Self::Theme => "\u{E790}",
            Self::Settings => "\u{E713}",
            Self::Shortcut(_) => "\u{E71B}",
            Self::Running(_) => "\u{ECAA}",
            Self::Recycle => "\u{E74D}",
            Self::More => "\u{E712}",
        }
    }

    pub fn executable(self) -> Option<PathBuf> {
        let name = match self {
            Self::Explorer | Self::Recycle => "explorer.exe",
            Self::Notepad => "notepad.exe",
            Self::Calculator => "calc.exe",
            _ => return None,
        };
        unsafe {
            let mut buffer = [0u16; 32768];
            let count = if matches!(self, Self::Explorer | Self::Recycle) {
                GetWindowsDirectoryW(Some(&mut buffer))
            } else {
                GetSystemDirectoryW(Some(&mut buffer))
            } as usize;
            (count > 0 && count < buffer.len())
                .then(|| PathBuf::from(OsString::from_wide(&buffer[..count])).join(name))
        }
    }

    pub fn launch(self) -> Result<Child> {
        let executable = self
            .executable()
            .ok_or("System application path unavailable")?;
        let mut command = Command::new(executable);
        if self == Self::Recycle {
            command.arg("shell:RecycleBinFolder");
        }
        Ok(command.spawn()?)
    }

    fn stays_in_menu(self) -> bool {
        matches!(self, Self::Theme | Self::Replay | Self::Settings)
    }
}

fn shortcut_path(path: &Path) -> bool {
    path.is_absolute()
        && path
            .extension()
            .and_then(|ext| ext.to_str())
            .is_some_and(|ext| ext.eq_ignore_ascii_case("lnk"))
}

pub fn choose_shortcut(owner: HWND) -> Result<Option<PathBuf>> {
    let selected = choose_file(
        owner,
        w!("Windows 快捷方式\0*.lnk\0"),
        w!("选择要固定到 Dock 的快捷方式"),
    )?;
    if selected.as_ref().is_some_and(|path| !shortcut_path(path)) {
        return Err("请选择 .lnk 快捷方式".into());
    }
    Ok(selected)
}

pub fn choose_lyrics(owner: HWND) -> Result<Option<PathBuf>> {
    let selected = choose_file(
        owner,
        w!("LRC 歌词\0*.lrc\0"),
        w!("为当前歌曲选择 LRC 歌词"),
    )?;
    if selected.as_ref().is_some_and(|path| {
        !path
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("lrc"))
    }) {
        return Err("请选择 .lrc 歌词".into());
    }
    Ok(selected)
}

pub(crate) fn choose_file(owner: HWND, filter: PCWSTR, title: PCWSTR) -> Result<Option<PathBuf>> {
    let mut path = [0u16; 32768];
    let mut open = OPENFILENAMEW {
        lStructSize: size_of::<OPENFILENAMEW>() as u32,
        hwndOwner: owner,
        lpstrFilter: filter,
        lpstrFile: PWSTR(path.as_mut_ptr()),
        nMaxFile: path.len() as u32,
        lpstrTitle: title,
        Flags: OFN_FILEMUSTEXIST | OFN_PATHMUSTEXIST | OFN_NOCHANGEDIR,
        ..Default::default()
    };
    unsafe {
        if !GetOpenFileNameW(&mut open).as_bool() {
            let reason = CommDlgExtendedError().0;
            return if reason == 0 {
                Ok(None)
            } else {
                Err(format!("无法打开 Windows 文件选择器 ({reason})").into())
            };
        }
    }
    let length = path
        .iter()
        .position(|&unit| unit == 0)
        .unwrap_or(path.len());
    let path = PathBuf::from(OsString::from_wide(&path[..length]));
    Ok(Some(path))
}

pub fn launch_shortcut(owner: HWND, shortcut: &Path) -> Result<()> {
    if !shortcut_path(shortcut) || !shortcut.is_file() {
        return Err("固定的快捷方式已移动或不可用".into());
    }
    let wide: Vec<_> = shortcut.as_os_str().encode_wide().chain([0]).collect();
    let outcome = unsafe {
        ShellExecuteW(
            Some(owner),
            w!("open"),
            PCWSTR(wide.as_ptr()),
            None,
            None,
            SW_SHOWNORMAL,
        )
    };
    if outcome.0 as isize <= 32 {
        return Err(format!("Windows 打开快捷方式失败 ({})", outcome.0 as isize).into());
    }
    Ok(())
}

#[derive(Clone, PartialEq, Eq)]
pub struct DockSettings {
    pub enabled: bool,
    pub top_bar: bool,
    pub icon_size: u32,
    pub auto_hide: bool,
    pub top_auto_hide: bool,
    pub edge: Edge,
    pub edge_offset: u32,
    pub order: Vec<Action>,
    pub shortcuts: Vec<PathBuf>,
}

impl Default for DockSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            top_bar: true,
            icon_size: 48,
            auto_hide: true,
            top_auto_hide: true,
            edge: Edge::Bottom,
            edge_offset: DEFAULT_DOCK_OFFSET,
            order: [Action::AppCenter, Action::Explorer, Action::Notepad]
                .into_iter()
                .filter(|item| {
                    *item == Action::AppCenter
                        || item.executable().is_some_and(|path| path.is_file())
                })
                .collect(),
            shortcuts: Vec::new(),
        }
    }
}

pub const DEFAULT_DOCK_OFFSET: u32 = 18;
pub const MAX_DOCK_OFFSET: u32 = 200;

impl DockSettings {
    pub fn reorder(&mut self, from: usize, to: usize) {
        if from >= self.order.len() || to >= self.order.len() || from == to {
            return;
        }
        let items = &mut self.order[from.min(to)..=from.max(to)];
        if from < to {
            items.rotate_left(1);
        } else {
            items.rotate_right(1);
        }
    }

    pub fn load(root: &Path, monitor: &str) -> Result<Self> {
        let file = crate::monitor_preferences::dock_file(root, monitor);
        let data = match fs::read(&file) {
            Ok(data) => data,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Ok(Self::default());
            }
            Err(error) => return Err(error.into()),
        };
        Self::decode(monitor, Some(&data))
    }

    fn decode(monitor: &str, data: Option<&[u8]>) -> Result<Self> {
        let Some(data) = data else { return Ok(Self::default()) };
        let saved: serde_json::Value = serde_json::from_slice(data)?;
        if saved["display"].as_str() != Some(monitor) {
            return Err("Dock settings do not belong to this display".into());
        }
        let edge = match saved["edge"].as_str() {
            Some("bottom") => Edge::Bottom,
            Some("left") => Edge::Left,
            Some("right") => Edge::Right,
            _ => return Err("Invalid Dock edge".into()),
        };
        let entries = saved["order"]
            .as_array()
            .filter(|items| items.len() <= 32)
            .ok_or("Invalid Dock order")?;
        let mut settings = Self {
            icon_size: saved["iconSize"].as_u64().unwrap_or(48).clamp(32, 72) as u32,
            auto_hide: saved["autoHide"].as_bool().unwrap_or(true),
            top_auto_hide: saved["topAutoHide"].as_bool().unwrap_or(true),
            enabled: match saved.get("enabled") {
                None => true,
                Some(value) => value.as_bool().ok_or("Invalid Dock enabled state")?,
            },
            top_bar: match saved.get("topBar") {
                None => true,
                Some(value) => value.as_bool().ok_or("Invalid top bar enabled state")?,
            },
            edge,
            edge_offset: match saved.get("edgeOffset") {
                None => DEFAULT_DOCK_OFFSET,
                Some(value) => value
                    .as_u64()
                    .filter(|offset| *offset <= u64::from(MAX_DOCK_OFFSET))
                    .ok_or("Invalid Dock edge offset")? as u32,
            },
            order: Vec::with_capacity(entries.len()),
            shortcuts: Vec::new(),
        };
        for item in entries {
            if let Some(path) = item.get("shortcut").and_then(serde_json::Value::as_str) {
                settings.pin(PathBuf::from(path))?;
            } else {
                let action = Action::ALL
                    .iter()
                    .copied()
                    .find(|action| item.as_str() == Some(action.key()))
                    .filter(|action| !settings.order.contains(action))
                    .ok_or("Invalid Dock action")?;
                if !action.stays_in_menu() {
                    settings.order.push(action);
                }
            }
        }
        if settings.order.len() < 32 && !settings.order.contains(&Action::AppCenter) {
            settings.order.insert(0, Action::AppCenter);
        }
        Ok(settings)
    }

    pub fn pin(&mut self, path: PathBuf) -> Result<()> {
        if self.order.len() >= 31 {
            return Err("此显示器的 Dock 已满".into());
        }
        if !shortcut_path(&path) || path.to_str().is_none_or(|name| name.contains('\0')) {
            return Err("无效的 Windows 快捷方式路径".into());
        }
        if self.shortcuts.iter().any(|saved| {
            saved
                .to_string_lossy()
                .eq_ignore_ascii_case(&path.to_string_lossy())
        }) {
            return Err("此快捷方式已经固定".into());
        }
        self.order.push(Action::Shortcut(self.shortcuts.len()));
        self.shortcuts.push(path);
        Ok(())
    }

    pub fn unpin(&mut self, index: usize) {
        self.order
            .retain(|action| *action != Action::Shortcut(index));
        self.shortcuts.remove(index);
        for action in &mut self.order {
            if let Action::Shortcut(previous) = action {
                if *previous > index {
                    *previous -= 1;
                }
            }
        }
    }

    pub fn save(&self, root: &Path, monitor: &str) -> Result<()> {
        // A malformed or foreign settings file can be recovered before we overwrite it.
        Self::load(root, monitor)?;
        if self.edge_offset > MAX_DOCK_OFFSET {
            return Err("Invalid Dock edge offset".into());
        }
        save_json(&crate::monitor_preferences::dock_file(root, monitor), &self.encoded(monitor))
    }

    pub fn guarded_edit(
        &self, root: &Path, monitor: &str, expected: &Self,
    ) -> Result<crate::settings_file::FileEdit> {
        if self.edge_offset > MAX_DOCK_OFFSET {
            return Err("Invalid Dock edge offset".into());
        }
        let mut encoded = serde_json::to_vec_pretty(&self.encoded(monitor))?;
        encoded.push(b'\n');
        let edit = crate::settings_file::FileEdit::capture(
            crate::monitor_preferences::dock_file(root, monitor),
            crate::monitor_preferences::DOCK_LIMIT, encoded,
        )?;
        if &Self::decode(monitor, edit.previous())? != expected {
            return Err(std::io::Error::new(std::io::ErrorKind::WouldBlock,
                "磁盘上的 Dock 设置已更新，原文件保留；请重启应用后检查再保存。").into());
        }
        Ok(edit)
    }

    fn encoded(&self, monitor: &str) -> serde_json::Value {
        let order: Vec<_> = self
            .order
            .iter()
            .map(|action| match action {
                Action::Shortcut(index) => serde_json::json!({"shortcut": self.shortcuts[*index]}),
                _ => serde_json::json!(action.key()),
            })
            .collect();
        serde_json::json!({
            "display": monitor,
            "enabled": self.enabled,
            "topBar": self.top_bar,
            "iconSize": self.icon_size,
            "autoHide": self.auto_hide,
            "topAutoHide": self.top_auto_hide,
            "edge": match self.edge { Edge::Bottom => "bottom", Edge::Left => "left", Edge::Right => "right" },
            "edgeOffset": self.edge_offset,
            "order": order,
        })
    }
}

pub struct DesktopFrame {
    pub clock: String,
    pub dock_enabled: bool,
    pub layout: Option<Layout>,
    pub slots: Vec<Slot>,
    pub order: Vec<Action>,
    pub shortcuts: Vec<PathBuf>,
    pub selection: Option<usize>,
    pub apps: Rc<Vec<RunningApp>>,
    pub recycle_full: bool,
    foreground: HWND,
    owners: Vec<(Action, usize)>,
    overflow: Vec<usize>,
    pins: usize,
}

impl DesktopFrame {
    /// A single inert action in the verifier's own HWND, not a persisted pin.
    /// Normal previews and the normal Dock continue to keep Replay in the menu.
    pub(crate) fn owned_replay_fixture(width: u32, height: u32, dpi: u32, clock: String) -> Self {
        Self {
            clock,
            dock_enabled: true,
            layout: crate::preview_verification::layout(width, height, dpi),
            slots: Vec::new(),
            order: vec![Action::Replay],
            shortcuts: Vec::new(),
            selection: None,
            apps: Rc::default(),
            recycle_full: false,
            foreground: HWND::default(),
            owners: Vec::new(),
            overflow: Vec::new(),
            pins: 1,
        }.positioned(None, 0., None)
    }

    pub fn new(
        width: u32,
        height: u32,
        dpi: u32,
        settings: &DockSettings,
        clock: String,
        pointer: Option<(f64, f64)>,
        wave: f64,
        selection: Option<usize>,
    ) -> Self {
        let work = Rect {
            left: 0.,
            top: 0.,
            right: f64::from(width),
            bottom: f64::from(height),
        };
        Self::for_work(work, dpi, settings, clock, pointer, wave, selection)
    }

    pub fn for_work(
        work: Rect,
        dpi: u32,
        settings: &DockSettings,
        clock: String,
        pointer: Option<(f64, f64)>,
        wave: f64,
        selection: Option<usize>,
    ) -> Self {
        Self::with_apps(
            work,
            dpi,
            settings,
            clock,
            Rc::default(),
            HWND::default(),
            false,
        )
        .positioned(pointer, wave, selection)
    }

    pub fn with_apps(
        work: Rect,
        dpi: u32,
        settings: &DockSettings,
        clock: String,
        apps: Rc<Vec<RunningApp>>,
        foreground: HWND,
        recycle_full: bool,
    ) -> Self {
        let mut order: Vec<_> = settings
            .order
            .iter()
            .copied()
            .filter(|action| match *action {
                Action::Explorer | Action::Notepad | Action::Calculator => {
                    action.executable().is_some_and(|path| path.is_file())
                }
                Action::Shortcut(item) => settings
                    .shortcuts
                    .get(item)
                    .is_some_and(|path| path.is_file()),
                Action::AppCenter => true,
                _ => false,
            })
            .collect();
        let pins = order.len();
        let mut owners = Vec::new();
        let mut claimed = vec![false; apps.len()];
        for action in &order {
            let shortcut = match *action {
                Action::Shortcut(index) => apps::shortcut_executable(&settings.shortcuts[index]),
                _ => None,
            };
            for (index, app) in apps.iter().enumerate() {
                let name = app
                    .path
                    .file_name()
                    .and_then(|part| part.to_str())
                    .unwrap_or("");
                let matches = match action {
                    Action::Explorer => name.eq_ignore_ascii_case("explorer.exe"),
                    Action::Notepad => name.eq_ignore_ascii_case("notepad.exe"),
                    Action::Calculator => ["calculator.exe", "calculatorapp.exe", "calc.exe"]
                        .iter()
                        .any(|value| name.eq_ignore_ascii_case(value)),
                    _ => shortcut.as_ref().is_some_and(|path| {
                        path.to_string_lossy()
                            .eq_ignore_ascii_case(&app.path.to_string_lossy())
                    }),
                };
                if !claimed[index] && matches {
                    claimed[index] = true;
                    owners.push((*action, index));
                }
            }
        }
        let running: Vec<_> = claimed
            .iter()
            .enumerate()
            .filter_map(|(index, used)| (!used).then_some(index))
            .collect();
        let capacity = 31_usize.saturating_sub(pins);
        let count = if running.len() > capacity {
            capacity.saturating_sub(1)
        } else {
            running.len()
        };
        let overflow = running[count..].to_vec();
        for index in running.into_iter().take(count) {
            order.push(Action::Running(index));
            owners.push((Action::Running(index), index));
        }
        if !overflow.is_empty() && capacity > 0 {
            order.push(Action::More);
        }
        order.push(Action::Recycle);
        let layout = Layout::for_desktop(
            work,
            settings.edge,
            dpi,
            settings.edge_offset,
            settings.icon_size,
            &(0..order.len())
                .map(|index| index < pins)
                .collect::<Vec<_>>(),
        );
        let mut result = Self {
            clock,
            dock_enabled: settings.enabled,
            layout,
            slots: Vec::new(),
            order,
            shortcuts: settings.shortcuts.clone(),
            selection: None,
            apps,
            recycle_full,
            foreground,
            owners,
            overflow,
            pins,
        };
        result.reposition(None, 0., None);
        result
    }

    fn positioned(
        mut self,
        pointer: Option<(f64, f64)>,
        wave: f64,
        selection: Option<usize>,
    ) -> Self {
        self.reposition(pointer, wave, selection);
        self
    }

    pub fn reposition(&mut self, pointer: Option<(f64, f64)>, wave: f64, selection: Option<usize>) {
        self.slots = self
            .layout
            .as_ref()
            .map_or_else(Vec::new, |layout| layout.slots(pointer, wave));
        self.selection = if self.dock_enabled {
            selection.or_else(|| pointer.and_then(|(x, y)| self.hit(x, y)))
        } else {
            None
        };
    }

    pub fn pin_index(&self, settings: &DockSettings, visible: usize) -> Option<usize> {
        if visible >= self.pins {
            return None;
        }
        settings
            .order
            .iter()
            .enumerate()
            .filter(|(_, action)| self.order[..self.pins].contains(action))
            .nth(visible)
            .map(|(index, _)| index)
    }

    pub fn apply_pin_order(&mut self, persisted: &[Action]) {
        let keys: Vec<_> = persisted
            .iter()
            .copied()
            .filter(|action| self.order[..self.pins].contains(action))
            .collect();
        self.order[..self.pins].copy_from_slice(&keys);
    }

    fn app_indices(&self, action: Action) -> impl Iterator<Item = usize> + '_ {
        self.owners
            .iter()
            .filter_map(move |(owner, index)| (*owner == action).then_some(*index))
            .chain(
                self.overflow
                    .iter()
                    .copied()
                    .filter(move |_| action == Action::More),
            )
    }

    pub fn activity(&self, action: Action) -> Option<bool> {
        let mut windows = self
            .app_indices(action)
            .flat_map(|index| &self.apps[index].windows)
            .peekable();
        windows.peek()?;
        Some(windows.any(|target| target.hwnd == self.foreground))
    }

    pub fn running_windows(&self, action: Action) -> Vec<Target> {
        self.app_indices(action)
            .flat_map(|index| &self.apps[index].windows)
            .filter(|target| target.current())
            .cloned()
            .collect()
    }

    pub fn foreground(&self) -> HWND {
        self.foreground
    }

    pub fn same_entries(&self, other: &Self) -> bool {
        self.order == other.order
            && self.order.iter().all(|action| {
                self.activity(*action) == other.activity(*action)
                    && match action {
                        Action::Running(index) => {
                            self.apps.get(*index).map(|app| &app.path)
                                == other.apps.get(*index).map(|app| &app.path)
                        }
                        _ => true,
                    }
            })
            && self.recycle_full == other.recycle_full
    }

    pub fn same_layout(&self, other: &Self) -> bool {
        match (&self.layout, &other.layout) {
            (Some(left), Some(right)) => left.window == right.window,
            (None, None) => true,
            _ => false,
        }
    }

    pub fn hit(&self, x: f64, y: f64) -> Option<usize> {
        if !self.dock_enabled {
            return None;
        }
        self.slots.iter().position(|slot| slot.hit.contains(x, y))
    }

    pub fn label(&self, action: Action) -> &str {
        match action {
            Action::Shortcut(index) => self
                .shortcuts
                .get(index)
                .and_then(|path| path.file_stem())
                .and_then(|name| name.to_str())
                .unwrap_or(action.label()),
            Action::Running(index) => self
                .apps
                .get(index)
                .map_or(action.label(), |app| &app.label),
            _ => action.label(),
        }
    }

    pub fn follows(&self, x: f64, y: f64) -> bool {
        self.dock_enabled
            && (self.hit(x, y).is_some()
                || self
                    .layout
                    .as_ref()
                    .is_some_and(|layout| layout.reveal_zone().contains(x, y)))
    }
}

pub fn clock() -> (String, u32) {
    let now = unsafe { GetLocalTime() };
    (
        format!("{:02}:{:02}", now.wHour, now.wMinute),
        60_000 - u32::from(now.wSecond) * 1000 - u32::from(now.wMilliseconds),
    )
}

pub fn recycle_full() -> Option<bool> {
    let mut info = SHQUERYRBINFO {
        cbSize: size_of::<SHQUERYRBINFO>() as u32,
        ..Default::default()
    };
    unsafe {
        SHQueryRecycleBinW(PCWSTR::null(), &mut info).ok()?;
    }
    (info.i64NumItems >= 0).then_some(info.i64NumItems > 0)
}

fn utf16_string(buffer: &[u16]) -> String {
    String::from_utf16_lossy(&buffer[..buffer.iter().position(|c| *c == 0).unwrap_or(buffer.len())])
}

pub fn display_key(hwnd: HWND) -> Result<String> {
    let monitor = unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) };
    display_id(monitor)
}

pub fn display_source(hwnd: HWND) -> Result<String> {
    let monitor = unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) };
    Ok(utf16_string(&monitor_info(monitor)?.szDevice))
}

fn monitor_info(monitor: HMONITOR) -> Result<MONITORINFOEXW> {
    let mut info = MONITORINFOEXW::default();
    info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
    unsafe { GetMonitorInfoW(monitor, &mut info.monitorInfo) }.ok()?;
    Ok(info)
}

pub fn display_id(monitor: HMONITOR) -> Result<String> {
    let info = monitor_info(monitor)?;
    unsafe {
        let mut device = DISPLAY_DEVICEW {
            cb: size_of::<DISPLAY_DEVICEW>() as u32,
            ..Default::default()
        };
        const EDD_GET_DEVICE_INTERFACE_NAME: u32 = 1;
        if EnumDisplayDevicesW(
            PCWSTR(info.szDevice.as_ptr()),
            0,
            &mut device,
            EDD_GET_DEVICE_INTERFACE_NAME,
        )
        .as_bool()
        {
            let key = utf16_string(&device.DeviceID);
            if !key.is_empty() {
                return Ok(key);
            }
        }
        Ok(utf16_string(&info.szDevice))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::windows::fs::OpenOptionsExt;
    use windows::Win32::Storage::FileSystem::{FILE_SHARE_READ, FILE_SHARE_WRITE};

    fn read_without_delete_share(path: &Path) -> std::io::Result<fs::File> {
        fs::OpenOptions::new()
            .read(true)
            .share_mode(FILE_SHARE_READ.0 | FILE_SHARE_WRITE.0)
            .open(path)
    }

    #[test]
    fn settings_save_retries_when_a_reader_releases_the_file() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let target = directory.path().join("settings.json");
        save_json(&target, &serde_json::json!({"revision": 1}))?;
        let reader = read_without_delete_share(&target)?;
        let mut next = tempfile::NamedTempFile::new_in(directory.path())?;
        next.write_all(b"{\"revision\":2}\n")?;
        next.as_file().sync_all()?;
        let blocked = next.persist(&target).unwrap_err();
        assert_eq!(
            blocked.error.raw_os_error(),
            Some(ERROR_ACCESS_DENIED.0 as i32)
        );

        thread::scope(|scope| {
            scope.spawn(move || {
                thread::sleep(Duration::from_millis(60));
                drop(reader);
            });
            persist_json(blocked.file, &target)
        })?;
        assert_eq!(fs::read_to_string(&target)?, "{\"revision\":2}\n");
        assert_eq!(fs::read_dir(directory.path())?.count(), 1);
        Ok(())
    }

    #[test]
    fn settings_save_preserves_old_json_when_access_stays_blocked() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let target = directory.path().join("settings.json");
        save_json(&target, &serde_json::json!({"revision": 1}))?;
        let old = fs::read(&target)?;
        let reader = read_without_delete_share(&target)?;
        let failure = save_json(&target, &serde_json::json!({"revision": 2})).unwrap_err();
        assert!(failure.to_string().contains(&target.display().to_string()));
        assert_eq!(fs::read(&target)?, old);
        assert_eq!(fs::read_dir(directory.path())?.count(), 1);
        drop(reader);
        Ok(())
    }

    #[test]
    fn monitor_settings_replace_atomically_and_preserve_other_displays() {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path();
        let mut first = DockSettings {
            enabled: false,
            edge: Edge::Left,
            edge_offset: 72,
            ..Default::default()
        };
        let mut second = DockSettings {
            edge: Edge::Right,
            ..Default::default()
        };
        let end = first.order.len() - 1;
        let last_pin = first.order[end];
        first.reorder(end, 0);
        assert_eq!(first.order[0], last_pin);
        assert_eq!(first.order[1], Action::AppCenter);
        first.save(root, "first-monitor").unwrap();
        second.save(root, "second-monitor").unwrap();
        let saved = DockSettings::load(root, "first-monitor").unwrap();
        assert!(!saved.enabled);
        assert_eq!(saved.edge, Edge::Left);
        assert_eq!(saved.edge_offset, 72);
        assert_eq!(saved.order, first.order);
        second.edge = Edge::Bottom;
        second.save(root, "second-monitor").unwrap();
        assert_eq!(
            DockSettings::load(root, "second-monitor").unwrap().edge,
            Edge::Bottom
        );
        assert_eq!(
            DockSettings::load(root, "first-monitor").unwrap().edge,
            Edge::Left
        );
        let file = crate::monitor_preferences::dock_file(root, "second-monitor");
        let mut legacy: serde_json::Value =
            serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
        legacy.as_object_mut().unwrap().remove("enabled");
        legacy.as_object_mut().unwrap().remove("edgeOffset");
        legacy["order"] = serde_json::json!([
            "notepad",
            "replay",
            "app-center",
            "explorer",
            "settings",
            "calculator",
            "theme"
        ]);
        fs::write(&file, serde_json::to_vec(&legacy).unwrap()).unwrap();
        let restored = DockSettings::load(root, "second-monitor").unwrap();
        assert!(restored.enabled);
        assert_eq!(restored.edge_offset, DEFAULT_DOCK_OFFSET);
        assert_eq!(
            restored.order,
            [
                Action::Notepad,
                Action::AppCenter,
                Action::Explorer,
                Action::Calculator
            ]
        );
        fs::write(&file, "invalid").unwrap();
        assert!(second.save(root, "second-monitor").is_err());
        assert_eq!(fs::read_to_string(file).unwrap(), "invalid");
    }
}
