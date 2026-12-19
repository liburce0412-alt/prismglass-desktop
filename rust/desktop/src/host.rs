use std::{
    cell::RefCell,
    path::{Path, PathBuf},
    rc::Rc,
    sync::{
        atomic::{AtomicU32, Ordering},
        mpsc::{self, Receiver},
    },
    thread,
    time::{Duration, Instant},
};

use windows::{
    Win32::{
        Foundation::{
            CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, HANDLE, HINSTANCE, HWND, LPARAM,
            LRESULT, POINT, RECT, WAIT_FAILED, WAIT_OBJECT_0, WPARAM,
        },
        Graphics::{
            Direct3D11::ID3D11ShaderResourceView,
            Dwm::{DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS, DwmGetWindowAttribute},
            Gdi::{
                BeginPaint, ClientToScreen, CreatePolygonRgn, CreateRoundRectRgn, DEVMODEW,
                DeleteObject, ENUM_CURRENT_SETTINGS, EndPaint, EnumDisplayMonitors,
                EnumDisplaySettingsW, GetMonitorInfoW, HDC, HMONITOR, MONITORINFO, MONITORINFOEXW,
                PAINTSTRUCT, SetWindowRgn, WINDING,
            },
        },
        System::{
            LibraryLoader::GetModuleHandleW,
            Power::{
                HPOWERNOTIFY, POWERBROADCAST_SETTING, RegisterPowerSettingNotification,
                UnregisterPowerSettingNotification,
            },
            StationsAndDesktops::{GetThreadDesktop, GetUserObjectInformationW, UOI_IO, UOI_NAME},
            SystemServices::GUID_CONSOLE_DISPLAY_STATE,
            Threading::{
                CREATE_WAITABLE_TIMER_HIGH_RESOLUTION, CreateMutexW, CreateWaitableTimerExW,
                GetCurrentThreadId, INFINITE, SYNCHRONIZATION_SYNCHRONIZE, SetWaitableTimer,
                TIMER_MODIFY_STATE,
            },
        },
        UI::{
            HiDpi::{
                DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetDpiForWindow,
                SetThreadDpiAwarenessContext,
            },
            Input::KeyboardAndMouse::{
                GetActiveWindow, GetAsyncKeyState, GetCapture, GetFocus, GetKeyState,
                ReleaseCapture, SetActiveWindow, SetCapture, SetFocus, VK_BACK, VK_CONTROL,
                VK_DELETE, VK_END, VK_ESCAPE, VK_HOME, VK_LBUTTON, VK_LEFT, VK_RETURN, VK_RIGHT,
                VK_SHIFT,
            },
            Shell::NIN_SELECT,
            WindowsAndMessaging::*,
        },
    },
    core::{BOOL, PCWSTR, w},
};

use crate::{
    Result,
    addons::Tools,
    app_center::{PIN_CHANGED, dock_drop},
    apps, backlight,
    calculator::{self, Calculator, Direction as CalcDirection, Key as CalcKey},
    desktop::{
        Action, DesktopFrame, DockSettings, choose_lyrics, choose_shortcut, clock, display_id,
        launch_shortcut, recycle_full, stable_key,
    },
    desktop_icons::{self, DesktopIcons},
    display_settings,
    dock::{Edge, Rect, Visibility},
    dock_preview::{self, Choice, DockPreview, DockTransition},
    dock_settings_ui,
    frame_pacing::next_deadline,
    graphics::{
        CAPTURE_INTERVAL_MS, Composition, GlassFrame, GlassMotion, GlassScene, Graphics,
        LiveBackdrop, LiveTexture, OpticalMaterial, Target, WallpaperIdentity, WallpaperSnapshot,
        WallpaperTexture, wallpaper_snapshot_identity,
    },
    island::{self, Island, Panel, PanelMode, PanelMotion, PanelRow, Visual},
    lyrics, preferences,
    probe::Baseline,
    startup::{Stage, Startup, Theme, ease},
    status_bar::{self, Action as BarAction},
    tray::{TRAY_MESSAGE, Tray},
    updates::{self, Updates},
    wallpaper::{self, Monitor, Wallpaper},
    weather::WEATHER_UPDATED,
    window_recovery::Recovery,
};

const LAYER_CLASS: PCWSTR = w!("PrismGlassRustDesktopLayer");
const STILL_CLASS: PCWSTR = w!("PrismGlassRustStaticMask");
use prismglass_shelf::{TOP_SURFACE, reserve_top_surface_at};
const FOCUS: u32 = WM_APP + 22;
const TIMER: usize = 1;
const INPUT_WAKE_MS: u32 = 1;
const STARTUP_PERIOD: Duration = Duration::from_millis(16);
const IDLE_INTERVAL_MS: u32 = 120;
static TASKBAR_CREATED: AtomicU32 = AtomicU32::new(0);
static SHELL_NOTICE: AtomicU32 = AtomicU32::new(0);
const SHELL_FLASH: u32 = 0x8006;
const SHELL_RUDE_ACTIVATED: u32 = 0x8004;
type Events = RefCell<Vec<Event>>;
type Sample = std::result::Result<Wallpaper, String>;
#[path = "sidebars.rs"]
mod sidebars;
#[cfg(test)]
#[path = "widget_glass_tests.rs"]
mod widget_glass_tests;
#[path = "workspace/mod.rs"]
pub(crate) mod workspace;
use sidebars::{Rail, SidebarData};


#[derive(Clone, Copy, Eq, PartialEq)]
pub enum Verification {
    None,
    Isolated,
    Physical(usize),
}

enum Event {
    Workspace,
    LauncherHotkey,
    Tick,
    Topology(bool),
    DisplayPower(bool),
    Focus,
    Tray(POINT),
    Press(HWND, POINT),
    Release(HWND, POINT),
    Menu(HWND),
    Command(HWND, usize),
    SettingsCommand(HWND, usize),
    PointerMoved(HWND, POINT),
    StageWake,
    CaptureLost(HWND),
    DockPreviewChosen(HWND),
    TaskbarCreated(HWND),
    WeatherUpdated,
    WeatherVisibility(bool),
    WidgetRail(usize,POINT),
    UpdateComplete,
    Attention(HWND),
    AttentionEnded(HWND),
    PinsChanged,
    AppDragStarted,
    CalculatorBlur(HWND),
    Close,
}

fn point(parameter: isize) -> POINT {
    POINT {
        x: i32::from(parameter as i16),
        y: i32::from((parameter >> 16) as i16),
    }
}

// A moved no-activate layer can receive messages in the primary display's DPI
// context even when the renderer is on a different monitor. Pointer events
// and the layer coordinates must share physical virtual-desktop pixels.
fn layer_pointer(hwnd: HWND, parameter: isize) -> POINT {
    let mut cursor = point(parameter);
    unsafe {
        let previous=SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let _=ClientToScreen(hwnd,&mut cursor);
        SetThreadDpiAwarenessContext(previous);
    }
    cursor
}

unsafe extern "system" fn wnd_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    unsafe {
        let event = match message {
            msg if msg != 0 && msg == TASKBAR_CREATED.load(Ordering::Relaxed) => {
                Event::TaskbarCreated(hwnd)
            }
            msg if msg != 0 && msg == SHELL_NOTICE.load(Ordering::Relaxed) => {
                let window = HWND(lparam.0 as _);
                match wparam.0 as u32 {
                    SHELL_FLASH => Event::Attention(window),
                    HSHELL_WINDOWACTIVATED | SHELL_RUDE_ACTIVATED | HSHELL_WINDOWDESTROYED => {
                        Event::AttentionEnded(window)
                    }
                    _ => return DefWindowProcW(hwnd, message, wparam, lparam),
                }
            }
            WM_NCDESTROY => {
                if !GetPropW(hwnd, TOP_SURFACE).is_invalid() {
                    let _ = RemovePropW(hwnd, TOP_SURFACE);
                }
                return DefWindowProcW(hwnd, message, wparam, lparam);
            }
            WM_PAINT => {
                let mut paint = PAINTSTRUCT::default();
                let _ = BeginPaint(hwnd, &mut paint);
                let _ = EndPaint(hwnd, &paint);
                return LRESULT(0);
            }
            WM_ERASEBKGND => return LRESULT(1),
            WM_KILLFOCUS => Event::CalculatorBlur(hwnd),
            WM_CLOSE => {
                let _ = EndMenu();
                Event::Close
            }
            WM_KEYDOWN if wparam.0 == VK_ESCAPE.0 as usize => Event::Close,
            WM_DISPLAYCHANGE => Event::Topology(true),
            WM_POWERBROADCAST if wparam.0 == PBT_POWERSETTINGCHANGE as usize && lparam.0 != 0 => {
                let setting = &*(lparam.0 as *const POWERBROADCAST_SETTING);
                if setting.PowerSetting != GUID_CONSOLE_DISPLAY_STATE || setting.DataLength != 4 {
                    return DefWindowProcW(hwnd, message, wparam, lparam);
                }
                Event::DisplayPower(setting.Data[0] != 0)
            }
            WM_POWERBROADCAST if wparam.0 == PBT_APMPOWERSTATUSCHANGE as usize => Event::Topology(false),
            WM_SETTINGCHANGE | WM_DPICHANGED => Event::Topology(false),
            WM_TIMER if wparam.0 == TIMER => Event::Tick,
            FOCUS => Event::Focus,
            WEATHER_UPDATED => Event::WeatherUpdated,
            crate::weather::WEATHER_VISIBILITY => Event::WeatherVisibility(wparam.0 != 0),
            crate::addons::WIDGET_RAIL => Event::WidgetRail(wparam.0,point(lparam.0)),
            updates::COMPLETE => Event::UpdateComplete,
            PIN_CHANGED => Event::PinsChanged,
            dock_drop::BEGIN => Event::AppDragStarted,
            dock_preview::CHOSEN => Event::DockPreviewChosen(HWND(lparam.0 as _)),
            preferences::COMMAND => Event::SettingsCommand(HWND(lparam.0 as _), wparam.0),
            workspace::MESSAGE => Event::Workspace,
            WM_HOTKEY if workspace::is_launcher_hotkey(wparam.0) => Event::LauncherHotkey,
            TRAY_MESSAGE => match lparam.0 as u16 as u32 {
                WM_CONTEXTMENU | WM_RBUTTONUP => Event::Tray(point(wparam.0 as isize)),
                event
                    if event == NIN_SELECT || event == NIN_SELECT + 1 || event == WM_LBUTTONUP =>
                {
                    Event::Focus
                }
                _ => return LRESULT(0),
            },
            WM_CONTEXTMENU => Event::Menu(hwnd),
            WM_LBUTTONDOWN | WM_LBUTTONUP => {
                let cursor = layer_pointer(hwnd,lparam.0);
                if message == WM_LBUTTONDOWN {
                    Event::Press(hwnd, cursor)
                } else {
                    Event::Release(hwnd, cursor)
                }
            }
            WM_COMMAND if lparam.0 == 0 => Event::Command(hwnd, wparam.0 & 0xffff),
            WM_MOUSEMOVE => {
                let cursor = layer_pointer(hwnd,lparam.0);
                Event::PointerMoved(hwnd, cursor)
            }
            crate::stage_ui::WAKE_HOST | prismglass_display::chrome::WAKE_RENDERER => Event::StageWake,
            WM_CANCELMODE | WM_CAPTURECHANGED => Event::CaptureLost(hwnd),
            _ => return DefWindowProcW(hwnd, message, wparam, lparam),
        };
        if let Some(queue) = (GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const Events).as_ref() {
            queue.borrow_mut().push(event);
        }
        LRESULT(0)
    }
}

unsafe extern "system" fn still_proc(hwnd: HWND, message: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if message != WM_PAINT {
        return unsafe { wnd_proc(hwnd, message, wp, lp) };
    }
    use windows::Win32::{Foundation::COLORREF, Graphics::Gdi::*};
    unsafe {
        let mut paint = PAINTSTRUCT::default();
        let dc = BeginPaint(hwnd, &mut paint);
        let mut viewport = RECT::default();
        let _ = GetClientRect(hwnd, &mut viewport);
        let width = viewport.right;
        let height = viewport.bottom;
        FillRect(dc, &viewport, HBRUSH(GetStockObject(BLACK_BRUSH).0));
        SetBkMode(dc, TRANSPARENT);
        SetTextColor(dc, COLORREF(0x00eff4ff));
        let mut headline: Vec<_> = "welcome\n我们的心愿是世界和平".encode_utf16().collect();
        DrawTextW(
            dc,
            &mut headline,
            &mut RECT {
                left: 0,
                top: height * 43 / 100,
                right: width,
                bottom: height * 65 / 100,
            },
            DT_CENTER | DT_NOPREFIX,
        );
        let mut live = [0u16; 160];
        let count = GetWindowTextW(hwnd, &mut live).max(0) as usize;
        let label = String::from_utf16_lossy(&live[..count]);
        let percent = label
            .split_whitespace()
            .last()
            .and_then(|text| text.trim_end_matches('%').parse::<i32>().ok())
            .unwrap_or(0)
            .clamp(0, 100);
        let (left, right, top) = (width * 35 / 100, width * 65 / 100, height * 75 / 100);
        let brush = HBRUSH(GetStockObject(DC_BRUSH).0);
        SetDCBrushColor(dc, COLORREF(0x00634c3a));
        FillRect(
            dc,
            &RECT {
                left,
                top,
                right,
                bottom: top + 3,
            },
            brush,
        );
        SetDCBrushColor(dc, COLORREF(0x00ffd2a2));
        FillRect(
            dc,
            &RECT {
                left,
                top,
                right: left + (right - left) * percent / 100,
                bottom: top + 3,
            },
            brush,
        );
        DrawTextW(
            dc,
            &mut live[..count],
            &mut RECT {
                left: 0,
                top: top + 16,
                right: width,
                bottom: height,
            },
            DT_CENTER | DT_NOPREFIX,
        );
        let _ = EndPaint(hwnd, &paint);
    }
    LRESULT(0)
}

struct OwnedHandle(HANDLE);
impl Drop for OwnedHandle {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

struct FrameClock {
    precise: Option<OwnedHandle>,
    deadline: Option<Instant>,
}

impl FrameClock {
    fn new() -> Self {
        let precise = unsafe {
            CreateWaitableTimerExW(
                None,
                None,
                CREATE_WAITABLE_TIMER_HIGH_RESOLUTION,
                (SYNCHRONIZATION_SYNCHRONIZE | TIMER_MODIFY_STATE).0,
            )
        }
        .ok()
        .map(OwnedHandle);
        Self {
            precise,
            deadline: None,
        }
    }

    fn schedule(&mut self, owner: HWND, interval: u32) -> Result<()> {
        self.schedule_at(
            owner,
            Instant::now() + Duration::from_millis(u64::from(interval)),
        )
    }

    fn schedule_at(&mut self, owner: HWND, deadline: Instant) -> Result<()> {
        if self.deadline.is_some_and(|armed| armed <= deadline) {
            return Ok(());
        }
        let duration = deadline.saturating_duration_since(Instant::now());
        if let Some(timer) = &self.precise {
            // Relative deadlines use 100 ns units. One-shot deadlines avoid timer drift.
            let due = -(duration.as_nanos().div_ceil(100).max(1) as i64);
            if unsafe { SetWaitableTimer(timer.0, &due, 0, None, None, false) }.is_ok() {
                self.deadline = Some(deadline);
                return Ok(());
            }
            self.precise = None;
        }
        let interval = duration.as_nanos().div_ceil(1_000_000).max(1) as u32;
        if unsafe { SetTimer(Some(owner), TIMER, interval, None) } == 0 {
            return Err(windows::core::Error::from_win32().into());
        }
        self.deadline = Some(deadline);
        Ok(())
    }

    fn wait(&mut self) -> Result<bool> {
        let timer = self.precise.as_ref().map(|timer| [timer.0]);
        let wake = unsafe {
            MsgWaitForMultipleObjectsEx(
                timer.as_ref().map(|handles| handles.as_slice()),
                INFINITE,
                QS_ALLINPUT,
                MWMO_INPUTAVAILABLE,
            )
        };
        if wake == WAIT_FAILED {
            return Err(windows::core::Error::from_win32().into());
        }
        let ready = timer.is_some() && wake == WAIT_OBJECT_0;
        if ready {
            self.deadline = None;
        }
        Ok(ready)
    }

    fn consume_fallback(&mut self, owner: HWND) {
        if self.precise.is_none() {
            let _ = unsafe { KillTimer(Some(owner), TIMER) };
            self.deadline = None;
        }
    }
}

struct Native(HWND);
impl Drop for Native {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyWindow(self.0);
        }
    }
}

fn register(class: PCWSTR, instance: HINSTANCE) -> Result<()> {
    unsafe {
        if RegisterClassW(&WNDCLASSW {
            lpfnWndProc: Some(if class == STILL_CLASS {
                still_proc
            } else {
                wnd_proc
            }),
            hInstance: instance,
            lpszClassName: class,
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            ..Default::default()
        }) == 0
        {
            return Err(windows::core::Error::from_win32().into());
        }
    }
    Ok(())
}

fn size(bounds: RECT) -> (u32, u32) {
    (
        (bounds.right - bounds.left).max(1) as u32,
        (bounds.bottom - bounds.top).max(1) as u32,
    )
}

fn to_rect(r: RECT) -> Rect {
    Rect {
        left: r.left.into(),
        top: r.top.into(),
        right: r.right.into(),
        bottom: r.bottom.into(),
    }
}

fn pixels(r: Rect) -> RECT {
    RECT {
        left: r.left.round() as i32,
        top: r.top.round() as i32,
        right: r.right.round() as i32,
        bottom: r.bottom.round() as i32,
    }
}

fn set_panel_region(window: HWND, rect: Rect, scale: f64) -> Result<()> {
    let bounds = pixels(rect);
    let diameter = (2. * island::panel_radius(rect.height(), scale)).round() as i32;
    unsafe {
        let region = CreateRoundRectRgn(
            bounds.left,
            bounds.top,
            bounds.right + 1,
            bounds.bottom + 1,
            diameter,
            diameter,
        );
        if region.is_invalid() {
            return Err("无法创建灵动岛命中区域".into());
        }
        if SetWindowRgn(window, Some(region), true) == 0 {
            let _ = DeleteObject(region.into());
            return Err("无法更新灵动岛命中区域".into());
        }
    }
    Ok(())
}

fn native(
    instance: HINSTANCE,
    events: &Events,
    class: PCWSTR,
    label: PCWSTR,
    bounds: RECT,
    flags: WINDOW_EX_STYLE,
) -> Result<Native> {
    let (width, height) = size(bounds);
    unsafe {
        let hwnd = CreateWindowExW(
            flags | WS_EX_TOOLWINDOW,
            class,
            label,
            WS_POPUP,
            bounds.left,
            bounds.top,
            width as i32,
            height as i32,
            None,
            None,
            Some(instance),
            None,
        )?;
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, (events as *const Events) as isize);
        Ok(Native(hwnd))
    }
}

struct Layer {
    drop_target: Option<prismglass_shelf::file_drag::Target>,
    window: Native,
    bounds: RECT,
    surface: Composition,
    frame: Target,
}

impl Layer {
    fn new(host: &Host<'_>, title: PCWSTR, bounds: RECT, cover: bool) -> Result<Self> {
        let flags = if cover {
            WS_EX_NOREDIRECTIONBITMAP
        } else {
            WS_EX_NOREDIRECTIONBITMAP | WS_EX_NOACTIVATE
        };
        let window = native(
            host.instance,
            host.events,
            LAYER_CLASS,
            title,
            bounds,
            flags,
        )?;
        let (width, height) = size(bounds);
        let surface = host.graphics.compose_layer(window.0, width, height)?;
        let frame = host.graphics.target(width, height)?;
        Ok(Self {
            drop_target: None,
            window,
            bounds,
            surface,
            frame,
        })
    }

    fn dock(host: &Host<'_>, bounds: RECT) -> Result<Self> {
        let mut layer = Self::new(host, w!("PrismGlass Dock"), bounds, false)?;
        layer.drop_target = dock_drop::attach(layer.window.0).ok();
        Ok(layer)
    }

    fn show(&self) -> Result<()> {
        unsafe {
            SetWindowPos(
                self.window.0,
                Some(HWND_TOPMOST),
                0,
                0,
                0,
                0,
                SWP_SHOWWINDOW | SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE,
            )?;
        }
        Ok(())
    }

    fn hide(&self) {
        unsafe {
            let _ = ShowWindow(self.window.0, SW_HIDE);
        }
    }
}

#[derive(Clone)]
struct Display {
    id: String,
    bounds: RECT,
    work: RECT,
    virtual_bounds: RECT,
    primary: bool,
    fixture_dpi: Option<u32>,
    frame_period: Duration,
}

fn refresh_period(hertz: f64) -> Option<Duration> {
    (20. ..=1000.)
        .contains(&hertz)
        .then(|| Duration::from_secs_f64(1. / hertz))
}

unsafe extern "system" fn discover(handle: HMONITOR, _: HDC, _: *mut RECT, data: LPARAM) -> BOOL {
    unsafe {
        let found = &mut *(data.0 as *mut Vec<(Display, String)>);
        let mut info = MONITORINFOEXW {
            monitorInfo: MONITORINFO {
                cbSize: size_of::<MONITORINFOEXW>() as u32,
                ..Default::default()
            },
            ..Default::default()
        };
        if GetMonitorInfoW(handle, &mut info.monitorInfo).as_bool() {
            if let Ok(id) = display_id(handle) {
                let mut mode = DEVMODEW {
                    dmSize: size_of::<DEVMODEW>() as u16,
                    ..Default::default()
                };
                let frame_period = EnumDisplaySettingsW(
                    PCWSTR(info.szDevice.as_ptr()),
                    ENUM_CURRENT_SETTINGS,
                    &mut mode,
                )
                .as_bool()
                .then(|| refresh_period(f64::from(mode.dmDisplayFrequency)))
                .flatten()
                .unwrap_or(STARTUP_PERIOD);
                let source = String::from_utf16_lossy(
                    &info.szDevice[..info
                        .szDevice
                        .iter()
                        .position(|unit| *unit == 0)
                        .unwrap_or(info.szDevice.len())],
                );
                found.push((
                    Display {
                        id,
                        bounds: info.monitorInfo.rcMonitor,
                        work: info.monitorInfo.rcWork,
                        primary: info.monitorInfo.dwFlags & MONITORINFOF_PRIMARY != 0,
                        virtual_bounds: RECT::default(),
                        fixture_dpi: None,
                        frame_period,
                    },
                    source,
                ));
            }
        }
        BOOL(1)
    }
}

fn displays() -> Result<Vec<Display>> {
    let mut found: Vec<(Display, String)> = Vec::new();
    unsafe {
        EnumDisplayMonitors(
            None,
            None,
            Some(discover),
            LPARAM((&mut found as *mut Vec<(Display, String)>) as isize),
        )
        .ok()?;
    }
    const QDC_ONLY_ACTIVE_PATHS: u32 = 2;
    let periods: Vec<_> = prismglass_display::query_topology(QDC_ONLY_ACTIVE_PATHS)
        .into_iter()
        .flat_map(|topology| topology.paths)
        .filter_map(|path| {
            let rate = path.targetInfo.refreshRate;
            let period = refresh_period(f64::from(rate.Numerator) / f64::from(rate.Denominator))?;
            Some((prismglass_display::source_name(&path).ok()?, period))
        })
        .collect();
    let mut found: Vec<_> = found
        .into_iter()
        .map(|(mut display, source)| {
            // A cloned source has one renderer. Pace it to its slowest active target.
            if let Some(period) = periods
                .iter()
                .filter(|(name, _)| name.eq_ignore_ascii_case(&source))
                .map(|(_, period)| *period)
                .max()
            {
                display.frame_period = period;
            }
            display
        })
        .collect();
    let first = found.first().ok_or("Windows 未报告可用显示器")?;
    let bounds = found.iter().fold(first.bounds, |all, display| RECT {
        left: all.left.min(display.bounds.left),
        top: all.top.min(display.bounds.top),
        right: all.right.max(display.bounds.right),
        bottom: all.bottom.max(display.bounds.bottom),
    });
    for display in &mut found {
        display.virtual_bounds = bounds;
    }
    Ok(found)
}

