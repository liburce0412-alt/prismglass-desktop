mod art;
mod backdrop;
mod canvas;
mod draw;
mod manager;
mod personal;
mod platform;
use backdrop::Surface;

use std::{
    cell::RefCell,
    collections::{BTreeMap, VecDeque},
    ffi::OsStr,
    fs, io,
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicIsize, Ordering},
        mpsc,
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

use chrono::NaiveDate;
use prismglass_display::chrome;
use windows::{
    Win32::{
        Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM},
        Graphics::Gdi::*,
        System::{
            Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize},
            LibraryLoader::GetModuleHandleW,
            SystemInformation::GetLocalTime,
        },
        UI::{
            Controls::DRAWITEMSTRUCT,
            HiDpi::{
                DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetDpiForWindow,
                SetThreadDpiAwarenessContext,
            },
            Input::KeyboardAndMouse::{ReleaseCapture, SetCapture, SetFocus, VK_ESCAPE, VK_RETURN},
            WindowsAndMessaging::*,
        },
    },
    core::{PCWSTR, w},
};

#[cfg(test)]
use crate::model::Task;
use crate::{
    Daylight, Theme, WidgetKind as Kind, WidgetSettings,
    model::{Layout, State, cadence, illumination, parse_date, valid_title},
};
use canvas::{Canvas, Raster, error};
use draw::{Frame, Media, Metrics};
pub use platform::{clipboard_history as open_clipboard_history, pick_photos as choose_widget_photos};
use platform::{Artwork, SystemReader, now, wide};

const CLASS: PCWSTR = w!("PrismGlassNativeWidget");
const ROUTE: u32 = WM_APP + 91;
const STOP: u32 = WM_APP + 92;
const TICK: usize = 1;
const TOGGLE_BASE: usize = 200;
const AUTO_HIDE_BASE: usize = 300;
const INPUT_SAVE: usize = 700;
const MOON: &[u8] =
    include_bytes!("../../../rainmeter/PrismGlass/@Resources/AmbientArt/lunar-near-side.jpg");
const ORB: &[u8] =
    include_bytes!("../../../rainmeter/PrismGlass/@Resources/AmbientArt/aurora-orb.png");
const BONSAI_ART: &[u8] = include_bytes!("../assets/bonsai.png");
const PHOTO_SCENE: &[u8] =
    include_bytes!("../../../src/LiquidDesktop/companion-web/companion-scene.jpg");
const WEATHER_ATLAS: &[u8] = include_bytes!("../../../src/LiquidDesktop/weather-scenes.png");

pub struct WidgetOptions {
    pub data_dir: PathBuf,
    /// `None` uses all monitors. An empty rectangle suspends desktop presentation.
    pub display_scope: Option<RECT>,
    /// Desktop renderer notification window. Standalone probes use local glass.
    pub renderer: Option<isize>,
    #[cfg(test)]
    media_source: Option<String>,
    #[cfg(test)]
    lifecycle_fixture: bool,
    #[cfg(test)]
    desktop: Option<isize>,
    pub weather_action: Option<Box<dyn Fn() + Send>>,
    pub open_rail: Option<Box<dyn Fn(Kind, POINT) + Send>>,
    pub weather_visibility: Option<Box<dyn Fn(bool) + Send>>,
    pub capture_action: Option<Box<dyn Fn() + Send>>,
}

impl WidgetOptions {
    pub fn new(data_dir: PathBuf) -> Self {
        Self {
            data_dir,
            display_scope: None,
            renderer: None,
            #[cfg(test)]
            media_source: None,
            #[cfg(test)]
            lifecycle_fixture: false,
            #[cfg(test)]
            desktop: None,
            weather_action: None,
            open_rail: None,
            weather_visibility: None,
            capture_action: None,
        }
    }
}

#[derive(Clone, Copy)]
pub enum FocusAction {
    Toggle,
    Reset,
    Preset(u32),
    Start(u32),
}

pub enum SidebarAction {
    SaveNote {
        previous: String,
        text: String,
    },
    AddTask(String),
    CompleteTask(String),
    ToggleTask {
        index: usize,
        expected: Vec<(String, bool)>,
    },
    RemoveTask {
        index: usize,
        expected: Vec<(String, bool)>,
    },
    AddLink {
        title: String,
        url: String,
    },
    EditLink {
        index: usize,
        previous_title: String,
        previous_url: String,
        title: String,
        url: String,
    },
    OpenLink(String),
    OpenLinkAt {
        index: usize,
        title: String,
        url: String,
    },
    RemoveLink {
        index: usize,
        title: String,
        url: String,
    },
    RestoreLink {
        title: String,
        url: String,
    },
    SaveDate {
        title: String,
        date: String,
    },
    Water,
}

pub enum PhotoChange {
    Add(Vec<PathBuf>),
    Replace(Kind, PathBuf),
    Remove(Kind),
}

/// The widget owner publishes only after decoding and a successful commit.
pub type PhotoResult = io::Result<Option<String>>;

enum Command {
    Backdrops,
    Manager,
    Focus(FocusAction),
    Sidebar(SidebarAction, Instant, mpsc::SyncSender<io::Result<()>>),
    Personal(personal::Page),
    Show(Kind),
    Toggle(Kind),
    #[cfg(test)]
    Lifecycle(bool, Kind, mpsc::SyncSender<io::Result<()>>),
    ToggleAutoHide(Kind),
    LockLayout(bool),
    Settings {
        expected: Option<WidgetSettings>,
        visible: Option<Vec<Kind>>,
        auto_hide: Option<Vec<Kind>>,
        layout_locked: Option<bool>,
        saved: mpsc::SyncSender<io::Result<()>>,
    },
    Daylight(Option<Daylight>),
    Weather(Option<crate::WeatherTile>),
    DisplayScope(Option<RECT>),
    Theme(Theme),
    Motion(bool),
    Photo(Kind, PathBuf),
    RemovePhoto(Kind),
    ManagePhotos(PhotoChange, mpsc::SyncSender<PhotoResult>),
    Media(Option<(Media, Artwork)>),
}

pub use personal::Page as PersonalPage;

#[derive(Default)]
struct Bus {
    window: AtomicIsize,
    dark: AtomicBool,
    backdrops: backdrop::Exchange,
    commands: Mutex<VecDeque<Command>>,
    #[cfg(test)]
    frames: Mutex<BTreeMap<Kind, (isize, u32)>>,
    #[cfg(test)]
    media: Mutex<Option<(Media, bool)>>,
    #[cfg(test)]
    personal: AtomicIsize,
    #[cfg(test)]
    personal_paints: AtomicIsize,
}

impl Bus {
    fn post(&self, command: Command) -> io::Result<()> {
        let mut queue = self.commands.lock().map_err(error)?;
        let window = self.window.load(Ordering::Acquire);
        if window == 0 {
            return Err(io::Error::other("桌面组件宿主已关闭"));
        }
        queue.push_back(command);
        if let Err(e) =
            unsafe { PostMessageW(Some(HWND(window as _)), ROUTE, WPARAM(0), LPARAM(0)) }
        {
            queue.pop_back();
            return Err(error(e));
        }
        Ok(())
    }
}

pub struct WidgetHandle {
    bus: Arc<Bus>,
    thread: Option<JoinHandle<()>>,
}

impl WidgetHandle {
    /// The manager can change the widget theme independently of the desktop.
    pub fn dark(&self) -> bool {
        self.bus.dark.load(Ordering::Acquire)
    }

    pub fn show_manager(&self) -> io::Result<()> {
        self.bus.post(Command::Manager)
    }
    pub fn focus_action(&self, action: FocusAction) -> io::Result<()> {
        self.bus.post(Command::Focus(action))
    }
    pub fn sidebar_action(&self, action: SidebarAction) -> io::Result<()> {
        self.confirm(|reply| Command::Sidebar(action, Instant::now(), reply))
    }
    pub fn show_personal(&self) -> io::Result<()> {
        self.open_personal(PersonalPage::Notes)
    }
    pub fn open_personal(&self, page: PersonalPage) -> io::Result<()> {
        self.bus.post(Command::Personal(page))
    }
    pub fn show_widget(&self, kind: Kind) -> io::Result<()> {
        self.bus.post(Command::Show(kind))
    }
    pub fn toggle(&self, kind: Kind) -> io::Result<()> {
        self.bus.post(Command::Toggle(kind))
    }
    pub fn toggle_auto_hide(&self, kind: Kind) -> io::Result<()> {
        self.bus.post(Command::ToggleAutoHide(kind))
    }
    pub fn set_layout_locked(&self, value: bool) -> io::Result<()> {
        self.bus.post(Command::LockLayout(value))
    }
    /// Waits for the one atomic settings write. All HWND operations follow the
    /// acknowledgement so a settings window cannot block a widget callback.
    pub fn apply_settings(
        &self,
        visible: Option<Vec<Kind>>,
        auto_hide: Option<Vec<Kind>>,
        layout_locked: Option<bool>,
    ) -> io::Result<()> {
        self.settings(None, visible, auto_hide, layout_locked)
    }

    /// Compare the published workbench settings on the widget owner before saving.
    pub fn apply_settings_if_current(
        &self,
        expected: WidgetSettings,
        visible: Option<Vec<Kind>>,
        auto_hide: Option<Vec<Kind>>,
        layout_locked: Option<bool>,
    ) -> io::Result<()> {
        self.settings(Some(expected), visible, auto_hide, layout_locked)
    }

    fn settings(
        &self,
        expected: Option<WidgetSettings>,
        visible: Option<Vec<Kind>>,
        auto_hide: Option<Vec<Kind>>,
        layout_locked: Option<bool>,
    ) -> io::Result<()> {
        self.confirm(|saved| Command::Settings {
            expected,
            visible,
            auto_hide,
            layout_locked,
            saved,
        })
    }

