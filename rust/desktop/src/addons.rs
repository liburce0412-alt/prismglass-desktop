use std::{
    fs::File,
    io::{self, Read},
    os::windows::ffi::OsStringExt,
    path::{Path, PathBuf},
    rc::Rc,
    time::{Duration, Instant},
};

use prismglass_shelf::{ShelfHandle, ShelfOptions, ShelfSources, Shortcut};
use prismglass_widgets::{PersonalPage, WidgetHandle, WidgetKind, WidgetOptions};
use windows::Win32::{
    Foundation::{HWND, LPARAM, POINT, RECT, WPARAM},
    System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, CoTaskMemFree},
    UI::{
        Input::KeyboardAndMouse::{MOD_CONTROL, MOD_SHIFT},
        Shell::{
            FOS_FORCEFILESYSTEM, FOS_PICKFOLDERS, FileOpenDialog, IFileOpenDialog,
            SIGDN_FILESYSPATH,
        },
        WindowsAndMessaging::*,
    },
};
use windows::core::w;

use crate::{
    Result,
    app_center::{AppCenter, LaunchReceipt},
    backlight::BacklightWindow,
    desktop::save_json,
    dock::Rect,
    graphics::Graphics,
    preferences::Preferences,
    stage_ui::StageWindow,
    startup::Theme,
    weather::{self, WeatherWindow},
    window_recovery::Recovery,
};

#[path = "cursor.rs"]
mod cursor;
pub(crate) use cursor::CursorMode;
#[cfg(test)]
pub(crate) use cursor::tests::IsolatedDesktop;
#[path = "cursor_theme.rs"]
mod cursor_theme;
pub(crate) use cursor_theme::PointerTheme;

pub const SHELF_SETTINGS: usize = 67;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ShelfKeys {
    ControlAlt,
    ControlShift,
    Off,
}

struct ShelfPreferences {
    enabled: bool,
    keys: ShelfKeys,
    top: bool,
    clipboard: bool,
    folder: Option<PathBuf>,
}

impl ShelfPreferences {
    fn load(root: &Path) -> Result<Self> {
        let data: serde_json::Value = match File::open(root.join("shelf-preferences.json")) {
            Ok(file) => serde_json::from_reader(file.take(65_536))?,
            Err(error) if error.kind() == io::ErrorKind::NotFound => serde_json::Value::Null,
            Err(error) => return Err(error.into()),
        };
        Ok(Self {
            enabled: data["enabled"].as_bool().unwrap_or(true),
            keys: match data["hotkeys"].as_str() {
                Some("ctrl-shift") => ShelfKeys::ControlShift,
                Some("off") => ShelfKeys::Off,
                _ => ShelfKeys::ControlAlt,
            },
            top: data["topEdge"].as_bool().unwrap_or(true),
            clipboard: data["clipboard"].as_bool().unwrap_or(false),
            folder: data["captureDirectory"]
                .as_str()
                .map(PathBuf::from)
                .filter(|value| value.is_absolute()),
        })
    }

    fn save(&self, root: &Path) -> Result<()> {
        save_json(
            &root.join("shelf-preferences.json"),
            &serde_json::json!({
                "enabled": self.enabled,
                "hotkeys": match self.keys {
                    ShelfKeys::ControlAlt => "ctrl-alt",
                    ShelfKeys::ControlShift => "ctrl-shift",
                    ShelfKeys::Off => "off",
                },
                "topEdge": self.top,
                "clipboard": self.clipboard,
                "captureDirectory": self.folder,
            }),
        )
    }

    fn sources(&self) -> ShelfSources {
        let shortcut = |key| match self.keys {
            ShelfKeys::ControlAlt => Some(Shortcut::ctrl_alt(key)),
            ShelfKeys::ControlShift => Some(Shortcut {
                modifiers: (MOD_CONTROL | MOD_SHIFT).0,
                key: u32::from(key),
            }),
            ShelfKeys::Off => None,
        };
        ShelfSources {
            capture_shortcut: shortcut(b'S'),
            shelf_shortcut: shortcut(b'T'),
            clipboard_monitor: self.clipboard,
            capture_directory: self.folder.clone(),
            reveal_at_top_edge: self.top,
        }
    }
}