/// No images, paths, hardware identifiers or window titles. This switch changes
/// logging only; it cannot enable live capture or alter display selection.
fn trace_backdrop(stage: &'static str, source: &'static str, rect: RECT, dpi: u32, raster: Option<[u32; 2]>) {
    use std::sync::OnceLock;
    static CLOCK: OnceLock<Option<Instant>> = OnceLock::new();
    if let Some(started) = CLOCK.get_or_init(|| {
        (std::env::var_os("PRISMGLASS_TRACE_BACKDROP").as_deref() == Some(std::ffi::OsStr::new("1")))
            .then(Instant::now)
    }) {
        let [w, h] = raster.unwrap_or_default();
        println!("PRISMGLASS_BACKDROP t_ms={} stage={stage} source={source:?} rect_px=[{},{},{},{}] dpi={dpi} texture_px=[{w},{h}]",
            started.elapsed().as_millis(), rect.left, rect.top, rect.right, rect.bottom);
    }
}

struct Cover {
    presentation: MaskPresentation,
    bounds: RECT,
    startup: Startup,
    started: Instant,
    wallpaper: Option<WallpaperTexture>,
    pending: Option<Receiver<Sample>>,
    ready: bool,
    trace: Option<Vec<Instant>>,
}

enum MaskPresentation {
    Optical(Layer),
    Still(Native),
}

impl Cover {
    fn new(host: &Host<'_>, display: &Display) -> Result<Self> {
        Self::create(host, display, false)
    }

    fn create(host: &Host<'_>, display: &Display, force_still: bool) -> Result<Self> {
        let start = Instant::now();
        let mut startup = Startup::new(host.reduced);
        let optical = || -> Result<Layer> {
            if force_still {
                return Err("isolated static-mask verification".into());
            }
            let layer = Layer::new(host, w!("PrismGlass 正在开启桌面"), display.bounds, true)?;
            host.graphics.draw_cover(
                &layer.frame,
                &host.backdrop,
                None,
                host.theme,
                startup.shot(0.),
            )?;
            host.graphics.flip(&layer.surface, &layer.frame, 0)?;
            Ok(layer)
        };
        let presentation = match optical() {
            Ok(layer) => MaskPresentation::Optical(layer),
            Err(error) => {
                eprintln!("Static startup mask · {error}");
                MaskPresentation::Still(Self::still(host.instance, host.events, display.bounds)?)
            }
        };
        startup.advance(Stage::Graphics, start.elapsed().as_secs_f32());
        let fixture = if host.side_data.sample {
            let monitor = Monitor {
                bounds: display.bounds,
                virtual_bounds: display.virtual_bounds,
            };
            wallpaper::sidebar_fixture(monitor, &host.data_root)?
                .map(|scene| host.graphics.upload_wallpaper(scene))
                .transpose()?
        } else {
            None
        };
        let pending = if host.fixture_wallpaper || display.fixture_dpi.is_some() {
            None
        } else {
            let (send, receive) = mpsc::sync_channel(1);
            let monitor = Monitor {
                bounds: display.bounds,
                virtual_bounds: display.virtual_bounds,
            };
            thread::Builder::new()
                .name("PrismGlass display wallpaper".into())
                .spawn(move || {
                    let _ = send.send(wallpaper::load(monitor).map_err(|error| error.to_string()));
                })?;
            Some(receive)
        };
        Ok(Self {
            presentation,
            bounds: display.bounds,
            startup,
            started: start,
            wallpaper: fixture,
            pending,
            ready: false,
            trace: (host.verification != Verification::None).then(Vec::new),
        })
    }

    fn still(instance: HINSTANCE, events: &Events, bounds: RECT) -> Result<Native> {
        native(
            instance,
            events,
            STILL_CLASS,
            w!("正在开启桌面 12%"),
            bounds,
            WINDOW_EX_STYLE(0),
        )
    }

    fn hwnd(&self) -> HWND {
        match &self.presentation {
            MaskPresentation::Optical(layer) => layer.window.0,
            MaskPresentation::Still(window) => window.0,
        }
    }

    fn show(&self) -> Result<()> {
        unsafe {
            SetWindowPos(
                self.hwnd(),
                Some(HWND_TOPMOST),
                0,
                0,
                0,
                0,
                SWP_SHOWWINDOW | SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE,
            )?;
            if matches!(self.presentation, MaskPresentation::Still(_)) {
                let _ = windows::Win32::Graphics::Gdi::UpdateWindow(self.hwnd());
            }
        }
        Ok(())
    }

    fn present(
        &self,
        gfx: &Graphics,
        backdrop: &ID3D11ShaderResourceView,
        wallpaper: Option<&WallpaperTexture>,
        theme: Theme,
    ) -> Result<bool> {
        let shot = self.startup.shot(self.started.elapsed().as_secs_f32());
        match &self.presentation {
            MaskPresentation::Optical(layer) => {
                if shot.handoff == 1. {
                    return Ok(false);
                }
                gfx.draw_cover(&layer.frame, backdrop, wallpaper.or(self.wallpaper.as_ref()), theme, shot)?;
                gfx.flip(&layer.surface, &layer.frame, 0)?;
                if self.ready {
                    // The input region follows the covered pixels during the reveal.
                    Self::cut(layer, ease(0.02, 0.99, shot.handoff))?;
                    layer
                        .surface
                        .set_opacity(1. - ease(0.71, 1., shot.handoff))?;
                }
            }
            MaskPresentation::Still(window) => {
                if self.ready {
                    return Ok(false);
                }
                let (percent, label) = shot.stage.display();
                let wide: Vec<_> = format!("{label} {percent}%")
                    .encode_utf16()
                    .chain([0])
                    .collect();
                unsafe {
                    SetWindowTextW(window.0, PCWSTR(wide.as_ptr()))?;
                    let _ =
                        windows::Win32::Graphics::Gdi::InvalidateRect(Some(window.0), None, true);
                }
            }
        }
        Ok(true)
    }

    fn measure(&mut self, display: &str, completed: bool) {
        let Some(times) = self.trace.as_mut() else {
            return;
        };
        if completed {
            let mut gaps: Vec<_> = times
                .windows(2)
                .map(|twice| twice[1].duration_since(twice[0]).as_secs_f64() * 1000.)
                .collect();
            gaps.sort_by(f64::total_cmp);
            if !gaps.is_empty() {
                let percentile = |n: f64| {
                    gaps[((gaps.len() as f64 * n).ceil() as usize - 1).min(gaps.len() - 1)]
                };
                let long = gaps.iter().filter(|&&time| time >= 33.33).count();
                println!(
                    "Display {:016x} · submission intervals n={} p50={:.1} ms p95={:.1} ms p99={:.1} ms ≥33.33ms={long}",
                    stable_key(display),
                    gaps.len(),
                    percentile(0.50),
                    percentile(0.95),
                    percentile(0.99)
                );
            }
        } else if matches!(self.presentation, MaskPresentation::Optical(_)) {
            times.push(Instant::now());
        }
    }
    fn wallpaper_ready(&mut self, graphics: &Graphics, dpi: u32) -> Result<bool> {
        let Some(pending) = self.pending.as_ref() else {
            return Ok(true);
        };
        match pending.try_recv() {
            Ok(Ok(sample)) => {
                let origin = sample.origin;
                let raster = [sample.width, sample.height];
                match graphics.upload_wallpaper(sample) {
                    Ok(texture) => {
                        self.wallpaper = Some(texture);
                        trace_backdrop("startup-ready", origin, self.bounds, dpi, Some(raster));
                        println!("Display wallpaper ready · {origin}");
                    }
                    Err(error) => eprintln!("Clean display fallback · wallpaper upload failed · {error}"),
                }
            }
            Err(mpsc::TryRecvError::Empty) if self.started.elapsed() < Duration::from_secs(2) => {
                return Ok(false);
            }
            Ok(Err(error)) => eprintln!("Clean display fallback · {error}"),
            Err(mpsc::TryRecvError::Disconnected) => eprintln!("Clean display fallback · wallpaper worker disconnected"),
            Err(mpsc::TryRecvError::Empty) => eprintln!("Clean display fallback · wallpaper preparation timed out"),
        }
        if self.wallpaper.is_none() {
            trace_backdrop("startup-fallback", "Windows desktop color", self.bounds, dpi, Some([1, 1]));
        }
        self.pending = None;
        Ok(true)
    }

    fn cut(layer: &Layer, progress: f32) -> Result<()> {
        if progress <= 0. {
            return Ok(());
        }
        let width = layer.frame.width as f32;
        let height = layer.frame.height as f32;
        let mut boundary = Vec::with_capacity(27);
        for i in 0..=24 {
            let y = i as f32 / 24.;
            let curve = (1. - (2. * y - 1.).powi(2)) * progress * (1. - progress);
            let x = (progress + 0.52 * curve).min(1.);
            boundary.push(POINT {
                x: (x * width).round() as i32,
                y: (y * height).round() as i32,
            });
        }
        boundary.extend([
            POINT {
                x: width as i32,
                y: height as i32,
            },
            POINT {
                x: width as i32,
                y: 0,
            },
        ]);
        unsafe {
            let region = CreatePolygonRgn(&boundary, WINDING);
            if region.is_invalid() {
                return Err(windows::core::Error::from_win32().into());
            }
            if SetWindowRgn(layer.window.0, Some(region), true) == 0 {
                let _ = DeleteObject(region.into());
                return Err(windows::core::Error::from_win32().into());
            }
        }
        Ok(())
    }
}

enum PanelPress {
    Handle,
    Row(PanelRow),
    Status(BarAction),
}

#[derive(PartialEq)]
struct DockMediaText {
    text: String,
    next: Option<String>,
    preset: Option<usize>,
    phase: u8,
}

impl DockMediaText {
    fn draw(&self, graphics: &Graphics, layer: &Layer, glass: &GlassFrame<'_>) -> Result<()> {
        if let Some(index) = self.preset {
            let preset = &lyrics::PRESETS[index];
            graphics.draw_dock_lyric(
                &layer.frame,
                glass,
                &self.text,
                self.next.as_deref(),
                preset,
                f32::from(self.phase) / 20.,
            )?;
        } else {
            graphics.draw_optical_pill(&layer.frame, glass, &self.text)?;
        }
        graphics.flip(&layer.surface, &layer.frame, 0)
    }
}

enum DockSave<'a> {
    Keep,
    Write,
    Guarded(&'a mut crate::settings_file::FileEdit),
}

struct Screen {
    display: Display,
    top_position: sidebars::Placement,
    rails: [Rail; 2],
    glass_generation: u64,
    wallpaper_generation: u64,
    cover: Option<Cover>,
    glass_wallpaper: Option<WallpaperTexture>,
    wallpaper_refresh: wallpaper::Refresh,
    wallpaper_identity: Option<WallpaperIdentity>,
    wallpaper_probe_due: Option<Instant>,
    wallpaper_capture_allowed: bool,
    wallpaper_pending: Option<WallpaperSnapshot>,
    wallpaper_snapshot: Option<WallpaperTexture>,
    glass_dynamic: Option<LiveTexture>,
    glass_foreground: Option<LiveTexture>,
    glass_reference: ID3D11ShaderResourceView,
    glass_material: OpticalMaterial,
    glass_strength: f32,
    glass_opacity: f32,
    glass_dock_motion: GlassMotion,
    glass_top_motion: GlassMotion,
    glass_dock_dirty: bool,
    glass_tip_dirty: bool,
    dock: Layer,
    top_bar: Layer,
    panel: Panel,
    panel_motion: PanelMotion,
    panel_press: Option<PanelPress>,
    panel_forced: bool,
    status_hover: Option<BarAction>,
    top_bar_paint: Option<(Theme, String, Visual, u8)>,
    top_bar_caption: String,
    disk_caption: String,
    tip: Option<(Action, Layer)>,
    preview: Option<(Action, DockPreview)>,
    preview_hover: Option<(Action, Instant, bool)>,
    preview_linger: Option<Instant>,
    dock_media: bool,
    lyric_active: bool,
    dock_icons_until: Option<Instant>,
    dock_media_layer: Option<(Layer, Theme, DockMediaText)>,
    dock_lyrics: Option<workspace::LyricSurface>,
    lyric_retry: Option<Instant>,
    lyric_palette: std::cell::RefCell<workspace::Palette>,
    dock_transition: Option<DockTransition>,
    dock_restore_bounds: Option<(apps::Target, RECT)>,
    settings: DockSettings,
    view: DesktopFrame,
    dpi: u32,
    press: Option<(usize, POINT)>,
    drag_to: Option<usize>,
    icon_motion: Option<(usize, bool, f64)>,
    bounce: Option<(Action, Instant, bool)>,
    pointer: Option<(f64, f64)>,
    wave: f64,
    last_motion: Instant,
    next_frame: Option<Instant>,
    animation_active: bool,
    dock_visible: bool,
    top_bar_visible: bool,
    visibility: Visibility,
}

impl Screen {
    fn new(host: &Host<'_>, display: Display) -> Result<Self> {
        let cover = Cover::new(host, &display)?;
        let dpi = display
            .fixture_dpi
            .unwrap_or_else(|| unsafe { GetDpiForWindow(cover.hwnd()) }.max(96));
        let initial = if cover.wallpaper.is_some() {
            "explicit sidebar fixture"
        } else if host.fixture_wallpaper {
            "explicit theme fixture"
        } else {
            "Windows desktop color"
        };
        trace_backdrop("startup", initial, display.bounds, dpi, None);
        let settings = DockSettings::load(&host.data_root, &display.id).unwrap_or_else(|error| {
            eprintln!("Cannot read display's Dock settings · {error}");
            DockSettings::default()
        });
        let view = DesktopFrame::with_apps(
            to_rect(display.work),
            dpi,
            &settings,
            host.time.clone(),
            host.dock_apps.clone(),
            HWND::default(),
            host.recycle_has_items,
        );
        let dock_bounds = pixels(
            view.layout
                .as_ref()
                .ok_or("当前显示器没有适合 Dock 的工作区")?
                .window,
        );
        let dock = Layer::dock(host, dock_bounds)?;
        let scale = island::panel_scale(dpi);
        let center = f64::from(display.work.left + display.work.right) * 0.5;
        // TopIsland.Place adds 24px at each side and a fixed 2px top inset.
        // The rendered capsule starts 4px inside this view and 12px below it.
        let top = f64::from(display.work.top) + 14.;
        let half_width = (f64::from(display.work.right - display.work.left) / 2. - 28.).max(1.);
        let top_bar = Layer::new(
            host,
            w!("PrismGlass 顶栏"),
            pixels(Rect {
                left: center - half_width,
                top,
                right: center + half_width,
                bottom: (top + island::PANEL_HEIGHT * scale).min(f64::from(display.work.bottom)),
            }),
            false,
        )?;
        let rails = [
            Rail::new(host, &display, dpi, false, &settings, dock.bounds)?,
            Rail::new(host, &display, dpi, true, &settings, dock.bounds)?,
        ];
        let now = Instant::now();
        let canvas = to_rect(top_bar.bounds);
        let panel_motion = PanelMotion::new(now, canvas.width() / scale);
        let (mode, region) = panel_motion.geometry(canvas.width(), canvas.height(), scale);
        let panel = host.island.panel(mode, region, scale, now);
        set_panel_region(top_bar.window.0, panel.region, scale)?;
        // Shelf and host share this marker, not a window title or an HWND guessed by class.
        unsafe { SetPropW(top_bar.window.0, TOP_SURFACE, Some(HANDLE(1usize as _)))? };
        Ok(Self {
            top_position: sidebars::Placement::load(&host.data_root, &display.id, "top"),
            display,
            rails,
            glass_generation: 1,
            wallpaper_generation: 1,
            cover: Some(cover),
            glass_wallpaper: None,
            wallpaper_refresh: wallpaper::Refresh::default(),
            wallpaper_identity: None,
            wallpaper_probe_due: None,
            wallpaper_capture_allowed: false,
            wallpaper_pending: None,
            wallpaper_snapshot: None,
            glass_dynamic: None,
            glass_foreground: None,
            glass_reference: host.backdrop.clone(),
            glass_material: host.appearance.material.clone(),
            glass_strength: host.appearance.strength,
            glass_opacity: host.appearance.opacity,
            glass_dock_motion: GlassMotion::default(),
            glass_top_motion: GlassMotion::island(),
            glass_dock_dirty: true,
            glass_tip_dirty: true,
            dock,
            top_bar,
            panel,
            panel_motion,
            panel_press: None,
            panel_forced: false,
            status_hover: None,
            top_bar_paint: None,
            top_bar_caption: String::new(),
            disk_caption: String::new(),
            tip: None,
            preview: None,
            preview_hover: None,
            preview_linger: None,
            dock_media: false,
            lyric_active: false,
            dock_icons_until: None,
            dock_media_layer: None,
            dock_lyrics: None,
            lyric_retry: None,
            lyric_palette: Default::default(),
            dock_transition: None,
            dock_restore_bounds: None,
            settings,
            view,
            dpi,
            press: None,
            drag_to: None,
            icon_motion: None,
            bounce: None,
            pointer: None,
            wave: 0.,
            last_motion: Instant::now(),
            next_frame: None,
            animation_active: false,
            dock_visible: false,
            top_bar_visible: false,
            visibility: Visibility::default(),
        })
    }

    fn glass_scene<'a>(&'a self, reference: &'a ID3D11ShaderResourceView) -> GlassScene<'a> {
        let area = self.display.bounds;
        GlassScene::new(
            self.wallpaper_snapshot
                .as_ref()
                .or(self.glass_wallpaper.as_ref()),
            reference,
            [
                area.left as f32,
                area.top as f32,
                (area.right - area.left) as f32,
                (area.bottom - area.top) as f32,
            ],
        )
        .with_capture(self.glass_dynamic.as_ref(), self.glass_foreground.as_ref())
    }