    fn confirm(
        &self,
        make: impl FnOnce(mpsc::SyncSender<io::Result<()>>) -> Command,
    ) -> io::Result<()> {
        if self
            .thread
            .as_ref()
            .is_some_and(|host| host.thread().id() == thread::current().id())
        {
            return Err(io::Error::new(
                io::ErrorKind::WouldBlock,
                "组件线程不能等待自身",
            ));
        }
        let (saved, receive) = mpsc::sync_channel(1);
        self.bus.post(make(saved))?;
        receive
            .recv_timeout(Duration::from_secs(2))
            .map_err(|e| match e {
                mpsc::RecvTimeoutError::Timeout => {
                    io::Error::new(io::ErrorKind::TimedOut, "组件尚未确认，请核对当前状态")
                }
                mpsc::RecvTimeoutError::Disconnected => io::Error::other("桌面组件宿主已关闭"),
            })?
    }
    pub fn close(&self) -> io::Result<()> {
        let hwnd = self.bus.window.load(Ordering::Acquire);
        if hwnd == 0 {
            return Ok(());
        }
        unsafe { PostMessageW(Some(HWND(hwnd as _)), STOP, WPARAM(0), LPARAM(0)) }.map_err(error)
    }
    pub fn set_daylight(&self, value: Option<Daylight>) -> io::Result<()> {
        self.bus.post(Command::Daylight(value))
    }
    pub fn set_weather(&self, value: Option<crate::WeatherTile>) -> io::Result<()> {
        self.bus.post(Command::Weather(value))
    }
    pub fn set_display_scope(&self, value: Option<RECT>) -> io::Result<()> {
        self.bus.post(Command::DisplayScope(value))
    }
    pub fn set_theme(&self, value: Theme) -> io::Result<()> {
        self.bus.post(Command::Theme(value))
    }
    pub fn set_reduced_motion(&self, value: bool) -> io::Result<()> {
        self.bus.post(Command::Motion(value))
    }
    pub fn import_photo(&self, slot: Kind, path: PathBuf) -> io::Result<()> {
        if slot.photo().is_none() {
            return Err(io::Error::other("请选择照片组件"));
        }
        self.bus.post(Command::Photo(slot, path))
    }
    pub fn remove_photo(&self, slot: Kind) -> io::Result<()> {
        if slot.photo().is_none() {
            return Err(io::Error::other("请选择照片组件"));
        }
        self.bus.post(Command::RemovePhoto(slot))
    }
    pub fn change_photos(&self, change: PhotoChange) -> io::Result<mpsc::Receiver<PhotoResult>> {
        let (done, receive) = mpsc::sync_channel(1);
        self.bus.post(Command::ManagePhotos(change, done))?;
        Ok(receive)
    }

    pub fn wait(mut self) -> thread::Result<()> {
        self.thread.take().map_or(Ok(()), JoinHandle::join)
    }
}

impl Drop for WidgetHandle {
    fn drop(&mut self) {
        if let Some(thread) = self.thread.take() {
            let _ = self.close();
            let _ = thread.join();
        }
    }
}

pub fn start(options: WidgetOptions) -> io::Result<WidgetHandle> {
    let bus = Arc::new(Bus::default());
    let copy = bus.clone();
    let (send, receive) = mpsc::sync_channel(1);
    let thread = thread::Builder::new()
        .name("PrismGlass desktop widgets".to_owned())
        .spawn(move || {
            let errors = send.clone();
            if let Err(error) = run(options, copy.clone(), send) {
                let _ = errors.send(Err(error));
            }
            copy.window.store(0, Ordering::Release);
        })?;
    receive.recv().map_err(error)??;
    Ok(WidgetHandle {
        bus,
        thread: Some(thread),
    })
}

struct Apartment;
impl Drop for Apartment {
    fn drop(&mut self) {
        unsafe {
            CoUninitialize();
        }
    }
}

fn run(
    options: WidgetOptions,
    bus: Arc<Bus>,
    ready: mpsc::SyncSender<io::Result<()>>,
) -> io::Result<()> {
    // A widget thread otherwise inherits the process startup desktop, even
    // when its renderer belongs to a different, private desktop. Only follow
    // a live renderer in our process, before COM or any HWND is initialized.
    if let Some(owner) = options.renderer {
        use windows::Win32::System::{
            StationsAndDesktops::{GetThreadDesktop, SetThreadDesktop},
            Threading::GetCurrentThreadId,
        };
        unsafe {
            let mut pid = 0;
            let thread = GetWindowThreadProcessId(HWND(owner as _), Some(&mut pid));
            if thread == 0 || pid != std::process::id() {
                return Err(io::Error::other("组件渲染窗口不属于当前进程"));
            }
            let target = GetThreadDesktop(thread).map_err(error)?;
            if GetThreadDesktop(GetCurrentThreadId()).map_err(error)? != target {
                SetThreadDesktop(target).map_err(error)?;
            }
        }
    }
    #[cfg(test)]
    if let Some(desktop) = options.desktop {
        // Non-input desktops never receive IME events. A new MsCtfMonitor
        // on each private desktop can otherwise block teardown of the last
        // widget in a sequence of tests. Zero targets this test thread only.
        #[link(name = "imm32")]
        unsafe extern "system" {
            fn ImmDisableIME(thread_id: u32) -> windows::core::BOOL;
        }
        unsafe {
            windows::Win32::System::StationsAndDesktops::SetThreadDesktop(
                windows::Win32::System::StationsAndDesktops::HDESK(desktop as _),
            )
            .map_err(error)?;
            let _ = ImmDisableIME(0);
        }
    }
    unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }
        .ok()
        .map_err(error)?;
    let _apartment = Apartment;
    unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    let instance = HINSTANCE(unsafe { GetModuleHandleW(None) }.map_err(error)?.0);
    let class = WNDCLASSW {
        hCursor: unsafe { LoadCursorW(None, IDC_ARROW) }.map_err(error)?,
        style: CS_DBLCLKS,
        hInstance: instance,
        lpszClassName: CLASS,
        lpfnWndProc: Some(window_proc),
        ..Default::default()
    };
    if unsafe { RegisterClassW(&class) } == 0
        && io::Error::last_os_error().raw_os_error() != Some(1410)
    {
        return Err(io::Error::last_os_error());
    }
    let mut host = Box::new(RefCell::new(Host::new(options, bus.clone(), instance)?));
    let owner = &mut *host as *mut RefCell<Host>;
    host.borrow_mut().context = owner;
    let root = Box::new(Context {
        host: owner,
        kind: None,
    });
    let manager = unsafe {
        CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_CONTROLPARENT,
            CLASS,
            w!("PrismGlass 桌面组件"),
            WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            574,
            481,
            None,
            None,
            Some(instance),
            Some((&*root as *const Context).cast()),
        )
    }
    .map_err(error)?;
    {
        let mut host = host.borrow_mut();
        host.manager = manager;
        if let Err(error) = chrome::attach(manager, host.state.data.theme == Theme::Astro)
            .map_err(error)
            .and_then(|()| size_dialog(manager, host.display_scope, manager::DESIGN))
            .and_then(|()| host.manager_controls())
        {
            let _ = unsafe { DestroyWindow(manager) };
            return Err(error);
        }
        chrome::set_header_height(manager, 44);
        chrome::set_drag_height(manager, 66);
        bus.window.store(manager.0 as isize, Ordering::Release);
        let active: Vec<_> = host
            .state
            .data
            .layouts
            .iter()
            .filter(|(_, l)| l.visible)
            .map(|(&k, _)| k)
            .collect();
        for kind in active {
            if let Err(error) = host.show(kind) {
                notice(manager, &error);
            }
        }
        if host.watches_coverage() {
            host.sync_coverage();
        }
        host.schedule();
    }
    // WM_PAINT needs to borrow Host again. Release the restore borrow before
    // updating each visible card and acknowledging the desktop's first frame.
    let restored: Vec<_> = host
        .borrow()
        .views
        .values()
        .filter(|v| v.visible)
        .map(|v| v.hwnd)
        .collect();
    for window in restored {
        let _ = unsafe { UpdateWindow(window) };
    }
    ready.send(Ok(())).map_err(error)?;
    let mut message = MSG::default();
    while unsafe { GetMessageW(&mut message, None, 0, 0) }.0 > 0 {
        let panel = host.borrow().personal.as_ref().map(|p| p.hwnd);
        let dialog = [Some(manager), panel]
            .into_iter()
            .flatten()
            .find(|&window| {
                message.hwnd == window || unsafe { IsChild(window, message.hwnd) }.as_bool()
            });
        if dialog.is_none_or(|window| !unsafe { IsDialogMessageW(window, &message) }.as_bool()) {
            unsafe {
                let _ = TranslateMessage(&message);
                DispatchMessageW(&message);
            }
        }
    }
    bus.window.store(0, Ordering::Release);
    let mut state = host.borrow_mut();
    if let Some(visible) = &state.weather_visibility {
        visible(false);
    }
    state.personal.take();
    for (_, view) in std::mem::take(&mut state.views) {
        let _ = unsafe { DestroyWindow(view.hwnd) };
    }
    let _ = unsafe { DestroyWindow(manager) };
    art::release();
    state.state.save()?;
    Ok(())
}

struct Context {
    host: *mut RefCell<Host>,
    kind: Option<Kind>,
}
struct View {
    hwnd: HWND,
    _message_data: Box<Context>,
    last: Instant,
    elapsed: f64,
    visible: bool,
    calendar_key: u32,
    #[cfg(test)]
    paints: u32,
}
struct Drag {
    kind: Kind,
    start: POINT,
    window: RECT,
    moved: bool,
}
struct Input {
    kind: Kind,
    edit: HWND,
    button: HWND,
}

struct Host {
    state: State,
    open_rail: Option<Box<dyn Fn(Kind, POINT) + Send>>,
    renderer: Option<isize>,
    backdrops: BTreeMap<Surface, Raster>,
    bus: Arc<Bus>,
    context: *mut RefCell<Host>,
    instance: HINSTANCE,
    manager: HWND,
    personal: Option<personal::Panel>,
    display_scope: Option<RECT>,
    scoped_layouts: BTreeMap<Kind, Layout>,
    resume_manager: bool,
    resume_personal: bool,
    pending_personal: Option<PersonalPage>,
    views: BTreeMap<Kind, View>,
    buttons: Vec<HWND>,
    coverage_at: Option<Instant>,
    drag: Option<Drag>,
    input: Option<Input>,
    date_offset: i32,
    bonsai_motion: Option<Instant>,
    photos: BTreeMap<Kind, Raster>,
    photo_scene: Option<Raster>,
    weather_atlas: Option<Raster>,
    weather: Option<crate::WeatherTile>,
    bonsai_art: Option<Raster>,
    moon_source: Option<Raster>,
    moon_image: Option<Raster>,
    moon_hour: u64,
    moon_value: (f64, bool),
    orb: Vec<Raster>,
    daylight: Option<Daylight>,
    metrics: Metrics,
    reader: SystemReader,
    read_at: u64,
    media: Option<Media>,
    media_cover: Option<Raster>,
    media_cover_at: u64,
    #[cfg(test)]
    lifecycle_fixture: bool,
    media_source: Option<String>,
    media_busy: bool,
    media_toggle: bool,
    media_at: u64,
    volume: Option<u8>,
    weather_action: Option<Box<dyn Fn() + Send>>,
    weather_visibility: Option<Box<dyn Fn(bool) + Send>>,
    capture_action: Option<Box<dyn Fn() + Send>>,
}