pub(crate) fn pick_directory(owner: HWND, title: windows::core::PCWSTR) -> Result<Option<PathBuf>> {
    let _apartment = crate::wallpaper::Apartment::new()?;
    unsafe {
        let picker: IFileOpenDialog =
            CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)?;
        picker.SetTitle(title)?;
        picker.SetOptions(picker.GetOptions()? | FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM)?;
        if let Err(error) = picker.Show(Some(owner)) {
            return if error.code().0 as u32 == 0x800704C7 {
                Ok(None)
            } else {
                Err(error.into())
            };
        }
        let result = picker.GetResult()?.GetDisplayName(SIGDN_FILESYSPATH)?;
        let path = PathBuf::from(std::ffi::OsString::from_wide(result.as_wide()));
        CoTaskMemFree(Some(result.0.cast()));
        Ok(Some(path))
    }
}

pub(crate) fn empty_display_scope(rect: RECT) -> bool {
    rect.left >= rect.right || rect.top >= rect.bottom
}

pub(crate) fn fit_tool_rect(scope: RECT, rect: &mut RECT) {
    let width = (rect.right - rect.left).min(scope.right - scope.left);
    let height = (rect.bottom - rect.top).min(scope.bottom - scope.top);
    rect.left = rect.left.clamp(scope.left, scope.right - width);
    rect.top = rect.top.clamp(scope.top, scope.bottom - height);
    rect.right = rect.left + width;
    rect.bottom = rect.top + height;
}

pub(crate) const WIDGET_RAIL: u32 = windows::Win32::UI::WindowsAndMessaging::WM_APP + 0x3f2;

#[derive(Default)]
pub struct Tools {
    display_scope: Option<RECT>,
    cursor: cursor::CursorTrail,
    pointer_theme: cursor_theme::PointerSession,
    shelf: Option<ShelfHandle>,
    weather: Option<WeatherWindow>,
    widgets: Option<WidgetHandle>,
    stage: Option<StageWindow>,
    stage_options: crate::stage::Options,
    stage_automatic: bool,
    apps: Option<AppCenter>,
    preferences: Option<Preferences>,
    backlight: Option<BacklightWindow>,
}

impl Tools {
    /// `None` uses all monitors. An empty rectangle means the selected monitor is absent.
    pub fn set_display_scope(&mut self, scope: Option<RECT>) -> Result<()> {
        if self.display_scope == scope {
            return Ok(());
        }
        let weather = self
            .weather
            .as_ref()
            .map(|window| window.set_display_scope(scope));
        self.display_scope = scope;
        if self
            .shelf
            .as_ref()
            .is_some_and(|shelf| shelf.set_display_scope(scope).is_err())
        {
            self.shelf.take();
        }
        if self
            .widgets
            .as_ref()
            .is_some_and(|widgets| widgets.set_display_scope(scope).is_err())
        {
            self.widgets.take();
        }
        weather.unwrap_or(Ok(()))
    }

    pub fn update_cursor(
        &mut self,
        mode: CursorMode,
        tint: [u8; 3],
        pointer: Option<POINT>,
        scale: f32,
    ) -> Result<bool> {
        self.cursor.update(mode, tint, pointer, scale)
    }

    pub fn pause_cursor(&mut self) {
        self.cursor.pause();
    }

    pub fn set_pointer_theme(
        &mut self,
        root: &Path,
        theme: PointerTheme,
        scale_percent: u16,
    ) -> Result<()> {
        self.pointer_theme.set(root, theme, scale_percent)
    }

    pub fn recover_pointer_theme(&mut self, root: &Path) -> Result<()> {
        self.pointer_theme.recover(root)
    }