    fn window_glass(&self, bounds: RECT, theme: Theme) -> GlassFrame<'_> {
        let mut glass = GlassFrame::new(
            self.glass_scene(&self.glass_reference),
            [bounds.left as f32, bounds.top as f32],
            self.dpi as f32 / 96.,
            theme,
            &self.glass_material,
        );
        glass.strength = self.glass_strength;
        glass.opacity = self.glass_opacity;
        glass
    }

    fn panel_backdrop(&self, gfx: &Graphics, bounds: RECT, theme: Theme, radius: f32) -> Option<crate::app_center::GlassBackdrop> {
        let (w, h) = size(bounds);
        let radius = radius * self.dpi as f32 / 96.;
        let pixels = self.panel_pixels(gfx, bounds, theme, radius, 0.)?;
        crate::app_center::GlassBackdrop::new(w as i32, h as i32, &pixels)
    }

    fn panel_pixels(&self, gfx: &Graphics, bounds: RECT, theme: Theme, radius_px: f32, readability: f32) -> Option<Vec<u8>> {
        Self::render_panel(gfx, bounds, self.window_glass(bounds, theme), radius_px, readability)
    }

    fn render_panel(
        gfx: &Graphics,
        bounds: RECT,
        glass: GlassFrame<'_>,
        radius_px: f32,
        readability: f32,
    ) -> Option<Vec<u8>> {
        let (w, h) = size(bounds);
        if w == 0 || h == 0 || w > 8192 || h > 4096 {
            return None;
        }
        // GDI needs an opaque result. Apply opacity to the finished lens in the
        // shader, over its own backdrop, without changing the optical strength.
        let area = if radius_px == 0. {
            crate::graphics::GlassRegion::client_area(w, h, glass.dpi_scale)
        } else {
            crate::graphics::GlassRegion::rounded([0., 0., w as f32, h as f32], radius_px)
        }
        .with_rim_strength(0.45)
        .over_scene();
        // Scenic artwork may need white lettering even in Sky.
        let area = if readability > 0. {
            area.with_readability(readability)
        } else {
            area.with_theme_ink()
        };
        gfx.glass_bgra(w, h, &glass, &[area]).ok()
    }

    fn set_glass_appearance(&mut self, material: &OpticalMaterial, strength: f32, opacity: f32) {
        self.glass_material = material.clone();
        self.glass_strength = strength;
        self.glass_opacity = opacity;
        self.dirty_glass();
    }

    fn dirty_glass(&mut self) {
        for rail in &mut self.rails {
            rail.dirty = true;
        }
        self.glass_generation = self.glass_generation.wrapping_add(1);
        self.glass_dock_dirty = true;
        self.glass_tip_dirty = true;
        self.top_bar_paint = None;
    }

    fn set_glass_wallpaper(&mut self, wallpaper: WallpaperTexture) {
        self.glass_wallpaper = Some(wallpaper);
        self.wallpaper_generation = self.wallpaper_generation.wrapping_add(1);
        self.dirty_glass();
    }

    fn refresh_wallpaper(&mut self, gfx: &Graphics, now: Instant) {
        if self.wallpaper_pending.is_some() && !on_input_desktop() {
            self.wallpaper_pending = None;
        }
        if let Some(pending) = self.wallpaper_pending.as_mut() {
            match pending.poll(gfx, now) {
                Ok(Some(frame)) => {
                    trace_backdrop("snapshot-ready", pending.source_label(), self.display.bounds, self.dpi, None);
                    self.wallpaper_pending = None;
                    self.wallpaper_snapshot = Some(frame.into_monitor_wallpaper());
                    self.wallpaper_generation = self.wallpaper_generation.wrapping_add(1);
                    self.dirty_glass();
                    println!("Display wallpaper snapshot ready · {}", self.display.id);
                }
                Ok(None) => {}
                Err(error) => {
                    eprintln!("Wallpaper snapshot · using the display wallpaper · {error}");
                    self.use_static_wallpaper();
                    self.wallpaper_probe_due = Some(now + Duration::from_secs(10));
                }
            }
        }
        let monitor = Monitor {
            bounds: self.display.bounds,
            virtual_bounds: self.display.virtual_bounds,
        };
        match self.wallpaper_refresh.poll(monitor, now) {
            Some(crate::backdrop_refresh::Update::Apply(sample)) => {
                let source = sample.origin;
                let raster = [sample.width, sample.height];
                match gfx.upload_wallpaper(sample) {
                    Ok(texture) => {
                        self.set_glass_wallpaper(texture);
                        trace_backdrop("static-ready", source, self.display.bounds, self.dpi, Some(raster));
                    }
                    Err(error) => {
                        eprintln!("Optical wallpaper upload · using the display fallback · {error}");
                        self.wallpaper_refresh.upload_failed();
                        self.clear_static_texture();
                    }
                }
            }
            Some(crate::backdrop_refresh::Update::Clear) => self.clear_static_texture(),
            None => {}
        }
    }

    fn clear_static_texture(&mut self) {
        if self.glass_wallpaper.take().is_some() {
            trace_backdrop("static-fallback", "Windows desktop color", self.display.bounds, self.dpi, Some([1, 1]));
            self.wallpaper_generation = self.wallpaper_generation.wrapping_add(1);
            self.dirty_glass();
        }
    }

    fn use_static_wallpaper(&mut self) {
        self.wallpaper_pending = None;
        if self.wallpaper_snapshot.take().is_some() {
            trace_backdrop("snapshot-released", "static layer restored", self.display.bounds, self.dpi, None);
            self.wallpaper_generation = self.wallpaper_generation.wrapping_add(1);
            self.dirty_glass();
        }
    }

    fn request_wallpaper(&mut self, gfx: &Graphics, now: Instant, internal_only: bool, allow_capture: bool, force: bool) {
        if self.wallpaper_capture_allowed != allow_capture {
            // Drop any outstanding WGC session and cached frame before polling or
            // honoring the probe interval, including immediately after opting out.
            self.use_static_wallpaper();
            self.wallpaper_identity = None;
            self.wallpaper_probe_due = None;
            self.wallpaper_capture_allowed = allow_capture;
        }
        if !force && self.wallpaper_probe_due.is_some_and(|due| now < due) {
            return;
        }
        self.wallpaper_probe_due = Some(now + Duration::from_secs(2));
        if force {
            self.wallpaper_refresh.request();
        }
        let area = self.display.bounds;
        let identity = if on_input_desktop() {
            wallpaper_snapshot_identity(area, internal_only, allow_capture)
        } else {
            None
        };
        if self.wallpaper_identity != identity {
            self.use_static_wallpaper();
            self.wallpaper_identity = identity;
        }
        let Some(identity) = self.wallpaper_identity.as_ref() else {
            return;
        };
        if self.wallpaper_pending.is_some() || (!force && self.wallpaper_snapshot.is_some()) {
            return;
        }
        match WallpaperSnapshot::start(gfx, identity, area, internal_only, now) {
            Ok(Some(pending)) => self.wallpaper_pending = Some(pending),
            Ok(None) => self.use_static_wallpaper(),
            Err(error) => {
                eprintln!("Wallpaper snapshot · using the display wallpaper · {error}");
                self.use_static_wallpaper();
                self.wallpaper_probe_due = Some(now + Duration::from_secs(10));
            }
        }
    }

    fn set_glass_live(&mut self, dynamic: Option<LiveTexture>, foreground: Option<LiveTexture>) {
        let serial = |layer: &Option<LiveTexture>| layer.as_ref().map(|texture| texture.serial);
        if serial(&self.glass_dynamic) != serial(&dynamic)
            || serial(&self.glass_foreground) != serial(&foreground)
        {
            self.glass_dynamic = dynamic;
            self.glass_foreground = foreground;
            self.dirty_glass();
        }
    }

    fn draw_dock(&mut self, gfx: &Graphics, theme: Theme, wait: bool) -> Result<()> {
        let mut glass = self.window_glass(self.dock.bounds, theme);
        glass.motion = self.glass_dock_motion.input;
        gfx.draw_dock_layer(&self.dock.frame, &glass, &self.view)?;
        self.glass_dock_dirty = if wait {
            gfx.flip(&self.dock.surface, &self.dock.frame, 0)?;
            false
        } else {
            !gfx.try_flip(&self.dock.surface, &self.dock.frame)?
        };
        Ok(())
    }

    fn draw_top_bar(
        &mut self,
        gfx: &Graphics,
        theme: Theme,
        visual: &Visual,
        pulse: u8,
        wait: bool,
    ) -> Result<()> {
        self.position_top()?;
        if self
            .top_bar_paint
            .as_ref()
            .is_some_and(|(old_theme, time, old, phase)| {
                *old_theme == theme
                    && *time == self.view.clock
                    && old == visual && *phase == pulse
            })
        {
            return Ok(());
        }
        let mut glass = self.window_glass(self.top_bar.bounds, theme);
        glass.motion = self.glass_top_motion.input;
        let date = status_bar::date(&self.view.clock);
        let pressed = match self.panel_press {
            Some(PanelPress::Status(action)) => Some(action),
            Some(PanelPress::Handle) => Some(BarAction::Collapse),
            _ => None,
        };
        gfx.draw_island_panel(
            &self.top_bar.frame,
            &glass,
            &self.view.clock,
            visual,
            pulse,
            &self.panel,
            &date,
            &self.disk_caption,
            self.status_hover,
            pressed,
        )?;
        if wait {
            gfx.flip(&self.top_bar.surface, &self.top_bar.frame, 0)?;
        } else if !gfx.try_flip(&self.top_bar.surface, &self.top_bar.frame)? {
            return Ok(());
        }
        let accessible_name = match self.panel.mode {
            PanelMode::Bar => format!("PrismGlass 顶栏 · 应用中心 · {} · {date}", visual.text),
            _ => format!("PrismGlass 灵动岛 · {} · {}", self.view.clock, visual.text),
        };
        if self.top_bar_caption != accessible_name {
            let accessible: Vec<_> = accessible_name.encode_utf16().chain([0]).collect();
            if unsafe { SetWindowTextW(self.top_bar.window.0, PCWSTR(accessible.as_ptr())) }.is_ok()
            {
                self.top_bar_caption = accessible_name;
            }
        }
        self.top_bar_paint = Some((theme, self.view.clock.clone(), visual.clone(), pulse));
        Ok(())
    }

    fn menu_owner(&self) -> HWND {
        if let Some(window)=self.dock_lyrics.as_ref().and_then(|layer|layer.shown_window()){
            window
        } else if let Some((layer, _, _)) = &self.dock_media_layer {
            layer.window.0
        } else if self.dock_visible {
            self.dock.window.0
        } else {
            self.top_bar.window.0
        }
    }

    fn advance(
        &mut self,
        gfx: &Graphics,
        backdrop: &ID3D11ShaderResourceView,
        theme: Theme,
        time: &str,
        visual: &Visual,
        instance: HINSTANCE,
        events: &Events,
        side_states: [bool; 4],
        side_data: &SidebarData,
    ) -> Result<bool> {
        let Some(mut cover) = self.cover.take() else {
            return Ok(false);
        };
        self.view.clock = time.to_owned();
        // Prepare the first Dock and rail paints with the player's frame while the mask is up.
        // A sleeping player must not hold up the desktop handoff.
        let waiting_for_player = self.wallpaper_pending.is_some()
            && cover.started.elapsed() < Duration::from_millis(180);
        if !cover.ready && cover.wallpaper_ready(gfx, self.dpi)? && !waiting_for_player {
            let elapsed = cover.started.elapsed().as_secs_f32();
            cover.startup.advance(Stage::Wallpaper, elapsed);
            if let Some(wallpaper) = &cover.wallpaper {
                self.set_glass_wallpaper(wallpaper.clone());
            }
            if self.settings.enabled {
                self.draw_dock(gfx, theme, true)?;
                self.dock.show()?;
            }
            self.position_top()?;
            let top_ready = self.settings.top_bar && self.shelf_clears(self.panel.region);
            if top_ready {
                self.draw_top_bar(gfx, theme, visual, 0, true)?;
                self.top_bar.show()?;
            }
            self.side_frame(
                gfx,
                theme,
                side_states,
                None,
                POINT {
                    x: i32::MIN,
                    y: i32::MIN,
                },
                None,
                side_data,
                true,
                Instant::now(),
            )?;
            if !unsafe {
                (!top_ready || IsWindowVisible(self.top_bar.window.0).as_bool())
                    && (!self.settings.enabled || IsWindowVisible(self.dock.window.0).as_bool())
            } {
                return Err("Dock and clock did not become visible under the startup mask".into());
            }
            cover.show()?;
            self.dock_visible = self.settings.enabled;
            self.top_bar_visible = top_ready;
            cover
                .startup
                .advance(Stage::Surfaces, cover.started.elapsed().as_secs_f32());
            if self.settings.enabled {
                gfx.acknowledge(&self.dock.surface)?;
            }
            if top_ready {
                gfx.acknowledge(&self.top_bar.surface)?;
            }
            for rail in &self.rails {
                if rail.visible {
                    gfx.acknowledge(&rail.layer.surface)?;
                }
            }
            cover
                .startup
                .advance(Stage::Ready, cover.started.elapsed().as_secs_f32());
            cover.ready = true;
            println!(
                "Display surfaces ready · {:.0} ms",
                cover.started.elapsed().as_secs_f64() * 1000.
            );
        }
        let visible = match cover.present(gfx, backdrop, self.wallpaper_snapshot.as_ref(), theme) {
            Ok(visible) => visible,
            Err(error) => {
                eprintln!("Static startup mask · {error}");
                cover.presentation =
                    MaskPresentation::Still(Cover::still(instance, events, cover.bounds)?);
                cover.show()?;
                cover.present(gfx, backdrop, self.wallpaper_snapshot.as_ref(), theme)?
            }
        };
        cover.measure(&self.display.id, !visible);
        if !visible {
            println!(
                "Display input available · {:.0} ms",
                cover.started.elapsed().as_secs_f64() * 1000.
            );
            return Ok(false);
        }
        self.cover = Some(cover);
        Ok(true)
    }

    fn covers_hwnd(&self, hwnd: HWND) -> bool {
        self.rails.iter().any(|r| r.layer.window.0 == hwnd)
            || self.dock.window.0 == hwnd
            || self.top_bar.window.0 == hwnd
            || self
                .cover
                .as_ref()
                .is_some_and(|cover| cover.hwnd() == hwnd)
            || self
                .tip
                .as_ref()
                .is_some_and(|(_, tip)| tip.window.0 == hwnd)
            || self
                .preview
                .as_ref()
                .is_some_and(|(_, view)| view.hwnd() == hwnd)
            || self.dock_lyrics.as_ref().and_then(|layer|layer.shown_window())==Some(hwnd)
            || self
                .dock_media_layer
                .as_ref()
                .is_some_and(|(layer, _, _)| layer.window.0 == hwnd)
    }

    fn panel_point(&self, point: POINT) -> (f64, f64) {
        (
            f64::from(point.x - self.top_bar.bounds.left),
            f64::from(point.y - self.top_bar.bounds.top),
        )
    }

    fn status_hit(&self, x: f64, y: f64) -> Option<BarAction> {
        if self.panel.mode != PanelMode::Bar || !self.panel.region.contains(x, y) {
            return None;
        }
        status_bar::Layout::for_panel(&self.panel, island::panel_scale(self.dpi)).hit(x, y)
    }

    fn media_in_dock(&self) -> bool {
        (self.dock_media || self.lyric_active) && self.dock_icons_until.is_none()
    }

    fn dock_lyric_hover(&mut self, cursor: POINT, now: Instant, lyric_playing: bool) {
        if (!self.dock_media && !self.lyric_active) || !lyric_playing {
            self.dock_icons_until = None;
            return;
        }
        let (x, y) = (f64::from(cursor.x), f64::from(cursor.y));
        let scale = f64::from(self.dpi) / 96.;
        let near = |bounds| {
            let mut rect = to_rect(bounds);
            rect.left -= 24. * scale;
            rect.right += 24. * scale;
            rect.top -= 32. * scale;
            rect.bottom += 32. * scale;
            rect.contains(x, y)
        };
        if (self.dock_visible && near(self.dock.bounds))
            || self.dock_lyrics.as_ref().and_then(|layer|layer.visible_bounds()).is_some_and(near)
            || self
                .dock_media_layer
                .as_ref()
                .is_some_and(|(layer, _, _)| near(layer.bounds))
            || self.press.is_some()
            || self
                .preview
                .as_ref()
                .is_some_and(|(_, view)| view.contains(cursor))
        {
            self.dock_icons_until = Some(now + Duration::from_millis(650));
        } else if self
            .dock_icons_until
            .is_some_and(|deadline| now >= deadline)
        {
            self.dock_icons_until = None;
        }
    }

    fn shelf_clears(&self, region: Rect) -> bool {
        self.shelf_clears_at(region, 0, 0)
    }

    fn shelf_clears_at(&self, region: Rect, dx: i32, dy: i32) -> bool {
        let visible = pixels(region);
        let x = self.top_bar.bounds.left.saturating_add(dx);
        let y = self.top_bar.bounds.top.saturating_add(dy);
        // Keep the exclusive right and bottom in sync with CreateRoundRectRgn.
        let at = RECT {
            left: x.saturating_add(visible.left),
            top: y.saturating_add(visible.top),
            right: x.saturating_add(visible.right).saturating_add(1),
            bottom: y.saturating_add(visible.bottom).saturating_add(1),
        };
        reserve_top_surface_at(self.top_bar.window.0, at).is_ok()
    }

    fn update_panel(
        &mut self,
        island: &Island,
        cursor: POINT,
        now: Instant,
        reduced: bool,
    ) -> Result<bool> {
        let scale = island::panel_scale(self.dpi);
        self.panel_motion.set_transient(island.is_transient(now));
        if matches!(self.panel_press, Some(PanelPress::Handle)) {
            self.panel_motion
                .drag(self.panel_point(cursor).1 / scale, now, reduced);
        }
        let moving = self.panel_motion.tick(now, reduced);
        let canvas = to_rect(self.top_bar.bounds);
        let (mode, region) = self
            .panel_motion
            .geometry(canvas.width(), canvas.height(), scale);
        let mut next = island.panel(mode, region, scale, now);
        next.moving = moving;
        if mode == PanelMode::Expanded {
            let (x, y) = self.panel_point(cursor);
            next.hovered = next.rows.iter().position(|row| row.enabled && row.bounds.contains(x, y));
            if let Some(PanelPress::Row(pressed)) = &self.panel_press {
                next.pressed = next.hovered.filter(|&index| next.rows[index] == *pressed);
            }
        }
        if next != self.panel {
            if pixels(next.region) != pixels(self.panel.region) {
                if self.top_bar_visible && !self.shelf_clears(next.region) {
                    // Leave both the painted and clickable regions unchanged. Retry on the
                    // next frame rather than expanding over a busy screenshot toolbar.
                    return Ok(true);
                }
                set_panel_region(self.top_bar.window.0, next.region, scale)?;
            }
            self.panel = next;
            self.top_bar_paint = None;
        }
        Ok(moving)
    }

    fn hover(
        &mut self,
        gfx: &Graphics,
        theme: Theme,
        reduced: bool,
        cursor: POINT,
        front: Option<Rect>,
        visual: &Visual,
        pulse: u8,
    ) -> Result<bool> {
        let now = Instant::now();
        let frame_duration = now.duration_since(self.last_motion);
        self.last_motion = now;
        let position = [cursor.x as f32, cursor.y as f32];
        let over_preview = self
            .preview
            .as_ref()
            .is_some_and(|(_, view)| view.contains(cursor));
        let media_bounds=self.dock_lyrics.as_ref().and_then(|layer|layer.visible_bounds())
            .or_else(||self.dock_media_layer.as_ref().map(|(layer,_,_)|layer.bounds));
        let over_media = media_bounds.is_some_and(|bounds| {
            to_rect(bounds).contains(cursor.x.into(), cursor.y.into())
        });
        let cursor = (f64::from(cursor.x), f64::from(cursor.y));
        let edge = self.settings.enabled
            && self.view.layout.as_ref().is_some_and(|dock| {
                let strip = dock.reveal_zone();
                let bounds = to_rect(self.display.bounds);
                let actual = match dock.edge {
                    Edge::Bottom => Rect {
                        top: bounds.bottom - strip.height(),
                        bottom: bounds.bottom,
                        ..strip
                    },
                    Edge::Left => Rect {
                        left: bounds.left,
                        right: bounds.left + strip.width(),
                        ..strip
                    },
                    Edge::Right => Rect {
                        left: bounds.right - strip.width(),
                        right: bounds.right,
                        ..strip
                    },
                };
                strip.contains(cursor.0, cursor.1) || actual.contains(cursor.0, cursor.1)
            });
        let in_dock = self.dock_visible
            && !self.media_in_dock()
            && (self.view.hit(cursor.0, cursor.1).is_some() || self.press.is_some());
        let overlap = |bounds: RECT| {
            front.is_some_and(|front| {
                let area = to_rect(bounds);
                front.left < area.right
                    && front.right > area.left
                    && front.top < area.bottom
                    && front.bottom > area.top
            })
        };
        let obscured = overlap(media_bounds.unwrap_or(self.dock.bounds));
        let visible = self.visibility.tick(
            self.settings.enabled,
            self.settings.auto_hide && obscured,
            edge,
            in_dock || over_preview || over_media,
            now,
        );
        if visible != self.dock_visible {
            if visible && !self.media_in_dock() {
                self.dock.show()?;
            } else {
                self.dock.hide();
                self.tip.take();
                self.preview.take();
                self.dock_media_layer.take();
            }
            self.dock_visible = visible;
        }
        self.position_top()?;
        let region = pixels(self.panel.region);
        let top_bar_bounds = RECT {
            left: self.top_bar.bounds.left + region.left,
            top: self.top_bar.bounds.top + region.top,
            right: self.top_bar.bounds.left + region.right,
            bottom: self.top_bar.bounds.top + region.bottom,
        };
        let top_bar_visible =
            self.panel_forced || (self.settings.top_bar && (self.top_position.dragging() || !self.settings.top_auto_hide || !overlap(top_bar_bounds)));
        let top_bar_visible = top_bar_visible
            && (self.top_bar_visible || self.shelf_clears(self.panel.region));
        let local_x = cursor.0 - f64::from(self.top_bar.bounds.left);
        let local_y = cursor.1 - f64::from(self.top_bar.bounds.top);
        let status_hover = top_bar_visible
            .then(|| self.status_hit(local_x, local_y))
            .flatten();
        if status_hover != self.status_hover {
            self.status_hover = status_hover;
            self.top_bar_paint = None;
        }
        let top = top_bar_bounds;
        let (top_changed, top_animation) = self.glass_top_motion.update(
            [
                top.left as f32,
                top.top as f32,
                (top.right - top.left) as f32,
                (top.bottom - top.top) as f32,
            ],
            position,
            self.panel_press.is_some(),
            top_bar_visible && !reduced,
            theme,
            frame_duration,
        );
        if top_changed {
            self.top_bar_paint = None;
        }
        if top_bar_visible {
            self.draw_top_bar(gfx, theme, visual, pulse, !self.top_bar_visible)?;
        }
        if top_bar_visible != self.top_bar_visible {
            if top_bar_visible {
                self.top_bar.show()?;
            } else {
                self.top_bar.hide();
            }
            self.top_bar_visible = top_bar_visible;
        }
        let pointer = if self.press.is_some() {
            self.pointer
        } else {
            (in_dock && visible).then_some(cursor)
        };
        let target = if self.press.is_some() && !reduced {
            self.wave
        } else {
            f64::from(pointer.is_some() && !reduced)
        };
        let old_wave = self.wave;
        let dt = frame_duration.as_secs_f64();
        self.wave += (target - self.wave) * (1. - (-dt * 22.).exp());
        if (target - self.wave).abs() < 0.005 {
            self.wave = target;
        }
        let drag_to = self.press.and_then(|(from, initial)| {
            let distance = (cursor.0 - f64::from(initial.x)).hypot(cursor.1 - f64::from(initial.y));
            if distance < 8. * f64::from(self.dpi) / 96. {
                return None;
            }
            let to = self.view.hit(cursor.0, cursor.1)?;
            (self.view.pin_index(&self.settings, from).is_some()
                && self.view.pin_index(&self.settings, to).is_some())
            .then_some(to)
        });
        let pressed = self.press.map(|(from, _)| drag_to.unwrap_or(from));
        let bounce = self.bounce.and_then(|(action, start, attention)| {
            let elapsed = now.saturating_duration_since(start).as_secs_f64();
            let lift = if attention && elapsed < 2.4 {
                24. * (elapsed * 8.).sin().abs() * (2.4 - elapsed).min(1.)
            } else if !attention && elapsed < 0.42 {
                12. * (elapsed * std::f64::consts::PI / 0.42).sin()
            } else {
                return None;
            };
            self.view
                .order
                .iter()
                .position(|item| *item == action)
                .map(|index| (index, false, lift))
        });
        if bounce.is_none() {
            self.bounce = None;
        }
        let icon_motion =
            pressed
                .map(|index| (index, !reduced, 0.))
                .or(if reduced { None } else { bounce });
        let geometry_changed = pointer != self.pointer
            || self.wave != old_wave
            || drag_to != self.drag_to
            || icon_motion != self.icon_motion;
        if geometry_changed {
            self.pointer = pointer;
            self.drag_to = drag_to;
            self.icon_motion = icon_motion;
            let mut drag_settings;
            let settings = if let Some((from, to)) =
                self.press.zip(drag_to).and_then(|((from, _), to)| {
                    Some((
                        self.view.pin_index(&self.settings, from)?,
                        self.view.pin_index(&self.settings, to)?,
                    ))
                }) {
                drag_settings = self.settings.clone();
                drag_settings.reorder(from, to);
                &drag_settings
            } else {
                &self.settings
            };
            self.view.apply_pin_order(&settings.order);
            self.view.reposition(pointer, self.wave, pressed);
            if let (Some(layout), Some((index, down, lift))) = (&self.view.layout, icon_motion) {
                if let Some(slot) = self.view.slots.get_mut(index) {
                    slot.icon = layout.icon_motion(slot.icon, down, lift);
                }
            }
        }
        let plate = self
            .view
            .layout
            .as_ref()
            .map(|layout| {
                let plate = layout.plate();
                [
                    plate.left as f32,
                    plate.top as f32,
                    plate.width() as f32,
                    plate.height() as f32,
                ]
            })
            .unwrap_or([0.; 4]);
        let (dock_changed, dock_animation) = self.glass_dock_motion.update(
            plate,
            position,
            self.press.is_some(),
            visible && !reduced,
            theme,
            frame_duration,
        );
        if visible && (geometry_changed || dock_changed || self.glass_dock_dirty) {
            self.draw_dock(gfx, theme, false)?;
        }
        Ok(self.wave != target
            || (edge && !visible)
            || dock_animation
            || top_animation
            || (!reduced && self.bounce.is_some()))
    }
}

struct Host<'a> {
    instance: HINSTANCE,
    events: &'a Events,
    owner: Native,
    display_notification: Option<HPOWERNOTIFY>,
    display_awake: bool,
    live_backdrop: LiveBackdrop,
    graphics: Rc<Graphics>,
    screens: Vec<Screen>,
    backdrop: ID3D11ShaderResourceView,
    data_root: PathBuf,
    fixture_wallpaper: bool,
    fixture_mouse_messages: bool,
    fixture_cursor: Option<(Instant, POINT)>,
    internal_only: bool,
    reduced: bool,
    force_reduced: bool,
    appearance: crate::appearance::Appearance,
    side_data: SidebarData,
    calculator: Calculator,
    calculator_focus: Option<CalculatorFocus>,
    calculator_write: Option<Instant>,
    next_side_read: Instant,
    integrations: crate::local_tools::LocalTools,
    hero_key: Option<(RECT, usize, u64, Theme)>,
    hero_next: Instant,
    settings_owner: Option<HWND>,
    workspace: Option<workspace::Workspace>,
    launcher_hotkey: workspace::Hotkey,
    theme: Theme,
    time: String,
    timer: FrameClock,
    tools: Tools,
    window_recovery: Recovery,
    desktop_icons: DesktopIcons,
    dock_apps: Rc<Vec<apps::RunningApp>>,
    dock_scan_due: Instant,
    recycle_has_items: bool,
    recycle_read: Option<Receiver<Option<bool>>>,
    recycle_due: Instant,
    island: Island,
    shell_registered: bool,
    last_notice: Option<u64>,
    rim_started: Option<Instant>,
    updates: Updates,
    tray: Option<Tray>,
    signaled: bool,
    verifying: u8,
    verification_deadline: Instant,
    verification: Verification,
    click_checks: usize,
    baseline: Vec<Baseline>,
    shortcut_probe: Option<PathBuf>,
    app_center_probe: Option<PathBuf>,
    started: Instant,
}

struct CalculatorFocus {
    window: HWND,
    previous: Option<(HWND, crate::stage::Identity)>,
}