impl Host {
    fn new(options: WidgetOptions, bus: Arc<Bus>, instance: HINSTANCE) -> io::Result<Self> {
        let mut state = State::open(&options.data_dir)?;
        bus.dark
            .store(state.data.theme == Theme::Astro, Ordering::Release);
        let time = now();
        let elapsed = state.data.focus.tick(time)
            | state.data.hourglass.tick(time)
            | state.data.tide.tick(time);
        if state.data.garden.credit(state.data.focus.completed()) || elapsed {
            state.save()?;
        }
        Ok(Self {
            state,
            open_rail: options.open_rail,
            renderer: options.renderer,
            backdrops: BTreeMap::new(),
            bus,
            context: std::ptr::null_mut(),
            instance,
            manager: HWND::default(),
            personal: None,
            display_scope: options.display_scope,
            scoped_layouts: BTreeMap::new(),
            resume_manager: false,
            resume_personal: false,
            pending_personal: None,
            views: BTreeMap::new(),
            buttons: vec![],
            coverage_at: None,
            drag: None,
            input: None,
            date_offset: 0,
            bonsai_motion: None,
            photos: BTreeMap::new(),
            photo_scene: None,
            weather_atlas: None,
            weather: None,
            bonsai_art: None,
            moon_source: None,
            moon_image: None,
            moon_hour: u64::MAX,
            moon_value: (0.0, false),
            orb: vec![],
            daylight: None,
            metrics: Metrics::default(),
            reader: SystemReader::default(),
            read_at: 0,
            media: None,
            media_cover: None,
            media_cover_at: 0,
            #[cfg(test)]
            lifecycle_fixture: options.lifecycle_fixture,
            media_source: {
                #[cfg(test)]
                {
                    options.media_source
                }
                #[cfg(not(test))]
                {
                    None
                }
            },
            media_busy: false,
            media_toggle: false,
            media_at: 0,
            volume: None,
            weather_action: options.weather_action,
            weather_visibility: options.weather_visibility,
            capture_action: options.capture_action,
        })
    }

    fn visible(&self, kind: Kind) -> bool {
        self.views.get(&kind).is_some_and(|view| view.visible)
    }

    fn enabled(&self, kind: Kind) -> bool {
        self.state
            .data
            .layouts
            .get(&kind)
            .is_some_and(|layout| layout.visible)
    }

    fn saved_layout(&self, kind: Kind) -> Layout {
        self.state
            .data
            .layouts
            .get(&kind)
            .copied()
            .unwrap_or_else(|| default_layout(kind, None))
    }

    fn layout(&self, kind: Kind) -> Layout {
        if let Some(bounds) = self.display_scope.filter(|bounds| !empty(*bounds)) {
            if let Some(&layout) = self.scoped_layouts.get(&kind) {
                return layout;
            }
            let mut layout = self.saved_layout(kind);
            if !contains(
                bounds,
                POINT {
                    x: layout.x,
                    y: layout.y,
                },
            ) {
                let fallback = default_layout(kind, Some(bounds));
                (layout.x, layout.y) = (fallback.x, fallback.y);
            }
            layout
        } else {
            self.saved_layout(kind)
        }
    }

    fn store_geometry(&mut self, kind: Kind, layout: Layout) {
        if self.display_scope.is_some() {
            self.scoped_layouts.insert(kind, layout);
        } else {
            self.state.data.layouts.insert(kind, layout);
        }
    }

    fn show(&mut self, kind: Kind) -> io::Result<()> {
        let mut saved = self.saved_layout(kind);
        saved.visible = true;
        if self.display_scope.is_some_and(empty) {
            self.state.data.layouts.insert(kind, saved);
            return Ok(());
        }
        let mut layout = self.layout(kind);
        let check = RECT {
            left: layout.x,
            top: layout.y,
            right: layout.x.saturating_add(25),
            bottom: layout.y.saturating_add(25),
        };
        if self.display_scope.is_none()
            && unsafe { MonitorFromRect(&check, MONITOR_DEFAULTTONULL) }.is_invalid()
        {
            let fallback = default_layout(kind, None);
            (layout.x, layout.y) = (fallback.x, fallback.y);
        }
        layout.visible = true;
        if !self.views.contains_key(&kind) {
            let name = wide(&format!("PrismGlass {}", kind.title()));
            let ctx = Box::new(Context {
                host: self.context,
                kind: Some(kind),
            });
            let (width, height) = kind.size();
            // Keep photo pixels, album artwork, and the forecast illustration at full opacity.
            // The other cards transmit the actual desktop beneath their coloured glass.
            let opacity = match kind {
                _ if self.renderer.is_some() => 255,
                Kind::System | Kind::DigitalClock | Kind::Battery => 207,
                Kind::Bonsai | Kind::Tide | Kind::Orrery => 235,
                Kind::Weather | Kind::Music => 255,
                kind if kind.photo().is_some() => 255,
                _ => 224,
            };
            let hwnd = unsafe {
                CreateWindowExW(
                    if opacity < 255 {
                        WS_EX_TOOLWINDOW | WS_EX_LAYERED
                    } else {
                        WS_EX_TOOLWINDOW
                    },
                    CLASS,
                    PCWSTR(name.as_ptr()),
                    WS_POPUP | WS_CLIPCHILDREN,
                    layout.x,
                    layout.y,
                    width,
                    height,
                    None,
                    None,
                    Some(self.instance),
                    Some((&*ctx as *const Context).cast()),
                )
            }
            .map_err(error)?;
            if opacity < 255 && kind != Kind::System {
                let _ = unsafe {
                    SetLayeredWindowAttributes(hwnd, Default::default(), opacity, LWA_ALPHA)
                };
            }
            self.views.insert(
                kind,
                View {
                    hwnd,
                    _message_data: ctx,
                    last: Instant::now(),
                    elapsed: 0.0,
                    visible: false,
                    calendar_key: day_key(),
                    #[cfg(test)]
                    paints: 0,
                },
            );
        }
        self.load_assets(kind)?;
        let hwnd = self.views[&kind].hwnd;
        resize(hwnd, self.logical_size(kind), layout, self.display_scope)?;
        self.state.data.layouts.insert(kind, saved);
        self.store_geometry(kind, layout);
        let view = self.views.get_mut(&kind).expect("created widget");
        view.visible = true;
        view.last = Instant::now();
        view.calendar_key = day_key();
        unsafe {
            let _ = ShowWindow(hwnd, SW_SHOWNA);
        }
        self.track(Surface::Card(kind), hwnd);
        if kind == Kind::Battery || kind == Kind::System {
            self.sample(now());
        }
        if kind == Kind::Music && self.platform_sources_enabled() {
            self.volume = platform::volume(0).ok();
            self.query_media(false);
        }
        if matches!(kind, Kind::Weather | Kind::SunPath) {
            if let Some(visible) = &self.weather_visibility {
                visible(true);
            }
        }
        changed(hwnd);
        Ok(())
    }

    fn toggle(&mut self, kind: Kind) -> io::Result<()> {
        if self.enabled(kind) {
            // Keep the HWND visible if its saved setting cannot be replaced.
            self.state.edit(|data| {
                if let Some(layout) = data.layouts.get_mut(&kind) {
                    layout.visible = false;
                }
                if kind == Kind::Tide && data.tide.running() {
                    data.tide.toggle(now());
                }
                Ok(())
            })?;
            self.hide(kind);
        } else {
            let previous = self.state.data.clone();
            if let Err(error) = self.show(kind).and_then(|()| self.state.save()) {
                self.hide(kind);
                self.state.data = previous;
                self.schedule();
                return Err(error);
            }
        }
        self.update_manager();
        self.schedule();
        Ok(())
    }

    fn hide(&mut self, kind: Kind) {
        self.release_backdrop(Surface::Card(kind));
        if self.input.as_ref().is_some_and(|input| input.kind == kind) {
            self.discard_input();
        }
        if let Some(view) = self.views.get_mut(&kind) {
            view.visible = false;
            unsafe {
                let _ = ShowWindow(view.hwnd, SW_HIDE);
            }
        }
        if let Some(layout) = self.state.data.layouts.get_mut(&kind) {
            layout.visible = false;
        }
        if kind == Kind::Tide && self.state.data.tide.running() {
            self.state.data.tide.toggle(now());
        }
        if kind == Kind::Bonsai {
            self.bonsai_motion = None;
        }
        if matches!(kind, Kind::Weather | Kind::SunPath) {
            if let Some(visible) = &self.weather_visibility {
                visible(self.visible(Kind::Weather) || self.visible(Kind::SunPath));
            }
        }
        if kind == Kind::Music {
            self.media = None;
            self.media_cover = None;
            self.media_cover_at = 0;
            self.media_toggle = false;
            self.volume = None;
        }
    }

    fn load_assets(&mut self, kind: Kind) -> io::Result<()> {
        if kind == Kind::Weather && self.weather_atlas.is_none() {
            self.weather_atlas = Raster::decode(WEATHER_ATLAS, 1254).ok();
        }
        if kind == Kind::Bonsai && self.bonsai_art.is_none() {
            self.bonsai_art = Raster::decode(BONSAI_ART, 402).ok();
        }
        if kind == Kind::Moon && self.moon_source.is_none() {
            self.moon_source = Some(Raster::decode(MOON, 224)?);
            self.refresh_moon(now());
        }
        if kind == Kind::BreathingOrb && self.orb.is_empty() {
            let base = Raster::decode(ORB, 420)?;
            let evening = base.tinted(255, 208, 226)?;
            let sky = base.tinted(198, 255, 232)?;
            self.orb = vec![base, evening, sky];
        }
        if kind.photo().is_some() && !self.photos.contains_key(&kind) {
            if self.photo_scene.is_none() {
                self.photo_scene = Raster::decode(PHOTO_SCENE, 600).ok();
            }
            let path = self.state.photo(kind);
            if path.try_exists()? {
                let (_, image) = platform::photo_file(&path)?;
                self.photos.insert(kind, image);
            }
        }
        Ok(())
    }

    fn refresh_moon(&mut self, time: u64) -> bool {
        if self.moon_hour == time / 3_600_000 {
            return false;
        }
        self.moon_hour = time / 3_600_000;
        self.moon_value = illumination(time as f64 / 1000.0);
        self.moon_image = self
            .moon_source
            .as_ref()
            .and_then(|image| image.moon(self.moon_value.0, self.moon_value.1).ok());
        true
    }

    fn platform_sources_enabled(&self) -> bool {
        #[cfg(test)]
        if self.lifecycle_fixture {
            return false;
        }
        true
    }

    fn sample(&mut self, time: u64) {
        self.read_at = time;
        if self.platform_sources_enabled() {
            let (system, battery) = (self.visible(Kind::System), self.visible(Kind::Battery));
            self.reader.read(&mut self.metrics, time, system, battery);
        }
    }