    pub fn shelf(&mut self, root: &Path, capture: bool) -> Result<()> {
        let settings = ShelfPreferences::load(root)?;
        if !settings.enabled {
            return Err("截图与晾绳已关闭，可从「截图与晾绳设置」重新开启。".into());
        }
        let shelf = self.apply_shelf(root, &settings)?.ok_or("截图晾绳未就绪")?;
        if capture {
            shelf.capture()?;
        } else {
            shelf.show()?;
        }
        Ok(())
    }

    pub fn restore_shelf(&mut self, root: &Path) -> Result<()> {
        self.apply_shelf(root, &ShelfPreferences::load(root)?)?;
        Ok(())
    }

    fn apply_shelf(
        &mut self,
        root: &Path,
        settings: &ShelfPreferences,
    ) -> Result<Option<&ShelfHandle>> {
        if !settings.enabled {
            self.shelf.take();
            return Ok(None);
        }
        if !self
            .shelf
            .as_ref()
            .is_some_and(|shelf| shelf.configure(settings.sources()).is_ok())
        {
            self.shelf.take();
            let mut options = ShelfOptions::new(root.join("shelf"));
            options.dark = crate::appearance::Appearance::load(root)?.theme() == Theme::Astro;
            options.display_scope = self.display_scope;
            options.set_sources(settings.sources());
            let config = root.to_owned();
            options.disable = Some(Box::new(move || {
                let mut saved = ShelfPreferences::load(&config)
                    .map_err(|error| io::Error::other(error.to_string()))?;
                saved.enabled = false;
                saved
                    .save(&config)
                    .map_err(|error| io::Error::other(error.to_string()))
            }));
            self.shelf = Some(prismglass_shelf::start(options)?);
        }
        Ok(self.shelf.as_ref())
    }

    pub fn shelf_settings(&mut self, owner: HWND, root: &Path) -> Result<()> {
        if self.display_scope.is_some_and(empty_display_scope) {
            return Ok(());
        }
        let current = ShelfPreferences::load(root)?;
        let action = unsafe {
            let menu = CreatePopupMenu()?;
            let choice = (|| -> Result<i32> {
                for (id, label, checked) in [
                    (1, w!("启用截图与晾绳"), current.enabled),
                    (2, w!("屏幕顶边呼出晾绳"), current.top),
                    (3, w!("接受剪贴板新图片"), current.clipboard),
                ] {
                    AppendMenuW(
                        menu,
                        MF_STRING | if checked { MF_CHECKED } else { MF_UNCHECKED },
                        id,
                        label,
                    )?;
                }
                AppendMenuW(menu, MF_SEPARATOR, 0, None)?;
                for (id, label, keys) in [
                    (
                        4,
                        w!("Ctrl+Alt+S 截图／Ctrl+Alt+T 晾绳"),
                        ShelfKeys::ControlAlt,
                    ),
                    (
                        5,
                        w!("Ctrl+Shift+S 截图／Ctrl+Shift+T 晾绳"),
                        ShelfKeys::ControlShift,
                    ),
                    (6, w!("关闭全局截图快捷键"), ShelfKeys::Off),
                ] {
                    AppendMenuW(
                        menu,
                        MF_STRING
                            | if current.keys == keys {
                                MF_CHECKED
                            } else {
                                MF_UNCHECKED
                            },
                        id,
                        label,
                    )?;
                }
                AppendMenuW(menu, MF_SEPARATOR, 0, None)?;
                AppendMenuW(menu, MF_STRING, 7, w!("选择接收 PNG 的文件夹…"))?;
                let remove = if current.folder.is_some() {
                    MF_STRING
                } else {
                    MF_GRAYED
                };
                AppendMenuW(menu, remove, 8, w!("停止接收文件夹图片"))?;
                let mut cursor = POINT::default();
                GetCursorPos(&mut cursor)?;
                if let Some(bounds) = self.display_scope {
                    cursor.x = cursor.x.clamp(bounds.left, bounds.right - 1);
                    cursor.y = cursor.y.clamp(bounds.top, bounds.bottom - 1);
                }
                Ok(TrackPopupMenu(
                    menu,
                    TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_NONOTIFY,
                    cursor.x,
                    cursor.y,
                    None,
                    owner,
                    None,
                )
                .0)
            })();
            let _ = DestroyMenu(menu);
            choice?
        };
        let mut saved = ShelfPreferences::load(root)?;
        match action {
            1 => saved.enabled = !saved.enabled,
            2 => saved.top = !saved.top,
            3 => saved.clipboard = !saved.clipboard,
            4 => saved.keys = ShelfKeys::ControlAlt,
            5 => saved.keys = ShelfKeys::ControlShift,
            6 => saved.keys = ShelfKeys::Off,
            7 => {
                let Some(folder) = pick_directory(owner, w!("选择接收截图的文件夹"))? else {
                    return Ok(());
                };
                saved.folder = Some(folder);
            }
            8 => saved.folder = None,
            _ => return Ok(()),
        }
        saved.save(root)?;
        self.apply_shelf(root, &saved)?;
        Ok(())
    }

