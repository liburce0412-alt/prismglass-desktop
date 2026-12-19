mod backdrop;
#[cfg(test)]
mod capture_tests;
#[cfg(test)]
mod drop_tests;
mod gdi;
mod line;
mod markup;
pub use gdi::capture as capture_region;
pub mod file_drag;
mod shell;

use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    fs, io,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicIsize, Ordering},
        mpsc,
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant, SystemTime},
};

use prismglass_display::chrome;
use windows::{
    Win32::{
        Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM},
        Graphics::{Dwm::DwmFlush, Gdi::*},
        System::{
            DataExchange::{
                AddClipboardFormatListener, GetClipboardSequenceNumber,
                RemoveClipboardFormatListener,
            },
            LibraryLoader::GetModuleHandleW,
            Ole::{OleInitialize, OleUninitialize},
        },
        UI::{
            Controls::{DRAWITEMSTRUCT, ODS_DISABLED, ODS_FOCUS, ODS_SELECTED},
            HiDpi::{
                DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetDpiForMonitor, GetDpiForWindow,
                MDT_EFFECTIVE_DPI,
                SetThreadDpiAwarenessContext,
            },
            Input::KeyboardAndMouse::{
                EnableWindow, GetKeyState, HOT_KEY_MODIFIERS, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT,
                RegisterHotKey, ReleaseCapture, SetCapture, SetFocus, UnregisterHotKey, VK_CONTROL,
                VK_ESCAPE, VK_RETURN,
            },
            Shell::{DragAcceptFiles, HDROP},
            WindowsAndMessaging::*,
        },
    },
    core::{BOOL, PCWSTR, w},
};

use crate::{
    Annotation, Discarded, Editor, Image, Point, Region, Shelf, image::Ink, rope_height,
    swing_offset,
};
use gdi::{Surface, other, repaint, rgb};

const CLASS: PCWSTR = w!("PrismGlassScreenshotShelf");
pub const TOP_SURFACE: PCWSTR = w!("PrismGlass.TopSurface");
static ACTIVE_SHELF: AtomicIsize = AtomicIsize::new(0);
const WM_ACTION: u32 = WM_APP + 77;
const WM_RESERVE_TOP: u32 = WM_APP + 78;
const SHOW: usize = 1;
const CAPTURE: usize = 2;
const CLOSE: usize = 3;
const IMPORT: usize = 4;
const SNIP: usize = 5;
const CONFIGURE: usize = 8;
const DISPLAY_SCOPE: usize = 9;
const DARK: usize = 11;
const LIGHT: usize = 12;
const BACKDROP: usize = 13;
#[cfg(test)]
const TEST_CROP: usize = 6;
#[cfg(test)]
const TEST_CARD_POINT: usize = 7;
#[cfg(test)]
const TEST_EDGE: usize = 10;
const POLL: usize = 1;
const ANIMATE: usize = 2;
const HOLD: usize = 3;
const TEXT_ID: usize = 118;
const HOT_CAPTURE: i32 = 27;
const HOT_SHELF: i32 = 28;
const SHELF_BUTTON: i32 = 96;
const SHELF_STEP: i32 = SHELF_BUTTON + 5;
const DISABLE_EXTRA: i32 = 24;

/// Compatibility helper for a surface that will resize in its current position.
pub fn reserve_top_surface(window: HWND, relative_bottom: i32) -> io::Result<()> {
    let mut proposed = RECT::default();
    unsafe { GetWindowRect(window, &mut proposed) }.map_err(other)?;
    proposed.bottom = proposed.top.saturating_add(relative_bottom);
    reserve_top_surface_at(window, proposed)
}

/// Reserve the future *visible* footprint, not the old HWND's transparent backing
/// rectangle. This works for moving a saved or dragged island as well as expanding it.
pub fn reserve_top_surface_at(window: HWND, mut proposed: RECT) -> io::Result<()> {
    let shelf = HWND(ACTIVE_SHELF.load(Ordering::Acquire) as _);
    if shelf.is_invalid() || !unsafe { IsWindowVisible(shelf) }.as_bool() {
        return Ok(());
    }
    let mut pid = 0;
    let mut current = RECT::default();
    unsafe { GetWindowThreadProcessId(shelf, Some(&mut pid)) };
    if pid != std::process::id() {
        return Ok(());
    }
    unsafe { GetWindowRect(shelf, &mut current) }.map_err(other)?;
    let occupied = proposed.bottom;
    let target = unsafe { MonitorFromRect(&proposed, MONITOR_DEFAULTTONULL) };
    proposed.bottom = occupied.saturating_add(dpi_scale(shelf, 8));
    if target.is_invalid() || target != unsafe { MonitorFromWindow(shelf, MONITOR_DEFAULTTONULL) }
        || !intersects(proposed, current)
    {
        return Ok(());
    }
    let mut accepted = 0;
    let sent = unsafe {
        SendMessageTimeoutW(
            shelf,
            WM_RESERVE_TOP,
            WPARAM(window.0 as usize),
            LPARAM(occupied as isize),
            SMTO_ABORTIFHUNG | SMTO_BLOCK,
            50,
            Some(&mut accepted),
        )
    };
    if sent.0 == 0 || accepted == 0 {
        Err(io::Error::other("截图晾绳无法避让顶栏"))
    } else {
        Ok(())
    }
}