    fn query_media(&mut self, toggle: bool) {
        self.media_toggle ^= toggle;
        if self.media_busy {
            return;
        }
        self.media_at = now();
        let bus = self.bus.clone();
        let previous = self.media.clone();
        let retry_cover = self.media_cover.is_none()
            && self.media_at.saturating_sub(self.media_cover_at) >= 10_000;
        let source = self.media_source.clone();
        let toggle = std::mem::take(&mut self.media_toggle);
        self.media_busy = thread::Builder::new()
            .name("PrismGlass media session".to_owned())
            .spawn(move || {
                let result =
                    platform::media(toggle, previous.as_ref(), retry_cover, source.as_deref());
                let _ = bus.post(Command::Media(result));
            })
            .is_ok();
    }

    fn update_media(&mut self, value: Option<(Media, Artwork)>) {
        self.media_busy = false;
        if !self.visible(Kind::Music) {
            return;
        }
        let mut repaint = false;
        if let Some((next, art)) = value {
            if let Artwork::Replace(bytes) = art {
                self.media_cover_at = now();
                let cover = bytes.and_then(|bytes| Raster::decode(&bytes, 160).ok());
                repaint |= cover.is_some() || self.media_cover.is_some();
                self.media_cover = cover;
            }
            repaint |= self.media.as_ref() != Some(&next);
            self.media = Some(next);
        } else {
            repaint |= self.media.take().is_some() || self.media_cover.is_some();
            self.media_cover = None;
        }
        #[cfg(test)]
        if let Ok(mut value) = self.bus.media.lock() {
            *value = self
                .media
                .clone()
                .map(|media| (media, self.media_cover.is_some()));
        }
        if repaint {
            self.repaint(Kind::Music);
        }
        if self.media_toggle {
            self.query_media(false);
        }
    }

    fn set_volume(&mut self, step: i8) -> io::Result<()> {
        let updated = platform::volume(step)?;
        if self.volume != Some(updated) {
            self.volume = Some(updated);
            self.repaint(Kind::Music);
        }
        Ok(())
    }

    fn volume_wheel(&mut self, hwnd: HWND, mut local: POINT, direction: i8) -> io::Result<()> {
        let bounds = client(hwnd);
        if direction == 0
            || self.volume.is_none()
            || bounds.right == 0
            || bounds.bottom == 0
            || !unsafe { ScreenToClient(hwnd, &mut local) }.as_bool()
        {
            return Ok(());
        }
        let (w, h) = Kind::Music.size();
        let x = f64::from(local.x) * f64::from(w) / f64::from(bounds.right);
        let y = f64::from(local.y) * f64::from(h) / f64::from(bounds.bottom);
        if (16.0..135.0).contains(&x) && (128.0..160.0).contains(&y) {
            self.set_volume(5 * direction)?;
        }
        Ok(())
    }

    fn schedule(&self) {
        let idle = self.state.data.focus.running() || self.state.data.hourglass.running();
        let min = self
            .views
            .iter()
            .filter_map(|(&kind, view)| cadence(kind, view.visible, &self.state.data))
            .chain(self.bonsai_motion.map(|_| 33))
            .chain(self.watches_coverage().then_some(250))
            .chain(
                self.weather
                    .as_ref()
                    .filter(|_| self.visible(Kind::Weather))
                    .and_then(|weather| weather.cadence(self.state.data.reduced_motion, now())),
            )
            .min();
        let interval = if idle {
            Some(min.unwrap_or(1000).min(1000))
        } else {
            min
        };
        unsafe {
            let _ = KillTimer(Some(self.manager), TICK);
            if let Some(ms) = interval {
                SetTimer(Some(self.manager), TICK, ms as u32, None);
            }
        }
    }

    fn tick(&mut self) {
        if self.watches_coverage()
            && self
                .coverage_at
                .is_none_or(|last| last.elapsed() >= Duration::from_millis(230))
        {
            self.sync_coverage();
        }
        let time = now();
        if self
            .weather
            .as_mut()
            .is_some_and(|weather| weather.freeze_if_expired(time))
        {
            self.repaint(Kind::Weather);
            self.repaint(Kind::SunPath);
            self.schedule();
        }
        let weather_animates = self.weather.as_ref().is_some_and(|weather| {
            weather.cadence(self.state.data.reduced_motion, time) == Some(33)
        });
        if let Some(start) = self.bonsai_motion {
            self.repaint(Kind::Bonsai);
            if start.elapsed() >= Duration::from_millis(1100) {
                self.bonsai_motion = None;
                self.schedule();
            }
        }
        let focus = self.state.data.focus.tick(time);
        if focus {
            self.state
                .data
                .garden
                .credit(self.state.data.focus.completed());
        }
        let hour = self.state.data.hourglass.tick(time);
        let tide = self.state.data.tide.tick(time);
        if focus || hour || tide {
            if let Err(error) = self.state.save() {
                notice(self.manager, &error);
            }
            if focus {
                self.repaint(Kind::Focus);
                self.repaint(Kind::Orrery);
                self.refresh_garden();
            }
            if hour {
                self.repaint(Kind::Hourglass);
            }
            if tide {
                self.repaint(Kind::Tide);
            }
            self.schedule();
        }
        if time.saturating_sub(self.read_at) >= 1000
            && (self.visible(Kind::System) || self.visible(Kind::Battery))
        {
            self.sample(time);
        }
        if time.saturating_sub(self.media_at) >= 2000
            && self.visible(Kind::Music)
            && self.platform_sources_enabled()
        {
            if !self.media_busy && self.set_volume(0).is_err() && self.volume.take().is_some() {
                self.repaint(Kind::Music);
            }
            self.query_media(false);
        }
        let moon_changed = self.visible(Kind::Moon) && self.refresh_moon(time);
        if moon_changed {
            self.repaint(Kind::Moon);
        }
        let today = day_key();
        for (&kind, view) in &mut self.views {
            let interval = if kind == Kind::Weather {
                (view.visible && weather_animates).then_some(33)
            } else {
                cadence(kind, view.visible, &self.state.data)
            };
            let Some(ms) = interval else {
                continue;
            };
            let elapsed = view.last.elapsed();
            if elapsed >= Duration::from_millis(ms) {
                if ms == 33 {
                    view.elapsed += (elapsed.as_secs_f64()).min(0.18);
                }
                view.last = Instant::now();
                if matches!(kind, Kind::Moon | Kind::Music) {
                    continue;
                }
                if matches!(kind, Kind::Calendar | Kind::YearDots) && view.calendar_key == today {
                    continue;
                }
                view.calendar_key = today;
                changed(view.hwnd);
            }
        }
    }

    fn repaint(&self, kind: Kind) {
        if let Some(view) = self.views.get(&kind).filter(|v| v.visible) {
            changed(view.hwnd);
        }
    }
    fn repaint_all(&self) {
        for view in self.views.values().filter(|v| v.visible) {
            changed(view.hwnd);
        }
    }

    fn logical_size(&self, kind: Kind) -> (i32, i32) {
        if let Some(image) = self.photos.get(&kind) {
            let factor = 280.0 / f64::from(image.width.max(image.height));
            (
                (f64::from(image.width) * factor).round() as i32 + 10,
                (f64::from(image.height) * factor).round() as i32 + 10,
            )
        } else {
            kind.size()
        }
    }

    fn resize_view(&self, kind: Kind) -> io::Result<()> {
        if let Some(view) = self
            .views
            .get(&kind)
            .filter(|_| !self.display_scope.is_some_and(empty))
        {
            resize(
                view.hwnd,
                self.logical_size(kind),
                self.layout(kind),
                self.display_scope,
            )?;
            self.wake_glass();
        }
        Ok(())
    }

    fn paint(&mut self, hwnd: HWND, kind: Option<Kind>, dc: HDC, present: bool) {
        let r = client(hwnd);
        let Some(kind) = kind else {
            self.paint_manager(dc);
            return;
        };
        let local = unsafe { GetLocalTime() };
        let Some(date) = NaiveDate::from_ymd_opt(
            i32::from(local.wYear),
            u32::from(local.wMonth),
            u32::from(local.wDay),
        ) else {
            return;
        };
        let picture = match kind {
            Kind::Bonsai => self.bonsai_art.as_ref(),
            Kind::Moon => self.moon_image.as_ref(),
            Kind::BreathingOrb => self.orb.get(self.state.data.orb_choice),
            Kind::Music => self.media_cover.as_ref(),
            Kind::Weather => self.weather_atlas.as_ref(),
            kind if kind.photo().is_some() => self.photos.get(&kind).or(self.photo_scene.as_ref()),
            _ => self.photos.get(&kind),
        };
        let mut window = RECT::default();
        if matches!(kind, Kind::Bonsai | Kind::Tide | Kind::Orrery) {
            let _ = unsafe { GetWindowRect(hwnd, &mut window) };
        }
        let frame = Frame {
            data: &self.state.data,
            rail: self.has_rail(kind),
            backdrop: self.backdrops.get(&Surface::Card(kind)),
            now: now(),
            local,
            date,
            offset: self.date_offset,
            elapsed: self.views.get(&kind).map_or(0.0, |v| v.elapsed),
            metrics: &self.metrics,
            daylight: self.daylight.as_ref(),
            weather: self.weather.as_ref(),
            picture,
            photo_empty: kind.photo().is_some() && !self.photos.contains_key(&kind),
            size: self.logical_size(kind),
            moon: self.moon_value,
            media: self.media.as_ref(),
            volume: self.volume,
            bonsai_settle: self.bonsai_motion.map_or(0.0, |start| {
                (1.0 - start.elapsed().as_secs_f32() / 1.1).clamp(0.0, 1.0)
            }),
            scene_x: window.left as f32 * 96. / unsafe { GetDpiForWindow(hwnd) }.max(96) as f32,
        };
        if r.right <= 0 || r.bottom <= 0 {
            return;
        }
        // Direct2D antialiases at the window's physical pixel size.
        unsafe {
            let (width, height) = (r.right, r.bottom);
            let buffer = CreateCompatibleDC(Some(dc));
            let mut pixels = std::ptr::null_mut();
            let system_glass = kind == Kind::System
                && self.renderer.is_none()
                && present
                && GetLayeredWindowAttributes(
                    hwnd,
                    None,
                    None,
                    Some(&mut LAYERED_WINDOW_ATTRIBUTES_FLAGS::default()),
                )
                .is_err();
            let bitmap = if system_glass {
                canvas::pixel_bitmap(Some(dc), width, height, &mut pixels).unwrap_or_default()
            } else {
                CreateCompatibleBitmap(dc, width, height)
            };
            if buffer.is_invalid() || bitmap.is_invalid() || (system_glass && pixels.is_null()) {
                if !buffer.is_invalid() {
                    let _ = DeleteDC(buffer);
                }
                if !bitmap.is_invalid() {
                    let _ = DeleteObject(bitmap.into());
                }
                return;
            }
            let old = SelectObject(buffer, bitmap.into());
            let canvas = Canvas::new(buffer, width, height, frame.size);
            if system_glass {
                let pixels = std::slice::from_raw_parts_mut(
                    pixels.cast::<u8>(),
                    width as usize * height as usize * 4,
                );
                draw::system_glass(&canvas, &frame, pixels);
                let size = windows::Win32::Foundation::SIZE {
                    cx: width,
                    cy: height,
                };
                let blend = BLENDFUNCTION {
                    BlendOp: AC_SRC_OVER as u8,
                    SourceConstantAlpha: 255,
                    AlphaFormat: AC_SRC_ALPHA as u8,
                    BlendFlags: 0,
                };
                if UpdateLayeredWindow(
                    hwnd,
                    None,
                    None,
                    Some(&size),
                    Some(buffer),
                    Some(&POINT::default()),
                    Default::default(),
                    Some(&blend),
                    ULW_ALPHA,
                )
                .is_err()
                {
                    let _ = SetLayeredWindowAttributes(hwnd, Default::default(), 210, LWA_ALPHA);
                    draw::paint(&canvas, kind, &frame);
                    let _ = BitBlt(dc, 0, 0, width, height, Some(buffer), 0, 0, SRCCOPY);
                }
            } else {
                draw::paint(&canvas, kind, &frame);
                let _ = BitBlt(dc, 0, 0, width, height, Some(buffer), 0, 0, SRCCOPY);
            }
            SelectObject(buffer, old);
            let _ = DeleteObject(bitmap.into());
            let _ = DeleteDC(buffer);
        }
        #[cfg(test)]
        if let Some(view) = self.views.get_mut(&kind) {
            view.paints += 1;
            if let Ok(mut counts) = self.bus.frames.lock() {
                counts.insert(kind, (hwnd.0 as isize, view.paints));
            }
        }
    }