impl Host<'_> {
    fn calculator_has_focus(&self, window: HWND) -> bool {
        unsafe {
            GetFocus() == window
                && (self.verification == Verification::Isolated || GetForegroundWindow() == window)
        }
    }

    fn focus_calculator(&mut self, index: usize) -> Result<()> {
        let rail = &mut self.screens[index].rails[1];
        rail.open_calculator();
        rail.layer.show()?;
        let window = rail.layer.window.0;
        if !self
            .calculator_focus
            .as_ref()
            .is_some_and(|active| active.window == window)
            || !self.calculator_has_focus(window)
        {
            let before = unsafe {
                if self.verification == Verification::Isolated {
                    GetActiveWindow()
                } else {
                    GetForegroundWindow()
                }
            };
            let previous = match self.calculator_focus.take() {
                Some(active) if active.window == before => active.previous,
                _ => crate::stage::Identity::of(before)
                    .filter(|_| before != window)
                    .map(|identity| (before, identity)),
            };
            unsafe {
                if self.verification == Verification::Isolated {
                    let _ = SetActiveWindow(window);
                } else {
                    let _ = SetForegroundWindow(window);
                }
                if self.verification == Verification::Isolated || GetForegroundWindow() == window {
                    let _ = SetFocus(Some(window));
                }
            }
            if self.calculator_has_focus(window) {
                self.calculator_focus = Some(CalculatorFocus { window, previous });
            }
        }
        self.side_data.calculator = self.calculator.view(self.calculator_focus.is_some());
        self.timer.schedule(self.owner.0, INPUT_WAKE_MS)
    }

    fn apply_calculator(&mut self, key: CalcKey) -> Result<()> {
        if self.calculator.act(key) {
            self.calculator_write = Some(Instant::now() + Duration::from_millis(280));
        }
        self.side_data.calculator = self.calculator.view(self.calculator_focus.is_some());
        self.timer.schedule(self.owner.0, INPUT_WAKE_MS)
    }

    fn flush_calculator(&mut self) {
        if let Err(error) = self.calculator.save(&self.data_root) {
            eprintln!("右栏计算器保存失败 · {error}");
            self.calculator_write = Some(Instant::now() + Duration::from_secs(2));
        } else {
            self.calculator_write = None;
        }
    }

    fn blur_calculator(&mut self, restore: bool) -> Result<()> {
        let Some(focus) = self.calculator_focus.take() else {
            return Ok(());
        };
        if restore {
            unsafe {
                if GetFocus() == focus.window {
                    let _ = SetFocus(None);
                }
                let previous = focus
                    .previous
                    .filter(|(window, identity)| {
                        crate::stage::Identity::of(*window) == Some(*identity)
                            && IsWindowVisible(*window).as_bool()
                    })
                    .map(|(window, _)| window);
                if self.verification == Verification::Isolated && GetActiveWindow() == focus.window
                {
                    let _ = SetActiveWindow(previous.unwrap_or_default());
                } else if GetForegroundWindow() == focus.window {
                    if let Some(previous) = previous {
                        let _ = SetForegroundWindow(previous);
                    }
                }
            }
        }
        self.calculator.end_selection();
        self.side_data.calculator = self.calculator.view(false);
        self.timer.schedule(self.owner.0, INPUT_WAKE_MS)
    }

    fn calculator_message(&mut self, message: &MSG) -> Result<bool> {
        let Some(focus) = self
            .calculator_focus
            .as_ref()
            .filter(|active| active.window == message.hwnd)
        else {
            return Ok(false);
        };
        let rail_screen = self.screens.iter().position(|screen| {
            let rail = &screen.rails[1];
            rail.layer.window.0 == focus.window && rail.calculator_selected()
        });
        let foreground = self.calculator_has_focus(focus.window);
        let escape = (message.message == WM_KEYDOWN
            && message.wParam.0 == usize::from(VK_ESCAPE.0))
            || (message.message == WM_CHAR && message.wParam.0 == 27);
        if !foreground || rail_screen.is_none() || escape {
            if escape {
                if let Some(index) = rail_screen {
                    self.screens[index].rails[1].close_calculator();
                }
            }
            self.blur_calculator(escape)?;
            return Ok(escape);
        }
        let key = match message.message {
            WM_CHAR => match char::from_u32(message.wParam.0 as u32) {
                Some('=' | '＝' | '\r') => Some(CalcKey::Equals),
                Some('\u{8}') => Some(CalcKey::Backspace),
                Some(value) => CalcKey::text(value),
                None => None,
            },
            WM_KEYDOWN => {
                let extend = unsafe { GetKeyState(i32::from(VK_SHIFT.0)) } < 0;
                match message.wParam.0 as u16 {
                    code if code == VK_BACK.0 => Some(CalcKey::Backspace),
                    code if code == VK_DELETE.0 => Some(CalcKey::Delete),
                    code if code == VK_RETURN.0 => Some(CalcKey::Equals),
                    code if code == VK_LEFT.0 => Some(CalcKey::Move(CalcDirection::Left, extend)),
                    code if code == VK_RIGHT.0 => Some(CalcKey::Move(CalcDirection::Right, extend)),
                    code if code == VK_HOME.0 => Some(CalcKey::Move(CalcDirection::Home, extend)),
                    code if code == VK_END.0 => Some(CalcKey::Move(CalcDirection::End, extend)),
                    0x41 if unsafe { GetKeyState(i32::from(VK_CONTROL.0)) } < 0 => {
                        Some(CalcKey::SelectAll)
                    }
                    _ => None,
                }
            }
            _ => None,
        };
        let Some(key) = key else {
            return Ok(false);
        };
        self.apply_calculator(key)?;
        Ok(true)
    }

    fn sync_motion(&mut self) -> Result<()> {
        let mut animations = BOOL(1);
        unsafe {
            SystemParametersInfoW(
                SPI_GETCLIENTAREAANIMATION,
                0,
                Some((&raw mut animations).cast()),
                SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
            )?;
        }
        let reduced = self.force_reduced || self.appearance.reduced || !animations.as_bool()
            || workspace::pause_for_power(&self.appearance.data);
        prismglass_display::chrome::set_reduced_motion(reduced);
        prismglass_display::chrome::set_right(self.appearance.data["trafficLights"] == "right");
        if self.reduced != reduced {
            self.reduced = reduced;
            self.tools
                .sync_widgets(&self.data_root, self.theme, reduced)?;
            if reduced {
                self.tools.pause_cursor();
                self.rim_started = None;
            }
            for screen in &mut self.screens {
                screen.dirty_glass();
            }
        }
        Ok(())
    }
    fn backdrop_screen(&self, bounds: RECT) -> Option<usize> {
        crate::backdrop_layout::source_monitor(
            [bounds.left, bounds.top, bounds.right, bounds.bottom],
            self.screens.iter().map(|screen| {
                let area = screen.display.bounds;
                [area.left, area.top, area.right, area.bottom]
            }),
        )
    }

    fn refresh_settings_glass(&mut self, now: Instant) -> Result<()> {
        let Some(prefs) = self.tools.preferences_hero() else {
            return Ok(());
        };
        let Some(bounds) = prefs.hero_bounds() else {
            self.hero_key = None;
            return Ok(());
        };
        if now < self.hero_next {
            return Ok(());
        }
        let Some(index) = self.backdrop_screen(bounds) else {
            self.hero_key = None;
            return Ok(());
        };
        let screen = &self.screens[index];
        let key = (bounds, index, screen.glass_generation, self.theme);
        if self.hero_key == Some(key) {
            return Ok(());
        }
        let (w, h) = size(bounds);
        if w > 8192 || h > 4096 {
            return Ok(());
        }
        let pixels = screen.panel_pixels(&self.graphics, bounds, self.theme, 0., 0.)
            .ok_or("无法渲染设置页玻璃")?;
        prefs.set_hero(w, h, pixels);
        self.hero_key = Some(key);
        self.hero_next = now + Duration::from_millis(180);
        Ok(())
    }

    fn refresh_tool_glass(&self, now: Instant) -> Option<Instant> {
        let screen_for = |area: RECT| self.backdrop_screen(area).map(|index| &self.screens[index]);
        if let Some(center) = self.tools.app_center_surface()
            && let Some(area) = center.backdrop_bounds()
            && let Some(screen) = screen_for(area)
            && center.needs_backdrop(area, screen.glass_generation, self.theme, now)
        {
            let glass = screen.panel_backdrop(&self.graphics, area, self.theme, 0.);
            center.set_backdrop(area, screen.glass_generation, self.theme, now, glass);
        }
        if let Some(weather) = self.tools.weather_surface()
            && let Some(area) = weather.backdrop_bounds()
            && let Some(screen) = screen_for(area)
            && weather.needs_backdrop(area, screen.glass_generation, self.theme, now)
        {
            let glass = screen.panel_backdrop(&self.graphics, area, self.theme, 0.);
            weather.set_backdrop(area, screen.glass_generation, self.theme, now, glass);
        }
        for window in self.tools.native_tool_surfaces().into_iter().flatten() {
            if let Some(area)=dock_settings_ui::area(window)
                && let Some(screen)=screen_for(area) {
                dock_settings_ui::sample(window,area,screen.glass_generation,now,||
                    screen.panel_backdrop(&self.graphics,area,self.theme,0.));
            }
        }
        let generation = |area| screen_for(area).map(|screen| screen.glass_generation);
        let widgets = self.tools.widget_surface().and_then(|widgets| {
            let theme = if widgets.dark() { Theme::Astro } else { Theme::Sky };
            widgets.refresh_backdrops(
                now,
                theme == Theme::Astro,
                generation,
                |area, radius, contrast| screen_for(area)?.panel_pixels(&self.graphics, area, theme, radius, contrast),
            )
        });
        let shelf = self.tools.shelf_surface().and_then(|shelf| {
            shelf.set_renderer(self.owner.0.0 as isize);
            shelf.refresh_backdrops(
                now,
                self.theme == Theme::Astro,
                generation,
                |area, radius, contrast| screen_for(area)?.panel_pixels(&self.graphics, area, self.theme, radius, contrast),
            )
        });
        widgets.into_iter().chain(shelf).min()
    }

    fn dialog_glass(&self) -> impl Drop + use<> {
        let graphics = self.graphics.clone();
        let monitors = self.screens.iter().map(|screen| {
            let bounds = screen.display.bounds;
            ([bounds.left, bounds.top, bounds.right, bounds.bottom],
                screen.window_glass(bounds, self.theme).snapshot())
        }).collect::<Vec<_>>();
        dock_settings_ui::dialog_backdrops(move |area| {
            let (w, h) = size(area);
            let index = crate::backdrop_layout::source_monitor(
                [area.left, area.top, area.right, area.bottom],
                monitors.iter().map(|(r, _)| *r),
            )?;
            let (_, snapshot) = &monitors[index];
            let frame = snapshot.frame([area.left as f32, area.top as f32]);
            let image = Screen::render_panel(&graphics, area, frame, 0., 0.)?;
            crate::app_center::GlassBackdrop::new(w as i32, h as i32, &image)
        })
    }

    fn reconcile(&mut self) -> Result<()> {
        let mut current = displays()?;
        if self.internal_only {
            let targets = prismglass_display::active_targets()?;
            current.retain(|display| {
                prismglass_display::is_independent_internal(&display.id, &targets)
            });
            if !self.signaled && current.is_empty() {
                return Err("没有可单独显示桌面的活动内屏，请在 Windows 扩展模式下重试".into());
            }
        }
        self.apply_displays(current)
    }

    fn apply_displays(&mut self, displays: Vec<Display>) -> Result<()> {
        let tool_scope = self.internal_only.then(|| match displays.as_slice() {
            [display] => display.bounds,
            _ => RECT::default(),
        });
        self.tools.set_display_scope(tool_scope)?;
        if let Verification::Physical(expected) = self.verification {
            if displays.len() != expected {
                return Err(format!(
                    "Expected {expected} active desktop surfaces, found {}",
                    displays.len()
                )
                .into());
            }
            if self.baseline.is_empty() {
                self.baseline = displays
                    .iter()
                    .map(|display| Baseline::new(display.bounds))
                    .collect();
            }
        }
        let mut previous = std::mem::take(&mut self.screens);
        let mut added = Vec::new();
        for display in displays {
            if let Some(index) = previous.iter().position(|screen| {
                screen.display.id == display.id
                    && screen.display.bounds == display.bounds
                    && screen.display.work == display.work
                    && screen.display.virtual_bounds == display.virtual_bounds
                    && screen.dpi
                        == display.fixture_dpi.unwrap_or_else(|| {
                            unsafe { GetDpiForWindow(screen.dock.window.0) }.max(96)
                        })
            }) {
                let mut unchanged = previous.swap_remove(index);
                if unchanged.display.frame_period != display.frame_period {
                    unchanged.next_frame = None;
                }
                unchanged.display = display;
                self.screens.push(unchanged);
            } else {
                added.push(Screen::new(self, display)?);
            }
        }
        for screen in &added {
            screen.cover.as_ref().unwrap().show()?;
        }
        self.screens.extend(added);
        self.desktop_icons.invalidate();
        if matches!(self.verification, Verification::Physical(_)) && self.verifying == 1 {
            for (screen, baseline) in self.screens.iter().zip(&self.baseline) {
                let cover = screen
                    .cover
                    .as_ref()
                    .ok_or("Display topology changed during the first-frame probe")?;
                let MaskPresentation::Optical(layer) = &cover.presentation else {
                    return Err("Physical first-frame check requires the optical renderer".into());
                };
                self.graphics.acknowledge(&layer.surface)?;
                println!(
                    "Display {:016x} · bounds {:?} · work {:?} · DPI {}",
                    stable_key(&screen.display.id),
                    screen.display.bounds,
                    screen.display.work,
                    screen.dpi
                );
                baseline.mask(
                    &self.graphics,
                    &layer.frame,
                    layer.window.0,
                    screen.display.bounds,
                )?;
            }
        }
        self.timer.schedule(self.owner.0, INPUT_WAKE_MS)
    }

    fn sync_explorer(&mut self, now: Instant) {
        if self.verification != Verification::None
            || self.fixture_wallpaper
            || self.internal_only
            || !self.desktop_icons.due(now)
        {
            return;
        }
        let ready = |screen: &Screen| screen.cover.as_ref().is_none_or(|cover| cover.ready);
        if !self.signaled && !self.screens.iter().any(ready) {
            return;
        }
        let cover_icons = self.screens.iter().any(|screen| {
            let [left, right, ..] = self.appearance.sides(&screen.display.id);
            screen.display.primary
                && ready(screen)
                && (screen.settings.enabled || screen.settings.top_bar || left || right)
        });
        self.desktop_icons.sync(
            now,
            cover_icons,
            self.screens
                .iter()
                .filter(|screen| ready(screen) && screen.settings.enabled)
                .map(|screen| screen.display.bounds),
        );
    }

    fn tick(&mut self) -> Result<()> {
        let (clock, _) = clock();
        self.time = clock;
        let now = Instant::now();
        if self
            .calculator_write
            .is_some_and(|deadline| now >= deadline)
        {
            self.flush_calculator();
        }
        let observe_devices = self.signaled && !self.side_data.sample
            && self.verification == Verification::None
            && self
                .screens
                .iter()
                .any(|screen| screen.settings.top_bar || screen.dock_media || screen.panel_forced ||
                    (screen.settings.enabled && self.island.lyric_settings.enabled));
        self.island.tick(now, observe_devices);
        self.island.tick_lyrics(
            now,
            observe_devices && (self.island.lyric_settings.enabled || self.screens.iter().any(|screen| screen.dock_media)),
        );
        let lyric_playing = self
            .island
            .current_lyric(now)
            .is_some_and(|line| line.age_ms != u64::MAX);
        for receipt in self.tools.take_launch_receipts() {
            self.island.receipt(
                &receipt.path.to_string_lossy(),
                &receipt.title,
                receipt.succeeded,
            );
        }
        if now >= self.next_side_read {
            self.next_side_read = now + Duration::from_secs(12);
            self.side_data.refresh(&self.data_root);
            self.island.weather.clone_from(&self.side_data.weather_brief);
            self.island.weather_meta.clone_from(&self.side_data.weather_meta);
            let disk = status_bar::disk_caption();
            for screen in &mut self.screens {
                if screen.disk_caption != disk {
                    screen.disk_caption.clone_from(&disk);
                    screen.top_bar_paint = None;
                }
            }
        }
        self.side_data.poll_personal(&self.data_root, now);
        self.side_data.update_time();
        self.island.focus = self.side_data.focus_state();
        self.island.manual_paused = self.appearance.data["manualPaused"] == true;
        let visual = self.island.visual(now);
        self.side_data.music = self.island.dock_media_line(now);
        if let crate::island_media::Reading::Active(track) = &self.island.media.reading {
            self.side_data.song.clone_from(&track.title);
            self.side_data.artist.clone_from(&track.artist);
            self.side_data.music_status = track.status.into();
            self.side_data.media_available = track.controls.map(|control| control.is_some());
        } else {
            self.side_data.music_status.clear();
            self.side_data.media_available = [false; 3];
        }
        let stage_bounds = self.tools.stage_bounds();
        if let Some(text) = self.integrations.poll() {
            let _glass = self.dialog_glass();
            let owner = self.screens.first().map_or(self.owner.0, Screen::menu_owner);
            let _ = dock_settings_ui::show_text(owner, "本机 NPU · 识别结果", &text);
        }
        if !self.side_data.sample && self.screens
            .iter()
            .any(|screen| screen.rails[1].selected() == Some((true, 0)))
        {
            self.integrations.refresh_open_quota(&self.data_root, now);
        }
        self.side_data.quota.clone_from(&self.integrations.quota);
        self.side_data
            .quota_info
            .clone_from(&self.integrations.quota_info);
        if visual.notice != self.last_notice {
            self.rim_started = (visual.notice.is_some() && !self.reduced).then_some(now);
            self.last_notice = visual.notice;
        }
        let pulse = self.rim_started.map_or(0, |started| {
            let elapsed = now.saturating_duration_since(started).as_secs_f32();
            ((1. - elapsed / 0.22).clamp(0., 1.) * 8.).round() as u8
        });
        let mut cursor = POINT::default();
        unsafe {
            let _ = GetCursorPos(&mut cursor);
        }
        if let Some((_, point)) = self.fixture_cursor.filter(|(received, _)| {
            now.saturating_duration_since(*received) < Duration::from_millis(80)
        }) {
            cursor = point;
        }
        self.tick_grip(cursor)?;
        if self.verification == Verification::None
            && unsafe { GetAsyncKeyState(i32::from(VK_LBUTTON.0)) } >= 0
        {
            let releases: Vec<_> = self
                .screens
                .iter()
                .flat_map(|screen| {
                    [
                        screen.panel_press.as_ref().map(|_| screen.top_bar.window.0),
                        screen.press.map(|_| screen.dock.window.0),
                    ]
                    .into_iter()
                    .flatten()
                })
                .collect();
            for hwnd in releases {
                self.input(Event::Release(hwnd, cursor))?;
            }
        }
        let foreground = unsafe { GetForegroundWindow() };
        if self.signaled && !self.side_data.sample && self.verification == Verification::None {
            self.refresh_dock_apps(now, foreground)?;
        }
        let front = foreground_coverage(foreground);
        let live_glass = self.appearance.live
            && self.signaled
            && self.display_awake
            && !self.reduced
            && !self.fixture_wallpaper
            && self.verification == Verification::None;
        let areas: Vec<_> = self
            .screens
            .iter()
            .map(|screen| screen.display.bounds)
            .collect();
        let captured = self.live_backdrop.poll(
            &self.graphics,
            live_glass,
            foreground,
            &areas,
            self.internal_only,
            now,
        );
        for (screen, (dynamic, app)) in self.screens.iter_mut().zip(captured) {
            screen.set_glass_live(dynamic, app);
        }
        let cursor_screen = (self.verification == Verification::None && !self.reduced)
            .then(|| {
                self.screens.iter().position(|screen| {
                    screen.cover.is_none()
                        && to_rect(screen.display.bounds).contains(cursor.x.into(), cursor.y.into())
                })
            })
            .flatten();
        for index in 0..self.screens.len() {
            let screen = &mut self.screens[index];
            if screen.next_frame.is_some_and(|deadline| deadline > now) {
                continue;
            }
            let starting = screen.cover.is_some();
            let period = if starting {
                STARTUP_PERIOD
            } else {
                screen.display.frame_period
            };
            let side_states = self.appearance.sides(&screen.display.id);
            if self.display_awake && !self.fixture_wallpaper && screen.display.fixture_dpi.is_none() {
                if self.verification == Verification::None {
                    screen.request_wallpaper(&self.graphics, now, self.internal_only, self.appearance.live && !self.reduced, false);
                }
                if !starting || screen.wallpaper_pending.is_some() {
                    screen.refresh_wallpaper(&self.graphics, now);
                }
            }
            let mut animation = if starting {
                screen.advance(
                    &self.graphics,
                    &self.backdrop,
                    self.theme,
                    &self.time,
                    &visual,
                    self.instance,
                    self.events,
                    side_states,
                    &self.side_data,
                )?
            } else {
                screen.lyric_active = self.island.lyric_settings.enabled && lyric_playing;
                screen.dock_lyric_hover(cursor, now, lyric_playing);
                screen.view.clock.clone_from(&self.time);
                let mut moving = screen.update_panel(&self.island, cursor, now, self.reduced)?;
                moving |= screen.hover(
                    &self.graphics,
                    self.theme,
                    self.reduced,
                    cursor,
                    front,
                    &visual,
                    pulse,
                )?;
                moving |=
                    screen.top_bar_visible && screen.panel.mode != PanelMode::Bar && pulse > 0;
                moving
                    | screen.side_frame(
                        &self.graphics,
                        self.theme,
                        side_states,
                        front,
                        cursor,
                        stage_bounds,
                        &self.side_data,
                        self.reduced,
                        now,
                    )?
            };
            if self.screens[index].take_calendar_fallback() {
                self.show_calendar_card()?;
            }
            if let Some(mut transition) = self.screens[index].dock_transition.take() {
                match transition.advance(now) {
                    Ok(true) => {
                        self.screens[index].dock_transition = Some(transition);
                        animation = true;
                    }
                    Ok(false) => {
                        if let Err(error) = transition.finish() {
                            eprintln!("Dock restore · {error}");
                        }
                    }
                    Err(error) => {
                        eprintln!("Dock window transition · {error}");
                        if let Err(error) = transition.finish() {
                            eprintln!("Dock restore · {error}");
                        }
                    }
                }
            }
            animation |= self.refresh_dock_media(index, now)?;
            if self.verification == Verification::None {
                self.refresh_preview(index, cursor, now)?;
            }
            self.refresh_tip(index)?;
            if cursor_screen == Some(index) {
                let dpi_scale = self.screens[index].dpi as f32 / 96.;
                let tint = if self.theme == Theme::Sky {
                    [105, 184, 231]
                } else {
                    [177, 153, 255]
                };
                animation |= self.tools.update_cursor(
                    self.appearance.cursor,
                    sidebars::trail_color(&self.appearance.data,tint),
                    Some(cursor),
                    dpi_scale,
                )?;
            }
            let screen = &mut self.screens[index];
            screen.next_frame = Some(next_deadline(screen.next_frame, now, period));
            screen.animation_active = animation;
        }
        self.sync_explorer(now);
        if self.verification == Verification::None && cursor_screen.is_none() {
            self.tools.pause_cursor();
        }
        if !self.signaled
            && !self.screens.is_empty()
            && self.screens.iter().all(|screen| screen.cover.is_none())
        {
            if self.verification != Verification::None {
                println!(
                    "All native surfaces interactive · {:.0} ms from host entry",
                    self.started.elapsed().as_secs_f64() * 1000.
                );
            }
            prismglass_launch::signal_ready("prismglass-desktop");
            self.signaled = true;
            if self.verification == Verification::None {
                self.island.media.start(now);
                let message = unsafe { RegisterWindowMessageW(w!("SHELLHOOK")) };
                if message != 0 && unsafe { RegisterShellHookWindow(self.owner.0) }.as_bool() {
                    SHELL_NOTICE.store(message, Ordering::Relaxed);
                    self.shell_registered = true;
                }
            }
        }
        if self.verifying > 0 {
            self.verify()?;
        }
        if self.calculator_focus.as_ref().is_some_and(|focus| {
            !self.screens.iter().any(|screen| {
                let rail = &screen.rails[1];
                rail.layer.window.0 == focus.window && rail.calculator_selected()
            })
        }) {
            self.blur_calculator(true)?;
        }
        self.refresh_settings_glass(now)?;
        let frame_next = self.refresh_tool_glass(now);
        self.pump_workspace(now);
        let idle = if live_glass || self.screens.iter().any(|s| s.wallpaper_pending.is_some()) {
            CAPTURE_INTERVAL_MS
        } else {
            IDLE_INTERVAL_MS
        };
        let next = self
            .screens
            .iter()
            .filter(|screen| screen.animation_active)
            .filter_map(|screen| screen.next_frame)
            .fold(now + Duration::from_millis(u64::from(idle)), std::cmp::min);
        let stage_next = stage_bounds.and_then(|bounds| {
            let (x, y) = (
                (bounds.left + bounds.right) * 0.5,
                (bounds.top + bounds.bottom) * 0.5,
            );
            let period = self
                .screens
                .iter()
                .find(|screen| to_rect(screen.display.bounds).contains(x, y))
                .map_or(STARTUP_PERIOD, |screen| screen.display.frame_period);
            self.tools.stage_frame(now, period)
        });
        let next = stage_next.map_or(next, |due| next.min(due));
        let next = frame_next.map_or(next, |due| next.min(due));
        self.timer.schedule_at(self.owner.0, next)
    }

    fn verify(&mut self) -> Result<()> {
        if Instant::now() >= self.verification_deadline {
            return Err("Isolated desktop handoff or input timed out".into());
        }
        if !self.signaled || self.screens.iter().any(|screen| screen.cover.is_some()) {
            return Ok(());
        }
        let app_review = (self.verification == Verification::Isolated)
            .then(|| std::env::var_os("PRISMGLASS_APP_CENTER_CAPTURE_DIR"))
            .flatten()
            .map(PathBuf::from);
        match self.verifying {
            1 => {
                for baseline in &self.baseline {
                    baseline.restored();
                }
                if self.verification == Verification::Isolated || self.fixture_wallpaper {
                    self.verify_default_dock()?;
                }
                if let Some(shortcut) = self.shortcut_probe.take().filter(|_| app_review.is_none())
                {
                    let mut settings = self.screens[0].settings.clone();
                    let slot = settings.shortcuts.len();
                    settings.pin(shortcut)?;
                    self.update_dock(0, settings)?;
                    self.action(0, Action::Shortcut(slot))?;
                    println!("Isolated desktop · input path launched a pinned Windows shortcut");
                    self.verify_running_dock()?;
                }
                self.click_checks = self.screens.len();
                self.verifying = 2;
                for active in 0..self.screens.len() {
                    self.verify_dock(active)?;
                }
                println!(
                    "Desktop host · all placements persisted on each display · native Dock clicks dispatched"
                );
            }
            3 => {
                if let Some(review) = app_review {
                    self.app_center(0)?;
                    let shortcut = self
                        .app_center_probe
                        .clone()
                        .ok_or("App Center review requires the controlled .lnk fixture")?;
                    if std::env::var_os("PRISMGLASS_APP_CENTER_VERIFY_RESTART").is_some() {
                        self.tools.verify_app_center_restart(&shortcut)?;
                        self.verify_app_dock_restart(&shortcut)?;
                    } else {
                        self.tools
                            .verify_app_center_reviews(Some(&review), Some(&shortcut))?;
                        self.verify_app_dock_drag(&shortcut)?;
                    }
                    self.finish_verification();
                    return Ok(());
                }
                for screen in &mut self.screens {
                    screen.verify_sidebars(
                        &self.graphics,
                        self.theme,
                        &self.side_data,
                        matches!(self.verification, Verification::Physical(_)),
                        (self.fixture_wallpaper
                            && matches!(self.verification, Verification::Physical(_)))
                        .then_some(self.data_root.as_path()),
                    )?;
                }
                if self.verification == Verification::Isolated {
                    self.verify_surface_grips()?;
                    let work = self.screens[0].display.work;
                    let second = self.screens.get(1).map(|screen| screen.display.work);
                    crate::stage::verify_fixture(work, second, self.owner.0, self.graphics.clone())?;
                    self.verify_topology()?;
                    self.verify_island()?;
                    self.verify_calculator()?;
                    self.action(0, Action::Settings)?;
                    self.tools.verify_preferences()?;
                    self.verifying = 4;
                    return Ok(());
                }
                self.finish_verification();
            }
            4 => {
                if self
                    .screens
                    .first()
                    .is_some_and(|screen| screen.settings.edge == Edge::Left)
                {
                    println!(
                        "Native settings · Dock entry opened the welcome window · search changed the selected display's Dock edge"
                    );
                    self.finish_verification();
                }
            }
            _ => {}
        }
        Ok(())
    }

    fn verify_calculator(&mut self) -> Result<()> {
        self.command(0, calculator::OPEN)?;
        let screen = &mut self.screens[0];
        screen.side_frame(
            &self.graphics,
            self.theme,
            [true; 4],
            None,
            POINT::default(),
            None,
            &self.side_data,
            true,
            Instant::now(),
        )?;
        let window = self.screens[0].rails[1].layer.window.0;
        if unsafe { GetFocus() } != window || !self.side_data.calculator.editing {
            return Err(
                "The isolated right calculator did not receive explicit input focus".into(),
            );
        }
        let post = |host: &mut Self, message, value| -> Result<()> {
            let mut read = MSG::default();
            unsafe {
                PostMessageW(Some(window), message, WPARAM(value), LPARAM(0))?;
                if !PeekMessageW(&mut read, Some(window), message, message, PM_REMOVE).as_bool() {
                    return Err(
                        "The isolated calculator did not receive its posted HWND message".into(),
                    );
                }
            }
            if !host.calculator_message(&read)? {
                return Err(
                    "The isolated calculator keyboard route did not handle its focused key".into(),
                );
            }
            Ok(())
        };
        let click = |host: &mut Self, command| -> Result<()> {
            let rail = &host.screens[0].rails[1];
            let center = rail
                .calculator_key_at(command)
                .ok_or("The calculator didn't expose a visible key hit region")?;
            let x = center.x - rail.layer.bounds.left;
            let y = center.y - rail.layer.bounds.top;
            let packed = LPARAM((x as u16 as usize | ((y as u16 as usize) << 16)) as isize);
            for message in [WM_LBUTTONDOWN, WM_LBUTTONUP] {
                unsafe {
                    SendMessageW(window, message, None, Some(packed));
                }
                let pending = {
                    let mut events = host.events.borrow_mut();
                    let index = events
                        .iter()
                        .position(|event| match event {
                            Event::Press(source, _) => {
                                message == WM_LBUTTONDOWN && *source == window
                            }
                            Event::Release(source, _) => {
                                message == WM_LBUTTONUP && *source == window
                            }
                            _ => false,
                        })
                        .ok_or("The calculator's mouse event missed its HWND input queue")?;
                    events.remove(index)
                };
                host.input(pending)?;
            }
            Ok(())
        };
        click(self, calculator::KEYS[0][0].1)?;
        let outside = MSG {
            hwnd: self.screens[0].dock.window.0,
            message: WM_CHAR,
            wParam: WPARAM('9' as usize),
            ..Default::default()
        };
        if self.calculator_message(&outside)? || !self.side_data.calculator.expression.is_empty() {
            return Err("The calculator accepted a key addressed to a different HWND".into());
        }
        for character in "(8+3)".chars() {
            post(self, WM_CHAR, character as usize)?;
        }
        click(self, calculator::KEYS[2][3].1)?;
        post(self, WM_CHAR, '2' as usize)?;
        post(self, WM_KEYDOWN, usize::from(VK_BACK.0))?;
        post(self, WM_CHAR, '9' as usize)?;
        post(self, WM_KEYDOWN, usize::from(VK_LEFT.0))?;
        post(self, WM_KEYDOWN, usize::from(VK_DELETE.0))?;
        post(self, WM_CHAR, '4' as usize)?;
        post(self, WM_KEYDOWN, usize::from(VK_RETURN.0))?;
        if self.side_data.calculator.expression != "(8+3)×4"
            || self.side_data.calculator.result != "44"
        {
            return Err("The isolated calculator GUI lost a keypad or keyboard edit".into());
        }
        self.flush_calculator();
        let loaded = Calculator::load(&self.data_root).view(false);
        if loaded.expression != "(8+3)×4" || loaded.result != "44" {
            return Err(
                "The isolated calculator could not reload its actual last expression and answer"
                    .into(),
            );
        }
        post(self, WM_KEYDOWN, usize::from(VK_ESCAPE.0))?;
        if self.calculator_focus.is_some()
            || self.screens[0].rails[1].calculator_selected()
            || unsafe { GetFocus() } == window
        {
            return Err("Escape left the isolated calculator or its input focus open".into());
        }
        println!(
            "Native right rail calculator · focused HWND keyboard/editing and keypad commands evaluated (8+3)×4 = 44 · reopened state matched · Escape returned focus"
        );
        Ok(())
    }

    fn verify_island(&mut self) -> Result<()> {
        Island::verify_panel()?;
        if self.verification == Verification::Isolated {
            let screen = self
                .screens
                .first()
                .ok_or("No isolated screen for Dock preview")?;
            let layout = screen
                .view
                .layout
                .as_ref()
                .ok_or("No isolated Dock layout")?;
            dock_preview::verify_fixture(
                self.owner.0,
                layout,
                screen.view.slots[0].icon,
                self.theme,
            )?;
        }
        for index in 0..self.screens.len() {
            let before = self.screens[index].settings.top_bar;
            if before {
                self.verify_workbench(index)?;
            }
            let other_displays: Vec<_> = self
                .screens
                .iter()
                .map(|screen| screen.settings.top_bar)
                .collect();
            self.command(index, island::TOGGLE)?;
            let screen = &self.screens[index];
            if screen.settings.top_bar == before
                || DockSettings::load(&self.data_root, &screen.display.id)?.top_bar == before
                || !screen.settings.top_bar
                    && unsafe { IsWindowVisible(screen.top_bar.window.0) }.as_bool()
                || self.screens.iter().enumerate().any(|(n, candidate)| {
                    n != index && candidate.settings.top_bar != other_displays[n]
                })
            {
                return Err(
                    "Native top bar visibility did not persist on the selected display".into(),
                );
            }
            self.command(index, island::TOGGLE)?;
        }
        println!(
            "Native top bar · per-display settings and native media/reminder dropdown verified"
        );
        Ok(())
    }

    fn verify_workbench(&mut self, index: usize) -> Result<()> {
        let screen = &self.screens[index];
        let scale = island::panel_scale(screen.dpi);
        let work = to_rect(screen.display.work);
        let width = screen.panel.region.width();
        let layout = status_bar::Layout::for_panel(&screen.panel, scale);
        if !unsafe { IsWindowVisible(screen.top_bar.window.0) }.as_bool()
            || screen.panel.mode != PanelMode::Bar
            || (work.width() - width - 56.).abs() > 1.1
            || !layout
                .buttons
                .iter()
                .any(|button| button.action == BarAction::Workbench)
            || !layout
                .buttons
                .iter()
                .any(|button| button.action == BarAction::Calendar)
        {
            return Err("Workbench did not use the selected display's full work area".into());
        }
        let hwnd = screen.top_bar.window.0;
        if unsafe { GetPropW(hwnd, TOP_SURFACE) }.is_invalid() {
            return Err("Visible workbench is not marked for screenshot shelf avoidance".into());
        }
        let point = |action| -> Result<POINT> {
            let rect = layout
                .buttons
                .iter()
                .find(|button| button.action == action)
                .ok_or("Workbench action has no native hit region")?
                .bounds;
            Ok(POINT {
                x: ((rect.left + rect.right) * 0.5).round() as i32,
                y: ((rect.top + rect.bottom) * 0.5).round() as i32,
            })
        };
        let collapse = point(BarAction::Collapse)?;
        self.verify_bar_gesture(hwnd, collapse, collapse)?;
        let now = Instant::now();
        self.screens[index].update_panel(&self.island, POINT::default(), now, true)?;
        let screen = &self.screens[index];
        let compact_width = if self.island.is_transient(now) { 316. } else { 272. };
        if screen.panel.mode != PanelMode::Pill
            || (screen.panel.region.width() - (compact_width * scale).min(width)).abs() > 0.1
            || (screen.panel.region.height() - 48. * scale).abs() > 0.1
            || (screen.panel.region.left + screen.panel.region.right - width).abs() > 1.
        {
            return Err(
                "Clicking the native bar handle did not fold it into the centered island".into(),
            );
        }
        self.command(index, BarAction::Collapse as usize)?;
        self.screens[index].update_panel(&self.island, POINT::default(), now, true)?;
        if (self.screens[index].panel.region.width() - width).abs() > 0.1 {
            return Err(
                "The native keyboard menu command did not restore the full-width workbench".into(),
            );
        }
        self.verify_bar_gesture(hwnd, collapse, collapse)?;
        self.screens[index].update_panel(&self.island, POINT::default(), now, true)?;
        let down = POINT { x: collapse.x, y: collapse.y + (126. * scale).round() as i32 };
        self.verify_bar_gesture(hwnd, collapse, down)?;
        self.screens[index].update_panel(&self.island, POINT::default(), now, true)?;
        let screen = &mut self.screens[index];
        if screen.panel.mode != PanelMode::Expanded
            || (screen.panel.region.width() - (island::PANEL_WIDTH * scale).min(width)).abs() > 0.1
            || screen.panel.rows.is_empty()
        {
            return Err("Dragging the native island did not open its media and reminder rows".into());
        }
        screen.panel_motion.set(PanelMode::Bar);
        screen.panel_forced = false;
        screen.update_panel(&self.island, POINT::default(), now, true)?;
        println!(
            "Workbench top bar · {} · {} DPI · {width:.0} / {:.0} px · native hit fold and expand · menu command restores",
            screen.display.id,
            screen.dpi,
            work.width()
        );
        Ok(())
    }

    fn verify_bar_gesture(&mut self, hwnd: HWND, from: POINT, to: POINT) -> Result<()> {
        let offset = self.events.borrow().len();
        let position = |point: POINT| LPARAM(point.x as isize | ((point.y as isize) << 16));
        unsafe {
            SendMessageW(hwnd, WM_LBUTTONDOWN, None, Some(position(from)));
            SendMessageW(hwnd, WM_LBUTTONUP, None, Some(position(to)));
        }
        let events = self.events.borrow_mut().split_off(offset);
        if !matches!(events.as_slice(), [Event::Press(pressed, _), Event::Release(released, _)]
            if *pressed == hwnd && *released == hwnd)
        {
            return Err("The workbench HWND did not dispatch native mouse messages".into());
        }
        if let Some(index) = self.index(hwnd)
            && let Event::Press(_, cursor) = events[0]
            && self.screens[index].panel_point(cursor) != (f64::from(from.x), f64::from(from.y))
        {
            return Err("Moving the native bar changed the pointer's physical pixel coordinates".into());
        }
        for event in events {
            self.input(event)?;
        }
        Ok(())
    }

    fn finish_verification(&self) {
        println!(
            "Verified desktop · Dock click replayed the normal display handoff on {} display(s)",
            self.screens.len()
        );
        unsafe {
            PostQuitMessage(0);
        }
    }

    fn verify_topology(&mut self) -> Result<()> {
        let mut original: Vec<_> = self
            .screens
            .iter()
            .map(|screen| screen.display.clone())
            .collect();
        let old_windows: Vec<_> = self
            .screens
            .iter()
            .map(|screen| screen.dock.window.0)
            .collect();
        let left = original
            .iter()
            .map(|display| display.bounds.left)
            .min()
            .ok_or("No initial displays")?
            - 1280;
        let fake = RECT {
            left,
            top: -160,
            right: left + 1200,
            bottom: 740,
        };
        let mut connected = original.clone();
        connected.push(Display {
            id: "temporary-144-dpi-monitor".into(),
            bounds: fake,
            work: fake,
            virtual_bounds: fake,
            primary: false,
            fixture_dpi: Some(144),
            frame_period: STARTUP_PERIOD,
        });
        self.apply_displays(connected)?;
        let screen = self
            .screens
            .last()
            .ok_or("Attached display surface missing")?;
        let cover = screen
            .cover
            .as_ref()
            .ok_or("Attached display revealed before starting")?;
        let added = cover.hwnd();
        let mut bounds = RECT::default();
        unsafe {
            GetWindowRect(added, &mut bounds)?;
        }
        if bounds != fake || screen.dpi != 144 || !unsafe { IsWindowVisible(added).as_bool() } {
            return Err("Attached fixture did not receive an opaque full-screen cover".into());
        }
        if original.len() > 1 {
            let last = original.len() - 1;
            for (i, display) in original.iter_mut().enumerate() {
                display.primary = i == last;
            }
        }
        self.apply_displays(original)?;
        if unsafe { IsWindow(Some(added)).as_bool() }
            || self
                .screens
                .iter()
                .map(|screen| screen.dock.window.0)
                .ne(old_windows)
        {
            return Err("Detaching a fixture affected unaffected surfaces".into());
        }
        println!(
            "Topology fixture · new 144 DPI display covered · detached mask released · existing Dock windows preserved"
        );
        Ok(())
    }

    fn verify_dock(&mut self, active: usize) -> Result<()> {
        if self.verification == Verification::Isolated {
            self.command(active, dock_settings_ui::TOGGLE)?;
            let screen = &self.screens[active];
            if unsafe { IsWindowVisible(screen.dock.window.0).as_bool() }
                || DockSettings::load(&self.data_root, &screen.display.id)?.enabled
            {
                return Err("Disabled display Dock was visible or its setting was lost".into());
            }
            self.command(active, dock_settings_ui::TOGGLE)?;
            println!("Display · re-enabled Dock through the per-display settings command");
        }
        for edge in [Edge::Left, Edge::Right, Edge::Bottom] {
            let mut settings = self.screens[active].settings.clone();
            settings.edge = edge;
            if self.verification == Verification::Isolated {
                settings.edge_offset = 62;
            }
            self.update_dock(active, settings)?;
            let screen = &self.screens[active];
            let saved = DockSettings::load(&self.data_root, &screen.display.id)?;
            if saved != screen.settings {
                return Err("Did not persist per-display Dock settings".into());
            }
            let bounds = screen.dock.bounds;
            let work = screen.display.work;
            let margin = match edge {
                Edge::Left => bounds.left - work.left,
                Edge::Right => work.right - bounds.right,
                Edge::Bottom => work.bottom - bounds.bottom,
            };
            if margin != saved.edge_offset as i32 {
                return Err("Dock margin did not use the selected work area edge".into());
            }
            let slot = screen
                .view
                .order
                .iter()
                .position(|action| *action == Action::AppCenter)
                .unwrap();
            let icon = screen.view.slots[slot].icon;
            let center = POINT {
                x: ((icon.left + icon.right) * 0.5).round() as i32,
                y: ((icon.top + icon.bottom) * 0.5).round() as i32,
            };
            if screen.view.hit(center.x.into(), center.y.into()) != Some(slot) {
                return Err("Dock layout and callback disagree on App Center hit region".into());
            }
            let hwnd = screen.dock.window.0;
            if !unsafe { IsWindowVisible(hwnd).as_bool() } {
                return Err("Native Dock window did not open at the selected edge".into());
            }
            if matches!(self.verification, Verification::Physical(_))
                && unsafe { WindowFromPoint(center) } != hwnd
            {
                return Err(format!(
                    "Dock {edge:?} physical hit test did not reach the owned surface"
                )
                .into());
            }
            println!(
                "Display {:016x} · {edge:?} · native icon center ({}, {}) passed hit test",
                stable_key(&screen.display.id),
                center.x,
                center.y
            );
            if edge == Edge::Bottom {
                let x = (center.x - screen.dock.bounds.left) as isize;
                let y = (center.y - screen.dock.bounds.top) as isize;
                let point = LPARAM(x | (y << 16));
                unsafe {
                    PostMessageW(Some(hwnd), WM_LBUTTONDOWN, WPARAM(0), point)?;
                    PostMessageW(Some(hwnd), WM_LBUTTONUP, WPARAM(0), point)?;
                }
            }
        }
        if matches!(self.verification, Verification::Physical(_)) {
            display_settings::verify_menu(self.screens[active].dock.window.0)?;
        }
        Ok(())
    }

    fn verify_default_dock(&self) -> Result<()> {
        let screen = &self.screens[0];
        let area = to_rect(screen.display.work);
        let default = DockSettings::default();
        let view = DesktopFrame::with_apps(
            area,
            screen.dpi,
            &default,
            self.time.clone(),
            Rc::default(),
            HWND::default(),
            false,
        );
        let expected = [
            Action::AppCenter,
            Action::Explorer,
            Action::Notepad,
            Action::Recycle,
        ];
        let source_scale = ((area.height() - 240.) / 680.).min((area.width() - 48.) / 852.).clamp(0.5, 1.25);
        let dpi = f64::from(screen.dpi) / 96.;
        let source_span = area.width() / dpi - 2. * ((16. + 92. * source_scale) / dpi).ceil();
        if view.order != expected
            || view.layout.as_ref().is_none_or(|layout| {
                (layout.span - source_span).abs() > 1. || layout.dividers(&view.slots).count() != 1
            })
        {
            return Err("The factory Dock's real items or its original work-area insets changed".into());
        }
        let mut populated = default;
        for link in crate::app_center::fixture_shortcuts(24) {
            populated.pin(link)?;
        }
        let dense = DesktopFrame::with_apps(
            area,
            screen.dpi,
            &populated,
            self.time.clone(),
            Rc::default(),
            HWND::default(),
            true,
        );
        let layout = dense
            .layout
            .as_ref()
            .ok_or("The dense Dock verification did not fit")?;
        if (layout.span - source_span).abs() > 1. {
            return Err("Adding real shortcuts changed the original bottom Dock span".into());
        }
        for (index, slot) in dense.slots.iter().enumerate() {
            if dense.hit(
                (slot.icon.left + slot.icon.right) * 0.5,
                (slot.icon.top + slot.icon.bottom) * 0.5,
            ) != Some(index)
            {
                return Err(
                    "Dense Dock native icon geometry did not agree with its hit map".into(),
                );
            }
        }
        let bounds = pixels(layout.window);
        let target = self.graphics.target(
            (bounds.right - bounds.left) as u32,
            (bounds.bottom - bounds.top) as u32,
        )?;
        let glass = screen.window_glass(bounds, self.theme);
        self.graphics.draw_dock_layer(&target, &glass, &dense)?;
        if self.fixture_wallpaper {
            let sparse_target = self.graphics.target(target.width, target.height)?;
            self.graphics.draw_dock_layer(&sparse_target, &glass, &view)?;
            screen.export_dock_proof(&self.graphics, &sparse_target, &self.data_root.join("dock-factory.png"))?;
            screen.export_dock_proof(&self.graphics, &target, &self.data_root.join("dock-installed-shortcuts.png"))?;
        }
        let mean = (layout.span - 52.) * layout.scale / dense.order.len() as f64;
        println!(
            "Dock layout · 4 factory items · {} dense items using installed shortcuts · {:.1} px mean slot interval · renderer and hit map passed",
            dense.order.len(),
            mean
        );
        Ok(())
    }

    fn verify_running_dock(&self) -> Result<()> {
        let deadline = Instant::now() + Duration::from_secs(2);
        let (found, snapshot) = loop {
            let all = apps::running();
            if let Some(index) = all.iter().position(|app| {
                app.windows.len() == 2
                    && app
                        .windows
                        .iter()
                        .all(|window| window.title.starts_with("PrismGlass running fixture "))
            }) {
                break (index, Rc::new(all));
            }
            if Instant::now() >= deadline {
                return Err(
                    "Dock did not group the real two native windows of the shortcut fixture".into(),
                );
            }
            thread::sleep(Duration::from_millis(20));
        };
        let fixture = Action::Running(found);
        let display = &self.screens[0];
        let view = DesktopFrame::with_apps(
            to_rect(display.display.work),
            display.dpi,
            &display.settings,
            self.time.clone(),
            snapshot,
            HWND::default(),
            false,
        );
        if view.order.last() != Some(&Action::Recycle)
            || view.running_windows(fixture).len() != 2
            || view
                .layout
                .as_ref()
                .is_none_or(|layout| layout.dividers(&view.slots).count() != 2)
        {
            return Err(
                "The running entry did not preserve its separate Dock section and real targets"
                    .into(),
            );
        }
        println!(
            "Native Dock · two real HWNDs from one unpinned executable formed one running entry between separate dividers"
        );
        Ok(())
    }

    fn refresh_tip(&mut self, index: usize) -> Result<()> {
        let screen = &self.screens[index];
        let selected = screen.view.selection.filter(|_| {
            !screen.media_in_dock()
                && screen.cover.is_none()
                && screen.dock_visible
                && screen.press.is_none()
                && screen.preview.is_none()
        });
        let Some(selected) = selected else {
            self.screens[index].tip.take();
            return Ok(());
        };
        let layout = screen
            .view
            .layout
            .as_ref()
            .expect("selected Dock item needs layout");
        let action = screen.view.order[selected];
        if screen.glass_dock_dirty {
            if screen
                .tip
                .as_ref()
                .is_some_and(|(shown, _)| *shown != action)
            {
                self.screens[index].tip.take();
            }
            return Ok(());
        }
        let label = screen.view.label(action).to_owned();
        let bounds = pixels(layout.popup(
            screen.view.slots[selected].icon,
            122. * layout.scale,
            32. * layout.scale,
        ));
        if let Some((shown, mut tip)) = self.screens[index].tip.take() {
            let moved = tip.bounds != bounds;
            if moved {
                unsafe {
                    SetWindowPos(
                        tip.window.0,
                        None,
                        bounds.left,
                        bounds.top,
                        0,
                        0,
                        SWP_NOACTIVATE | SWP_NOSIZE | SWP_NOZORDER,
                    )?;
                }
                tip.bounds = bounds;
            }
            if moved || shown != action || self.screens[index].glass_tip_dirty {
                let glass = self.screens[index].window_glass(bounds, self.theme);
                self.graphics
                    .draw_optical_pill(&tip.frame, &glass, &label)?;
                self.screens[index].glass_tip_dirty =
                    !self.graphics.try_flip(&tip.surface, &tip.frame)?;
            }
            self.screens[index].tip = Some((action, tip));
            return Ok(());
        }
        let tip = Layer::new(self, w!("PrismGlass Dock 名称"), bounds, false)?;
        let glass = self.screens[index].window_glass(bounds, self.theme);
        self.graphics
            .draw_optical_pill(&tip.frame, &glass, &label)?;
        self.graphics.flip(&tip.surface, &tip.frame, 0)?;
        self.screens[index].glass_tip_dirty = false;
        tip.show()?;
        self.screens[index].tip = Some((action, tip));
        Ok(())
    }

    fn dock_targets(&self, index: usize, action: Action) -> Vec<apps::Target> {
        let live = self.screens[index].view.running_windows(action);
        if !live.is_empty() || matches!(action, Action::Running(_) | Action::More) {
            return live;
        }
        match action {
            Action::Shortcut(link) => self.screens[index]
                .settings
                .shortcuts
                .get(link)
                .map_or_else(Vec::new, |path| apps::shortcut_windows(path)),
            Action::Explorer | Action::Notepad | Action::Calculator => apps::windows(action),
            _ => Vec::new(),
        }
    }

    fn show_dock_preview(
        &mut self,
        index: usize,
        action: Action,
        targets: Vec<apps::Target>,
    ) -> Result<()> {
        let screen = &mut self.screens[index];
        let Some(position) = screen.view.order.iter().position(|item| *item == action) else {
            return Ok(());
        };
        let Some(layout) = screen.view.layout.as_ref() else {
            return Ok(());
        };
        screen.tip.take();
        let view = DockPreview::show(
            self.owner.0,
            layout,
            screen.view.slots[position].icon,
            targets,
            self.theme,
            !matches!(action, Action::Running(_) | Action::More),
        )?;
        if let Some(glass) = screen.panel_backdrop(&self.graphics, pixels(view.bounds()), self.theme, 16.) {
            view.set_backdrop(glass);
        }
        screen.preview = Some((action, view));
        screen.preview_linger = Some(Instant::now() + Duration::from_millis(360));
        Ok(())
    }

    fn refresh_preview(&mut self, index: usize, cursor: POINT, now: Instant) -> Result<()> {
        let screen = &mut self.screens[index];
        let hovering = screen
            .view
            .selection
            .filter(|_| {
                !screen.media_in_dock()
                    && screen.cover.is_none()
                    && screen.dock_visible
                    && screen.press.is_none()
            })
            .and_then(|selected| screen.view.order.get(selected).copied());
        if let Some((action, preview)) = &screen.preview {
            if preview.contains(cursor) || Some(*action) == hovering {
                screen.preview_linger = Some(now + Duration::from_millis(300));
                return Ok(());
            }
            if hovering.is_none() && screen.preview_linger.is_some_and(|until| now < until) {
                return Ok(());
            }
            screen.preview.take();
        }
        let Some(action) = hovering else {
            screen.preview_hover = None;
            return Ok(());
        };
        if screen
            .preview_hover
            .is_none_or(|(prior, _, _)| prior != action)
        {
            screen.preview_hover = Some((action, now, false));
            return Ok(());
        }
        let Some((_, since, ready)) = screen.preview_hover.as_mut() else {
            return Ok(());
        };
        if *ready || now.saturating_duration_since(*since) < Duration::from_millis(420) {
            return Ok(());
        }
        *ready = true;
        let targets = self.dock_targets(index, action);
        if !targets.is_empty() {
            self.show_dock_preview(index, action, targets)?;
        }
        Ok(())
    }

    fn refresh_dock_media(&mut self, index: usize, now: Instant) -> Result<bool> {
        if let Some(animating)=self.lyric_overlay(index,now){return Ok(animating)}
        let screen = &mut self.screens[index];
        if !screen.media_in_dock() || !screen.dock_visible || screen.cover.is_some() {
            if screen.dock_media_layer.take().is_some()
                && screen.dock_visible
                && screen.cover.is_none()
            {
                screen.dock.show()?;
            }
            return Ok(false);
        }
        let label = if let Some(line) = self.island.current_lyric(now) {
            let index = self.island.lyric_settings.preset;
            let duration = lyrics::PRESETS[index].entrance_ms;
            let phase = if self.reduced {
                20
            } else {
                (20 * line.age_ms.min(duration) / duration) as u8
            };
            DockMediaText {
                text: line.text.into(),
                next: line.next.map(|s| s.into_owned()),
                preset: Some(index),
                phase,
            }
        } else {
            DockMediaText {
                text: self.island.dock_media_line(now),
                next: None,
                preset: None,
                phase: 20,
            }
        };
        let animating = label.phase < 20;
        if let Some((layer, theme, shown)) = &screen.dock_media_layer {
            if *theme == self.theme && *shown == label {
                return Ok(animating);
            }
            let glass = screen.window_glass(layer.bounds, self.theme);
            label.draw(&self.graphics, layer, &glass)?;
            if let Some((_, theme, shown)) = &mut screen.dock_media_layer {
                *theme = self.theme;
                *shown = label;
            }
            return Ok(animating);
        }
        let layout = screen.view.layout.as_ref().ok_or("Dock 位置未就绪")?;
        let width = (356. * layout.scale).min(layout.work.width());
        let height = (58. * layout.scale).min(layout.work.height());
        let (left, top) = match layout.edge {
            Edge::Bottom => (
                (layout.work.left + layout.work.right - width) / 2.,
                layout.window.bottom - height,
            ),
            Edge::Left => (
                layout.window.left,
                (layout.window.top + layout.window.bottom - height) / 2.,
            ),
            Edge::Right => (
                layout.window.right - width,
                (layout.window.top + layout.window.bottom - height) / 2.,
            ),
        };
        let left = left.clamp(layout.work.left, layout.work.right - width);
        let top = top.clamp(layout.work.top, layout.work.bottom - height);
        let bounds = pixels(Rect {
            left,
            top,
            right: left + width,
            bottom: top + height,
        });
        let layer = Layer::new(
            self,
            w!("PrismGlass Dock 媒体 · 点按返回应用图标"),
            bounds,
            false,
        )?;
        let screen = &mut self.screens[index];
        let glass = screen.window_glass(bounds, self.theme);
        label.draw(&self.graphics, &layer, &glass)?;
        layer.show()?;
        screen.dock.hide();
        screen.preview.take();
        screen.tip.take();
        screen.dock_media_layer = Some((layer, self.theme, label));
        Ok(animating)
    }

    fn index(&self, hwnd: HWND) -> Option<usize> {
        self.screens
            .iter()
            .position(|screen| screen.covers_hwnd(hwnd))
    }

    fn at(&self, point: POINT) -> Option<usize> {
        self.screens
            .iter()
            .position(|screen| {
                to_rect(screen.display.bounds).contains(point.x.into(), point.y.into())
            })
            .or_else(|| {
                self.screens
                    .iter()
                    .position(|screen| screen.display.primary)
            })
    }

    fn menu(&mut self, index: usize, point: Option<POINT>) -> Result<()> {
        let screen = &self.screens[index];
        let Some(layout) = &screen.view.layout else {
            return Ok(());
        };
        let bounds = layout.popup(
            screen.view.slots.last().unwrap().icon,
            172. * layout.scale,
            211. * layout.scale,
        );
        let anchor = point.unwrap_or(POINT {
            x: bounds.left.round() as i32,
            y: bounds.top.round() as i32,
        });
        let owner = screen.menu_owner();
        let mut cursor = POINT::default();
        let _ = unsafe { GetCursorPos(&mut cursor) };
        let unpin = screen
            .view
            .hit(cursor.x.into(), cursor.y.into())
            .and_then(|item| match screen.view.order[item] {
                Action::Shortcut(index) => Some(index),
                _ => None,
            });
        let command = unsafe {
            let menu = CreatePopupMenu()?;
            let result = (|| -> Result<usize> {
                AppendMenuW(menu, MF_STRING, preferences::OPEN, w!("设置…"))?;
                AppendMenuW(menu, MF_STRING, 29, w!("重播开场"))?;
                AppendMenuW(menu, MF_STRING, island::OPEN, w!("媒体与提醒…"))?;
                if screen.settings.top_bar {
                    status_bar::append_menu(menu, screen.panel_motion.mode())?;
                }
                let media_label = if self.screens[index].dock_media {
                    w!("返回 Dock 应用图标")
                } else {
                    w!("显示 Dock 媒体与歌词")
                };
                AppendMenuW(menu, MF_STRING, island::DOCK_MEDIA, media_label)?;
                AppendMenuW(
                    menu,
                    MF_STRING,
                    island::DOCK_LRC,
                    w!("为当前曲目导入 LRC 歌词…"),
                )?;
                if self.verification == Verification::None && !self.fixture_wallpaper && !self.internal_only {
                    let label = if self.desktop_icons.temporary_hide() {
                        w!("恢复 Explorer 桌面图标")
                    } else {
                        w!("暂时隐藏 Explorer 桌面图标")
                    };
                    AppendMenuW(menu, MF_STRING, desktop_icons::TOGGLE, label)?;
                }
                let preferences = &self.island.lyric_settings;
                AppendMenuW(
                    menu,
                    MF_STRING
                        | if preferences.online {
                            MF_CHECKED
                        } else {
                            MF_UNCHECKED
                        },
                    lyrics::ONLINE,
                    w!("自动匹配在线歌词"),
                )?;
                let styles = CreatePopupMenu()?;
                let added = (|| -> Result<()> {
                    for (item, preset) in lyrics::PRESETS.iter().enumerate() {
                        let label: Vec<u16> = preset.label.encode_utf16().chain([0]).collect();
                        AppendMenuW(
                            styles,
                            MF_STRING
                                | if item == preferences.preset {
                                    MF_CHECKED
                                } else {
                                    MF_UNCHECKED
                                },
                            lyrics::FIRST_PRESET + item,
                            PCWSTR(label.as_ptr()),
                        )?;
                    }
                    AppendMenuW(menu, MF_POPUP, styles.0 as usize, w!("歌词风格"))?;
                    Ok(())
                })();
                if let Err(error) = added {
                    let _ = DestroyMenu(styles);
                    return Err(error);
                }
                AppendMenuW(menu, MF_SEPARATOR, 0, None)?;
                for (id, edge, label) in [
                    (1, Edge::Bottom, w!("停靠在底部")),
                    (2, Edge::Left, w!("停靠在左侧")),
                    (3, Edge::Right, w!("停靠在右侧")),
                ] {
                    AppendMenuW(
                        menu,
                        MF_STRING
                            | if screen.settings.edge == edge {
                                MF_CHECKED
                            } else {
                                MF_UNCHECKED
                            },
                        id,
                        label,
                    )?;
                }
                dock_settings_ui::append_menu(menu, &screen.settings)?;
                AppendMenuW(
                    menu,
                    MF_STRING
                        | if screen.settings.top_bar {
                            MF_CHECKED
                        } else {
                            MF_UNCHECKED
                        },
                    island::TOGGLE,
                    w!("显示此屏顶栏"),
                )?;
                AppendMenuW(menu, MF_SEPARATOR, 0, None)?;
                AppendMenuW(menu, MF_STRING, 4, w!("截图…"))?;
                AppendMenuW(menu, MF_STRING, 5, w!("截图晾绳"))?;
                AppendMenuW(menu, MF_STRING, 6, w!("天气与城市设置…"))?;
                AppendMenuW(menu, MF_STRING, 7, w!("桌面组件…"))?;
                AppendMenuW(menu, MF_STRING, 8, w!("台前调度…"))?;
                display_settings::append_menu(menu, owner)?;
                AppendMenuW(menu, MF_STRING, backlight::OPEN, w!("物理背光…"))?;
                AppendMenuW(menu, MF_STRING, 12, w!("应用中心…"))?;
                AppendMenuW(menu, MF_STRING, 10, w!("固定快捷方式…"))?;
                if unpin.is_some() {
                    AppendMenuW(menu, MF_STRING, 11, w!("取消固定此快捷方式"))?;
                }
                AppendMenuW(menu, MF_SEPARATOR, 0, None)?;
                updates::append_menu(menu)?;
                AppendMenuW(menu, MF_STRING, 9, w!("退出 PrismGlass"))?;
                let _ = SetForegroundWindow(owner);
                Ok(TrackPopupMenuEx(
                    menu,
                    (TPM_RETURNCMD | TPM_RIGHTBUTTON).0,
                    anchor.x,
                    anchor.y,
                    owner,
                    None,
                )
                .0 as usize)
            })();
            let _ = DestroyMenu(menu);
            result?
        };
        if command == 11 {
            if let Some(index_in_profile) = unpin {
                let mut next = self.screens[index].settings.clone();
                next.unpin(index_in_profile);
                return self.update_dock(index, next);
            }
        }
        self.command(index, command)
    }

    fn command(&mut self, index: usize, command: usize) -> Result<()> {
        let _glass = matches!(command,
            dock_settings_ui::MARGIN | crate::appearance::INTEGRATIONS
            | crate::appearance::MATERIAL..=crate::appearance::SIDES
            | crate::appearance::COLORS | crate::appearance::LIGHT
        ).then(|| self.dialog_glass());
        let owner = self
            .settings_owner
            .unwrap_or_else(|| self.screens[index].menu_owner());
        match command {
            status_bar::FIRST..=BarAction::LAST => {
                if let Some(action) = BarAction::from_command(command) {
                    self.status_action(index, action)?;
                }
            }
            sidebars::FIRST..=sidebars::LAST => self.side_command(index, command)?,
            island::FOCUS_TOGGLE..=island::FOCUS_BREAK => {
                use prismglass_widgets::FocusAction;
                let action = match command {
                    island::FOCUS_TOGGLE => FocusAction::Toggle,
                    island::FOCUS_RESET => FocusAction::Reset,
                    island::FOCUS_AGAIN => FocusAction::Start(25),
                    _ => FocusAction::Start(5),
                };
                self.tools.focus_action(self.owner.0, &self.data_root, action)?;
                self.side_data.personal_changed();
                self.timer.schedule(self.owner.0, 80)?;
            }
            island::FULL_BAR => {
                let screen = &mut self.screens[index];
                screen.panel_motion.set(PanelMode::Bar);
                screen.panel_forced = false;
                self.timer.schedule(self.owner.0, INPUT_WAKE_MS)?;
            }
            island::COMPANION => self.workspace_section(index, "companion")?,
            523 => {
                let items = lyrics::PRESETS
                    .iter()
                    .enumerate()
                    .map(|(i, p)| (p.label, self.island.lyric_settings.preset == i))
                    .collect::<Vec<_>>();
                if let Some(i) = crate::appearance::menu(owner, &items)? {
                    self.command(index, lyrics::FIRST_PRESET + i)?;
                }
            }
            520 | 521 => {
                if let Some(chosen) = sidebars::accessible_menu(owner, command == 521, &self.side_data)? {
                    self.command(index, chosen)?;
                }
            }
            501 => crate::local_tools::shell(
                self.screens[index].menu_owner(),
                "ms-settings:network-status",
            )?,
            507 => self.action(index, Action::Explorer)?,
            509 => crate::local_tools::shell(
                self.screens[index].menu_owner(),
                "shell:RecycleBinFolder",
            )?,
            calculator::OPEN => self.focus_calculator(index)?,
            calculator::FIRST_KEY..=calculator::LAST_KEY => {
                if let Some(key) = CalcKey::button(command) {
                    self.focus_calculator(index)?;
                    self.apply_calculator(key)?;
                }
            }
            513 => self.open_calendar(index)?,
            502..=506 | 508 | 510 | 512 => {
                use prismglass_widgets::WidgetKind::*;
                let kind = match command {
                    502 => Battery,
                    503 => Weather,
                    504 => Music,
                    505 => Focus,
                    506 => Hourglass,
                    508 => Folders,
                    510 => System,
                    _ => Moon,
                };
                self.tools.show_widget(
                    self.owner.0,
                    &self.data_root,
                    self.theme,
                    self.reduced,
                    kind,
                )?;
            }
            511 | 515..=518 => {
                use prismglass_widgets::PersonalPage::*;
                let page = match command {
                    511 => Garden,
                    515 => Notes,
                    516 => Tasks,
                    517 => Countdown,
                    _ => Links,
                };
                self.tools.personal_tool(
                    self.owner.0,
                    &self.data_root,
                    self.theme,
                    self.reduced,
                    page,
                )?;
            }
            514 if self.side_data.sample => (),
            514 => self.integrations.request_quota(&self.data_root)?,
            crate::appearance::WALLPAPERS => crate::local_tools::gallery(
                owner,
                &self.data_root,
                self.screens[index].display.bounds,
            )?,
            crate::appearance::INTEGRATIONS => self.integrations.open(
                owner,
                &self.data_root,
                self.screens[index].display.bounds,
                self.settings_owner,
            )?,
            crate::appearance::MATERIAL..=crate::appearance::SIDES
            | crate::appearance::MOTION
            | crate::appearance::COLORS
            | crate::appearance::LIGHT => {
                let screen = &self.screens[index];
                if let Some(next) = self.appearance.edit(owner, command, &screen.display.id)? {
                    let pointer_changed = self.appearance.pointer != next.pointer
                        || self.appearance.pointer_size != next.pointer_size;
                    if pointer_changed {
                        self.tools.set_pointer_theme(
                            &self.data_root,
                            next.pointer,
                            next.pointer_size,
                        )?;
                    }
                    if let Err(error) = next.save(&self.data_root) {
                        if pointer_changed {
                            let _ = self.tools.set_pointer_theme(
                                &self.data_root,
                                self.appearance.pointer,
                                self.appearance.pointer_size,
                            );
                        }
                        return Err(error);
                    }
                    for screen in &mut self.screens {
                        screen.set_glass_appearance(&next.material, next.strength, next.opacity);
                    }
                    self.appearance = next;
                    if let Some(prefs) = self.tools.preferences_hero() {
                        prefs.update_appearance(&self.appearance);
                    }
                    self.sync_motion()?;
                    self.timer.schedule(self.owner.0, INPUT_WAKE_MS)?;
                }
            }
            crate::addons::SHELF_SETTINGS => {
                self.tools.shelf_settings(self.owner.0, &self.data_root)?
            }
            1..=3 => {
                let mut next = self.screens[index].settings.clone();
                next.edge = [Edge::Bottom, Edge::Left, Edge::Right][command - 1];
                self.update_dock(index, next)?;
            }
            4 | 5 => self.tools.shelf(&self.data_root, command == 4)?,
            6 => self.tools.weather(
                self.owner.0,
                &self.data_root,
                Some(self.screens[index].display.work),
            )?,
            7 => self
                .tools
                .widgets(self.owner.0, &self.data_root, self.theme, self.reduced)?,
            8 => {
                let screen = &self.screens[index];
                let area = to_rect(screen.display.work);
                let scale = f64::from(screen.dpi) / 96.;
                let rail = if screen.settings.enabled && screen.settings.edge == Edge::Left {
                    f64::from(screen.dock.bounds.right)
                } else {
                    area.left
                };
                self.tools.stage(
                    self.owner.0,
                    &self.data_root,
                    area,
                    rail + 16. * scale,
                    scale,
                    screen.display.frame_period,
                    self.reduced,
                    self.graphics.clone(),
                    self.window_recovery.clone(),
                )?;
            }
            10 => {
                if let Some(shortcut) = choose_shortcut(self.screens[index].dock.window.0)? {
                    let mut next = self.screens[index].settings.clone();
                    next.pin(shortcut)?;
                    self.update_dock(index, next)?;
                }
            }
            12 => self.app_center(index)?,
            preferences::OPEN => self.open_workspace(index, false)?,
            preferences::THEME => self.action(index, Action::Theme)?,
            island::OPEN => self.open_island(index)?,
            29 => self.action(index, Action::Replay)?,
            island::DOCK_MEDIA => {
                self.screens[index].dock_media = !self.screens[index].dock_media;
                self.refresh_dock_media(index, Instant::now())?;
            }
            island::DOCK_LRC => {
                if let Some(path) = choose_lyrics(self.screens[index].menu_owner())? {
                    self.island.load_lyrics(&path)?;
                    self.screens[index].dock_media = true;
                    self.refresh_dock_media(index, Instant::now())?;
                }
            }
            desktop_icons::TOGGLE if self.verification == Verification::None
                && !self.fixture_wallpaper && !self.internal_only => {
                self.desktop_icons.toggle()?
            }
            lyrics::ONLINE => {
                let mut settings = self.island.lyric_settings.clone();
                if !settings.online
                    && unsafe {
                        MessageBoxW(
                            Some(self.screens[index].menu_owner()),
                            w!(
                                "显示 Dock 媒体时，允许 PrismGlass 使用曲名、歌手、专辑和时长匿名匹配同步歌词？QQ 音乐查询 QQ 音乐。网易云音乐先读取本机播放列表核对曲目 ID，并尝试网易云音乐，失败时再试 LRCLIB。其他播放器使用 LRCLIB。可随时在 Dock 菜单关闭。"
                            ),
                            w!("开启在线歌词匹配"),
                            MB_YESNO | MB_ICONINFORMATION | MB_DEFBUTTON2,
                        )
                    } != IDYES
                {
                    return Ok(());
                }
                settings.online = !settings.online;
                self.island.lyrics_settings(&self.data_root, settings)?;
                self.timer.schedule(self.owner.0, INPUT_WAKE_MS)?;
            }
            item if (lyrics::FIRST_PRESET..lyrics::FIRST_PRESET + lyrics::PRESETS.len())
                .contains(&item) =>
            {
                let mut settings = self.island.lyric_settings.clone();
                settings.preset = item - lyrics::FIRST_PRESET;
                settings.appearance = serde_json::Value::Null;
                self.island.lyrics_settings(&self.data_root, settings)?;
                self.refresh_dock_media(index, Instant::now())?;
            }
            island::TOGGLE => {
                let screen = &mut self.screens[index];
                let mut next = screen.settings.clone();
                next.top_bar = !next.top_bar;
                next.save(&self.data_root, &screen.display.id)?;
                if !next.top_bar {
                    screen.panel_forced = false;
                    screen.panel_motion.set(PanelMode::Bar);
                    screen.top_bar.hide();
                    screen.top_bar_visible = false;
                }
                screen.settings = next;
            }
            display_settings::OPEN | display_settings::GENERAL => {
                display_settings::open(
                    self.screens[index].menu_owner(),
                    command == display_settings::OPEN,
                )?;
            }
            backlight::OPEN => {
                let screen = &self.screens[index];
                self.tools.backlight(
                    self.owner.0,
                    screen.menu_owner(),
                    &screen.display.id,
                    screen.display.work,
                )?;
            }
            dock_settings_ui::TOGGLE | dock_settings_ui::MARGIN => {
                let screen = &self.screens[index];
                if let Some(next) =
                    dock_settings_ui::changed(screen.menu_owner(), &screen.settings, command)?
                {
                    self.update_dock(index, next)?;
                }
            }
            updates::STATUS | updates::CHECK => {
                self.updates
                    .request(self.owner.0, command == updates::CHECK)?;
            }
            9 => unsafe {
                PostQuitMessage(0);
            },
            _ => {}
        }
        Ok(())
    }

    fn open_island(&mut self, index: usize) -> Result<()> {
        let screen = &mut self.screens[index];
        screen.panel_motion.set(PanelMode::Expanded);
        screen.panel_forced = true;
        self.timer.schedule(self.owner.0, INPUT_WAKE_MS)
    }

    fn status_action(&mut self, index: usize, action: BarAction) -> Result<()> {
        let owner = self.screens[index].top_bar.window.0;
        match action {
            BarAction::Workbench => self.app_center(index),
            BarAction::Theme => self.action(index, Action::Theme),
            BarAction::Motion => {
                let mut next = self.appearance.clone();
                next.data["manualPaused"] = serde_json::Value::Bool(next.data["manualPaused"] != true);
                next.save(&self.data_root)?;
                self.appearance = next;
                self.sync_motion()?;
                self.timer.schedule(self.owner.0, INPUT_WAKE_MS)
            }
            BarAction::Refresh => {
                let screen = &mut self.screens[index];
                if !self.display_awake || self.fixture_wallpaper || screen.display.fixture_dpi.is_some()
                {
                    return Ok(());
                }
                let now = Instant::now();
                if self.signaled && self.verification == Verification::None {
                    screen.request_wallpaper(&self.graphics, now, self.internal_only, self.appearance.live && !self.reduced, true);
                } else {
                    screen.wallpaper_refresh.request();
                }
                screen.refresh_wallpaper(&self.graphics, now);
                self.timer.schedule(self.owner.0, CAPTURE_INTERVAL_MS)
            }
            BarAction::Tasks => status_bar::open_task_view(owner),
            BarAction::Disk => crate::local_tools::shell(owner, &status_bar::system_root()),
            BarAction::Exit => self.command(index, 9),
            BarAction::Tray => {
                self.desktop_icons.reveal_tray(Instant::now());
                status_bar::open_system_tray()
            }
            BarAction::Bluetooth => crate::local_tools::shell(owner, "ms-settings:bluetooth"),
            BarAction::Settings => self.command(index, preferences::OPEN),
            BarAction::Calendar => self.command(index, 513),
            BarAction::Collapse => {
                let screen = &mut self.screens[index];
                let mode = if screen.panel_motion.mode() == PanelMode::Pill {
                    PanelMode::Bar
                } else {
                    PanelMode::Pill
                };
                screen.panel_motion.set(mode);
                screen.panel_forced = false;
                self.timer.schedule(self.owner.0, INPUT_WAKE_MS)
            }
            BarAction::Expand => self.open_island(index),
        }
    }

    fn update_dock(&mut self, index: usize, settings: DockSettings) -> Result<()> {
        self.update_dock_with(index, settings, DockSave::Write)
    }

    fn update_dock_with(&mut self, index: usize, settings: DockSettings, save: DockSave<'_>) -> Result<()> {
        let screen = &self.screens[index];
        if self.screens[index].cover.is_some() {
            return Ok(());
        }
        let view = DesktopFrame::with_apps(
            to_rect(screen.display.work),
            screen.dpi,
            &settings,
            self.time.clone(),
            self.dock_apps.clone(),
            screen.view.foreground(),
            self.recycle_has_items,
        );
        self.replace_dock(index, settings, view, save)
    }

    fn refresh_dock_apps(&mut self, now: Instant, foreground: HWND) -> Result<()> {
        if now >= self.dock_scan_due {
            self.dock_scan_due = now + Duration::from_millis(900);
            let next = apps::running();
            if *self.dock_apps != next {
                self.dock_apps = Rc::new(next);
            }
        }
        if let Some(read) = &self.recycle_read {
            match read.try_recv() {
                Ok(full) => {
                    if let Some(full) = full {
                        self.recycle_has_items = full;
                    }
                    self.recycle_read = None;
                }
                Err(mpsc::TryRecvError::Disconnected) => self.recycle_read = None,
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }
        if self.recycle_read.is_none() && now >= self.recycle_due {
            self.recycle_due = now + Duration::from_secs(3);
            let (result, read) = mpsc::sync_channel(1);
            if thread::Builder::new()
                .name("PrismGlass Recycle Bin state".into())
                .spawn(move || {
                    let _ = result.send(recycle_full());
                })
                .is_ok()
            {
                self.recycle_read = Some(read);
            }
        }
        for index in 0..self.screens.len() {
            let screen = &mut self.screens[index];
            if screen.cover.is_some()
                || screen.press.is_some()
                || screen.preview.is_some()
                || (Rc::ptr_eq(&screen.view.apps, &self.dock_apps)
                    && screen.view.foreground() == foreground
                    && screen.view.recycle_full == self.recycle_has_items)
            {
                continue;
            }
            let mut view = DesktopFrame::with_apps(
                to_rect(screen.display.work),
                screen.dpi,
                &screen.settings,
                self.time.clone(),
                self.dock_apps.clone(),
                foreground,
                self.recycle_has_items,
            );
            if !screen.view.same_layout(&view) {
                if screen.pointer.is_some() {
                    continue;
                }
                let settings = screen.settings.clone();
                self.replace_dock(index, settings, view, DockSave::Keep)?;
            } else {
                let changed = !screen.view.same_entries(&view);
                view.reposition(screen.pointer, screen.wave, None);
                if changed {
                    screen.glass_dock_dirty = true;
                    screen.preview_hover = None;
                    screen.tip.take();
                }
                screen.view = view;
            }
        }
        Ok(())
    }

    fn replace_dock(
        &mut self,
        index: usize,
        settings: DockSettings,
        view: DesktopFrame,
        save: DockSave<'_>,
    ) -> Result<()> {
        let screen = &self.screens[index];
        let bounds = pixels(view.layout.as_ref().ok_or("当前工作区无法停靠")?.window);
        let layer = Layer::dock(self, bounds)?;
        if settings.enabled {
            let glass = screen.window_glass(bounds, self.theme);
            self.graphics.draw_dock_layer(&layer.frame, &glass, &view)?;
            self.graphics.flip(&layer.surface, &layer.frame, 0)?;
        }
        let new_setting = !matches!(save, DockSave::Keep);
        match save {
            DockSave::Keep => {}
            DockSave::Write => settings.save(&self.data_root, &screen.display.id)?,
            DockSave::Guarded(file) => file.save()?,
        }
        let visible = settings.enabled && (new_setting || screen.dock_visible);
        if visible && !screen.media_in_dock() {
            layer.show()?;
        }
        let screen = &mut self.screens[index];
        if unsafe { GetCapture() } == screen.dock.window.0 {
            let _ = unsafe { ReleaseCapture() };
        }
        screen.dock_visible = visible;
        screen.dock = layer;
        if screen.settings.enabled != settings.enabled {
            self.desktop_icons.invalidate();
        }
        screen.settings = settings;
        screen.view = view;
        screen.press = None;
        screen.drag_to = None;
        screen.icon_motion = None;
        screen.bounce = None;
        screen.pointer = None;
        screen.glass_dock_motion = GlassMotion::default();
        screen.wave = 0.;
        screen.visibility = Visibility::default();
        screen.tip.take();
        screen.preview.take();
        screen.preview_hover = None;
        screen.preview_linger = None;
        screen.dock_media_layer.take();
        screen.dock_lyrics.take();
        Ok(())
    }

    fn launch_dock(&mut self, index: usize, action: Action) -> Result<()> {
        if let Action::Shortcut(link) = action {
            let screen = &self.screens[index];
            let shortcut = &screen.settings.shortcuts[link];
            let result = launch_shortcut(screen.dock.window.0, shortcut);
            self.island.receipt(
                &shortcut.to_string_lossy(),
                screen.view.label(action),
                result.is_ok(),
            );
            return result;
        }
        match action.launch() {
            Ok(process) => {
                self.island.begin_launch(action, process);
                println!("Requested Windows application · {}", action.key());
                Ok(())
            }
            Err(error) => {
                self.island.receipt(action.key(), action.label(), false);
                Err(error)
            }
        }
    }

    fn activate_dock_target(
        &mut self,
        index: usize,
        action: Action,
        target: &apps::Target,
        toggle: bool,
    ) -> Result<()> {
        let screen = &mut self.screens[index];
        let now = Instant::now();
        let animate = !self.reduced && self.appearance.data["windowAnimations"] != false;
        if toggle && animate {
            if let Some(transition) = screen
                .dock_transition
                .as_mut()
                .filter(|transition| transition.matches(target))
            {
                transition.reverse(now);
                return self.timer.schedule(self.owner.0, INPUT_WAKE_MS);
            }
        }
        screen.dock_transition.take();
        let restoring = unsafe { IsIconic(target.hwnd).as_bool() };
        let minimizing = toggle && unsafe { GetForegroundWindow() == target.hwnd };
        let slot = screen
            .view
            .order
            .iter()
            .position(|item| *item == action)
            .and_then(|index| screen.view.slots.get(index));
        if animate && (minimizing || restoring) {
            if let Some(slot) = slot {
                let normal = if restoring {
                    screen
                        .dock_restore_bounds
                        .as_ref()
                        .filter(|(prior, _)| prior.hwnd == target.hwnd && prior.current())
                        .map(|(_, bounds)| *bounds)
                } else {
                    let mut bounds = RECT::default();
                    unsafe { GetWindowRect(target.hwnd, &mut bounds).ok().map(|_| bounds) }
                };
                if let Some(bounds) = normal {
                    if let Ok(animation) = DockTransition::start(
                        self.owner.0,
                        target.clone(),
                        bounds,
                        pixels(slot.icon),
                        restoring,
                        now,
                    ) {
                        if minimizing && !restoring {
                            if apps::activate_window(target, true)? != apps::Outcome::Minimized {
                                return Ok(());
                            }
                            screen.dock_restore_bounds = Some((target.clone(), bounds));
                        }
                        screen.dock_transition = Some(animation);
                        return self.timer.schedule(self.owner.0, INPUT_WAKE_MS);
                    }
                }
            }
        }
        apps::activate_window(target, toggle).map(|_| ())
    }

    fn action(&mut self, index: usize, action: Action) -> Result<()> {
        match action {
            Action::AppCenter => {
                self.toggle_app_center(index)?;
                if self.verifying == 2 {
                    self.tools.verify_app_center()?;
                    println!(
                        "Native Dock · Launchpad/App Center opened from a posted press and release"
                    );
                    self.command(index, 29)?;
                }
                Ok(())
            }
            Action::Recycle => {
                action.launch()?;
                Ok(())
            }
            Action::Settings => self.command(index, preferences::OPEN),
            Action::Replay => {
                let cover = Cover::create(
                    self,
                    &self.screens[index].display,
                    self.verifying == 2 && self.verification == Verification::Isolated,
                )?;
                cover.show()?;
                self.screens[index].cover = Some(cover);
                if self.verifying == 2 {
                    self.click_checks -= 1;
                    if self.click_checks == 0 {
                        self.verifying = 3;
                    }
                }
                self.timer.schedule(self.owner.0, INPUT_WAKE_MS)
            }
            Action::Theme => {
                let theme = if self.theme == Theme::Sky {
                    Theme::Astro
                } else {
                    Theme::Sky
                };
                self.apply_theme(theme, true)
            }
            _ => {
                let targets = self.dock_targets(index, action);
                match targets.as_slice() {
                    [] if matches!(action, Action::Running(_) | Action::More) => Ok(()),
                    [] => self.launch_dock(index, action),
                    [target] => self.activate_dock_target(index, action, target, true),
                    _ => self.show_dock_preview(index, action, targets),
                }
            }
        }
    }

    fn apply_theme(&mut self, theme: Theme, persist: bool) -> Result<()> {
        let backdrop = self.graphics.initial_backdrop(theme, self.fixture_wallpaper)?;
        if persist {
            self.appearance.set_theme(theme, &self.data_root)?;
        }
        self.theme = theme;
        dock_settings_ui::set_theme(theme);
        self.backdrop = backdrop;
        let visual = self.island.visual(Instant::now());
        for screen in &mut self.screens {
            screen.tip.take();
            screen.glass_reference = self.backdrop.clone();
            for rail in &mut screen.rails {
                rail.dirty = true;
            }
            screen.draw_dock(&self.graphics, self.theme, true)?;
            if screen.settings.top_bar {
                screen.draw_top_bar(&self.graphics, self.theme, &visual, 0, true)?;
            }
        }
        self.tools.sync_widgets(&self.data_root, self.theme, self.reduced)?;
        self.tools.preferences_theme(self.theme);
        self.hero_next = Instant::now();
        self.refresh_settings_glass(self.hero_next)
    }

    fn app_center(&mut self, index: usize) -> Result<()> {
        self.open_workspace(index, true)
    }

    fn native_app_center(&mut self, index: usize) -> Result<()> {
        let screen = &self.screens[index];
        let work = to_rect(screen.display.work);
        let scale = f64::from(screen.dpi) / 96.;
        let width = (1000. * scale).min(work.width() - 24. * scale);
        let height = (720. * scale).min(work.height() - 24. * scale);
        let left = (work.left + work.right - width) / 2.;
        let top = (work.top + work.bottom - height) / 2.;
        let bounds = Rect {
            left,
            top,
            right: left + width,
            bottom: top + height,
        };
        self.tools.apps(
            self.owner.0,
            &self.data_root,
            &screen.display.id,
            bounds,
            self.theme,
        )?;
        self.refresh_tool_glass(Instant::now());
        Ok(())
    }

    fn pin_app_drop(&mut self, received: dock_drop::Drop) -> Result<()> {
        if !received.shortcut.is_file() {
            return Err("所拖动的 Windows 快捷方式已移除。".into());
        }
        let index = self
            .screens
            .iter()
            .position(|screen| {
                screen.dock.window.0 == received.dock
                    && screen.settings.enabled
                    && screen.cover.is_none()
                    && screen.dock_visible
                    && unsafe { IsWindowVisible(received.dock).as_bool() }
            })
            .ok_or("此显示器的 Dock 已关闭或改变位置。")?;
        let screen = &self.screens[index];
        let window = screen
            .view
            .layout
            .as_ref()
            .ok_or("此显示器的 Dock 布局已改变。")?
            .window;
        let [x, y] = [
            window.left + received.position[0] * window.width(),
            window.top + received.position[1] * window.height(),
        ];
        let mut settings = screen.settings.clone();
        let before = screen
            .view
            .slots
            .iter()
            .enumerate()
            .find_map(|(slot, position)| {
                let position = position.hit;
                let beyond = match settings.edge {
                    Edge::Bottom => x < (position.left + position.right) * 0.5,
                    Edge::Left | Edge::Right => y < (position.top + position.bottom) * 0.5,
                };
                beyond
                    .then(|| screen.view.pin_index(&settings, slot))
                    .flatten()
            });
        let from = if let Some(existing) = settings.shortcuts.iter().position(|path| {
            path.to_string_lossy()
                .eq_ignore_ascii_case(&received.shortcut.to_string_lossy())
        }) {
            settings
                .order
                .iter()
                .position(|item| *item == Action::Shortcut(existing))
                .ok_or("找不到已固定入口。")?
        } else {
            settings.pin(received.shortcut)?;
            settings.order.len() - 1
        };
        let destination = before.map_or(settings.order.len() - 1, |at| at - usize::from(from < at));
        let first_is_system = settings.order.first() == Some(&Action::AppCenter);
        settings.reorder(from, destination.max(usize::from(first_is_system)));
        self.update_dock(index, settings)
    }

    fn app_review_drop_screen(&self) -> usize {
        usize::from(self.screens.len() > 1)
    }

    fn with_visible_drop_docks<T>(
        &mut self,
        operation: impl FnOnce(&mut Self) -> Result<T>,
    ) -> Result<T> {
        let mut revealed = Vec::new();
        for (index, screen) in self.screens.iter_mut().enumerate() {
            if screen.settings.enabled
                && screen.cover.is_none()
                && !screen.media_in_dock()
                && !unsafe { IsWindowVisible(screen.dock.window.0).as_bool() }
                && screen.dock.show().is_ok()
            {
                screen.dock_visible = true;
                revealed.push(index);
            }
        }
        let result = operation(self);
        for index in revealed {
            let screen = &mut self.screens[index];
            screen.dock.hide();
            screen.dock_visible = false;
        }
        result
    }

    fn verify_app_dock_drag(&mut self, shortcut: &Path) -> Result<()> {
        self.with_visible_drop_docks(|host| host.verify_visible_app_dock_drag(shortcut))
    }

    fn verify_visible_app_dock_drag(&mut self, shortcut: &Path) -> Result<()> {
        let index = self.app_review_drop_screen();
        let screen = &self.screens[index];
        let target = screen
            .dock
            .drop_target
            .as_ref()
            .ok_or("The actual Dock HWND did not register its OLE target.")?;
        let next = screen
            .view
            .slots
            .get(1)
            .ok_or("No movable live Dock slot in the isolated test.")?
            .hit;
        let layout = screen
            .view
            .layout
            .as_ref()
            .ok_or("The isolated Dock did not have a layout.")?
            .window;
        let point = [
            next.left * 0.65 + next.right * 0.35,
            next.top * 0.65 + next.bottom * 0.35,
        ];
        let received = self
            .tools
            .verify_app_dock_drag(shortcut, target, layout, point)?;
        self.pin_app_drop(received)?;
        self.tools.report_app_drop(Ok(()));
        self.verify_app_dock_restart(shortcut)?;
        println!(
            "Native app-to-Dock drag · live tile pointer crossed the application boundary · registered OLE Drop callback accepted the exact Shell .lnk and declined unsolicited payload · selected monitor and insertion position saved"
        );
        Ok(())
    }

    fn verify_app_dock_restart(&self, shortcut: &Path) -> Result<()> {
        let screen = &self.screens[self.app_review_drop_screen()];
        let saved = DockSettings::load(&self.data_root, &screen.display.id)?;
        let expected = saved
            .shortcuts
            .iter()
            .position(|path| path == shortcut)
            .map(Action::Shortcut);
        if expected.is_none()
            || saved.order.get(1).copied() != expected
            || !screen.view.order.contains(&expected.unwrap())
        {
            return Err("The selected Dock lost the app drop or its position.".into());
        }
        println!(
            "Dock persisted · exact dropped shortcut visible at position 2 on its selected monitor"
        );
        Ok(())
    }

    fn input(&mut self, event: Event) -> Result<()> {
        if self.surface_pointer(&event)? {
            return Ok(());
        }
        match event {
            Event::Workspace => {
                self.pump_workspace(Instant::now());
                if self.screens.iter().any(|screen|screen.dock_lyrics.is_some()){
                    self.timer.schedule(self.owner.0,INPUT_WAKE_MS)?;
                }
                Ok(())
            }
            Event::LauncherHotkey => self.toggle_workspace(),
            Event::AppDragStarted => {
                let result = (|| -> Result<bool> {
                    let Some(shortcut) = self.tools.prepare_app_drag()? else {
                        return Ok(false);
                    };
                    self.with_visible_drop_docks(|host| {
                        let Some(received) = dock_drop::drag(shortcut)? else {
                            return Ok(false);
                        };
                        host.pin_app_drop(received)?;
                        Ok(true)
                    })
                })();
                match result {
                    Ok(true) => self.tools.report_app_drop(Ok(())),
                    Err(error) => self.tools.report_app_drop(Err(error)),
                    Ok(false) => {}
                }
                Ok(())
            }
            Event::CalculatorBlur(hwnd) => {
                if self
                    .calculator_focus
                    .as_ref()
                    .is_some_and(|focus| focus.window == hwnd)
                    && unsafe { GetFocus() } != hwnd
                {
                    self.blur_calculator(false)?;
                }
                Ok(())
            }
            Event::Tick => {
                self.timer.consume_fallback(self.owner.0);
                self.tick()
            }
            Event::DockPreviewChosen(hwnd) => {
                if let Some(index) = self.index(hwnd) {
                    if let Some((action, preview)) = self.screens[index].preview.take() {
                        match preview.choice() {
                            Some(Choice::Window(target)) => {
                                self.activate_dock_target(index, action, &target, false)?
                            }
                            Some(Choice::New) => self.launch_dock(index, action)?,
                            None => {}
                        }
                    }
                }
                Ok(())
            }
            Event::Attention(hwnd) => {
                self.island.attention(hwnd);
                if !self.reduced {
                    for screen in &mut self.screens {
                        let item = screen
                            .view
                            .order
                            .iter()
                            .copied()
                            .find(|action| match action {
                                Action::Shortcut(index) => screen
                                    .settings
                                    .shortcuts
                                    .get(*index)
                                    .is_some_and(|path| apps::shortcut_owns(path, hwnd)),
                                Action::Running(_) | Action::More => screen
                                    .view
                                    .running_windows(*action)
                                    .iter()
                                    .any(|window| window.hwnd == hwnd),
                                builtin => apps::owns(*builtin, hwnd),
                            });
                        if let Some(action) = item {
                            screen.bounce = Some((action, Instant::now(), true));
                        }
                    }
                    self.timer.schedule(self.owner.0, INPUT_WAKE_MS)?;
                }
                Ok(())
            }
            Event::AttentionEnded(hwnd) => {
                self.island.clear_attention(hwnd);
                Ok(())
            }
            Event::UpdateComplete => {
                self.updates.finish(self.owner.0);
                Ok(())
            }
            Event::WeatherUpdated => {
                self.next_side_read = Instant::now();
                self.tools
                    .sync_widgets(&self.data_root, self.theme, self.reduced)
            }
            Event::WidgetRail(kind, center) => {
                if let Some(&kind) = prismglass_widgets::WidgetKind::ALL.get(kind) {
                    if let Some(index) = self.at(center) {
                        self.open_widget_rail(index, kind)?;
                    } else if kind == prismglass_widgets::WidgetKind::Calendar {
                        self.show_calendar_card()?;
                    }
                }
                Ok(())
            }
            Event::WeatherVisibility(visible) => {
                self.tools
                    .weather_interest(self.owner.0, &self.data_root, visible)
            }
            Event::PinsChanged => {
                for index in 0..self.screens.len() {
                    let next =
                        DockSettings::load(&self.data_root, &self.screens[index].display.id)?;
                    if next != self.screens[index].settings {
                        self.update_dock(index, next)?;
                    }
                }
                Ok(())
            }
            Event::PointerMoved(window, cursor) => {
                let now = Instant::now();
                let index = self.index(window);
                if self.fixture_mouse_messages
                    && index.is_some_and(|index| {
                        let screen = &self.screens[index];
                        window == screen.dock.window.0 || window == screen.top_bar.window.0
                    })
                {
                    self.fixture_cursor = Some((now, cursor));
                }
                let deadline = index
                    .and_then(|index| self.screens[index].next_frame)
                    .filter(|deadline| *deadline > now)
                    .unwrap_or(now + Duration::from_millis(u64::from(INPUT_WAKE_MS)));
                self.timer.schedule_at(self.owner.0, deadline)
            }
            Event::StageWake => self.timer.schedule(self.owner.0, INPUT_WAKE_MS),
            Event::TaskbarCreated(hwnd) => {
                if hwnd == self.owner.0 {
                    if let Some(tray) = &self.tray {
                        tray.add();
                    }
                    self.desktop_icons.invalidate();
                    self.timer.schedule(self.owner.0, INPUT_WAKE_MS)?;
                }
                Ok(())
            }
            Event::CaptureLost(hwnd) => {
                if let Some(index) = self.index(hwnd) {
                    let screen = &mut self.screens[index];
                    if hwnd == screen.top_bar.window.0 {
                        screen.panel_press.take();
                        screen.panel_motion.cancel();
                        screen.top_bar_paint = None;
                    } else if hwnd == screen.dock.window.0 {
                        screen.press = None;
                    }
                }
                Ok(())
            }
            Event::Topology(changed) => {
                self.sync_motion()?;
                if changed {
                    self.tools.display_topology_changed();
                }
                self.reconcile()
            }
            Event::DisplayPower(awake) => {
                if self.display_awake != awake {
                    self.display_awake = awake;
                    for screen in &mut self.screens {
                        screen.wallpaper_probe_due = None;
                        screen.wallpaper_pending = None;
                    }
                    self.timer.schedule(self.owner.0, INPUT_WAKE_MS)?;
                }
                Ok(())
            }
            Event::Close => {
                unsafe {
                    PostQuitMessage(0);
                }
                Ok(())
            }
            Event::Focus | Event::Tray(_) => {
                let mut cursor = POINT::default();
                let at = if let Event::Tray(at) = event {
                    Some(at)
                } else {
                    unsafe {
                        let _ = GetCursorPos(&mut cursor);
                    }
                    None
                };
                if let Some(index) = self
                    .at(at.unwrap_or(cursor))
                    .filter(|i| self.screens[*i].cover.is_none())
                {
                    self.menu(index, at)?;
                }
                Ok(())
            }
            Event::Menu(hwnd) => {
                if let Some(index) = self
                    .index(hwnd)
                    .filter(|i| self.screens[*i].cover.is_none())
                {
                    let screen = &self.screens[index];
                    let anchor = if hwnd == screen.top_bar.window.0 {
                        let mut cursor = POINT::default();
                        let _ = unsafe { GetCursorPos(&mut cursor) };
                        let (x, y) = screen.panel_point(cursor);
                        Some(if screen.panel.region.contains(x, y) {
                            cursor
                        } else {
                            POINT {
                                x: (screen.top_bar.bounds.left + screen.top_bar.bounds.right) / 2,
                                y: screen.top_bar.bounds.top
                                    + screen.panel.region.bottom.round() as i32,
                            }
                        })
                    } else {
                        None
                    };
                    self.menu(index, anchor)?;
                }
                Ok(())
            }
            Event::Command(hwnd, command) => {
                let index = self.index(hwnd).or_else(|| {
                    (hwnd == self.owner.0).then(|| {
                        self.screens
                            .iter()
                            .position(|screen| screen.display.primary)
                            .unwrap_or(0)
                    })
                });
                if let Some(index) = index.filter(|i| {
                    self.screens
                        .get(*i)
                        .is_some_and(|screen| screen.cover.is_none())
                }) {
                    self.command(index, command)?;
                }
                Ok(())
            }
            Event::SettingsCommand(hwnd, command) => {
                let mut bounds = RECT::default();
                unsafe {
                    GetWindowRect(hwnd, &mut bounds)?;
                }
                let center = POINT {
                    x: bounds.left + (bounds.right - bounds.left) / 2,
                    y: bounds.top + (bounds.bottom - bounds.top) / 2,
                };
                if let Some(index) = self
                    .at(center)
                    .filter(|index| self.screens[*index].cover.is_none())
                {
                    self.settings_owner = Some(hwnd);
                    let result = self.command(index, command);
                    self.settings_owner = None;
                    result?;
                }
                Ok(())
            }
            Event::Press(hwnd, cursor) => {
                if let Some(screen) = self.index(hwnd).map(|index| &mut self.screens[index]) {
                    if screen.cover.is_none()
                        && let Some(rail) =
                            screen.rails.iter_mut().find(|r| r.layer.window.0 == hwnd)
                    {
                        rail.press(cursor);
                        unsafe {
                            SetCapture(hwnd);
                        }
                        return Ok(());
                    }
                    if hwnd == screen.top_bar.window.0
                        && screen.cover.as_ref().is_none_or(|cover| cover.ready)
                    {
                        let (x, y) = screen.panel_point(cursor);
                        let scale = island::panel_scale(screen.dpi);
                        let bar_action = screen.status_hit(x, y);
                        if let Some(action) =
                            bar_action.filter(|action| *action != BarAction::Collapse)
                        {
                            screen.panel_press = Some(PanelPress::Status(action));
                        } else if bar_action == Some(BarAction::Collapse)
                            || screen.panel.mode != PanelMode::Bar
                                && screen.panel.region.contains(x, y)
                                && y < screen.panel.region.top + island::PILL_HEIGHT * scale
                        {
                            screen.panel_motion.press(y / scale);
                            screen.panel_press = Some(PanelPress::Handle);
                        } else if let Some(row) = screen
                            .panel
                            .rows
                            .iter()
                            .find(|row| row.enabled && row.bounds.contains(x, y))
                        {
                            screen.panel_press = Some(PanelPress::Row(row.clone()));
                        }
                        if screen.panel_press.is_some() {
                            screen.top_bar_paint = None;
                            unsafe {
                                SetCapture(hwnd);
                            }
                            self.timer.schedule(self.owner.0, INPUT_WAKE_MS)?;
                        }
                        return Ok(());
                    }
                    if hwnd == screen.dock.window.0
                        && screen.cover.as_ref().is_none_or(|cover| cover.ready)
                    {
                        if let Some(item) = screen.view.hit(cursor.x.into(), cursor.y.into()) {
                            screen.preview.take();
                            screen.press = Some((item, cursor));
                            unsafe {
                                SetCapture(hwnd);
                            }
                            self.timer.schedule(self.owner.0, INPUT_WAKE_MS)?;
                        }
                    }
                }
                Ok(())
            }
            Event::Release(hwnd, cursor) => {
                let Some(index) = self.index(hwnd) else {
                    return Ok(());
                };
                let screen = &mut self.screens[index];
                if screen.cover.is_none()
                    && let Some(rail) = screen.rails.iter_mut().find(|r| r.layer.window.0 == hwnd)
                {
                    let action = rail.release(cursor);
                    if unsafe { GetCapture() } == hwnd {
                        let _ = unsafe { ReleaseCapture() };
                    }
                    if let Some(command) = action {
                        return self.command(index, command);
                    }
                    self.timer.schedule(self.owner.0, INPUT_WAKE_MS)?;
                    return Ok(());
                }
                if screen
                    .dock_media_layer
                    .as_ref()
                    .is_some_and(|(layer, _, _)| layer.window.0 == hwnd)
                {
                    return self.command(index, island::DOCK_MEDIA);
                }
                if hwnd == screen.top_bar.window.0
                    && screen.cover.as_ref().is_none_or(|cover| cover.ready)
                {
                    let (x, y) = screen.panel_point(cursor);
                    let press = screen.panel_press.take();
                    screen.top_bar_paint = None;
                    if unsafe { GetCapture() } == hwnd {
                        let _ = unsafe { ReleaseCapture() };
                    }
                    match press {
                        Some(PanelPress::Handle) => {
                            screen
                                .panel_motion
                                .release(y / island::panel_scale(screen.dpi), Instant::now());
                            if screen.panel_motion.mode() != PanelMode::Expanded {
                                screen.panel_forced = false;
                            }
                            self.timer.schedule(self.owner.0, INPUT_WAKE_MS)?;
                        }
                        Some(PanelPress::Row(pressed)) => {
                            if let Some(row) = screen
                                .panel
                                .rows
                                .iter()
                                .find(|row| row.enabled && row.bounds.contains(x, y))
                            {
                                if let Some(command) = self.island.panel_choice(&pressed, row)? {
                                    return self.command(index, command);
                                }
                            }
                        }
                        Some(PanelPress::Status(action))
                            if screen.status_hit(x, y) == Some(action) =>
                        {
                            return self.status_action(index, action);
                        }
                        Some(PanelPress::Status(_)) => {}
                        None => {}
                    }
                    return Ok(());
                }
                if hwnd != screen.dock.window.0 {
                    return Ok(());
                }
                let Some((from, initial)) = screen.press.take() else {
                    return Ok(());
                };
                unsafe {
                    if GetCapture() == hwnd {
                        let _ = ReleaseCapture();
                    }
                }
                if let Some(to) = screen.view.hit(cursor.x.into(), cursor.y.into()) {
                    let moved = f64::from(cursor.x - initial.x)
                        .hypot(f64::from(cursor.y - initial.y))
                        >= 8. * f64::from(screen.dpi) / 96.;
                    if !moved && from == to {
                        let action = screen
                            .view
                            .pin_index(&screen.settings, from)
                            .map_or(screen.view.order[from], |slot| screen.settings.order[slot]);
                        if !self.reduced {
                            screen.bounce = Some((action, Instant::now(), false));
                            self.timer.schedule(self.owner.0, INPUT_WAKE_MS)?;
                        }
                        return self.action(index, action);
                    }
                    if moved
                        && from != to
                        && let Some((from, to)) = screen
                            .view
                            .pin_index(&screen.settings, from)
                            .zip(screen.view.pin_index(&screen.settings, to))
                    {
                        let mut settings = screen.settings.clone();
                        settings.reorder(from, to);
                        return self.update_dock(index, settings);
                    }
                }
                Ok(())
            }
        }
    }
}