const TOOLBAR: [(i32, &str); 24] = [
    (100, "截图"),
    (101, "系统框选"),
    (102, "导入 PNG"),
    (103, "粘贴截图"),
    (104, "清空晾绳"),
    (105, "关闭截图功能"),
    (106, "收起"),
    (110, "箭头"),
    (111, "矩形"),
    (112, "文字"),
    (113, "马赛克"),
    (120, "红色"),
    (121, "金色"),
    (122, "绿色"),
    (123, "蓝色"),
    (124, "黑色"),
    (125, "白色"),
    (130, "线宽 4"),
    (131, "线宽 8"),
    (132, "线宽 12"),
    (114, "撤销"),
    (115, "重做"),
    (116, "保存上绳"),
    (117, "取消"),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Shortcut {
    pub modifiers: u32,
    pub key: u32,
}

impl Shortcut {
    pub fn ctrl_alt(key: u8) -> Self {
        Self {
            modifiers: (MOD_CONTROL | MOD_ALT).0,
            key: u32::from(key),
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct ShelfSources {
    pub capture_shortcut: Option<Shortcut>,
    pub shelf_shortcut: Option<Shortcut>,
    pub clipboard_monitor: bool,
    pub capture_directory: Option<PathBuf>,
    pub reveal_at_top_edge: bool,
}

pub struct ShelfOptions {
    pub data_dir: PathBuf,
    pub dark: bool,
    /// `None` uses all monitors. An empty rectangle suspends the shelf and capture sources.
    pub display_scope: Option<RECT>,
    pub capture_shortcut: Option<Shortcut>,
    pub shelf_shortcut: Option<Shortcut>,
    pub clipboard_monitor: bool,
    pub capture_directory: Option<PathBuf>,
    pub reveal_at_top_edge: bool,
    pub disable: Option<Box<dyn Fn() -> io::Result<()> + Send>>,
    #[cfg(test)]
    fixture_capture: Option<isize>,
    #[cfg(test)]
    desktop: Option<isize>,
}

impl ShelfOptions {
    pub fn new(data_dir: PathBuf) -> Self {
        Self {
            data_dir,
            dark: false,
            display_scope: None,
            capture_shortcut: Some(Shortcut::ctrl_alt(b'S')),
            shelf_shortcut: Some(Shortcut::ctrl_alt(b'T')),
            clipboard_monitor: false,
            capture_directory: None,
            reveal_at_top_edge: true,
            disable: None,
            #[cfg(test)]
            fixture_capture: None,
            #[cfg(test)]
            desktop: None,
        }
    }

    pub fn set_sources(&mut self, sources: ShelfSources) {
        self.capture_shortcut = sources.capture_shortcut;
        self.shelf_shortcut = sources.shelf_shortcut;
        self.clipboard_monitor = sources.clipboard_monitor;
        self.capture_directory = sources.capture_directory;
        self.reveal_at_top_edge = sources.reveal_at_top_edge;
    }
}

pub struct ShelfHandle {
    window: Arc<AtomicIsize>,
    backdrop: Arc<backdrop::Exchange>,
    pending: Arc<Mutex<Option<PathBuf>>>,
    settings: Arc<Mutex<Option<ShelfSources>>>,
    display_scope: Arc<Mutex<Option<RECT>>>,
    worker: Option<JoinHandle<()>>,
}

impl ShelfHandle {
    pub fn show(&self) -> io::Result<()> {
        self.post(SHOW)
    }
    pub fn capture(&self) -> io::Result<()> {
        self.post(CAPTURE)
    }
    pub fn system_snip(&self) -> io::Result<()> {
        self.post(SNIP)
    }
    pub fn close(&self) -> io::Result<()> {
        self.post(CLOSE)
    }

    pub fn configure(&self, sources: ShelfSources) -> io::Result<()> {
        *self
            .settings
            .lock()
            .map_err(|_| io::Error::other("截图设置暂不可用"))? = Some(sources);
        self.post(CONFIGURE)
    }

    pub fn set_display_scope(&self, scope: Option<RECT>) -> io::Result<()> {
        *self.display_scope.lock().map_err(other)? = scope;
        self.post(DISPLAY_SCOPE)
    }

    pub fn set_dark(&self, dark: bool) -> io::Result<()> {
        self.post(if dark { DARK } else { LIGHT })
    }

    pub fn import_png(&self, path: PathBuf) -> io::Result<()> {
        *self
            .pending
            .lock()
            .map_err(|_| io::Error::other("截图队列不可用"))? = Some(path);
        self.post(IMPORT)
    }

    pub fn wait(mut self) -> thread::Result<()> {
        self.worker.take().map_or(Ok(()), JoinHandle::join)
    }

    fn post(&self, action: usize) -> io::Result<()> {
        let window = self.window.load(Ordering::Acquire);
        if window == 0 {
            return Err(io::Error::other("截图晾绳已关闭"));
        }
        unsafe {
            PostMessageW(
                Some(HWND(window as _)),
                WM_ACTION,
                WPARAM(action),
                LPARAM(0),
            )
        }
        .map_err(other)
    }
}

impl Drop for ShelfHandle {
    fn drop(&mut self) {
        if let Some(worker) = self.worker.take() {
            let _ = self.close();
            let _ = worker.join();
        }
    }
}

pub fn start(options: ShelfOptions) -> io::Result<ShelfHandle> {
    let window = Arc::new(AtomicIsize::new(0));
    let backdrop = Arc::new(backdrop::Exchange::default());
    let worker_backdrop = backdrop.clone();
    let pending = Arc::new(Mutex::new(None));
    let settings = Arc::new(Mutex::new(None));
    let display_scope = Arc::new(Mutex::new(options.display_scope));
    let worker_window = window.clone();
    let worker_pending = pending.clone();
    let worker_settings = settings.clone();
    let worker_scope = display_scope.clone();
    let (ready, receive) = mpsc::sync_channel(1);
    let worker = thread::Builder::new()
        .name("PrismGlass screenshot shelf".to_owned())
        .spawn(move || {
            let report = ready.clone();
            if let Err(error) = run(
                options,
                worker_window.clone(),
                worker_pending,
                worker_settings,
                worker_scope,
                worker_backdrop,
                ready,
            ) {
                let _ = report.send(Err(error));
            }
            worker_window.store(0, Ordering::Release);
        })?;
    receive.recv().map_err(other)??;
    Ok(ShelfHandle {
        window,
        backdrop,
        pending,
        settings,
        display_scope,
        worker: Some(worker),
    })
}

struct Apartment;
impl Drop for Apartment {
    fn drop(&mut self) {
        unsafe {
            OleUninitialize();
        }
    }
}

fn run(
    options: ShelfOptions,
    handle: Arc<AtomicIsize>,
    pending: Arc<Mutex<Option<PathBuf>>>,
    settings: Arc<Mutex<Option<ShelfSources>>>,
    display_scope: Arc<Mutex<Option<RECT>>>,
    backdrop: Arc<backdrop::Exchange>,
    ready: mpsc::SyncSender<io::Result<()>>,
) -> io::Result<()> {
    #[cfg(test)]
    if let Some(desktop) = options.desktop {
        unsafe {
            windows::Win32::System::StationsAndDesktops::SetThreadDesktop(
                windows::Win32::System::StationsAndDesktops::HDESK(desktop as _),
            )
        }
        .map_err(other)?;
    }
    unsafe { OleInitialize(None) }.map_err(other)?;
    let _apartment = Apartment;
    let instance = HINSTANCE(unsafe { GetModuleHandleW(None) }.map_err(other)?.0);
    unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    let mut state = Box::new(RefCell::new(Ui::new(
        options,
        pending,
        settings,
        display_scope,
        backdrop,
    )?));
    let class = WNDCLASSW {
        style: CS_DBLCLKS,
        hInstance: instance,
        lpszClassName: CLASS,
        hCursor: unsafe { LoadCursorW(None, IDC_ARROW) }.map_err(other)?,
        lpfnWndProc: Some(procedure),
        ..Default::default()
    };
    if unsafe { RegisterClassW(&class) } == 0
        && io::Error::last_os_error().raw_os_error() != Some(1410)
    {
        return Err(io::Error::last_os_error());
    }
    let window = unsafe {
        CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_CONTROLPARENT,
            CLASS,
            w!("PrismGlass 截图晾绳"),
            WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            980,
            500,
            None,
            None,
            Some(instance),
            Some((&mut *state as *mut RefCell<Ui>).cast()),
        )
    }
    .map_err(other)?;
    if let Err(error) = state.borrow_mut().attach(window, instance) {
        let _ = unsafe { DestroyWindow(window) };
        return Err(error);
    }
    handle.store(window.0 as isize, Ordering::Release);
    ready.send(Ok(())).map_err(other)?;
    let mut message = MSG::default();
    loop {
        let reply = unsafe { GetMessageW(&mut message, None, 0, 0) };
        if reply.0 <= 0 {
            if reply.0 < 0 {
                let _ = unsafe { DestroyWindow(window) };
            }
            break;
        }
        let text_key = message.message == WM_KEYDOWN && message.hwnd == state.borrow().text;
        if text_key
            && matches!(message.wParam.0 as u16, key if key == VK_RETURN.0 || key == VK_ESCAPE.0)
        {
            let mut ui = state.borrow_mut();
            let result = ui.finish_text(window, message.wParam.0 == VK_RETURN.0 as usize);
            ui.native_error(window, result);
            continue;
        }
        if message.message == WM_KEYDOWN && message.wParam.0 == VK_ESCAPE.0 as usize {
            state.borrow_mut().cancel(window);
            continue;
        }
        if !text_key
            && message.message == WM_KEYDOWN
            && unsafe { GetKeyState(VK_CONTROL.0 as i32) } < 0
        {
            let action = match message.wParam.0 as u8 {
                b'Z' => Some(114),
                b'Y' => Some(115),
                _ => None,
            };
            if let Some(action) = action {
                state.borrow_mut().command(window, action);
                continue;
            }
        }
        if !unsafe { IsDialogMessageW(window, &message) }.as_bool() {
            unsafe {
                let _ = TranslateMessage(&message);
                DispatchMessageW(&message);
            }
        }
    }
    Ok(())
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tool {
    Arrow,
    Rectangle,
    Text,
    Mosaic,
}

struct Edit {
    editor: Editor,
    pixels: Image,
    preview: Surface,
    tool: Tool,
    ink: Ink,
    from: Option<Point>,
    typing: Option<Point>,
}

impl Edit {
    fn new(image: Image) -> Self {
        Self {
            editor: Editor::new(image.clone()),
            preview: Surface::new(&image.preview(1600, 1000)),
            pixels: image,
            tool: Tool::Arrow,
            ink: Ink::default(),
            from: None,
            typing: None,
        }
    }

    fn refresh(&mut self) -> io::Result<()> {
        self.pixels = self.editor.render_styled(gdi::rasterize_text)?;
        self.preview = Surface::new(&self.pixels.preview(1600, 1000));
        Ok(())
    }
}

struct Crop {
    image: Image,
    preview: Surface,
    previous: RECT,
    from: Option<Point>,
}

enum Mode {
    Shelf,
    Editor(Box<Edit>),
    Crop(Box<Crop>),
}

struct Pull {
    index: usize,
    start: Point,
    position: f64,
    sliding: bool,
}

struct Swing {
    index: usize,
    amplitude: f64,
    started: Instant,
}

struct Ui {
    options: ShelfOptions,
    backdrop: Arc<backdrop::Exchange>,
    glass: RefCell<Option<backdrop::Frame>>,
    store: Shelf,
    thumbs: Vec<Option<(Surface, u32, u32)>>,
    mode: Mode,
    buttons: Vec<(i32, HWND)>,
    text: HWND,
    text_font: HFONT,
    status: String,
    cursor: Point,
    drag: Option<Pull>,
    ole_drag_finished: bool,
    swing: Option<Swing>,
    selected: Option<usize>,
    hovered: Option<usize>,
    monitoring: bool,
    clip_sequence: u32,
    snip_sequence: Option<u32>,
    seen: HashMap<PathBuf, (SystemTime, u64)>,
    since: SystemTime,
    poll_count: u32,
    edge_was_active: bool,
    edge_since: Option<Instant>,
    shelf_area: Cell<Option<RECT>>,
    top_reservation: Cell<Option<(Instant, i32)>>,
    hover_open: bool,
    away_since: Option<Instant>,
    pending: Arc<Mutex<Option<PathBuf>>>,
    settings: Arc<Mutex<Option<ShelfSources>>>,
    display_scope: Arc<Mutex<Option<RECT>>>,
    resume_visible: bool,
}

impl Ui {
    fn new(
        options: ShelfOptions,
        pending: Arc<Mutex<Option<PathBuf>>>,
        settings: Arc<Mutex<Option<ShelfSources>>>,
        display_scope: Arc<Mutex<Option<RECT>>>,
        backdrop: Arc<backdrop::Exchange>,
    ) -> io::Result<Self> {
        let store = Shelf::open(&options.data_dir.join("shelf"))?;
        let mut ui = Self {
            options,
            backdrop,
            glass: RefCell::default(),
            store,
            thumbs: vec![],
            mode: Mode::Shelf,
            buttons: vec![],
            text: HWND::default(),
            text_font: HFONT::default(),
            status: "拖入 PNG 或开始截图".to_owned(),
            cursor: Point { x: 0, y: 0 },
            drag: None,
            ole_drag_finished: false,
            swing: None,
            selected: None,
            hovered: None,
            monitoring: false,
            clip_sequence: 0,
            snip_sequence: None,
            seen: HashMap::new(),
            since: SystemTime::now(),
            poll_count: 0,
            edge_was_active: false,
            edge_since: None,
            hover_open: false,
            shelf_area: Cell::new(None),
            top_reservation: Cell::new(None),
            away_since: None,
            pending,
            settings,
            display_scope,
            resume_visible: false,
        };
        ui.thumbnails();
        Ok(ui)
    }

    fn attach(&mut self, hwnd: HWND, instance: HINSTANCE) -> io::Result<()> {
        chrome::attach(hwnd, self.options.dark).map_err(other)?;
        chrome::set_header_height(hwnd, 43);
        chrome::set_drag_height(hwnd, 42);
        chrome::set_enabled(hwnd, false);
        for (id, label) in TOOLBAR {
            let label = shell::wide(label);
            let button = unsafe {
                CreateWindowExW(
                    WINDOW_EX_STYLE(0),
                    w!("BUTTON"),
                    PCWSTR(label.as_ptr()),
                    WS_CHILD | WS_TABSTOP | WINDOW_STYLE(BS_OWNERDRAW as u32),
                    0,
                    0,
                    0,
                    0,
                    Some(hwnd),
                    Some(HMENU(id as isize as _)),
                    Some(instance),
                    None,
                )
            }
            .map_err(other)?;
            self.buttons.push((id, button));
        }
        self.text = unsafe {
            CreateWindowExW(
                WS_EX_CLIENTEDGE,
                w!("EDIT"),
                w!(""),
                WS_CHILD | WS_TABSTOP | WINDOW_STYLE(ES_AUTOHSCROLL as u32),
                0,
                0,
                0,
                0,
                Some(hwnd),
                Some(HMENU(TEXT_ID as _)),
                Some(instance),
                None,
            )
        }
        .map_err(other)?;
        unsafe {
            SendMessageW(self.text, 0x00c5, Some(WPARAM(180)), None);
        }
        if !self.suspended() {
            self.start_sources(hwnd);
        }
        self.layout(hwnd);
        Ok(())
    }

    fn suspended(&self) -> bool {
        self.options.display_scope.is_some_and(empty)
    }

    fn start_sources(&mut self, hwnd: HWND) {
        unsafe {
            DragAcceptFiles(hwnd, true);
            SetTimer(Some(hwnd), POLL, 125, None);
        }
        self.hotkey(hwnd, HOT_CAPTURE, self.options.capture_shortcut);
        self.hotkey(hwnd, HOT_SHELF, self.options.shelf_shortcut);
        self.configure_clipboard(hwnd);
    }

    fn set_display_scope(&mut self, hwnd: HWND, scope: Option<RECT>) {
        if self.options.display_scope == scope {
            return;
        }
        let was_suspended = self.suspended();
        let was_visible = unsafe { IsWindowVisible(hwnd) }.as_bool();
        self.options.display_scope = scope;
        self.top_reservation.set(None);
        let suspended = self.suspended();
        let cropped = matches!(&self.mode, Mode::Crop(_));
        if cropped {
            unsafe {
                let _ = ShowWindow(hwnd, SW_HIDE);
            }
            self.cancel(hwnd);
        }
        self.edge_since = None;
        self.edge_was_active = false;
        self.hover_open = false;
        self.hovered = None;
        self.away_since = None;
        if suspended {
            self.resume_visible |= was_visible && !cropped;
            self.snip_sequence = None;
            self.drag = None;
            if let Mode::Editor(edit) = &mut self.mode {
                edit.from = None;
            }
            self.swing = None;
            unsafe {
                let _ = ReleaseCapture();
                let _ = ShowWindow(hwnd, SW_HIDE);
                let _ = KillTimer(Some(hwnd), POLL);
                let _ = KillTimer(Some(hwnd), ANIMATE);
                let _ = KillTimer(Some(hwnd), HOLD);
                let _ = UnregisterHotKey(Some(hwnd), HOT_CAPTURE);
                let _ = UnregisterHotKey(Some(hwnd), HOT_SHELF);
                DragAcceptFiles(hwnd, false);
            }
            self.configure_clipboard(hwnd);
            self.request_glass(hwnd);
            return;
        }
        if was_suspended {
            self.since = SystemTime::now();
            self.start_sources(hwnd);
        }
        let placed = self.place_panel(hwnd, self.work_area(hwnd), false);
        if placed && std::mem::take(&mut self.resume_visible) {
            unsafe {
                let _ = ShowWindow(hwnd, SW_SHOWNA);
            }
            self.request_glass(hwnd);
        }
    }

    fn hotkey(&mut self, hwnd: HWND, id: i32, key: Option<Shortcut>) {
        if let Some(key) = key {
            let result = unsafe {
                RegisterHotKey(
                    Some(hwnd),
                    id,
                    HOT_KEY_MODIFIERS(key.modifiers) | MOD_NOREPEAT,
                    key.key,
                )
            };
            if result.is_err() {
                let name = if id == HOT_CAPTURE {
                    "截图"
                } else {
                    "晾绳"
                };
                self.status = format!("{name}快捷键已被占用，仍可使用窗口按钮。");
            }
        }
    }

    fn configure_clipboard(&mut self, hwnd: HWND) {
        match (
            self.monitoring,
            self.options.clipboard_monitor && !self.suspended(),
        ) {
            (true, false) => unsafe {
                let _ = RemoveClipboardFormatListener(hwnd);
                self.monitoring = false;
            },
            (false, true) => unsafe {
                self.clip_sequence = GetClipboardSequenceNumber();
                match AddClipboardFormatListener(hwnd) {
                    Ok(()) => self.monitoring = true,
                    Err(_) => self.status = "无法启用剪贴板截图监听".to_owned(),
                }
            },
            _ => {}
        }
    }

    fn configure(&mut self, hwnd: HWND, sources: ShelfSources) {
        let capture = sources.capture_shortcut != self.options.capture_shortcut;
        let shelf = sources.shelf_shortcut != self.options.shelf_shortcut;
        if sources.capture_directory != self.options.capture_directory {
            self.since = SystemTime::now();
            self.seen.clear();
        }
        if sources.reveal_at_top_edge != self.options.reveal_at_top_edge {
            self.edge_since = None;
            self.edge_was_active = false;
        }
        self.options.set_sources(sources);
        if self.suspended() {
            return;
        }
        for (changed, id, key) in [
            (capture, HOT_CAPTURE, self.options.capture_shortcut),
            (shelf, HOT_SHELF, self.options.shelf_shortcut),
        ] {
            if changed {
                unsafe {
                    let _ = UnregisterHotKey(Some(hwnd), id);
                }
                self.hotkey(hwnd, id, key);
            }
        }
        self.configure_clipboard(hwnd);
        repaint(hwnd);
    }

    fn layout(&self, hwnd: HWND) {
        self.window_material(hwnd);
        let scale = self.scale(hwnd);
        let columns = self.toolbar_columns(hwnd);
        let mut column = 0;
        for &(id, button) in &self.buttons {
            let visible = match self.mode {
                Mode::Shelf => {
                    id < 110
                        && (id != 101 || self.options.display_scope.is_none())
                        && (!self.hover_open || self.thumbs.is_empty())
                }
                Mode::Editor(_) => id >= 110,
                Mode::Crop(_) => false,
            };
            unsafe {
                let _ = ShowWindow(button, if visible { SW_SHOWNA } else { SW_HIDE });
                if visible {
                    let (x, y, width, height) = if id >= 110 {
                        self.markup_button(hwnd, id)
                    } else {
                        let count = if self.options.display_scope.is_some() {
                            6
                        } else {
                            7
                        };
                        let offset = ((client(hwnd).right
                            - scale(columns.min(count) * SHELF_STEP + DISABLE_EXTRA))
                            / 2)
                        .max(0);
                        let y = if self.thumbs.is_empty() { 22 } else { 235 };
                        let extra_x = if id == 106 && column % columns > 0 {
                            DISABLE_EXTRA
                        } else {
                            0
                        };
                        let width = SHELF_BUTTON + if id == 105 { DISABLE_EXTRA } else { 0 };
                        let _ = MoveWindow(
                            button,
                            offset + scale((column % columns) * SHELF_STEP + extra_x),
                            scale(y + (column / columns) * 42),
                            scale(width),
                            scale(34),
                            false,
                        );
                        repaint(button);
                        column += 1;
                        continue;
                    };
                    let _ = MoveWindow(
                        button,
                        scale(x),
                        scale(y),
                        scale(width),
                        scale(height),
                        false,
                    );
                    repaint(button);
                    column += 1;
                }
            }
        }
        self.position_text(hwnd);
        self.update_tools();
        self.request_glass(hwnd);
    }

    fn toolbar_columns(&self, hwnd: HWND) -> i32 {
        let scale = self.scale(hwnd);
        ((client(hwnd).right - scale(32 + DISABLE_EXTRA)) / scale(SHELF_STEP)).max(1)
    }

    fn toolbar_height(&self, hwnd: HWND) -> i32 {
        let buttons = match self.mode {
            Mode::Shelf => {
                if self.options.display_scope.is_some() {
                    6
                } else {
                    7
                }
            }
            Mode::Editor(_) => return markup::Toolbar::new(hwnd).height(),
            Mode::Crop(_) => return 0,
        };
        55 + ((buttons - 1) / self.toolbar_columns(hwnd)) * 42
    }

    fn scale(&self, hwnd: HWND) -> impl Fn(i32) -> i32 + use<> {
        let dpi = window_dpi(hwnd);
        move |x| scale_px(dpi, x)
    }

    fn window_material(&self, hwnd: HWND) {
        let shelf = matches!(self.mode, Mode::Shelf);
        let editor = matches!(self.mode, Mode::Editor(_));
        if shelf {
            ACTIVE_SHELF.store(hwnd.0 as isize, Ordering::Release);
        } else {
            clear_active_shelf(hwnd);
        }
        if !editor {
            if unsafe { IsZoomed(hwnd).as_bool() || IsIconic(hwnd).as_bool() } {
                let _ = unsafe { ShowWindow(hwnd, SW_RESTORE) };
            }
            chrome::set_enabled(hwnd, false);
        }
        unsafe {
            let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
            let layered = WS_EX_LAYERED.0 as isize;
            let was_layered = ex & layered != 0;
            if shelf != was_layered {
                SetWindowLongPtrW(
                    hwnd,
                    GWL_EXSTYLE,
                    if shelf { ex | layered } else { ex & !layered },
                );
                if shelf {
                    let _ = SetLayeredWindowAttributes(hwnd, shelf_key(), 255, LWA_COLORKEY);
                }
            }
            let current = GetWindowLongPtrW(hwnd, GWL_STYLE);
            let frame = (WS_POPUP | WS_OVERLAPPEDWINDOW).0 as isize;
            let desired = if editor {
                (WS_OVERLAPPEDWINDOW.0 & !WS_CAPTION.0) as isize
            } else {
                WS_POPUP.0 as isize
            };
            if current & frame != desired {
                SetWindowLongPtrW(hwnd, GWL_STYLE, (current & !frame) | desired);
                if editor {
                    chrome::set_enabled(hwnd, true);
                }
                let _ = SetWindowPos(
                    hwnd,
                    None,
                    0,
                    0,
                    0,
                    0,
                    SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOZORDER,
                );
            }
        }
    }

    fn work_area(&self, hwnd: HWND) -> RECT {
        if let Some(rect) = self.options.display_scope.filter(|r| !empty(*r)) {
            return rect;
        }
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        unsafe {
            let monitor = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
            let _ = GetMonitorInfoW(monitor, &mut info);
        }
        info.rcWork
    }

    fn place_panel(&self, hwnd: HWND, area: RECT, reveal: bool) -> bool {
        if empty(area) {
            return false;
        }
        self.window_material(hwnd);
        let shelf = matches!(self.mode, Mode::Shelf);
        let dpi = if shelf {
            area_dpi(area, hwnd)
        } else {
            window_dpi(hwnd)
        };
        let scale = |value| scale_px(dpi, value);
        self.shelf_area.set(shelf.then_some(area));
        let top = if shelf {
            self.shelf_top(area, scale(8))
        } else {
            area.top
        };
        if top >= area.bottom {
            let _ = unsafe { ShowWindow(hwnd, SW_HIDE) };
            return false;
        }
        let width = if shelf {
            area.right - area.left
        } else {
            (area.right - area.left - scale(24)).max(1).min(scale(1120))
        };
        let columns = ((width - scale(32 + DISABLE_EXTRA)) / scale(SHELF_STEP)).max(1);
        let buttons = if self.options.display_scope.is_some() {
            6
        } else {
            7
        };
        let toolbar = 55 + ((buttons - 1) / columns) * 42;
        let height = if shelf {
            scale(
                toolbar
                    + if self.store.cards().is_empty() {
                        65
                    } else {
                        245
                    },
            )
        } else {
            scale(760)
        }
        .min((area.bottom - top - scale(16)).max(1));
        let x = area.left + (area.right - area.left - width) / 2;
        let y = if shelf {
            top
        } else {
            area.top + (area.bottom - area.top - height) / 2
        };
        let positioned = unsafe {
            SetWindowPos(
                hwnd,
                Some(if shelf { HWND_TOPMOST } else { HWND_NOTOPMOST }),
                x,
                y,
                width,
                height,
                SWP_NOACTIVATE
                    | if reveal {
                        SWP_SHOWWINDOW
                    } else {
                        SET_WINDOW_POS_FLAGS(0)
                    },
            )
        };
        if positioned.is_err() {
            return false;
        }
        self.layout(hwnd);
        true
    }

    fn position(&self, hwnd: HWND) {
        let Some(scope) = self.options.display_scope.filter(|rect| !empty(*rect)) else {
            return;
        };
        let mut rect = RECT::default();
        if unsafe { GetWindowRect(hwnd, &mut rect) }.is_ok() {
            fit_in(scope, &mut rect);
            unsafe {
                let _ = SetWindowPos(
                    hwnd,
                    None,
                    rect.left,
                    rect.top,
                    rect.right - rect.left,
                    rect.bottom - rect.top,
                    SWP_NOZORDER | SWP_NOACTIVATE,
                );
            }
            self.layout(hwnd);
        }
    }

    fn show(&mut self, hwnd: HWND) {
        if self.suspended() {
            self.resume_visible = true;
            return;
        }
        self.hover_open = false;
        self.away_since = None;
        if !self.place_panel(hwnd, self.work_area(hwnd), false) {
            return;
        }
        unsafe {
            let _ = ShowWindow(hwnd, SW_SHOWNORMAL);
            let _ = SetForegroundWindow(hwnd);
        }
        self.request_glass(hwnd);
    }

    fn open_image(&mut self, hwnd: HWND, image: Image) {
        self.hovered = None;
        self.drag = None;
        let _ = unsafe { KillTimer(Some(hwnd), HOLD) };
        // The selection and the editor share one HWND. Hide the old surface
        // until the new frame, toolbar and image have been sized together.
        let _ = unsafe { ShowWindow(hwnd, SW_HIDE) };
        self.mode = Mode::Editor(Box::new(Edit::new(image)));
        self.status.clear();
        let _ = unsafe { SetWindowTextW(hwnd, w!("标注截图")) };
        self.layout(hwnd);
        self.show(hwnd);
        repaint(hwnd);
    }

    fn import(&mut self, hwnd: HWND, path: &Path) -> io::Result<()> {
        if self.suspended() {
            return Err(io::Error::other("等待内屏连接后再导入图片"));
        }
        if !matches!(self.mode, Mode::Shelf) {
            return Err(io::Error::other("请先保存或取消当前截图"));
        }
        let image = Image::open_png(path)?;
        self.open_image(hwnd, image);
        Ok(())
    }

    fn thumbnails(&mut self) {
        self.hovered = None;
        self.thumbs = (0..self.store.cards().len())
            .map(|index| {
                let original = Image::open_png(&self.store.path(index)?).ok()?;
                let (width, height) = original.dimensions();
                let ratio = (136.0 / f64::from(width)).min(104.0 / f64::from(height));
                let w = (f64::from(width) * ratio).round().max(1.0) as u32;
                let h = (f64::from(height) * ratio).round().max(1.0) as u32;
                let image = original.preview(272, 208);
                Some((Surface::new(&image), w, h))
            })
            .collect();
    }

    fn capture(&mut self, hwnd: HWND) -> io::Result<()> {
        if self.suspended() {
            return Err(io::Error::other("等待内屏连接后再截图"));
        }
        if !matches!(self.mode, Mode::Shelf) {
            return Err(io::Error::other("请先保存或取消当前截图"));
        }
        self.position(hwnd);
        let mut previous = RECT::default();
        unsafe { GetWindowRect(hwnd, &mut previous) }.map_err(other)?;
        unsafe {
            let _ = ShowWindow(hwnd, SW_HIDE);
            let _ = DwmFlush();
        }
        self.request_glass(hwnd);
        #[cfg(test)]
        if let Some(fixture) = self.options.fixture_capture {
            let view = HWND(fixture as _);
            let (image, bounds) = gdi::capture_fixture(view)?;
            let Some(scope) = self.options.display_scope else {
                return self.begin_crop(hwnd, image, bounds, previous);
            };
            let visible = RECT {
                left: bounds.left.max(scope.left),
                top: bounds.top.max(scope.top),
                right: bounds.right.min(scope.right),
                bottom: bounds.bottom.min(scope.bottom),
            };
            let image = image.crop(Region {
                left: visible.left - bounds.left,
                top: visible.top - bounds.top,
                right: visible.right - bounds.left,
                bottom: visible.bottom - bounds.top,
            })?;
            return self.begin_crop(hwnd, image, visible, previous);
        }
        let bounds = self.options.display_scope.unwrap_or_else(|| unsafe {
            let x = GetSystemMetrics(SM_XVIRTUALSCREEN);
            let y = GetSystemMetrics(SM_YVIRTUALSCREEN);
            RECT {
                left: x,
                top: y,
                right: x + GetSystemMetrics(SM_CXVIRTUALSCREEN),
                bottom: y + GetSystemMetrics(SM_CYVIRTUALSCREEN),
            }
        });
        let image = match gdi::capture(bounds) {
            Ok(image) => image,
            Err(error) => {
                self.show(hwnd);
                return Err(error);
            }
        };
        self.begin_crop(hwnd, image, bounds, previous)
    }

    fn begin_crop(
        &mut self,
        hwnd: HWND,
        image: Image,
        bounds: RECT,
        previous: RECT,
    ) -> io::Result<()> {
        self.mode = Mode::Crop(Box::new(Crop {
            preview: Surface::new(&image.preview(3200, 1800)),
            image,
            previous,
            from: None,
        }));
        self.layout(hwnd);
        unsafe {
            SetWindowLongPtrW(hwnd, GWL_STYLE, (WS_POPUP | WS_CLIPCHILDREN).0 as isize);
            if let Err(error) = SetWindowPos(
                hwnd,
                Some(HWND_TOPMOST),
                bounds.left,
                bounds.top,
                bounds.right - bounds.left,
                bounds.bottom - bounds.top,
                SWP_FRAMECHANGED | SWP_SHOWWINDOW,
            ) {
                self.leave_crop(hwnd, previous);
                return Err(other(error));
            }
            let _ = SetForegroundWindow(hwnd);
            let _ = SetFocus(Some(hwnd));
        }
        repaint(hwnd);
        Ok(())
    }

    #[cfg(test)]
    fn crop_generated_png(&mut self, hwnd: HWND) -> io::Result<()> {
        let image = Image::open_png(
            &self
                .pending
                .lock()
                .map_err(other)?
                .take()
                .ok_or_else(|| io::Error::other("missing synthetic PNG"))?,
        )?;
        let mut previous = RECT::default();
        unsafe { GetWindowRect(hwnd, &mut previous) }.map_err(other)?;
        let (w, h) = image.dimensions();
        self.begin_crop(
            hwnd,
            image,
            RECT {
                left: previous.left,
                top: previous.top,
                right: previous.left + w as i32,
                bottom: previous.top + h as i32,
            },
            previous,
        )
    }

    fn leave_crop(&mut self, hwnd: HWND, previous: RECT) {
        self.mode = Mode::Shelf;
        self.window_material(hwnd);
        unsafe {
            let _ = SetWindowPos(
                hwnd,
                Some(HWND_NOTOPMOST),
                previous.left,
                previous.top,
                previous.right - previous.left,
                previous.bottom - previous.top,
                SWP_FRAMECHANGED
                    | if self.options.display_scope.is_none() {
                        SWP_SHOWWINDOW
                    } else {
                        SET_WINDOW_POS_FLAGS(0)
                    },
            );
        }
        self.layout(hwnd);
    }

    fn cancel(&mut self, hwnd: HWND) {
        unsafe {
            let _ = ReleaseCapture();
            let _ = KillTimer(Some(hwnd), HOLD);
        }
        self.hovered = None;
        self.drag = None;
        match &self.mode {
            Mode::Crop(crop) => {
                let previous = crop.previous;
                self.leave_crop(hwnd, previous);
                unsafe {
                    let _ = ShowWindow(hwnd, SW_HIDE);
                }
            }
            Mode::Editor(_) => {
                self.mode = Mode::Shelf;
                let _ = unsafe { SetWindowTextW(hwnd, w!("PrismGlass 截图晾绳")) };
                self.status = "已取消本次标注".to_owned();
                self.place_panel(hwnd, self.work_area(hwnd), false);
            }
            Mode::Shelf => {
                self.hover_open = false;
                self.away_since = None;
                unsafe {
                    let _ = ShowWindow(hwnd, SW_HIDE);
                }
            }
        }
        self.request_glass(hwnd);
        repaint(hwnd);
    }

    fn native_error(&mut self, hwnd: HWND, result: io::Result<()>) {
        if let Err(error) = result {
            self.status = error.to_string();
        }
        repaint(hwnd);
    }

    fn command(&mut self, hwnd: HWND, id: i32) {
        if self.suspended() {
            return;
        }
        if matches!(self.mode, Mode::Editor(_)) && id >= 110 {
            if let Err(error) = self.finish_text(hwnd, id != 117) {
                self.native_error(hwnd, Err(error));
                return;
            }
            self.status.clear();
        }
        let result = match id {
            100 => self.capture(hwnd),
            101 if self.options.display_scope.is_some() => self.capture(hwnd),
            101 => {
                let before = unsafe { GetClipboardSequenceNumber() };
                shell::snipping_tool(hwnd).map(|()| {
                    self.snip_sequence = Some(before);
                    self.status = "框选完成后点「粘贴截图」".to_owned();
                })
            }
            102 => shell::pick_file(hwnd).map_or(Ok(()), |path| self.import(hwnd, &path)),
            103 => match self.paste_if_new(unsafe { GetClipboardSequenceNumber() }, || {
                shell::paste(hwnd)
            }) {
                Ok(Some(image)) => {
                    self.open_image(hwnd, image);
                    Ok(())
                }
                Ok(None) => Err(io::Error::other("剪贴板中没有可粘贴的图片")),
                Err(error) => Err(error),
            },
            104 => self.store.clear().map(|()| {
                self.selected = None;
                self.thumbnails();
                self.status = "已清空晾绳，图像文件已保留".to_owned();
                self.place_panel(hwnd, self.work_area(hwnd), false);
            }),
            105 => (|| {
                if let Some(disable) = &self.options.disable {
                    disable()?;
                }
                unsafe { PostMessageW(Some(hwnd), WM_ACTION, WPARAM(CLOSE), LPARAM(0)) }
                    .map_err(other)
            })(),
            106 => {
                self.cancel(hwnd);
                Ok(())
            }
            110..=113 => {
                if let Mode::Editor(edit) = &mut self.mode {
                    edit.tool = [Tool::Arrow, Tool::Rectangle, Tool::Text, Tool::Mosaic]
                        [(id - 110) as usize];
                }
                Ok(())
            }
            120..=125 | 130..=132 => {
                if let Mode::Editor(edit) = &mut self.mode {
                    if id < 130 {
                        edit.ink.color = markup::COLORS[(id - 120) as usize];
                    } else {
                        edit.ink.width = markup::WIDTHS[(id - 130) as usize];
                    }
                }
                Ok(())
            }
            114 | 115 => match &mut self.mode {
                Mode::Editor(edit) => {
                    if id == 114 {
                        edit.editor.undo();
                    } else {
                        edit.editor.redo();
                    }
                    edit.refresh()
                }
                _ => Ok(()),
            },
            116 => match &self.mode {
                Mode::Editor(edit) => self.store.save(&edit.pixels).map(|index| {
                    self.mode = Mode::Shelf;
                    let _ = unsafe { SetWindowTextW(hwnd, w!("PrismGlass 截图晾绳")) };
                    self.selected = Some(index);
                    self.thumbnails();
                    self.place_panel(hwnd, self.work_area(hwnd), false);
                    self.status = "PNG 已保存并上绳".to_owned();
                }),
                _ => Ok(()),
            },
            117 => {
                self.cancel(hwnd);
                Ok(())
            }
            _ => Ok(()),
        };
        self.update_tools();
        self.native_error(hwnd, result);
    }

    fn canvas(&self, hwnd: HWND) -> RECT {
        let scale = self.scale(hwnd);
        let mut bounds = client(hwnd);
        bounds.left += scale(16);
        bounds.right = (bounds.right - scale(16)).max(bounds.left + 1);
        bounds.top += scale(self.toolbar_height(hwnd) + 16);
        bounds.bottom = (bounds.bottom - scale(16)).max(bounds.top + 1);
        bounds
    }

    fn image_point(&self, hwnd: HWND, point: Point, require_hit: bool) -> Option<Point> {
        let Mode::Editor(edit) = &self.mode else {
            return None;
        };
        let (w, h) = edit.pixels.dimensions();
        let rect = fit(self.canvas(hwnd), w, h);
        if require_hit && !contains(rect, point) {
            return None;
        }
        Some(Point {
            x: (((point.x - rect.left) as i64 * i64::from(w)) / (rect.right - rect.left) as i64)
                .clamp(0, i64::from(w) - 1) as i32,
            y: (((point.y - rect.top) as i64 * i64::from(h)) / (rect.bottom - rect.top) as i64)
                .clamp(0, i64::from(h) - 1) as i32,
        })
    }

    fn down(&mut self, hwnd: HWND, point: Point) {
        self.ole_drag_finished = false;
        self.cursor = point;
        if let Err(error) = self.finish_text(hwnd, true) {
            self.native_error(hwnd, Err(error));
            return;
        }
        let image_point = self.image_point(hwnd, point, true);
        match &mut self.mode {
            Mode::Crop(crop) => {
                crop.from = Some(point);
                unsafe {
                    SetCapture(hwnd);
                }
            }
            Mode::Editor(edit) => {
                if let Some(point) = image_point {
                    if edit.tool == Tool::Text {
                        self.start_text(hwnd, point);
                    } else {
                        edit.from = Some(point);
                        unsafe {
                            SetCapture(hwnd);
                        }
                    }
                }
            }
            Mode::Shelf => {
                if let Some((index, action)) = self.hover_action(hwnd, point) {
                    self.card_action(hwnd, index, action);
                    return;
                }
                if let Some(index) = self.card_at(hwnd, point) {
                    self.selected = Some(index);
                    let position = self.store.cards()[index].position();
                    self.drag = Some(Pull {
                        index,
                        start: point,
                        position,
                        sliding: false,
                    });
                    self.swing = None;
                    unsafe {
                        SetCapture(hwnd);
                        SetTimer(Some(hwnd), HOLD, 450, None);
                    }
                }
            }
        }
        repaint(hwnd);
    }

    fn pointer(&mut self, hwnd: HWND, point: Point) {
        self.cursor = point;
        let scale = self.scale(hwnd);
        let (left, right) = self.anchors(hwnd);
        if let Some(drag) = &mut self.drag {
            let dx = point.x - drag.start.x;
            let dy = point.y - drag.start.y;
            if !drag.sliding {
                if dx.abs() + dy.abs() <= scale(6) {
                    return;
                }
                drag.sliding = true;
                let _ = unsafe { KillTimer(Some(hwnd), HOLD) };
            }
            if point.y - drag.start.y > scale(70) {
                let path = self.store.path(drag.index);
                self.drag = None;
                unsafe {
                    let _ = ReleaseCapture();
                }
                if let Some(path) = path {
                    #[cfg(test)]
                    if std::env::var_os("PRISMGLASS_SHELF_DROP_RECEIVER").is_some() {
                        eprintln!("Shelf crossed its downward threshold and entered DoDragDrop");
                    }
                    self.status = match shell::drag_copy(&path) {
                        Ok(true) => "图片已拖出，晾绳中的文件仍可用".to_owned(),
                        Ok(false) => "拖放已取消".to_owned(),
                        Err(error) => error.to_string(),
                    };
                    self.ole_drag_finished = true;
                }
            } else {
                if let Some(card) = self.store.cards().get(drag.index) {
                    drag.position =
                        (card.position() + f64::from(dx) / f64::from(right - left)).clamp(0.0, 1.0);
                }
            }
            repaint(hwnd);
        } else if matches!(&self.mode, Mode::Crop(crop) if crop.from.is_some())
            || matches!(&self.mode, Mode::Editor(edit) if edit.from.is_some())
        {
            repaint(hwnd);
        } else if matches!(self.mode, Mode::Shelf) {
            self.hover(hwnd, point);
        }
    }

    fn up(&mut self, hwnd: HWND, point: Point) {
        self.cursor = point;
        let end = self.image_point(hwnd, point, false);
        let result = match &mut self.mode {
            Mode::Crop(crop) => {
                let previous = crop.previous;
                let Some(start) = crop.from.take() else {
                    return;
                };
                unsafe {
                    let _ = ReleaseCapture();
                }
                let region = Region::between(start, point);
                if region.left == region.right || region.top == region.bottom {
                    repaint(hwnd);
                    return;
                }
                match crop.image.crop(region) {
                    Ok(image) => {
                        self.open_image(hwnd, image);
                        Ok(())
                    }
                    Err(error) => {
                        self.leave_crop(hwnd, previous);
                        Err(error)
                    }
                }
            }
            Mode::Editor(edit) => {
                let Some(start) = edit.from.take() else {
                    return;
                };
                unsafe {
                    let _ = ReleaseCapture();
                }
                if let Some(end) = end.filter(|end| *end != start) {
                    let region = Region::between(start, end);
                    let mark = match edit.tool {
                        Tool::Arrow => Annotation::Arrow(start, end),
                        Tool::Mosaic => Annotation::Mosaic(region),
                        Tool::Rectangle => Annotation::Rectangle(region),
                        Tool::Text => return,
                    };
                    edit.editor.add_styled(mark, edit.ink);
                    edit.refresh()
                } else {
                    Ok(())
                }
            }
            Mode::Shelf => {
                let Some(drag) = self.drag.take() else { return };
                unsafe {
                    let _ = ReleaseCapture();
                    let _ = KillTimer(Some(hwnd), HOLD);
                }
                if !drag.sliding {
                    self.card_action(hwnd, drag.index, 1);
                    return;
                } else {
                    self.store.move_to(drag.index, drag.position).map(|()| {
                        self.swing = Some(Swing {
                            index: drag.index,
                            amplitude: f64::from((point.x - drag.start.x).clamp(-58, 58)) * 0.4,
                            started: Instant::now(),
                        });
                        unsafe {
                            SetTimer(Some(hwnd), ANIMATE, 16, None);
                        }
                    })
                }
            }
        };
        self.update_tools();
        self.native_error(hwnd, result);
    }

    fn anchors(&self, hwnd: HWND) -> (i32, i32) {
        let width = client(hwnd).right;
        let margin = self.scale(hwnd)(76).min(width / 3);
        (margin, (width - margin).max(margin + 1))
    }

    fn positions(&self) -> Vec<(f64, f64)> {
        self.thumbs
            .iter()
            .enumerate()
            .map(|(index, thumb)| {
                let card = &self.store.cards()[index];
                let position = self
                    .drag
                    .as_ref()
                    .filter(|drag| drag.index == index)
                    .map_or(card.position(), |drag| drag.position);
                let area = thumb.as_ref().map_or(2200.0, |(_, w, h)| f64::from(w * h));
                (position, area)
            })
            .collect()
    }

    fn card_bounds(&self, hwnd: HWND) -> Vec<RECT> {
        let loads = self.positions();
        let (left, right) = self.anchors(hwnd);
        let scale = self.scale(hwnd);
        loads
            .iter()
            .enumerate()
            .map(|(index, &(position, _))| {
                let swing = self
                    .swing
                    .as_ref()
                    .filter(|s| s.index == index)
                    .map_or(0.0, |s| {
                        swing_offset(s.amplitude, s.started.elapsed().as_secs_f64())
                    });
                let x = left + ((right - left) as f64 * position + swing).round() as i32;
                let top = scale(15 + rope_height(position, loads.iter().copied()).round() as i32);
                let (w, h) = self.thumbs[index]
                    .as_ref()
                    .map_or((96, 60), |(_, w, h)| (*w, *h));
                let width = scale(w as i32 + 8);
                let height = scale(h as i32 + 8);
                RECT {
                    left: x - width / 2,
                    top,
                    right: x - width / 2 + width,
                    bottom: top + height,
                }
            })
            .collect()
    }

    fn card_at(&self, hwnd: HWND, point: Point) -> Option<usize> {
        self.card_bounds(hwnd)
            .iter()
            .rposition(|rect| contains(*rect, point))
    }

    fn menu(&mut self, hwnd: HWND, point: Option<Point>) {
        if !matches!(self.mode, Mode::Shelf) {
            return;
        }
        let mut cursor = POINT::default();
        if let Some(p) = point {
            cursor = POINT { x: p.x, y: p.y };
        } else {
            let _ = unsafe { GetCursorPos(&mut cursor) };
        }
        let mut hit = cursor;
        unsafe {
            let _ = ScreenToClient(hwnd, &mut hit);
        }
        let Some(index) = (match point {
            Some(_) => self.card_at(hwnd, Point { x: hit.x, y: hit.y }),
            None => self.selected,
        }) else {
            return;
        };
        let action = unsafe {
            let Ok(menu) = CreatePopupMenu() else { return };
            for (item, label) in [
                (1, w!("复制图片")),
                (2, w!("打开文件")),
                (3, w!("编辑副本")),
                (4, w!("仅取下（保留文件）")),
                (5, w!("移入回收站")),
            ] {
                let _ = AppendMenuW(menu, MF_STRING, item, label);
            }
            let action = TrackPopupMenu(
                menu,
                TPM_RETURNCMD | TPM_RIGHTBUTTON,
                cursor.x,
                cursor.y,
                None,
                hwnd,
                None,
            )
            .0;
            let _ = DestroyMenu(menu);
            action
        };
        self.card_action(hwnd, index, action);
    }

    fn card_action(&mut self, hwnd: HWND, index: usize, action: i32) {
        let Some(path) = self.store.path(index) else {
            return;
        };
        let result = match action {
            1 => Image::open_png(&path)
                .and_then(|image| shell::copy(hwnd, &image))
                .map(|()| {
                    self.clip_sequence = unsafe { GetClipboardSequenceNumber() };
                    self.status = "已复制图片".into();
                }),
            2 => shell::open(hwnd, &path),
            3 => self.import(hwnd, &path),
            4 => self.store.take_down(index).map(|_| {
                self.selected = None;
                self.thumbnails();
                self.status = "图片已取下，文件已保留".to_owned();
            }),
            5 => {
                let message = shell::wide(&format!(
                    "将这张截图移入 Windows 回收站？\n{}",
                    path.display()
                ));
                if unsafe {
                    MessageBoxW(
                        Some(hwnd),
                        PCWSTR(message.as_ptr()),
                        w!("移入回收站"),
                        MB_ICONQUESTION | MB_YESNO | MB_DEFBUTTON2,
                    )
                } != IDYES
                {
                    return;
                }
                self.store
                    .discard(index, |path| shell::recycle(hwnd, path))
                    .map(|outcome| {
                        self.selected = None;
                        self.thumbnails();
                        self.status = match outcome {
                            Discarded::Recycled => "图片已移入回收站".to_owned(),
                            Discarded::AlreadyMissing => "文件已不存在，卡片已取下".to_owned(),
                            Discarded::Preserved { path, error } => format!(
                                "已取下，无法回收。原文件保留在 {}。{error}",
                                path.display()
                            ),
                        };
                    })
            }
            _ => Ok(()),
        };
        if matches!(action, 4 | 5) && self.thumbs.is_empty() {
            self.place_panel(hwnd, self.work_area(hwnd), false);
        }
        self.native_error(hwnd, result);
    }

    fn clipboard(&mut self, hwnd: HWND) {
        if !self.monitoring {
            return;
        }
        let sequence = unsafe { GetClipboardSequenceNumber() };
        if sequence == 0 || sequence == self.clip_sequence {
            return;
        }
        self.clip_sequence = sequence;
        if let Ok(Some(image)) = self.paste_if_new(sequence, || shell::paste(hwnd)) {
            self.add_received(hwnd, image);
        }
    }

    fn paste_if_new(
        &mut self,
        sequence: u32,
        load: impl FnOnce() -> io::Result<Option<Image>>,
    ) -> io::Result<Option<Image>> {
        if self
            .snip_sequence
            .is_some_and(|before| sequence == 0 || sequence == before)
        {
            return Err(io::Error::other("系统框选没有产生新截图"));
        }
        let image = load()?;
        if image.is_some() {
            self.snip_sequence = None;
        }
        Ok(image)
    }

    fn add_received(&mut self, hwnd: HWND, image: Image) {
        let len = self.store.cards().len();
        let result = self.store.save(&image).map(|_| {
            if self.store.cards().len() != len || len == 24 {
                self.thumbnails();
                if len == 0
                    && matches!(self.mode, Mode::Shelf)
                    && unsafe { IsWindowVisible(hwnd) }.as_bool()
                {
                    self.place_panel(hwnd, self.work_area(hwnd), false);
                }
            }
        });
        self.native_error(hwnd, result);
    }

    fn edge(&mut self, hwnd: HWND, p: POINT) {
        if let Some(area) = top_edge(self.options.display_scope, p) {
            if !self.edge_was_active
                && !unsafe { IsWindowVisible(hwnd) }.as_bool()
                && self.edge_since.get_or_insert_with(Instant::now).elapsed()
                    >= Duration::from_millis(260)
            {
                self.edge_was_active = true;
                self.hover_open = true;
                self.away_since = None;
                self.place_panel(hwnd, area, true);
            }
        } else {
            self.edge_was_active = false;
            self.edge_since = None;
        }
        if self.hover_open {
            let mut r = RECT::default();
            let bounds_known = unsafe { GetWindowRect(hwnd, &mut r) }.is_ok();
            // The pointer may cross the desktop surface reserved above the shelf.
            if let Some(area) = self.shelf_area.get() {
                r.top = area.top;
            }
            if !bounds_known || self.drag.is_some() || contains(r, Point { x: p.x, y: p.y }) {
                self.away_since = None;
            } else if self.away_since.get_or_insert_with(Instant::now).elapsed()
                >= Duration::from_millis(550)
            {
                self.cancel(hwnd);
            }
        }
    }

    fn refresh_shelf_position(&self, hwnd: HWND) {
        if !matches!(self.mode, Mode::Shelf) || !unsafe { IsWindowVisible(hwnd) }.as_bool() {
            return;
        }
        if let Some(area) = self.shelf_area.get() {
            let mut bounds = RECT::default();
            let top = self.shelf_top(area, self.scale(hwnd)(8));
            if unsafe { GetWindowRect(hwnd, &mut bounds) }.is_ok() && bounds.top != top {
                self.place_panel(hwnd, area, false);
            }
        }
    }

    fn shelf_top(&self, area: RECT, gap: i32) -> i32 {
        let occupied = self
            .top_reservation
            .get()
            .filter(|(since, _)| since.elapsed() < Duration::from_millis(250))
            .map_or(area.top, |(_, bottom)| bottom)
            .max(top_surface_bottom(area));
        shelf_top(area, occupied, gap)
    }

    fn reserve_top(&self, hwnd: HWND, source: HWND, occupied: i32) -> bool {
        let Some(area) = self.shelf_area.get() else {
            return true;
        };
        if !matches!(self.mode, Mode::Shelf) || !unsafe { IsWindowVisible(hwnd) }.as_bool() {
            return true;
        }
        let mut pid = 0;
        unsafe { GetWindowThreadProcessId(source, Some(&mut pid)) };
        if pid != std::process::id()
            || unsafe { GetPropW(source, TOP_SURFACE) }.is_invalid()
        {
            return false;
        }
        // The old region need not overlap the shelf: an island may be dragged
        // into its territory. The sender already checked the future rectangle.
        if occupied <= area.top || unsafe { MonitorFromWindow(source, MONITOR_DEFAULTTONULL) }
            != unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONULL) }
        {
            return true;
        }
        let top = shelf_top(area, occupied, self.scale(hwnd)(8));
        let mut current = RECT::default();
        if unsafe { GetWindowRect(hwnd, &mut current) }.is_err() {
            return false;
        }
        if current.top < top {
            self.top_reservation.set(Some((Instant::now(), occupied)));
            self.place_panel(hwnd, area, false);
            return !unsafe { IsWindowVisible(hwnd) }.as_bool()
                || (unsafe { GetWindowRect(hwnd, &mut current) }.is_ok() && current.top >= top);
        }
        true
    }

    fn poll(&mut self, hwnd: HWND) {
        if self.suspended() {
            return;
        }
        self.refresh_shelf_position(hwnd);
        if self.hovered.is_some() && self.drag.is_none() && matches!(self.mode, Mode::Shelf) {
            let mut cursor = POINT::default();
            if unsafe {
                GetCursorPos(&mut cursor).is_ok() && ScreenToClient(hwnd, &mut cursor).as_bool()
            } {
                self.hover(
                    hwnd,
                    Point {
                        x: cursor.x,
                        y: cursor.y,
                    },
                );
            }
        }
        if self.options.reveal_at_top_edge && matches!(self.mode, Mode::Shelf) {
            let mut p = POINT::default();
            if unsafe { GetCursorPos(&mut p) }.is_ok() {
                self.edge(hwnd, p);
            }
        }
        self.poll_count = self.poll_count.wrapping_add(1);
        if self.poll_count % 8 != 0 || self.drag.is_some() {
            return;
        }
        if self.store.prune_missing().unwrap_or(false) {
            self.selected = None;
            self.thumbnails();
            repaint(hwnd);
        }
        let Some(folder) = self.options.capture_directory.clone() else {
            return;
        };
        let Ok(files) = fs::read_dir(folder) else {
            return;
        };
        for item in files.flatten() {
            let path = item.path();
            if !path
                .extension()
                .is_some_and(|value| value.eq_ignore_ascii_case("png"))
            {
                continue;
            }
            let Ok(meta) = item.metadata() else { continue };
            if !meta.is_file() {
                continue;
            }
            let Ok(modified) = meta.modified() else {
                continue;
            };
            if modified < self.since
                || SystemTime::now()
                    .duration_since(modified)
                    .map_or(true, |age| age < Duration::from_millis(400))
            {
                continue;
            }
            let key = (modified, meta.len());
            if self.seen.insert(path.clone(), key) == Some(key) {
                continue;
            }
            if let Ok(image) = Image::open_png(&path) {
                self.add_received(hwnd, image);
            }
        }
    }

    fn paint(&self, hwnd: HWND, dc: HDC) {
        let bounds = client(hwnd);
        let scale = self.scale(hwnd);
        match &self.mode {
            Mode::Crop(crop) => {
                gdi::fill(dc, bounds, rgb(0, 0, 0));
                crop.preview.draw(dc, bounds);
                let header = RECT {
                    left: scale(16),
                    top: scale(12),
                    right: (bounds.right - scale(16)).min(scale(434)),
                    bottom: scale(46),
                };
                gdi::caption(
                    dc,
                    header,
                    scale(14),
                    "拖出矩形截图 · Esc 取消",
                    None,
                    self.options.dark,
                );
                if let Some(from) = crop.from {
                    let r = Region::between(from, self.cursor);
                    gdi::pen(dc, 2, rgb(247, 215, 102), || unsafe {
                        let _ = Rectangle(dc, r.left, r.top, r.right, r.bottom);
                    });
                }
            }
            Mode::Editor(edit) => self.paint_editor(hwnd, dc, edit),
            Mode::Shelf => {
                gdi::fill(dc, bounds, shelf_key());
                self.paint_line(hwnd, dc);
            }
        }
    }

    fn draw_button(&self, draw: &DRAWITEMSTRUCT) {
        let id = draw.CtlID as i32;
        let Some((_, label)) = TOOLBAR.iter().find(|(i, _)| *i == id) else {
            return;
        };
        let scale = self.scale(draw.hwndItem);
        if let Mode::Editor(edit) = &self.mode {
            self.draw_markup_button(draw, edit, label);
            return;
        }
        gdi::fill(
            draw.hDC,
            draw.rcItem,
            if matches!(self.mode, Mode::Shelf) {
                shelf_key()
            } else {
                rgb(25, 29, 40)
            },
        );
        let active = draw.itemState.0 & ODS_SELECTED.0 != 0 || id == 100;
        let disabled = draw.itemState.0 & ODS_DISABLED.0 != 0;
        let focus = draw.itemState.0 & ODS_FOCUS.0 != 0;
        if !active && !disabled && self.paint_shelf_button(draw, label, focus) {
            return;
        }
        gdi::caption(
            draw.hDC,
            draw.rcItem,
            scale(14),
            label,
            Some((active, disabled, focus)),
            self.options.dark,
        );
    }
}

fn shelf_key() -> windows::Win32::Foundation::COLORREF {
    rgb(1, 0, 2)
}

#[cfg(test)]
fn is_crop_overlay(hwnd: HWND) -> bool {
    unsafe {
        GetWindowLongPtrW(hwnd, GWL_STYLE) as u32 & WS_POPUP.0 != 0
            && GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32 & WS_EX_LAYERED.0 == 0
    }
}

fn client(hwnd: HWND) -> RECT {
    let mut rect = RECT::default();
    unsafe {
        let _ = GetClientRect(hwnd, &mut rect);
    }
    rect
}

fn fit(rect: RECT, width: u32, height: u32) -> RECT {
    let (w, h) = (
        (rect.right - rect.left).max(1),
        (rect.bottom - rect.top).max(1),
    );
    let scale = (w as f64 / width as f64).min(h as f64 / height as f64);
    let (dw, dh) = (
        (width as f64 * scale).round().max(1.0) as i32,
        (height as f64 * scale).round().max(1.0) as i32,
    );
    let (left, top) = (rect.left + (w - dw) / 2, rect.top + (h - dh) / 2);
    RECT {
        left,
        top,
        right: left + dw,
        bottom: top + dh,
    }
}

fn contains(rect: RECT, point: Point) -> bool {
    point.x >= rect.left && point.x < rect.right && point.y >= rect.top && point.y < rect.bottom
}

fn point(lp: LPARAM) -> Point {
    Point {
        x: i32::from(lp.0 as i16),
        y: i32::from((lp.0 >> 16) as i16),
    }
}

fn empty(rect: RECT) -> bool {
    rect.left >= rect.right || rect.top >= rect.bottom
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

fn shelf_top(area: RECT, occupied_bottom: i32, gap: i32) -> i32 {
    crate::avoidance::shelf_top(area.top, occupied_bottom, gap)
}

fn dpi_scale(hwnd: HWND, amount: i32) -> i32 {
    scale_px(window_dpi(hwnd), amount)
}

fn window_dpi(hwnd: HWND) -> u32 {
    unsafe { GetDpiForWindow(hwnd) }.max(96)
}

fn scale_px(dpi: u32, amount: i32) -> i32 {
    (amount * dpi.max(96) as i32 + 48) / 96
}

fn area_dpi(area: RECT, hwnd: HWND) -> u32 {
    let mut dpi = window_dpi(hwnd);
    let mut dpi_y = dpi;
    let monitor = unsafe { MonitorFromRect(&area, MONITOR_DEFAULTTONEAREST) };
    let _ = unsafe { GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi, &mut dpi_y) };
    dpi
}

fn clear_active_shelf(hwnd: HWND) {
    let _ = ACTIVE_SHELF.compare_exchange(hwnd.0 as isize, 0, Ordering::AcqRel, Ordering::Relaxed);
}

fn intersects(a: RECT, b: RECT) -> bool {
    a.left < b.right && a.right > b.left && a.top < b.bottom && a.bottom > b.top
}

fn top_surface_bottom(area: RECT) -> i32 {
    struct Occupancy {
        area: RECT,
        process: u32,
        bottom: i32,
    }

    unsafe extern "system" fn visit(window: HWND, context: LPARAM) -> BOOL {
        let occupancy = unsafe { &mut *(context.0 as *mut Occupancy) };
        let mut pid = 0;
        unsafe {
            GetWindowThreadProcessId(window, Some(&mut pid));
            if pid != occupancy.process
                || !IsWindowVisible(window).as_bool()
                || GetPropW(window, TOP_SURFACE).is_invalid()
            {
                return BOOL(1);
            }
            let mut bounds = RECT::default();
            if GetWindowRect(window, &mut bounds).is_ok() {
                let mut region = RECT::default();
                let kind = GetWindowRgnBox(window, &mut region);
                if kind == NULLREGION {
                    return BOOL(1);
                }
                if kind == SIMPLEREGION || kind == COMPLEXREGION {
                    bounds = RECT {
                        left: bounds.left + region.left,
                        top: bounds.top + region.top,
                        right: bounds.left + region.right,
                        bottom: bounds.top + region.bottom,
                    };
                }
                if intersects(occupancy.area, bounds) {
                    occupancy.bottom = occupancy.bottom.max(bounds.bottom);
                }
            }
        }
        BOOL(1)
    }

    let mut occupancy = Occupancy {
        area,
        process: std::process::id(),
        bottom: area.top,
    };
    let context = LPARAM((&mut occupancy as *mut Occupancy) as isize);
    let _ = unsafe { EnumWindows(Some(visit), context) };
    occupancy.bottom
}

fn top_edge(scope: Option<RECT>, point: POINT) -> Option<RECT> {
    let area = match scope {
        Some(area) => area,
        None => {
            let monitor = unsafe { MonitorFromPoint(point, MONITOR_DEFAULTTONULL) };
            let mut info = MONITORINFO {
                cbSize: std::mem::size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            if !unsafe { GetMonitorInfoW(monitor, &mut info) }.as_bool() {
                return None;
            }
            info.rcMonitor
        }
    };
    ((area.left..area.right).contains(&point.x)
        && (area.top..area.bottom).contains(&point.y)
        && point.y - area.top <= 1)
        .then_some(area)
}

unsafe extern "system" fn procedure(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        if msg == WM_NCCREATE {
            let ptr = (*(lp.0 as *const CREATESTRUCTW)).lpCreateParams;
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, ptr as isize);
            return DefWindowProcW(hwnd, msg, wp, lp);
        }
        if msg == WM_ERASEBKGND {
            return LRESULT(1);
        }
        if msg == WM_PRINT {
            return DefWindowProcW(hwnd, msg, wp, lp);
        }
        if msg == WM_ACTION && wp.0 == CLOSE {
            let _ = DestroyWindow(hwnd);
            return LRESULT(0);
        }
        if msg == WM_DESTROY {
            clear_active_shelf(hwnd);
            for id in [HOT_CAPTURE, HOT_SHELF] {
                let _ = UnregisterHotKey(Some(hwnd), id);
            }
            let _ = RemoveClipboardFormatListener(hwnd);
            let _ = KillTimer(Some(hwnd), POLL);
            let _ = KillTimer(Some(hwnd), ANIMATE);
            let _ = KillTimer(Some(hwnd), HOLD);
            PostQuitMessage(0);
            return LRESULT(0);
        }
        let data = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const RefCell<Ui>;
        let Some(data) = data.as_ref() else {
            return DefWindowProcW(hwnd, msg, wp, lp);
        };
        let Ok(mut ui) = data.try_borrow_mut() else {
            return DefWindowProcW(hwnd, msg, wp, lp);
        };
        match msg {
            WM_RESERVE_TOP => {
                return LRESULT(ui.reserve_top(hwnd, HWND(wp.0 as _), lp.0 as i32) as isize);
            }
            WM_PRINTCLIENT => ui.paint(hwnd, HDC(wp.0 as _)),
            WM_CTLCOLOREDIT if HWND(lp.0 as _) == ui.text => {
                if let Mode::Editor(edit) = &ui.mode {
                    let dc = HDC(wp.0 as _);
                    SetTextColor(dc, markup::color(edit.ink.color));
                    let background = if edit.ink.color == [255, 255, 255] {
                        rgb(49, 49, 49)
                    } else {
                        rgb(243, 243, 243)
                    };
                    SetBkColor(dc, background);
                    SetDCBrushColor(dc, background);
                    return LRESULT(GetStockObject(DC_BRUSH).0 as isize);
                }
            }
            WM_GETMINMAXINFO if matches!(ui.mode, Mode::Editor(_)) && lp.0 != 0 => {
                let minimum = &mut (*(lp.0 as *mut MINMAXINFO)).ptMinTrackSize;
                let area = ui.work_area(hwnd);
                let scale = ui.scale(hwnd);
                minimum.x = scale(720).min(area.right - area.left);
                minimum.y = scale(520).min(area.bottom - area.top);
            }
            WM_DRAWITEM if lp.0 != 0 => {
                ui.draw_button(&*(lp.0 as *const DRAWITEMSTRUCT));
                return LRESULT(1);
            }
            WM_ACTION => match wp.0 {
                SHOW => ui.show(hwnd),
                BACKDROP => ui.receive_glass(hwnd),
                DARK | LIGHT => {
                    ui.options.dark = wp.0 == DARK;
                    chrome::set_dark(hwnd, ui.options.dark);
                    ui.request_glass(hwnd);
                    for &(_, button) in &ui.buttons {
                        repaint(button);
                    }
                    repaint(hwnd);
                }
                CAPTURE => ui.command(hwnd, 100),
                SNIP => ui.command(hwnd, 101),
                CONFIGURE => {
                    let updated = ui
                        .settings
                        .lock()
                        .ok()
                        .and_then(|mut pending| pending.take());
                    if let Some(updated) = updated {
                        ui.configure(hwnd, updated);
                    }
                }
                DISPLAY_SCOPE => {
                    let requested = ui.display_scope.lock().ok().map(|scope| *scope);
                    if let Some(scope) = requested {
                        ui.set_display_scope(hwnd, scope);
                    }
                }
                IMPORT => {
                    let pending = ui.pending.lock().ok().and_then(|mut item| item.take());
                    if let Some(path) = pending {
                        let result = ui.import(hwnd, &path);
                        ui.native_error(hwnd, result);
                    }
                }
                #[cfg(test)]
                TEST_CROP => {
                    let result = ui.crop_generated_png(hwnd);
                    ui.native_error(hwnd, result);
                }
                #[cfg(test)]
                TEST_CARD_POINT => {
                    if let Some(rect) = ui.card_bounds(hwnd).first() {
                        let x = (rect.left + rect.right) / 2;
                        let y = (rect.top + rect.bottom) / 2;
                        return LRESULT((x as isize & 0xffff) | ((y as isize & 0xffff) << 16));
                    }
                }
                #[cfg(test)]
                TEST_EDGE => {
                    let p = point(lp);
                    ui.edge(hwnd, POINT { x: p.x, y: p.y });
                }
                _ => {}
            },
            WM_PAINT => {
                let mut paint = PAINTSTRUCT::default();
                let dc = BeginPaint(hwnd, &mut paint);
                ui.paint(hwnd, dc);
                let _ = EndPaint(hwnd, &paint);
            }
            WM_MOVE => ui.request_glass(hwnd),
            WM_SIZE | chrome::LAYOUT_CHANGED => {
                ui.layout(hwnd);
                repaint(hwnd);
            }
            WM_DISPLAYCHANGE if matches!(ui.mode, Mode::Crop(_)) => ui.cancel(hwnd),
            WM_MOVING | WM_SIZING if ui.options.display_scope.is_some() => {
                fit_in(ui.options.display_scope.unwrap(), &mut *(lp.0 as *mut RECT));
                return LRESULT(1);
            }
            WM_DPICHANGED if !ui.suspended() => {
                if !matches!(ui.mode, Mode::Crop(_)) {
                    let mut rect = *(lp.0 as *const RECT);
                    if let Some(scope) = ui.options.display_scope {
                        fit_in(scope, &mut rect);
                    }
                    let _ = SetWindowPos(
                        hwnd,
                        None,
                        rect.left,
                        rect.top,
                        rect.right - rect.left,
                        rect.bottom - rect.top,
                        SWP_NOZORDER | SWP_NOACTIVATE,
                    );
                    ui.layout(hwnd);
                }
                repaint(hwnd);
            }
            WM_COMMAND if wp.0 & 0xffff == TEXT_ID => {
                if wp.0 >> 16 == EN_KILLFOCUS as usize {
                    let result = ui.finish_text(hwnd, true);
                    ui.native_error(hwnd, result);
                }
            }
            WM_COMMAND => ui.command(hwnd, (wp.0 & 0xffff) as i32),
            WM_HOTKEY if wp.0 as i32 == HOT_CAPTURE => ui.command(hwnd, 100),
            WM_HOTKEY if wp.0 as i32 == HOT_SHELF && !ui.suspended() => {
                if IsWindowVisible(hwnd).as_bool() {
                    ui.cancel(hwnd);
                } else {
                    ui.show(hwnd);
                }
            }
            WM_LBUTTONDOWN => ui.down(hwnd, point(lp)),
            WM_LBUTTONUP => ui.up(hwnd, point(lp)),
            WM_MOUSEMOVE => ui.pointer(hwnd, point(lp)),
            WM_LBUTTONDBLCLK if matches!(ui.mode, Mode::Shelf) => {
                // OLE consumed the previous release. A new press can therefore arrive as a double-click.
                if ui.ole_drag_finished {
                    #[cfg(test)]
                    if std::env::var_os("PRISMGLASS_SHELF_DROP_RECEIVER").is_some() {
                        eprintln!(
                            "Win32 paired the next press with the previous OLE drag; rearmed the shelf card"
                        );
                    }
                    ui.down(hwnd, point(lp));
                    return LRESULT(0);
                }
                if let Some(path) = ui
                    .card_at(hwnd, point(lp))
                    .and_then(|index| ui.store.path(index))
                {
                    let result = shell::open(hwnd, &path);
                    ui.native_error(hwnd, result);
                }
            }
            WM_CONTEXTMENU => ui.menu(hwnd, (lp.0 != -1).then(|| point(lp))),
            WM_CAPTURECHANGED | WM_CANCELMODE => {
                ui.drag = None;
                let _ = KillTimer(Some(hwnd), HOLD);
                if let Mode::Editor(edit) = &mut ui.mode {
                    edit.from = None;
                }
                repaint(hwnd);
            }
            WM_DROPFILES => {
                if let Some(path) = shell::dropped_path(HDROP(wp.0 as _)) {
                    let result = ui.import(hwnd, &path);
                    ui.native_error(hwnd, result);
                }
            }
            WM_CLIPBOARDUPDATE => ui.clipboard(hwnd),
            WM_TIMER if wp.0 == POLL => ui.poll(hwnd),
            WM_TIMER if wp.0 == HOLD => {
                let _ = KillTimer(Some(hwnd), HOLD);
                if ui.drag.as_ref().is_some_and(|drag| !drag.sliding) {
                    let drag = ui.drag.take().unwrap();
                    let _ = ReleaseCapture();
                    ui.card_action(hwnd, drag.index, 3);
                }
            }
            WM_TIMER if wp.0 == ANIMATE => {
                if ui
                    .swing
                    .as_ref()
                    .is_none_or(|swing| swing.started.elapsed() > Duration::from_millis(850))
                {
                    ui.swing = None;
                    let _ = KillTimer(Some(hwnd), ANIMATE);
                }
                repaint(hwnd);
            }
            WM_CLOSE => ui.cancel(hwnd),
            _ => {
                // Let nested WM_SIZE update the tools while Windows handles
                // WM_WINDOWPOSCHANGED or starts a resize loop.
                drop(ui);
                return DefWindowProcW(hwnd, msg, wp, lp);
            }
        }
        LRESULT(0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::generated;
    pub(super) static WINDOW_TESTS: Mutex<()> = Mutex::new(());

    pub(super) fn enqueue(hwnd: HWND, message: u32, command: usize, point: Option<Point>) {
        let position = point.map_or(0, |point| {
            isize::from(point.x as i16) & 0xffff | ((point.y as isize) << 16)
        });
        // Match the screenshot thread. These synthetic coordinates refer to
        // source image pixels and must not be scaled by the sender's DPI.
        let result = unsafe {
            let before = SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
            let posted = PostMessageW(Some(hwnd), message, WPARAM(command), LPARAM(position));
            SetThreadDpiAwarenessContext(before);
            posted
        };
        result.unwrap();
    }

    pub(super) fn wait_until(mut expected: impl FnMut() -> bool) {
        let deadline = Instant::now() + Duration::from_secs(5);
        while !expected() {
            assert!(Instant::now() < deadline, "native window action timed out");
            thread::sleep(Duration::from_millis(16));
        }
    }

    #[test]
    fn native_annotation_roundtrip_from_png_through_window_to_shelf() {
        let _only_window = WINDOW_TESTS
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let dir = tempfile::tempdir().unwrap();
        let source = generated(360, 245, 155);
        let png = dir.path().join("generated.png");
        source.write_png(fs::File::create(&png).unwrap()).unwrap();
        let mut options = ShelfOptions::new(dir.path().to_owned());
        options.capture_shortcut = None;
        options.shelf_shortcut = None;
        options.reveal_at_top_edge = false;
        let shelf = start(options).unwrap();
        let hwnd = HWND(shelf.window.load(Ordering::Acquire) as _);
        let bounds = client(hwnd);
        assert!(bounds.right > 300 && bounds.bottom > 200);
        shelf.import_png(png.clone()).unwrap();
        enqueue(hwnd, WM_COMMAND, 111, None);
        let start = Point {
            x: bounds.right * 2 / 5,
            y: bounds.bottom / 2,
        };
        let end = Point {
            x: bounds.right * 3 / 5,
            y: bounds.bottom * 3 / 4,
        };
        enqueue(hwnd, WM_LBUTTONDOWN, 0, Some(start));
        enqueue(hwnd, WM_MOUSEMOVE, 0, Some(end));
        enqueue(hwnd, WM_LBUTTONUP, 0, Some(end));
        enqueue(hwnd, WM_COMMAND, 114, None);
        enqueue(hwnd, WM_COMMAND, 115, None);
        enqueue(hwnd, WM_COMMAND, 116, None);
        let scene = dir.path().join("shelf");
        wait_until(|| scene.join("shelf.json").exists());
        shelf.close().unwrap();
        shelf.wait().unwrap();
        let record = Shelf::open(&scene).unwrap();
        assert_eq!(record.cards().len(), 1);
        let output = Image::open_png(&record.path(0).unwrap()).unwrap();
        assert_eq!(output.dimensions(), source.dimensions());
        assert_ne!(output, source);
        assert_eq!(Image::open_png(&png).unwrap(), source);
    }

    #[test]
    fn native_selection_cancels_and_saves_exact_generated_pixel_region() {
        let _only_window = WINDOW_TESTS
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let dir = tempfile::tempdir().unwrap();
        let source = generated(360, 245, 205);
        let png = dir.path().join("generated.png");
        source.write_png(fs::File::create(&png).unwrap()).unwrap();
        let mut options = ShelfOptions::new(dir.path().to_owned());
        options.capture_shortcut = None;
        options.shelf_shortcut = None;
        options.reveal_at_top_edge = false;
        let shelf = start(options).unwrap();
        let hwnd = HWND(shelf.window.load(Ordering::Acquire) as _);
        let begin = || {
            *shelf.pending.lock().unwrap() = Some(png.clone());
            shelf.post(TEST_CROP).unwrap();
            wait_until(|| is_crop_overlay(hwnd));
        };
        begin();
        enqueue(hwnd, WM_KEYDOWN, VK_ESCAPE.0 as usize, None);
        wait_until(|| !is_crop_overlay(hwnd));
        let scene = dir.path().join("shelf");
        assert!(fs::read_dir(scene.join("images")).unwrap().next().is_none());

        begin();
        let from = Point { x: 21, y: 17 };
        let to = Point { x: 221, y: 167 };
        enqueue(hwnd, WM_LBUTTONDOWN, 0, Some(from));
        enqueue(hwnd, WM_MOUSEMOVE, 0, Some(to));
        enqueue(hwnd, WM_LBUTTONUP, 0, Some(to));
        enqueue(hwnd, WM_COMMAND, 116, None);
        wait_until(|| scene.join("shelf.json").exists());
        shelf.close().unwrap();
        shelf.wait().unwrap();
        let record = Shelf::open(&scene).unwrap();
        let cropped = Image::open_png(&record.path(0).unwrap()).unwrap();
        assert_eq!(cropped, source.crop(Region::between(from, to)).unwrap());
        assert_eq!(cropped.dimensions(), (200, 150));
    }

    #[test]
    fn native_ole_payload_points_at_the_generated_png() {
        use std::{ffi::OsString, os::windows::ffi::OsStringExt};
        use windows::Win32::{
            System::{
                Com::{DVASPECT_CONTENT, FORMATETC, TYMED_HGLOBAL},
                Ole::{CF_HDROP, ReleaseStgMedium},
            },
            UI::Shell::DragQueryFileW,
        };
        unsafe { OleInitialize(None) }.unwrap();
        let _apartment = Apartment;
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("ole-generated.png");
        generated(16, 16, 30)
            .write_png(fs::File::create(&path).unwrap())
            .unwrap();
        let object = shell::file_data(&path).unwrap();
        let format = FORMATETC {
            cfFormat: CF_HDROP.0,
            dwAspect: DVASPECT_CONTENT.0,
            lindex: -1,
            tymed: TYMED_HGLOBAL.0 as u32,
            ..Default::default()
        };
        let mut data = unsafe { object.GetData(&format) }.unwrap();
        let mut output = [0u16; 32768];
        let count =
            unsafe { DragQueryFileW(HDROP(data.u.hGlobal.0), 0, Some(&mut output)) } as usize;
        unsafe {
            ReleaseStgMedium(&mut data);
        }
        let actual = PathBuf::from(OsString::from_wide(&output[..count]));
        assert_eq!(actual.canonicalize().unwrap(), path.canonicalize().unwrap());
        assert!(path.exists());
    }

    #[test]
    fn gdi_text_rasterizes_into_saved_pixel_dimensions() {
        let original = generated(220, 60, 180);
        let mut editor = Editor::new(original.clone());
        editor.add(Annotation::Text(
            Point { x: 8, y: 9 },
            "PrismGlass 标注".to_owned(),
        ));
        let current = editor.render_styled(gdi::rasterize_text).unwrap();
        assert_ne!(current, original);
        assert_eq!(current.dimensions(), original.dimensions());
        editor.undo();
        assert_eq!(editor.render_styled(gdi::rasterize_text).unwrap(), original);
    }

    #[test]
    fn cancelled_system_snip_never_reads_old_clipboard_and_new_duplicate_pins_once() {
        let dir = tempfile::tempdir().unwrap();
        let original = generated(48, 35, 135);
        let path = dir.path().join("file-arrival.png");
        original
            .write_png(fs::File::create(&path).unwrap())
            .unwrap();
        let mut ui = Ui::new(
            ShelfOptions::new(dir.path().to_owned()),
            Arc::new(Mutex::new(None)),
            Arc::new(Mutex::new(None)),
            Arc::new(Mutex::new(None)),
            Arc::default(),
        )
        .unwrap();
        ui.snip_sequence = Some(4321);
        let old = ui.paste_if_new(4321, || {
            panic!("cancelled snip may not inspect old clipboard pixels")
        });
        assert!(old.is_err());
        assert!(ui.store.cards().is_empty());
        let file = Image::open_png(&path).unwrap();
        ui.store.save(&file).unwrap();
        let clipboard = ui
            .paste_if_new(4322, || Ok(Some(original)))
            .unwrap()
            .unwrap();
        ui.store.save(&clipboard).unwrap();
        assert_eq!(ui.store.cards().len(), 1);
    }

    #[test]
    #[ignore = "Moves one generated scratch image to Windows Recycle Bin"]
    fn shell_recycles_only_the_generated_shelf_png() {
        unsafe { OleInitialize(None) }.unwrap();
        let _apartment = Apartment;
        let dir = tempfile::Builder::new()
            .prefix("prismglass-shelf-recycle-")
            .tempdir()
            .unwrap();
        let mut shelf = Shelf::open(dir.path()).unwrap();
        let card = shelf.save(&generated(24, 16, 10)).unwrap();
        let path = shelf.path(card).unwrap();
        let result = shelf
            .discard(card, |path| shell::recycle(HWND::default(), path))
            .unwrap();
        assert!(matches!(result, Discarded::Recycled), "{result:?}");
        assert!(!path.exists());
        assert!(shelf.cards().is_empty());
    }

    #[test]
    #[ignore = "Checks a Windows Shell recycle failure against one locked scratch PNG"]
    fn shell_recycle_failure_keeps_locked_original_and_takes_down_the_card() {
        use std::os::windows::fs::OpenOptionsExt;
        unsafe { OleInitialize(None) }.unwrap();
        let _apartment = Apartment;
        let dir = tempfile::tempdir().unwrap();
        let mut shelf = Shelf::open(dir.path()).unwrap();
        let original = generated(24, 16, 20);
        let card = shelf.save(&original).unwrap();
        let path = shelf.path(card).unwrap();
        let reservation = fs::File::options()
            .read(true)
            .share_mode(0)
            .open(&path)
            .unwrap();
        let result = shelf
            .discard(card, |path| shell::recycle(HWND::default(), path))
            .unwrap();
        assert!(matches!(result,Discarded::Preserved {path:kept,..} if kept == path));
        assert!(shelf.cards().is_empty());
        drop(reservation);
        assert_eq!(Image::open_png(&path).unwrap(), original);
    }
}