    fn handle(&mut self, command: Command) -> io::Result<()> {
        match command {
            Command::Backdrops => self.receive_backdrops()?,
            Command::Manager => self.show_manager()?,
            Command::Focus(action) => self.focus_action(action)?,
            Command::Sidebar(action, queued, reply) => {
                if queued.elapsed() >= Duration::from_secs(2) {
                    let _ = reply.send(Err(io::Error::new(io::ErrorKind::TimedOut, "操作已超时")));
                    return Ok(());
                }
                match self.sidebar_action(action) {
                    Ok(page) => {
                        let _ = reply.send(Ok(()));
                        if let Some(page) = page {
                            match page {
                                PersonalPage::Tasks => self.tasks_changed(),
                                PersonalPage::Countdown => self.repaint(Kind::YearDots),
                                _ => {}
                            }
                            if let Some(panel) = &mut self.personal {
                                panel.sync_page(page, &self.state)?;
                            }
                        }
                    }
                    Err(error) => {
                        let _ = reply.send(Err(error));
                    }
                }
            }
            Command::Personal(page) => self.show_personal(page)?,
            Command::Show(kind) => {
                if !self.enabled(kind) {
                    self.toggle(kind)?;
                } else if !self.display_scope.is_some_and(empty) && !self.visible(kind) {
                    self.show(kind)?;
                    self.schedule();
                }
            }
            Command::Toggle(kind) => self.toggle(kind)?,
            #[cfg(test)]
            Command::Lifecycle(show, kind, reply) => {
                let result = self.handle(if show { Command::Show(kind) } else { Command::Toggle(kind) });
                let _ = reply.send(result);
            }
            Command::ToggleAutoHide(kind) => {
                self.state.edit(|data| {
                    if !data.auto_hide.remove(&kind) {
                        data.auto_hide.insert(kind);
                    }
                    Ok(())
                })?;
                self.sync_coverage();
                self.update_manager();
                self.schedule();
            }
            Command::LockLayout(locked) => {
                self.state.edit(|data| {
                    data.layout_locked = locked;
                    Ok(())
                })?;
                self.update_manager();
            }
            Command::Settings {
                expected,
                visible,
                auto_hide,
                layout_locked,
                saved,
            } => {
                if let Some(expected) = expected {
                    let result = (|| -> io::Result<()> {
                        let disk = self.state.current_widget_settings()?;
                        let same_members = |a: &[Kind], b: &[Kind]| {
                            a.len() == b.len() && a.iter().all(|kind| b.contains(kind))
                        };
                        let live = Kind::ALL.into_iter().filter(|&kind| self.enabled(kind)).collect::<Vec<_>>();
                        if !same_members(&expected.visible, &disk.visible)
                            || !same_members(&expected.visible, &live)
                            || !same_members(&expected.auto_hide, &disk.auto_hide)
                            || !self.state.data.auto_hide.iter().eq(disk.auto_hide.iter())
                            || expected.layout_locked != disk.layout_locked
                            || expected.layout_locked != self.state.data.layout_locked
                        {
                            return Err(io::Error::new(io::ErrorKind::WouldBlock,
                                "组件设置已在其他入口更新；未覆盖其他修改。"));
                        }
                        Ok(())
                    })();
                    if result.is_err() {
                        let _ = saved.send(result);
                        return Ok(());
                    }
                }
                let mut changes = Vec::new();
                if let Some(requested) = visible {
                    for kind in Kind::ALL {
                        let show = requested.contains(&kind);
                        if show != self.enabled(kind) {
                            changes.push((kind, show));
                        }
                    }
                }
                let auto_hide = auto_hide
                    .map(|set| set.into_iter().collect())
                    .filter(|set| set != &self.state.data.auto_hide);
                let layout_locked =
                    layout_locked.filter(|&locked| locked != self.state.data.layout_locked);
                if changes.is_empty() && auto_hide.is_none() && layout_locked.is_none() {
                    let _ = saved.send(Ok(()));
                    return Ok(());
                }
                let result = self.state.edit(|data| {
                    for &(kind, visible) in &changes {
                        data.layouts
                            .entry(kind)
                            .or_insert_with(|| default_layout(kind, None))
                            .visible = visible;
                        if !visible && kind == Kind::Tide && data.tide.running() {
                            data.tide.toggle(now());
                        }
                    }
                    if let Some(set) = auto_hide {
                        data.auto_hide = set;
                    }
                    if let Some(locked) = layout_locked {
                        data.layout_locked = locked;
                    }
                    Ok(())
                });
                let success = result.is_ok();
                let _ = saved.send(result);
                if success {
                    let mut err = None;
                    for (kind, visible) in changes {
                        if visible {
                            if let Err(cause) = self.show(kind) {
                                err = Some(cause);
                            }
                        } else {
                            self.hide(kind);
                        }
                    }
                    self.sync_coverage();
                    self.update_manager();
                    self.schedule();
                    if let Some(cause) = err {
                        return Err(cause);
                    }
                }
            }
            Command::DisplayScope(value) => self.set_display_scope(value)?,
            Command::Theme(theme) => {
                if self.state.data.theme == theme {
                    return Ok(());
                }
                self.state.edit(|data| {
                    data.theme = theme;
                    Ok(())
                })?;
                let dark = theme == Theme::Astro;
                self.bus.dark.store(dark, Ordering::Release);
                self.reset_theme_glass();
                chrome::set_dark(self.manager, dark);
                if let Some(panel) = &self.personal {
                    panel.set_palette(manager::Palette::new(theme), None);
                    chrome::set_dark(panel.hwnd, dark);
                    panel.redraw();
                }
                self.update_manager();
                self.repaint_all();
            }
            Command::Motion(value) => {
                if self.state.data.reduced_motion == value {
                    return Ok(());
                }
                self.state.data.reduced_motion = value;
                if value {
                    self.bonsai_motion = None;
                }
                self.state.save()?;
                self.update_manager();
                self.schedule();
                self.repaint_all();
            }
            Command::Daylight(value) => {
                if self.daylight == value {
                    return Ok(());
                }
                self.daylight = value;
                self.repaint(Kind::SunPath);
                self.repaint(Kind::Weather);
            }
            Command::Weather(mut value) => {
                if let Some(weather) = &mut value {
                    weather.freeze_if_expired(now());
                }
                if self.weather != value {
                    self.weather = value;
                    self.repaint(Kind::Weather);
                    self.repaint(Kind::SunPath);
                    self.schedule();
                }
            }
            Command::Photo(kind, path) => self.replace_photo(kind, path)?,
            Command::RemovePhoto(kind) => self.remove_photo(kind)?,
            Command::ManagePhotos(change, done) => {
                let _ = done.send(self.change_photos(change));
            }
            Command::Media(value) => self.update_media(value),
        }
        Ok(())
    }

    fn focus_action(&mut self, action: FocusAction) -> io::Result<()> {
        let stamp = now();
        self.state.edit(|data| {
            data.focus.tick(stamp);
            data.garden.credit(data.focus.completed());
            match action {
                FocusAction::Toggle => data.focus.toggle(stamp),
                FocusAction::Reset => data.focus.reset(),
                FocusAction::Preset(minutes) => data.focus.set_minutes(minutes),
                FocusAction::Start(minutes) => {
                    data.focus.set_minutes(minutes);
                    data.focus.toggle(stamp);
                }
            }
            Ok(())
        })?;
        self.schedule();
        self.repaint(Kind::Focus);
        self.repaint(Kind::Orrery);
        self.refresh_garden();
        Ok(())
    }

    fn refresh_garden(&self) {
        if let Some(panel) = &self.personal {
            panel.refresh_resources(&self.state.data.garden);
        }
    }

    fn show_manager(&mut self) -> io::Result<()> {
        if self.display_scope.is_some_and(empty) {
            self.resume_manager = true;
        } else {
            place_aux(self.manager, self.display_scope, None)?;
            for kind in Kind::PHOTOS {
                if self.state.photo(kind).is_file() {
                    self.load_assets(kind)?;
                }
            }
            self.update_manager();
            unsafe {
                let _ = ShowWindow(self.manager, SW_SHOWNORMAL);
                let _ = SetForegroundWindow(self.manager);
            }
            redraw_dialog(self.manager);
            self.track(Surface::Manager, self.manager);
        }
        Ok(())
    }

    fn show_personal(&mut self, page: personal::Page) -> io::Result<()> {
        if self.display_scope.is_some_and(empty) {
            self.pending_personal = Some(page);
            return Ok(());
        }
        if self.personal.is_none() {
            self.personal = Some(personal::Panel::create(
                self.manager,
                self.instance,
                self.context,
                self.state.data.theme,
                self.display_scope,
            )?);
        }
        let panel = self.personal.as_mut().expect("personal window created");
        place_aux(panel.hwnd, self.display_scope, None)?;
        panel.arrange();
        panel.show(page, &self.state)?;
        #[cfg(test)]
        self.bus
            .personal
            .store(panel.hwnd.0 as isize, Ordering::Release);
        let window = panel.hwnd;
        self.track(Surface::Personal, window);
        Ok(())
    }