impl Drop for Host<'_> {
    fn drop(&mut self) {
        if self.calculator_write.is_some() {
            self.flush_calculator();
        }
        if self.shell_registered {
            let _ = unsafe { DeregisterShellHookWindow(self.owner.0) };
        }
        if let Some(notification) = self.display_notification {
            let _ = unsafe { UnregisterPowerSettingNotification(notification) };
        }
    }
}

fn foreground_coverage(hwnd: HWND) -> Option<Rect> {
    if hwnd.is_invalid() {
        return None;
    }
    let mut wide = [0u16; 64];
    let count = unsafe { GetClassNameW(hwnd, &mut wide) }.max(0) as usize;
    let class = String::from_utf16_lossy(&wide[..count]);
    if matches!(
        class.as_str(),
        "Progman" | "WorkerW" | "Shell_TrayWnd" | "Shell_SecondaryTrayWnd" | "RainmeterMeterWindow"
    ) {
        return None;
    }
    unsafe {
        let mut pid = 0;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        if (pid == std::process::id() && !prismglass_display::chrome::is_framed_window(hwnd))
            || !IsWindowVisible(hwnd).as_bool()
            || IsIconic(hwnd).as_bool()
        {
            return None;
        }
        let mut cloaked: u32 = 0;
        let _ = DwmGetWindowAttribute(
            hwnd,
            DWMWA_CLOAKED,
            (&mut cloaked as *mut u32).cast(),
            size_of::<u32>() as u32,
        );
        if cloaked != 0 {
            return None;
        }
        let mut bounds = RECT::default();
        if DwmGetWindowAttribute(
            hwnd,
            DWMWA_EXTENDED_FRAME_BOUNDS,
            (&mut bounds as *mut RECT).cast(),
            size_of::<RECT>() as u32,
        )
        .is_err()
        {
            GetWindowRect(hwnd, &mut bounds).ok()?;
        }
        (bounds.right > bounds.left && bounds.bottom > bounds.top).then(|| to_rect(bounds))
    }
}