    pub fn weather(&mut self, owner: HWND, root: &Path, work: Option<RECT>) -> Result<()> {
        if self.weather.is_none() {
            self.weather = Some(WeatherWindow::new(
                owner,
                root.to_owned(),
                self.display_scope,
            )?);
        }
        self.weather.as_ref().ok_or("天气窗口未就绪")?.show(work)
    }

    pub fn weather_interest(&mut self, owner: HWND, root: &Path, visible: bool) -> Result<()> {
        if visible && self.weather.is_none() {
            self.weather = Some(WeatherWindow::new(
                owner,
                root.to_owned(),
                self.display_scope,
            )?);
        }
        if let Some(weather) = &self.weather {
            weather.background(visible)?;
        }
        Ok(())
    }

    pub fn handles(&self, message: &MSG) -> bool {
        self.preferences
            .as_ref()
            .is_some_and(|window| window.handles(message))
            || self
                .weather
                .as_ref()
                .is_some_and(|weather| weather.handles(message))
            || self
                .stage
                .as_ref()
                .is_some_and(|stage| stage.handles(message))
            || self.apps.as_ref().is_some_and(|apps| apps.handles(message))
            || self
                .backlight
                .as_ref()
                .is_some_and(|window| window.handles(message))
    }

    pub fn backlight(&mut self, owner: HWND, display: HWND, path: &str, work: RECT) -> Result<()> {
        if self.backlight.is_none() {
            self.backlight = Some(BacklightWindow::new(owner)?);
        }
        self.backlight.as_ref().unwrap().show(display, path, work)
    }

    pub fn display_topology_changed(&self) {
        if let Some(window) = &self.backlight {
            window.topology_changed();
        }
    }

    pub fn preferences(
        &mut self,
        owner: HWND,
        root: &Path,
        work: RECT,
        theme: Theme,
        full: bool,
    ) -> Result<()> {
        if self.preferences.is_none() {
            self.preferences = Some(Preferences::new(owner, root, theme, full)?);
        }
        self.preferences.as_ref().unwrap().show(work)
    }

    pub fn preferences_hero(&self) -> Option<&Preferences> {
        self.preferences.as_ref()
    }

    pub fn preferences_theme(&self, theme: Theme) {
        if let Some(window) = &self.stage {
            window.refresh_theme();
        }
        if let Some(window) = &self.backlight {
            window.refresh_theme();
        }
        if let Some(window) = &self.weather {
            window.theme(theme);
        }
        if let Some(shelf) = &self.shelf {
            let _ = shelf.set_dark(theme == Theme::Astro);
        }
        if let Some(window) = &self.preferences {
            window.theme(theme);
        }
    }

    pub fn verify_preferences(&self) -> Result<()> {
        self.preferences
            .as_ref()
            .ok_or("Native settings window was not created")?
            .verify()
    }

    pub(crate) fn app_center_surface(&self) -> Option<&AppCenter> {
        self.apps.as_ref()
    }

    pub(crate) fn native_tool_surfaces(&self) -> [Option<HWND>;2] {
        [self.backlight.as_ref().map(|w| w.hwnd),
         self.stage.as_ref().filter(|_| !self.stage_automatic).map(|w| w.hwnd)]
    }