    fn set_display_scope(&mut self, scope: Option<RECT>) -> io::Result<()> {
        if self.display_scope == scope {
            return Ok(());
        }
        let paused = self.display_scope.is_some_and(empty);
        self.display_scope = scope;
        if scope.is_none() {
            self.scoped_layouts.clear();
        }
        if scope.is_some_and(empty) {
            self.resume_manager |= unsafe { IsWindowVisible(self.manager) }.as_bool();
            let personal = self.personal.as_ref().map(|panel| panel.hwnd);
            self.resume_personal |=
                personal.is_some_and(|hwnd| unsafe { IsWindowVisible(hwnd) }.as_bool());
            for hwnd in [Some(self.manager), personal].into_iter().flatten() {
                unsafe {
                    let _ = ShowWindow(hwnd, SW_HIDE);
                }
            }
            self.drag = None;
            self.bonsai_motion = None;
            for view in self.views.values_mut().filter(|view| view.visible) {
                view.visible = false;
                unsafe {
                    let _ = ShowWindow(view.hwnd, SW_HIDE);
                }
            }
            if let Some(visible) = &self.weather_visibility {
                visible(false);
            }
            self.schedule();
            return Ok(());
        }
        if let Some(bounds) = scope {
            self.scoped_layouts.retain(|_, layout| {
                contains(
                    bounds,
                    POINT {
                        x: layout.x,
                        y: layout.y,
                    },
                )
            });
        }
        place_aux(self.manager, scope, None)?;
        self.update_manager();
        if let Some(panel) = &self.personal {
            place_aux(panel.hwnd, scope, None)?;
            panel.arrange();
            if self.resume_personal && self.pending_personal.is_none() {
                unsafe {
                    let _ = ShowWindow(panel.hwnd, SW_SHOWNA);
                }
                panel.redraw();
            }
            self.resume_personal = false;
        }
        if let Some(page) = self.pending_personal.take() {
            self.show_personal(page)?;
        }
        if std::mem::take(&mut self.resume_manager) {
            unsafe {
                let _ = ShowWindow(self.manager, SW_SHOWNA);
            }
            redraw_dialog(self.manager);
        }
        let enabled: Vec<_> = Kind::ALL
            .into_iter()
            .filter(|&kind| self.enabled(kind))
            .collect();
        for kind in enabled {
            if paused || !self.visible(kind) {
                self.show(kind)?;
            } else {
                self.resize_view(kind)?;
                self.repaint(kind);
            }
        }
        self.schedule();
        Ok(())
    }

    fn change_photos(&mut self, change: PhotoChange) -> PhotoResult {
        match change {
            PhotoChange::Add(paths) => self.add_photos(paths),
            PhotoChange::Replace(kind, path) => {
                self.require_managed_photo(kind)?;
                self.replace_photo(kind, path)?;
                Ok(None)
            }
            PhotoChange::Remove(kind) => {
                self.require_managed_photo(kind)?;
                self.remove_photo(kind)?;
                Ok(None)
            }
        }
    }

    fn require_managed_photo(&self, kind: Kind) -> io::Result<()> {
        if kind.photo().is_none() || !self.state.photo(kind).try_exists()? {
            return Err(io::Error::other("照片已移除，请刷新后重试"));
        }
        Ok(())
    }

    fn add_photos(&mut self, paths: Vec<PathBuf>) -> PhotoResult {
        let cards = self.state.add_photos(paths, platform::photo_file, |kind| default_layout(kind, None))?;
        let slots = cards.iter().map(|(kind, _)| *kind).collect::<Vec<_>>();
        self.photos.extend(cards);
        // The batch is already committed. Do not undo persisted files or
        // invite a duplicate import if a window cannot be presented today.
        let mut warning = None;
        for kind in slots {
            if let Err(error) = self.show(kind) {
                warning = Some(format!("照片已添加；部分照片窗口未能显示：{error}"));
            }
        }
        self.update_manager();
        self.sync_coverage();
        self.schedule();
        Ok(warning)
    }

    fn replace_photo(&mut self, kind: Kind, path: PathBuf) -> io::Result<()> {
        let (bytes, image) = platform::photo_file(&path)?;
        platform::store_photo(&self.state.photo(kind), &bytes)?;
        self.photos.insert(kind, image);
        self.update_manager();
        self.resize_view(kind)?;
        self.repaint(kind);
        Ok(())
    }

    fn choose_photo(&mut self, hwnd: HWND, kind: Kind) -> io::Result<()> {
        if let Some(path) = platform::pick_photo(hwnd)? {
            self.replace_photo(kind, path)?;
        }
        Ok(())
    }

    fn release_photo(&mut self, kind: Kind) -> io::Result<()> {
        let path = self.state.photo(kind);
        if path.try_exists()? {
            fs::remove_file(path)?;
        }
        self.photos.remove(&kind);
        self.update_manager();
        self.resize_view(kind)?;
        self.repaint(kind);
        Ok(())
    }

    fn remove_photo(&mut self, kind: Kind) -> io::Result<()> {
        if self.enabled(kind) {
            self.toggle(kind)?;
        }
        self.release_photo(kind)
    }

    fn begin_input(&mut self, hwnd: HWND, kind: Kind) -> io::Result<()> {
        self.discard_input();
        let bounds = client(hwnd);
        let value = if kind == Kind::YearDots {
            self.state.data.target.as_deref().unwrap_or("")
        } else {
            ""
        };
        let value = wide(value);
        let edit = child(
            hwnd,
            self.instance,
            w!("EDIT"),
            PCWSTR(value.as_ptr()),
            WS_TABSTOP | WS_BORDER | WINDOW_STYLE(ES_AUTOHSCROLL as u32),
            0,
            (
                bounds.right / 15,
                bounds.bottom * 4 / 5,
                bounds.right * 2 / 3,
                (bounds.bottom / 6).max(21),
            ),
        )?;
        let button = child(
            hwnd,
            self.instance,
            w!("BUTTON"),
            w!("保存"),
            WS_TABSTOP,
            INPUT_SAVE,
            (
                bounds.right * 3 / 4,
                bounds.bottom * 4 / 5,
                bounds.right / 5,
                (bounds.bottom / 6).max(21),
            ),
        )?;
        self.input = Some(Input { kind, edit, button });
        unsafe {
            SendMessageW(edit, 0x00c5, Some(WPARAM(120)), None);
            let _ = SetFocus(Some(edit));
        }
        Ok(())
    }

    fn discard_input(&mut self) {
        if let Some(input) = self.input.take() {
            unsafe {
                let _ = DestroyWindow(input.edit);
                let _ = DestroyWindow(input.button);
            }
        }
    }

    fn commit_input(&mut self, kind: Kind) -> io::Result<()> {
        let Some(input) = self.input.as_ref().filter(|input| input.kind == kind) else {
            return Ok(());
        };
        let mut value = [0u16; 121];
        let len = unsafe { GetWindowTextW(input.edit, &mut value) } as usize;
        let text = String::from_utf16_lossy(&value[..len]).trim().to_owned();
        if kind == Kind::Bonsai {
            self.state.add_task(&text)?;
        } else {
            if !text.is_empty() && parse_date(&text).is_none() {
                return Err(io::Error::other("请输入有效日期，如 2026-12-31"));
            }
            self.state.edit(|data| {
                data.target = (!text.is_empty()).then_some(text);
                if data.target.is_none() {
                    data.target_title.clear();
                }
                Ok(())
            })?;
        }
        self.discard_input();
        if kind == Kind::Bonsai {
            self.tasks_changed();
        } else {
            self.repaint(kind);
        }
        Ok(())
    }

    fn has_rail(&self, kind: Kind) -> bool {
        self.open_rail.is_some()
            && matches!(
                kind,
                Kind::Weather
                    | Kind::Music
                    | Kind::Focus
                    | Kind::System
                    | Kind::Folders
                    | Kind::Tools
            )
    }

    fn send_to_rail(&self, hwnd: HWND, kind: Kind) -> io::Result<bool> {
        let Some(open) = &self.open_rail else { return Ok(false) };
        let mut bounds = RECT::default();
        unsafe { GetWindowRect(hwnd, &mut bounds) }.map_err(error)?;
        open(kind, POINT {
            x: bounds.left + (bounds.right - bounds.left) / 2,
            y: bounds.top + (bounds.bottom - bounds.top) / 2,
        });
        Ok(true)
    }