fn on_input_desktop() -> bool {
    let mut active = BOOL::default();
    unsafe {
        GetThreadDesktop(GetCurrentThreadId())
            .and_then(|desktop| {
                GetUserObjectInformationW(
                    HANDLE(desktop.0),
                    UOI_IO,
                    Some((&raw mut active).cast()),
                    size_of::<BOOL>() as u32,
                    None,
                )
            })
            .is_ok()
            && active.as_bool()
    }
}

pub fn require_isolated_desktop() -> Result<()> {
    let mut name = [0u16; 256];
    unsafe {
        let desktop = GetThreadDesktop(GetCurrentThreadId())?;
        GetUserObjectInformationW(
            HANDLE(desktop.0),
            UOI_NAME,
            Some(name.as_mut_ptr().cast()),
            size_of_val(&name) as u32,
            None,
        )?;
    }
    let zero = name
        .iter()
        .position(|&unit| unit == 0)
        .unwrap_or(name.len());
    let desktop = String::from_utf16_lossy(&name[..zero]);
    if !desktop
        .strip_prefix("PrismGlassHostTest-")
        .is_some_and(|id| id.len() == 32 && id.bytes().all(|byte| byte.is_ascii_hexdigit()))
    {
        return Err("PrismGlass verification requires its dedicated test desktop".into());
    }
    Ok(())
}