    pub(crate) fn weather_surface(&self) -> Option<&WeatherWindow> {
        self.weather.as_ref()
    }

    pub fn apps(
        &mut self,
        owner: HWND,
        root: &Path,
        monitor: &str,
        bounds: Rect,
        theme: Theme,
    ) -> Result<()> {
        if self.apps.is_none() {
            self.apps = Some(AppCenter::new(owner, root.to_owned())?);
        }
        self.apps
            .as_ref()
            .ok_or("应用中心未就绪")?
            .show(bounds, monitor, theme)
    }

    pub fn verify_app_center_reviews(
        &self,
        output: Option<&Path>,
        shortcut: Option<&Path>,
    ) -> Result<()> {
        self.apps
            .as_ref()
            .ok_or("The app center did not open")?
            .verify_reviews(output, shortcut)
    }

    pub fn prepare_app_drag(&self) -> Result<Option<PathBuf>> {
        self.apps
            .as_ref()
            .map_or(Ok(None), AppCenter::prepare_app_drag)
    }

    pub fn report_app_drop(&self, result: Result<()>) {
        if let Some(apps) = &self.apps {
            apps.report_app_drop(result);
        }
    }

    pub fn verify_app_dock_drag(
        &self,
        shortcut: &Path,
        target: &prismglass_shelf::file_drag::Target,
        layout: Rect,
        point: [f64; 2],
    ) -> Result<crate::app_center::dock_drop::Drop> {
        self.apps
            .as_ref()
            .ok_or("The app center did not open")?
            .verify_dock_drag(shortcut, target, layout, point)
    }

    pub fn verify_app_center_restart(&self, shortcut: &Path) -> Result<()> {
        self.apps
            .as_ref()
            .ok_or("The app center did not open")?
            .verify_restart(shortcut)
    }

    pub fn take_launch_receipts(&self) -> Vec<LaunchReceipt> {
        self.apps
            .as_ref()
            .map_or_else(Vec::new, AppCenter::take_launch_receipts)
    }

    pub fn verify_app_center(&self) -> Result<()> {
        self.apps
            .as_ref()
            .ok_or("The Dock click did not create the App Center")?
            .verify_open_and_close()
    }

    pub(crate) fn widget_surface(&self) -> Option<&WidgetHandle> {
        self.widgets.as_ref()
    }

    pub(crate) fn shelf_surface(&self) -> Option<&ShelfHandle> {
        self.shelf.as_ref()
    }

    pub(crate) fn widgets_handle(&mut self, owner: HWND, root: &Path) -> Result<&WidgetHandle> {
        if self.widgets.is_none() {
            let mut options = WidgetOptions::new(root.join("widgets"));
            options.display_scope = self.display_scope;
            options.renderer = Some(owner.0 as isize);
            let window = owner.0 as isize;
            let action = |id| {
                Box::new(move || unsafe {
                    let _ =
                        PostMessageW(Some(HWND(window as _)), WM_COMMAND, WPARAM(id), LPARAM(0));
                }) as Box<dyn Fn() + Send>
            };
            options.weather_action = Some(action(6));
            options.open_rail = Some(Box::new(move |kind, center| {
                if let Some(index) = WidgetKind::ALL.iter().position(|&value| value == kind) {
                    let point = (center.x as u16 as isize) | ((center.y as u16 as isize) << 16);
                    unsafe {
                        let _ = PostMessageW(Some(HWND(window as _)), WIDGET_RAIL, WPARAM(index), LPARAM(point));
                    }
                }
            }));
            options.weather_visibility = Some(Box::new(move |visible| unsafe {
                let _ = PostMessageW(
                    Some(HWND(window as _)),
                    weather::WEATHER_VISIBILITY,
                    WPARAM(usize::from(visible)),
                    LPARAM(0),
                );
            }));
            options.capture_action = Some(action(4));
            self.widgets = Some(prismglass_widgets::start(options)?);
        }
        Ok(self.widgets.as_ref().ok_or("桌面组件未就绪")?)
    }