    fn click(&mut self, hwnd: HWND, kind: Kind, x: f64, y: f64) -> io::Result<()> {
        let stamp = now();
        let bottom = (160.0..192.0).contains(&y);
        if self.has_rail(kind)
            && x >= f64::from(kind.size().0) - 39.
            && y < 38.
            && self.send_to_rail(hwnd, kind)?
        {
            return Ok(());
        }
        match kind {
            Kind::Clock | Kind::DigitalClock => return self.handle(Command::Manager).map(|_| ()),
            Kind::Weather => {
                if let Some(open) = &self.weather_action {
                    open();
                }
                return Ok(());
            }
            Kind::Calendar if y < 38.0 && x >= 162.0 => {
                self.date_offset =
                    (self.date_offset + if x < 193.0 { -1 } else { 1 }).clamp(-120, 120);
                self.repaint(kind);
                return Ok(());
            }
            Kind::Focus if (123.0..146.0).contains(&y) && x < 112.0 => self
                .state
                .data
                .focus
                .set_minutes(if x < 62.0 { 25 } else { 5 }),
            Kind::Focus | Kind::Orrery
                if (kind == Kind::Focus && (146.0..180.0).contains(&y))
                    || (kind == Kind::Orrery && bottom) =>
            {
                return self.focus_action(if x < 122.0 {
                    FocusAction::Toggle
                } else {
                    FocusAction::Reset
                });
            }
            Kind::Tide if bottom => {
                if x < 122.0 {
                    self.state.data.tide.toggle(stamp)
                } else {
                    self.state.data.tide.reset()
                }
            }
            Kind::Hourglass if bottom => {
                if x < 122.0 {
                    self.state.data.hourglass.toggle(stamp)
                } else {
                    self.state.data.hourglass.reset()
                }
            }
            Kind::Hourglass if (10.0..234.0).contains(&x) && (126.0..156.0).contains(&y) => self
                .state
                .data
                .hourglass
                .set_minutes([5, 15, 25, 50][((x - 10.0) / 56.0) as usize]),
            Kind::Battery if y < 50.0 => {
                return platform::launch(hwnd, "ms-settings:powersleep", None);
            }
            Kind::System if y < 45.0 => return platform::launch(hwnd, "taskmgr.exe", None),
            Kind::SunPath if bottom => {
                if let Some(action) = &self.weather_action {
                    action();
                } else {
                    return Err(io::Error::other("可从桌面天气入口查看当前城市"));
                }
                return Ok(());
            }
            Kind::YearDots if bottom => {
                return if x < 122.0 {
                    self.show_personal(personal::Page::Countdown)
                } else if self.send_to_rail(hwnd, Kind::Calendar)? {
                    Ok(())
                } else {
                    self.handle(Command::Show(Kind::Calendar)).map(|_| ())
                };
            }
            Kind::Bonsai if bottom => {
                if x >= 122.0 {
                    return self.begin_input(hwnd, kind);
                }
                return self.show_personal(personal::Page::Tasks);
            }
            Kind::BreathingOrb => self.state.data.orb_choice = (self.state.data.orb_choice + 1) % 3,
            Kind::Folders | Kind::Tools => return self.action_link(hwnd, kind, x, y),
            Kind::Music if (128.0..160.0).contains(&y) => {
                if (16.0..135.0).contains(&x) {
                    return platform::launch(hwnd, "ms-settings:sound", None);
                }
                if self.volume.is_some() {
                    return match x {
                        x if (151.0..187.0).contains(&x) => self.set_volume(-5),
                        x if (194.0..230.0).contains(&x) => self.set_volume(5),
                        _ => Ok(()),
                    };
                }
                return Ok(());
            }
            Kind::Music
                if (104.0..127.0).contains(&y)
                    && (78.0..160.0).contains(&x)
                    && self
                        .media
                        .as_ref()
                        .is_some_and(|media| media.action.is_some()) =>
            {
                self.query_media(true);
                return Ok(());
            }
            _ if kind.photo().is_some() && !self.photos.contains_key(&kind) => {
                return self.choose_photo(hwnd, kind);
            }
            _ => return Ok(()),
        }
        if matches!(kind, Kind::Focus | Kind::Orrery) {
            self.state
                .data
                .garden
                .credit(self.state.data.focus.completed());
        }
        self.state.save()?;
        self.schedule();
        self.repaint(kind);
        if matches!(kind, Kind::Focus | Kind::Orrery) {
            self.repaint(Kind::Focus);
            self.repaint(Kind::Orrery);
        }
        Ok(())
    }

    fn action_link(&mut self, hwnd: HWND, kind: Kind, x: f64, y: f64) -> io::Result<()> {
        let first = if kind == Kind::Folders { 53.0 } else { 72.0 };
        let second = if kind == Kind::Folders { 100.0 } else { 123.0 };
        let row = if (first..first + 34.0).contains(&y) {
            0
        } else if (second..second + 34.0).contains(&y) {
            1
        } else {
            return Ok(());
        };
        let col = if (14.0..113.0).contains(&x) {
            0
        } else if (129.0..228.0).contains(&x) {
            1
        } else {
            return Ok(());
        };
        let index = row * 2 + col;
        if kind == Kind::Folders {
            return platform::launch(
                hwnd,
                "explorer.exe",
                Some(OsStr::new(
                    [
                        "shell:desktop",
                        "shell:Downloads",
                        "shell:Personal",
                        "shell:AppsFolder",
                    ][index],
                )),
            );
        }
        match index {
            0 => {
                if let Some(action) = &self.capture_action {
                    action();
                    Ok(())
                } else {
                    platform::launch(hwnd, "ms-screenclip:", None)
                }
            }
            1 => platform::clipboard_history(),
            2 => platform::launch(
                hwnd,
                "explorer.exe",
                Some(OsStr::new("shell:RecycleBinFolder")),
            ),
            _ => self.show_personal(personal::Page::Notes),
        }
    }

    fn tasks_changed(&mut self) {
        self.bonsai_motion =
            (self.visible(Kind::Bonsai) && !self.state.data.reduced_motion).then(Instant::now);
        self.repaint(Kind::Bonsai);
        self.repaint(Kind::YearDots);
        self.schedule();
    }

    fn popup(&mut self, hwnd: HWND, kind: Kind) -> io::Result<()> {
        let mut p = POINT::default();
        unsafe { GetCursorPos(&mut p) }.map_err(error)?;
        let menu = unsafe { CreatePopupMenu() }.map_err(error)?;
        let mut items = vec![
            (1, w!("隐藏组件")),
            (2, w!("缩放 75%")),
            (3, w!("缩放 100%")),
            (4, w!("缩放 125%")),
        ];
        if kind.photo().is_some() {
            items.extend([(5, w!("选择照片")), (6, w!("移除本槽照片"))]);
        }
        if kind == Kind::Bonsai {
            items.push((7, w!("新增待办")));
        }
        if kind == Kind::YearDots {
            items.push((7, w!("设定倒数日")));
        }
        items.push((8, w!("桌面组件设置")));
        let picked = unsafe {
            for (id, label) in items {
                let _ = AppendMenuW(menu, MF_STRING, id, label);
            }
            let result = TrackPopupMenu(
                menu,
                TPM_RETURNCMD | TPM_RIGHTBUTTON,
                p.x,
                p.y,
                None,
                hwnd,
                None,
            )
            .0;
            let _ = DestroyMenu(menu);
            result
        };
        match picked {
            1 => self.toggle(kind),
            2..=4 => {
                let mut layout = self.layout(kind);
                layout.scale = [75, 100, 125][picked as usize - 2];
                self.store_geometry(kind, layout);
                self.resize_view(kind)?;
                if self.display_scope.is_none() {
                    self.state.save()?;
                }
                self.repaint(kind);
                Ok(())
            }
            5 => self.choose_photo(hwnd, kind),
            6 => self.release_photo(kind),
            7 => self.begin_input(hwnd, kind),
            8 => self.handle(Command::Manager).map(|_| ()),
            _ => Ok(()),
        }
    }

    fn press(&mut self, hwnd: HWND, kind: Kind, mut point: POINT) {
        let mut rect = RECT::default();
        if unsafe { ClientToScreen(hwnd, &mut point) }.as_bool()
            && unsafe { GetWindowRect(hwnd, &mut rect) }.is_ok()
        {
            self.drag = Some(Drag {
                kind,
                start: point,
                window: rect,
                moved: false,
            });
            unsafe {
                SetCapture(hwnd);
            }
        }
    }

    fn moving(&mut self, hwnd: HWND, kind: Kind, mut point: POINT) {
        let Some(drag) = self.drag.as_mut().filter(|d| d.kind == kind) else {
            return;
        };
        if !unsafe { ClientToScreen(hwnd, &mut point) }.as_bool() {
            return;
        }
        let (x, y) = (point.x - drag.start.x, point.y - drag.start.y);
        if drag.moved || x.abs().max(y.abs()) > 4 {
            drag.moved = true;
            if self.state.data.layout_locked {
                return;
            }
            let mut rect = RECT {
                left: drag.window.left + x,
                right: drag.window.right + x,
                top: drag.window.top + y,
                bottom: drag.window.bottom + y,
            };
            if let Some(scope) = self.display_scope {
                fit_in(scope, &mut rect);
            }
            let _ = unsafe {
                SetWindowPos(
                    hwnd,
                    None,
                    rect.left,
                    rect.top,
                    0,
                    0,
                    SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOSIZE,
                )
            };
            self.wake_glass();
        }
    }

    fn release(&mut self, hwnd: HWND, kind: Kind, point: POINT) -> io::Result<()> {
        let drag = self.drag.take();
        unsafe {
            let _ = ReleaseCapture();
        }
        if drag.is_some_and(|drag| drag.kind == kind && drag.moved) {
            if self.state.data.layout_locked {
                return Ok(());
            }
            let mut rect = RECT::default();
            unsafe { GetWindowRect(hwnd, &mut rect) }.map_err(error)?;
            let mut layout = self.layout(kind);
            (layout.x, layout.y) = (rect.left, rect.top);
            self.store_geometry(kind, layout);
            self.resize_view(kind)?;
            return if self.display_scope.is_none() {
                self.state.save()
            } else {
                Ok(())
            };
        }
        let r = client(hwnd);
        let unit = self.logical_size(kind);
        self.click(
            hwnd,
            kind,
            f64::from(point.x) * f64::from(unit.0) / f64::from(r.right.max(1)),
            f64::from(point.y) * f64::from(unit.1) / f64::from(r.bottom.max(1)),
        )
    }
}

fn child(
    hwnd: HWND,
    instance: HINSTANCE,
    class: PCWSTR,
    label: PCWSTR,
    style: WINDOW_STYLE,
    id: usize,
    rect: (i32, i32, i32, i32),
) -> io::Result<HWND> {
    let control = unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE(0),
            class,
            label,
            WS_VISIBLE | WS_CHILD | style,
            rect.0,
            rect.1,
            rect.2,
            rect.3,
            Some(hwnd),
            Some(HMENU(id as _)),
            Some(instance),
            None,
        )
    }
    .map_err(error)?;
    unsafe {
        SendMessageW(
            control,
            WM_SETFONT,
            Some(WPARAM(GetStockObject(DEFAULT_GUI_FONT).0 as usize)),
            None,
        );
    }
    Ok(control)
}

fn default_layout(kind: Kind, scope: Option<RECT>) -> Layout {
    let i = Kind::ALL.iter().position(|&k| k == kind).unwrap_or(0) as i32;
    let area = scope.unwrap_or_else(|| RECT {
        right: unsafe { GetSystemMetrics(SM_CXSCREEN) },
        bottom: unsafe { GetSystemMetrics(SM_CYSCREEN) },
        ..Default::default()
    });
    let w = (area.right - area.left).max(360);
    let h = (area.bottom - area.top).max(320);
    let cols = (w / 280).clamp(1, 6);
    Layout {
        x: area.left + (18 + (i % cols) * 264).min(w - 120),
        y: area.top + (55 + (i / cols) * 203).min(h - 120),
        scale: 100,
        visible: false,
    }
}

fn empty(rect: RECT) -> bool {
    rect.left >= rect.right || rect.top >= rect.bottom
}

fn contains(rect: RECT, point: POINT) -> bool {
    (rect.left..rect.right).contains(&point.x) && (rect.top..rect.bottom).contains(&point.y)
}

fn fit_in(scope: RECT, rect: &mut RECT) {
    if empty(scope) {
        return;
    }
    let width = (rect.right - rect.left).min(scope.right - scope.left);
    let height = (rect.bottom - rect.top).min(scope.bottom - scope.top);
    rect.left = rect.left.clamp(scope.left, scope.right - width);
    rect.top = rect.top.clamp(scope.top, scope.bottom - height);
    rect.right = rect.left + width;
    rect.bottom = rect.top + height;
}