pub fn run(
    requested_theme: Option<Theme>,
    reduced: bool,
    data_root: PathBuf,
    fixture_wallpaper: bool,
    verify: Verification,
    shortcut_probe: Option<PathBuf>,
    internal_only: bool,
) -> Result<()> {
    let started = Instant::now();
    if verify == Verification::Isolated {
        require_isolated_desktop()?;
    }
    if matches!(verify, Verification::Physical(_)) {
        match std::fs::read_dir(&data_root) {
            Ok(mut entries) => {
                if entries.next().is_some() {
                    return Err("Physical verification requires an empty data directory".into());
                }
            }
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => return Err(error.into()),
            _ => {}
        }
    }
    let events = Events::default();
    let root = std::fs::canonicalize(&data_root).unwrap_or_else(|_| data_root.clone());
    let key = stable_key(
        &root
            .to_string_lossy()
            .trim_start_matches(r"\\?\")
            .replace('/', "\\")
            .to_lowercase(),
    );
    let class: Vec<_> = format!("PrismGlassRustDesktopHost-{key:016x}")
        .encode_utf16()
        .chain([0])
        .collect();
    let name: Vec<_> = format!("Local\\PrismGlassDesktopHost-{key:016x}")
        .encode_utf16()
        .chain([0])
        .collect();
    let class = PCWSTR(class.as_ptr());
    let force_reduced = reduced;
    let (lock, instance, reduced) = unsafe {
        let lock = OwnedHandle(CreateMutexW(None, false, PCWSTR(name.as_ptr()))?);
        if GetLastError() == ERROR_ALREADY_EXISTS {
            for _ in 0..50 {
                if let Ok(hwnd) = FindWindowW(class, None) {
                    let mut pid = 0;
                    GetWindowThreadProcessId(hwnd, Some(&mut pid));
                    let _ = AllowSetForegroundWindow(pid);
                    PostMessageW(Some(hwnd), FOCUS, WPARAM(0), LPARAM(0))?;
                    return Ok(());
                }
                thread::sleep(Duration::from_millis(50));
            }
            return Err("PrismGlass 已在启动".into());
        }
        SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        TASKBAR_CREATED.store(
            RegisterWindowMessageW(w!("TaskbarCreated")),
            Ordering::Relaxed,
        );
        let instance = HINSTANCE(GetModuleHandleW(None)?.0);
        let mut animations = BOOL(1);
        let _ = SystemParametersInfoW(
            SPI_GETCLIENTAREAANIMATION,
            0,
            Some((&mut animations as *mut BOOL).cast()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        );
        (lock, instance, reduced || !animations.as_bool())
    };
    let _drop_apartment = prismglass_shelf::file_drag::Apartment::enter().ok();
    register(class, instance)?;
    register(LAYER_CLASS, instance)?;
    register(STILL_CLASS, instance)?;
    let owner = native(
        instance,
        &events,
        class,
        w!("PrismGlass 桌面"),
        RECT::default(),
        WINDOW_EX_STYLE(0),
    )?;
    let preferred_adapter = if verify == Verification::Isolated {
        None
    } else {
        Graphics::preferred_display_adapter(internal_only)
    };
    let graphics = Rc::new(Graphics::for_display(preferred_adapter)?);
    println!(
        "PrismGlass native desktop · {} · Direct2D/DirectWrite · DirectComposition",
        graphics.backend
    );
    let appearance = crate::appearance::Appearance::load(&data_root)?;
    let theme = requested_theme.unwrap_or_else(|| appearance.theme());
    dock_settings_ui::set_theme(theme);
    let reduced = reduced || appearance.reduced;
    let backdrop = graphics.initial_backdrop(theme, fixture_wallpaper)?;
    let tray = if verify == Verification::None {
        Tray::new(owner.0).ok()
    } else {
        None
    };
    let integrations = crate::local_tools::LocalTools::restore(&data_root);
    let island = Island::with_lyric_settings(&data_root);
    let window_recovery = Recovery::default();
    let desktop_icons = DesktopIcons::new(window_recovery.clone());
    let calculator = Calculator::load(&data_root);
    let mut side_data = SidebarData::default();
    side_data.sample = internal_only && fixture_wallpaper
        && std::env::var("PRISMGLASS_SIDEBAR_QA").as_deref() == Ok("1")
        && data_root.file_name().and_then(|s| s.to_str())
            .is_some_and(|s| s.starts_with("sidebar-qa-"));
    side_data.calculator = calculator.view(false);
    let mut host = Host {
        instance,
        events: &events,
        display_notification: unsafe {
            RegisterPowerSettingNotification(
                HANDLE(owner.0.0),
                &GUID_CONSOLE_DISPLAY_STATE,
                DEVICE_NOTIFY_WINDOW_HANDLE,
            )
            .ok()
        },
        display_awake: true,
        owner,
        live_backdrop: LiveBackdrop::default(),
        graphics,
        screens: Vec::new(),
        backdrop,
        data_root,
        fixture_wallpaper,
        fixture_mouse_messages: fixture_wallpaper
            && internal_only
            && std::env::var_os("PRISMGLASS_PRESENTATION_TRACE").is_some()
            && std::env::var_os("PRISMGLASS_TEST_MOUSE_MESSAGES").is_some(),
        fixture_cursor: None,
        internal_only,
        reduced,
        force_reduced,
        appearance,
        side_data,
        calculator,
        calculator_focus: None,
        calculator_write: None,
        next_side_read: Instant::now(),
        integrations,
        hero_key: None,
        hero_next: Instant::now(),
        settings_owner: None,
        workspace: None,
        launcher_hotkey: workspace::Hotkey::default(),
        theme,
        time: clock().0,
        timer: FrameClock::new(),
        tools: Tools::default(),
        window_recovery,
        desktop_icons,
        dock_apps: Rc::default(),
        dock_scan_due: Instant::now(),
        recycle_has_items: false,
        recycle_read: None,
        recycle_due: Instant::now(),
        island,
        shell_registered: false,
        last_notice: None,
        rim_started: None,
        updates: Updates::default(),
        tray,
        signaled: false,
        verifying: u8::from(verify != Verification::None),
        verification_deadline: Instant::now() + Duration::from_secs(
            if verify==Verification::Isolated && std::env::var_os("PRISMGLASS_SIDEBAR_CAPTURE_DIR").is_some() { 18 } else { 12 }
        ),
        verification: verify,
        click_checks: 0,
        baseline: Vec::new(),
        app_center_probe: shortcut_probe.clone(),
        shortcut_probe,
        started,
    };
    host.sync_motion()?;
    host.reconcile()?;
    if host.side_data.sample {
        std::fs::write(host.data_root.join("sidebar-qa-ready.txt"), "1")?;
        std::fs::write(host.data_root.join("sidebar-qa-no-app-scan.txt"), "1")?;
    }
    if verify == Verification::None {
        host.register_launcher_hotkey();
        host.tools.configure_stage(&host.appearance.data)?;
        if host.appearance.data["stageManager"] == true && !host.screens.is_empty() {
            let index = host.screens.iter().position(|s| s.display.primary).unwrap_or(0);
            host.command(index,8)?;
        }
        host.tools.recover_pointer_theme(&host.data_root)?;
        if host.appearance.pointer != crate::addons::PointerTheme::Windows {
            host.tools.set_pointer_theme(
                &host.data_root,
                host.appearance.pointer,
                host.appearance.pointer_size,
            )?;
        }
        if let Err(error) = host.tools.restore_shelf(&host.data_root) {
            eprintln!("截图晾绳启动失败 · {error}");
        }
    }
    if let Err(error) =
        host.tools
            .restore_widgets(host.owner.0, &host.data_root, host.theme, host.reduced)
    {
        eprintln!("Cannot restore desktop widgets · {error}");
    }
    for screen in &host.screens {
        screen.cover.as_ref().unwrap().show()?;
    }
    let mut msg = MSG::default();
    loop {
        let tick = host.timer.wait()?;
        // Check input even when the frame timer is already signaled.
        if unsafe { PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE) }.as_bool() {
            if msg.message == WM_QUIT {
                break;
            }
            if !host.surface_key(&msg)? && !host.calculator_message(&msg)? && !host.tools.handles(&msg) {
                unsafe {
                    let _ = TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
            }
        }
        if tick {
            events.borrow_mut().push(Event::Tick);
        }
        for event in events.take() {
            let startup = matches!(event, Event::Tick | Event::Topology(_));
            if let Err(error) = host.input(event) {
                if startup {
                    return Err(error);
                }
                let message: Vec<_> = error.to_string().encode_utf16().chain([0]).collect();
                unsafe {
                    MessageBoxW(
                        None,
                        PCWSTR(message.as_ptr()),
                        w!("PrismGlass"),
                        MB_OK | MB_ICONERROR,
                    );
                }
            }
        }
    }
    drop(host);
    drop(lock);
    Ok(())
}