    pub fn widgets(&mut self, owner: HWND, root: &Path, theme: Theme, reduced: bool) -> Result<()> {
        if self.widgets_handle(owner, root)?.show_manager().is_err() {
            self.widgets.take();
            self.widgets_handle(owner, root)?.show_manager()?;
        }
        self.sync_widgets(root, theme, reduced)
    }

    pub fn personal_tool(
        &mut self,
        owner: HWND,
        root: &Path,
        theme: Theme,
        reduced: bool,
        page: PersonalPage,
    ) -> Result<()> {
        self.widgets_handle(owner, root)?;
        self.sync_widgets(root, theme, reduced)?;
        self.widgets_handle(owner, root)?.open_personal(page)?;
        Ok(())
    }

    pub fn show_widget(
        &mut self,
        owner: HWND,
        root: &Path,
        theme: Theme,
        reduced: bool,
        kind: WidgetKind,
    ) -> Result<()> {
        self.widgets_handle(owner, root)?;
        self.sync_widgets(root, theme, reduced)?;
        self.widgets_handle(owner, root)?.show_widget(kind)?;
        Ok(())
    }

    pub fn focus_action(
        &mut self,
        owner: HWND,
        root: &Path,
        action: prismglass_widgets::FocusAction,
    ) -> Result<()> {
        self.widgets_handle(owner, root)?.focus_action(action)?;
        Ok(())
    }

    pub fn stage_bounds(&self) -> Option<Rect> {
        self.stage.as_ref().and_then(StageWindow::bounds)
    }

    pub fn configure_stage(&mut self, data: &serde_json::Value) -> Result<()> {
        self.stage_options = crate::stage::Options::read(data);
        let automatic = data["stageManager"] == true;
        if automatic != self.stage_automatic {
            self.stage.take();
            self.stage_automatic = automatic;
        }
        if data["stageManager"] == false {
            // Drop the strip and restore only positions the recovery journal
            // still owns, including windows currently minimized by a switch.
            self.stage.take();
        } else if let Some(window) = &self.stage {
            window.configure(self.stage_options)?;
        }
        Ok(())
    }

    pub fn stage(
        &mut self,
        owner: HWND,
        root: &Path,
        work: Rect,
        left: f64,
        scale: f64,
        period: Duration,
        reduced: bool,
        graphics: Rc<Graphics>,
        recovery: Recovery,
    ) -> Result<()> {
        if self.stage.is_none() {
            let position = self.stage_automatic.then(|| root.join("stage-position.json"));
            self.stage = Some(StageWindow::new(owner, scale, reduced, graphics, recovery, position)?);
        }
        let stage = self.stage
            .as_ref()
            .ok_or("台前调度未就绪")?;
        stage.configure(self.stage_options)?;
        stage.show(work, left, scale, period)
    }

    pub fn stage_frame(&self, now: Instant, period: Duration) -> Option<Instant> {
        self.stage.as_ref()?.advance_frame(now, period)
    }

    pub fn restore_widgets(
        &mut self,
        owner: HWND,
        root: &Path,
        theme: Theme,
        reduced: bool,
    ) -> Result<()> {
        if root.join("widgets/widgets.json").is_file() {
            self.widgets_handle(owner, root)?;
            self.sync_widgets(root, theme, reduced)?;
        }
        Ok(())
    }

    pub fn sync_widgets(&self, root: &Path, theme: Theme, reduced: bool) -> Result<()> {
        if let Some(widgets) = &self.widgets {
            let theme = match theme {
                Theme::Sky => prismglass_widgets::Theme::Sky,
                Theme::Astro => prismglass_widgets::Theme::Astro,
            };
            widgets.set_theme(theme)?;
            widgets.set_reduced_motion(reduced)?;
            let (daylight, forecast) = match &self.weather {
                Some(weather) => weather.widget_weather(),
                None => weather::cached_widget_weather(root)?,
            };
            widgets.set_daylight(daylight)?;
            widgets.set_weather(forecast)?;
        }
        Ok(())
    }
}