// CreateWindowExW accepts physical pixels. Measure the installed frame on the
// destination monitor before deciding the size of the first visible client.
fn size_dialog(hwnd: HWND, scope: Option<RECT>, design: (i32, i32)) -> io::Result<()> {
    let scope = scope.filter(|area| !empty(*area));
    place_aux(hwnd, scope, None)?;
    let mut frame = RECT::default();
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    unsafe {
        GetWindowRect(hwnd, &mut frame).map_err(error)?;
        GetMonitorInfoW(MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST), &mut info)
            .ok()
            .map_err(error)?;
    }
    let work = scope.unwrap_or(info.rcWork);
    let body = client(hwnd);
    let dpi = unsafe { GetDpiForWindow(hwnd) }.max(96) as i32;
    let width =
        (design.0 * dpi / 96 + frame.right - frame.left - body.right).min(work.right - work.left);
    let height =
        (design.1 * dpi / 96 + frame.bottom - frame.top - body.bottom).min(work.bottom - work.top);
    unsafe {
        SetWindowPos(
            hwnd,
            None,
            work.left + (work.right - work.left - width) / 2,
            work.top + (work.bottom - work.top - height) / 2,
            width,
            height,
            SWP_NOZORDER | SWP_NOACTIVATE,
        )
    }
    .map_err(error)
}

fn place_aux(hwnd: HWND, scope: Option<RECT>, suggested: Option<RECT>) -> io::Result<()> {
    if scope.is_some_and(empty) || (scope.is_none() && suggested.is_none()) {
        return Ok(());
    }
    let mut rect = suggested.unwrap_or_default();
    if suggested.is_none() {
        unsafe { GetWindowRect(hwnd, &mut rect) }.map_err(error)?;
    }
    if let Some(scope) = scope {
        fit_in(scope, &mut rect);
    }
    unsafe {
        SetWindowPos(
            hwnd,
            None,
            rect.left,
            rect.top,
            rect.right - rect.left,
            rect.bottom - rect.top,
            SWP_NOZORDER | SWP_NOACTIVATE,
        )
    }
    .map_err(error)
}

fn resize(hwnd: HWND, size: (i32, i32), layout: Layout, scope: Option<RECT>) -> io::Result<()> {
    let dpi = f64::from(unsafe { GetDpiForWindow(hwnd) }.max(96));
    let scale = (dpi / 96.0) * (f64::from(layout.scale) / 100.0);
    let (w, h) = (
        (f64::from(size.0) * scale).round() as i32,
        (f64::from(size.1) * scale).round() as i32,
    );
    let corner = (46.0 * scale).round() as i32;
    let mut rect = RECT {
        left: layout.x,
        top: layout.y,
        right: layout.x + w,
        bottom: layout.y + h,
    };
    if let Some(scope) = scope {
        fit_in(scope, &mut rect);
    }
    unsafe {
        SetWindowPos(
            hwnd,
            None,
            rect.left,
            rect.top,
            rect.right - rect.left,
            rect.bottom - rect.top,
            SWP_NOACTIVATE | SWP_NOZORDER,
        )
        .map_err(error)?;
        let region = CreateRoundRectRgn(
            0,
            0,
            rect.right - rect.left + 1,
            rect.bottom - rect.top + 1,
            corner,
            corner,
        );
        if SetWindowRgn(hwnd, Some(region), true) == 0 {
            let _ = DeleteObject(region.into());
        }
    }
    Ok(())
}

fn client(hwnd: HWND) -> RECT {
    let mut r = RECT::default();
    unsafe {
        let _ = GetClientRect(hwnd, &mut r);
    }
    r
}
fn day_key() -> u32 {
    let t = unsafe { GetLocalTime() };
    u32::from(t.wYear) * 10_000 + u32::from(t.wMonth) * 100 + u32::from(t.wDay)
}
fn changed(hwnd: HWND) {
    unsafe {
        let _ = InvalidateRect(Some(hwnd), None, false);
    }
}

// ShowWindow can synchronously validate paint messages while Host is still
// borrowed. Queue a full pass afterwards, including the unused part of each
// native edit/list box, which is only filled on WM_ERASEBKGND.
fn redraw_dialog(hwnd: HWND) {
    unsafe {
        let _ = RedrawWindow(
            Some(hwnd),
            None,
            None,
            RDW_INVALIDATE | RDW_ERASE | RDW_ALLCHILDREN,
        );
    }
}
fn notice(hwnd: HWND, value: &io::Error) {
    let message = wide(&value.to_string());
    unsafe {
        MessageBoxW(
            Some(hwnd),
            PCWSTR(message.as_ptr()),
            w!("桌面组件"),
            MB_ICONWARNING,
        );
    }
}
fn point(value: LPARAM) -> POINT {
    POINT {
        x: i32::from(value.0 as i16),
        y: i32::from((value.0 >> 16) as i16),
    }
}

unsafe extern "system" fn window_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        if msg == WM_NCCREATE {
            let data = (*(lp.0 as *const CREATESTRUCTW)).lpCreateParams;
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, data as isize);
            return DefWindowProcW(hwnd, msg, wp, lp);
        }
        if msg == WM_ERASEBKGND {
            return LRESULT(1);
        }
        if msg == WM_PRINT {
            return DefWindowProcW(hwnd, msg, wp, lp);
        }
        let Some(ctx) = (GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const Context).as_ref() else {
            return DefWindowProcW(hwnd, msg, wp, lp);
        };
        if msg == STOP && ctx.kind.is_none() {
            let _ = DestroyWindow(hwnd);
            return LRESULT(0);
        }
        if msg == WM_DESTROY && ctx.kind.is_none() {
            let _ = KillTimer(Some(hwnd), TICK);
            PostQuitMessage(0);
            return LRESULT(0);
        }
        let Ok(mut host) = (*ctx.host).try_borrow_mut() else {
            return DefWindowProcW(hwnd, msg, wp, lp);
        };
        let result = match (msg, ctx.kind) {
            (ROUTE, None) => {
                let commands = host
                    .bus
                    .commands
                    .lock()
                    .map(|mut queue| std::mem::take(&mut *queue))
                    .unwrap_or_default();
                for command in commands {
                    if let Err(error) = host.handle(command) {
                        notice(hwnd, &error);
                    }
                }
                Ok(())
            }
            (WM_TIMER, None) if wp.0 == TICK => {
                host.tick();
                Ok(())
            }
            (WM_PAINT, kind) => {
                let mut paint = PAINTSTRUCT::default();
                let dc = BeginPaint(hwnd, &mut paint);
                host.paint(hwnd, kind, dc, true);
                let _ = EndPaint(hwnd, &paint);
                Ok(())
            }
            (WM_PRINTCLIENT, kind) => {
                host.paint(hwnd, kind, HDC(wp.0 as _), false);
                Ok(())
            }
            (WM_COMMAND, None) if wp.0 >> 16 == 0 => host.manager_action(wp.0 & 0xffff),
            (WM_DRAWITEM, None) if lp.0 != 0 => {
                host.draw_manager_button(&*(lp.0 as *const DRAWITEMSTRUCT));
                return LRESULT(1);
            }
            (WM_SIZE | chrome::LAYOUT_CHANGED, None) => {
                host.update_manager();
                host.wake_glass();
                Ok(())
            }
            (WM_MOVE, None) => {
                host.wake_glass();
                Ok(())
            }
            (WM_GETMINMAXINFO, None) if lp.0 != 0 => {
                let dpi = GetDpiForWindow(hwnd).max(96) as i32;
                let info = &mut *(lp.0 as *mut MINMAXINFO);
                info.ptMinTrackSize.x = 748 * dpi / 96;
                info.ptMinTrackSize.y = 580 * dpi / 96;
                Ok(())
            }
            (WM_COMMAND, Some(kind)) if wp.0 & 0xffff == INPUT_SAVE => host.commit_input(kind),
            (WM_LBUTTONDOWN, Some(kind)) => {
                host.press(hwnd, kind, point(lp));
                Ok(())
            }
            (WM_MOUSEMOVE, Some(kind)) => {
                host.moving(hwnd, kind, point(lp));
                Ok(())
            }
            (WM_LBUTTONUP, Some(kind)) => host.release(hwnd, kind, point(lp)),
            (WM_LBUTTONDBLCLK, Some(kind)) if kind.photo().is_some() => {
                host.choose_photo(hwnd, kind)
            }
            (WM_CONTEXTMENU, Some(kind)) => host.popup(hwnd, kind),
            (WM_MOUSEWHEEL, Some(Kind::Music)) => {
                host.volume_wheel(hwnd, point(lp), ((wp.0 >> 16) as i16).signum() as i8)
            }
            (WM_KEYDOWN, Some(kind)) if wp.0 == VK_ESCAPE.0 as usize => {
                host.discard_input();
                host.toggle(kind)
            }
            (WM_KEYDOWN, Some(kind)) if wp.0 == VK_RETURN.0 as usize => {
                if host.input.as_ref().is_some_and(|v| v.kind == kind) {
                    host.commit_input(kind)
                } else {
                    host.popup(hwnd, kind)
                }
            }
            (WM_CLOSE, None) => {
                let _ = ShowWindow(hwnd, SW_HIDE);
                Ok(())
            }
            (WM_CLOSE, Some(kind)) => host.toggle(kind),
            (WM_CAPTURECHANGED | WM_CANCELMODE, Some(_)) => {
                host.drag = None;
                Ok(())
            }
            (WM_MOVING | WM_SIZING, None) if host.display_scope.is_some() => {
                fit_in(host.display_scope.unwrap(), &mut *(lp.0 as *mut RECT));
                return LRESULT(1);
            }
            (WM_DPICHANGED, kind) => {
                let suggested = *(lp.0 as *const RECT);
                if let Some(kind) = kind {
                    if !host.display_scope.is_some_and(empty) && host.views.contains_key(&kind) {
                        let mut layout = host.layout(kind);
                        (layout.x, layout.y) = (suggested.left, suggested.top);
                        host.store_geometry(kind, layout);
                        let _ = host.resize_view(kind);
                    }
                } else {
                    let _ = place_aux(hwnd, host.display_scope, Some(suggested));
                    host.update_manager();
                }
                changed(hwnd);
                Ok(())
            }
            _ => {
                // DefWindowProc dispatches WM_SIZE/WM_MOVE synchronously
                // while processing WM_WINDOWPOSCHANGED and SC_SIZE.
                drop(host);
                return DefWindowProcW(hwnd, msg, wp, lp);
            }
        };
        if let Err(error) = result {
            notice(hwnd, &error);
        }
        LRESULT(0)
    }
}

#[cfg(test)]
mod native_tests;
