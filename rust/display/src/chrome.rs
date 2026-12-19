//! Borderless PrismGlass windows. The whole HWND is client space. Native
//! windows blend the controls into their first existing row, the preview
//! composites the same pixels on its D3D surface, and WebView owns its DOM.
mod outline;
mod paint;
pub use paint::LampImage;
#[cfg(test)]
mod tests;

use std::{
    mem::size_of,
    sync::{
        atomic::{AtomicBool, AtomicI32, Ordering::Relaxed},
        Arc, Mutex,
    },
    time::{Duration, Instant},
};
use windows::{
    core::{Error, Result},
    Win32::{
        Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM},
        Graphics::{Dwm::*, Gdi::*},
        UI::{
            Controls::MARGINS,
            HiDpi::GetDpiForWindow,
            Input::KeyboardAndMouse::*,
            Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass},
            WindowsAndMessaging::*,
        },
    },
};

const SUBCLASS: usize = 0x50474348;
const REPAINT: u32 = WM_APP + 0x38a;
pub const WAKE_RENDERER: u32 = WM_APP + 0x38b;
pub const LAYOUT_CHANGED: u32 = WM_APP + 0x38c;
const SETTLE: Duration = Duration::from_millis(135);
const HEADER: i32 = 32;
const RESERVED: i32 = 82;
const DIAMETER: i32 = 14;
const PADDING: i32 = 14;
const GAP: i32 = 9;
// One outer silhouette for the native, composed and WebView windows.
const CORNER: i32 = 20;
const CORNER_GRIP: i32 = 14;
const BUTTONS: [u32; 3] = [HTCLOSE, HTMINBUTTON, HTMAXBUTTON];
static RIGHT: AtomicBool = AtomicBool::new(false);
static REDUCED: AtomicBool = AtomicBool::new(false);
// Some owned windows have separate event loops. Never call Win32 or the host
// renderer while holding a lock, as either can synchronously dispatch messages.
static FRAMES: Mutex<Vec<Arc<Frame>>> = Mutex::new(Vec::new());

#[derive(Clone, Copy, PartialEq)]
enum Mode {
    Native,
    Composed,
    Web,
}

/// Left and right clearance in physical client pixels. Call again on
/// LAYOUT_CHANGED, WM_SIZE or WM_DPICHANGED. The default row is 32 DIP high.
pub fn header_insets(hwnd: HWND) -> (i32, i32) {
    if frame(hwnd).is_some_and(|frame| frame.mode == Mode::Web || !frame.enabled.load(Relaxed)) {
        return (0, 0);
    }
    let dpi = unsafe { GetDpiForWindow(hwnd) }.max(96) as i32;
    let inset = (RESERVED * dpi + 48) / 96;
    if RIGHT.load(Relaxed) {
        (0, inset)
    } else {
        (inset, 0)
    }
}

/// WebView2 fills the entire client and owns the controls.
pub fn attach_web(hwnd: HWND) -> Result<()> {
    attach_window(hwnd, false, Mode::Web)
}

/// Ordinary product windows can cover the desktop rails just like other apps.
/// Desktop overlays have no registered chrome and must not hide one another.
pub fn is_framed_window(hwnd: HWND) -> bool {
    frame(hwnd).is_some_and(|f| f.enabled.load(Relaxed))
}

/// DirectComposition clients call lamp_image immediately before presenting.
pub fn attach_composed(hwnd: HWND, dark: bool) -> Result<()> {
    attach_window(hwnd, dark, Mode::Composed)
}

/// Extend the draggable area over otherwise unused client space, for windows
/// whose top row is filled with tabs. Child controls and resize edges win.
pub fn set_drag_height(hwnd: HWND, dip: i32) {
    if let Some(frame) = frame(hwnd) {
        frame.drag_height.store(dip.clamp(HEADER, 4096), Relaxed);
    }
}

/// Centre the lamps in a taller first row without changing the size or
/// spacing of the buttons. Additional draggable space is independent.
pub fn set_header_height(hwnd: HWND, dip: i32) {
    if let Some(frame) = frame(hwnd) {
        let height = dip.clamp(HEADER, 96);
        if frame.header_height.swap(height, Relaxed) != height {
            frame.post(true);
        }
    }
}

pub fn lamp_image(hwnd: HWND) -> Option<Arc<LampImage>> {
    let frame = frame(hwnd)?;
    if frame.mode != Mode::Composed || !frame.enabled.load(Relaxed) {
        return None;
    }
    frame.image()
}

struct Frame {
    handle: isize,
    mode: Mode,
    drag_height: AtomicI32,
    header_height: AtomicI32,
    enabled: AtomicBool,
    dark: AtomicBool,
    printing: AtomicBool,
    outline: Mutex<Option<(i32, i32, i32)>>,
    image: Mutex<Option<Arc<LampImage>>>,
    input: Mutex<Input>,
}

#[derive(Clone, Copy)]
struct Tween {
    start: f32,
    target: f32,
    since: Instant,
}

impl Tween {
    fn zero(now: Instant) -> Self {
        Self {
            start: 0.,
            target: 0.,
            since: now,
        }
    }

    fn value(self, now: Instant) -> f32 {
        if REDUCED.load(Relaxed) || self.start == self.target {
            return self.target;
        }
        let t = (now.saturating_duration_since(self.since).as_secs_f32() / SETTLE.as_secs_f32())
            .min(1.);
        self.target + (self.start - self.target) * (1. - t).powi(3)
    }

    fn retarget(&mut self, on: bool, now: Instant) -> bool {
        let target = if on { 1. } else { 0. };
        if self.target == target {
            return false;
        }
        self.start = self.value(now);
        self.target = target;
        self.since = now;
        true
    }
}

#[derive(Clone, Copy)]
struct Input {
    active: bool,
    hover: Tween,
    pressure: Tween,
    pressed: Option<u32>,
    captured: bool,
    armed: bool,
}

impl Input {
    fn new(active: bool, now: Instant) -> Self {
        Self {
            active,
            hover: Tween::zero(now),
            pressure: Tween::zero(now),
            pressed: None,
            captured: false,
            armed: false,
        }
    }

    fn begin(&mut self, button: u32, now: Instant) {
        self.pressed = Some(button);
        self.captured = true;
        self.armed = true;
        self.hover.retarget(true, now);
        self.pressure = Tween::zero(now);
        self.pressure.retarget(true, now);
    }

    fn track(&mut self, over: Option<u32>, group: bool, now: Instant) -> bool {
        let hover_changed = self.hover.retarget(group, now);
        if self.armed && self.pressed != over {
            // Re-entering after dragging off must not accidentally close a window.
            self.armed = false;
            self.pressure.retarget(false, now);
            return true;
        }
        hover_changed
    }

    fn finish(&mut self, over: Option<u32>, group: bool, now: Instant) -> Option<u32> {
        self.track(over, group, now);
        let action = self
            .pressed
            .filter(|_| self.captured && self.armed && self.active);
        self.captured = false;
        self.armed = false;
        self.pressure.retarget(false, now);
        action
    }
}

#[derive(Clone, Copy, PartialEq)]
struct Layout {
    width: i32,
    height: i32,
    header: i32,
    dpi: i32,
    right: bool,
    style: WINDOW_STYLE,
    zoomed: bool,
}

impl Layout {
    fn new(hwnd: HWND, bounds: RECT) -> Self {
        unsafe {
            Self {
                width: bounds.right - bounds.left,
                height: bounds.bottom - bounds.top,
                header: HEADER,
                dpi: (GetDpiForWindow(hwnd) as i32).max(96),
                right: RIGHT.load(Relaxed),
                style: WINDOW_STYLE(GetWindowLongW(hwnd, GWL_STYLE) as u32),
                zoomed: IsZoomed(hwnd).as_bool(),
            }
        }
    }

    fn px(self, dip: i32) -> i32 {
        (dip * self.dpi + 48) / 96
    }

    fn top(self) -> i32 {
        self.px(self.header).min(self.height)
    }
    fn lamps(self) -> RECT {
        let width = self.px(RESERVED).min(self.width);
        let left = if self.right { self.width - width } else { 0 };
        RECT {
            left,
            top: 0,
            right: left + width,
            bottom: self.top(),
        }
    }
    // Keep hit testing in scaled DIP units until the last step. At 150% a
    // 14 DIP lamp spans an odd 21 pixels and its ideal centre can be half-integral.
    fn scaled_center(self, index: usize) -> POINT {
        let distance = (PADDING + DIAMETER / 2 + (DIAMETER + GAP) * index as i32) * self.dpi;
        POINT {
            x: if self.right {
                self.width * 96 - distance
            } else {
                distance
            },
            y: self.header * self.dpi / 2,
        }
    }

    fn raster_center(self, index: usize) -> POINT {
        let p = self.scaled_center(index);
        let diameter = self.px(DIAMETER);
        let snap = |value: i32| (value - diameter * 48 + 48).div_euclid(96) + diameter / 2;
        POINT {
            x: snap(p.x),
            y: snap(p.y),
        }
    }

    fn supported(self, button: u32) -> bool {
        match button {
            HTCLOSE => self.style.contains(WS_SYSMENU),
            HTMINBUTTON => self.style.contains(WS_MINIMIZEBOX),
            HTMAXBUTTON => self.style.contains(WS_MAXIMIZEBOX),
            _ => false,
        }
    }

    fn button(self, p: POINT, group: bool) -> Option<u32> {
        let reach = |padding| (DIAMETER + padding) * self.dpi;
        BUTTONS.iter().enumerate().find_map(|(index, &button)| {
            let center = self.scaled_center(index);
            let dx = (p.x * 96 - center.x).abs() * 2;
            let dy = (p.y * 96 - center.y).abs() * 2;
            (dx <= reach(if group { GAP } else { 3 }) && dy <= reach(3)).then_some(button)
        })
    }

    fn hit(self, p: POINT, inline: bool) -> u32 {
        if !(0..self.width).contains(&p.x) || !(0..self.height).contains(&p.y) {
            return HTNOWHERE;
        }
        if let Some(button) = self.button(p, false).filter(|_| inline) {
            return if self.supported(button) {
                button
            } else {
                HTBORDER
            };
        }
        if !self.zoomed && self.style.contains(WS_THICKFRAME) {
            let edge = self.px(5);
            // Diagonal grips extend beyond the narrow edge strips so they
            // remain usable where the continuous corner clips the window.
            let grip = self.px(CORNER_GRIP);
            let near_x = p.x.min(self.width - 1 - p.x);
            let near_y = p.y.min(self.height - 1 - p.y);
            if near_x < grip && near_y < grip {
                return match (p.x < grip, p.y < grip) {
                    (true, true) => HTTOPLEFT,
                    (false, true) => HTTOPRIGHT,
                    (true, false) => HTBOTTOMLEFT,
                    (false, false) => HTBOTTOMRIGHT,
                };
            }
            if p.y < edge {
                return HTTOP;
            }
            if p.y >= self.height - edge {
                return HTBOTTOM;
            }
            if near_x < edge {
                return if p.x < edge { HTLEFT } else { HTRIGHT };
            }
        }

        if inline && p.y < self.top() {
            HTCAPTION
        } else {
            HTCLIENT
        }
    }
}

fn frame(hwnd: HWND) -> Option<Arc<Frame>> {
    FRAMES
        .lock()
        .ok()?
        .iter()
        .find(|f| f.handle == hwnd.0 as isize)
        .cloned()
}

// Snap is independent of maximization. The query is optional on Windows 10
// versions before 1903, where an ordinary window must still be able to open.
fn snapped(hwnd: HWND) -> bool {
    use std::sync::OnceLock;
    use windows::{
        core::{s, w, BOOL},
        Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress},
    };
    type Arranged = unsafe extern "system" fn(HWND) -> BOOL;
    static QUERY: OnceLock<Option<Arranged>> = OnceLock::new();
    let query = QUERY.get_or_init(|| unsafe {
        let user32 = GetModuleHandleW(w!("user32.dll")).ok()?;
        let proc = GetProcAddress(user32, s!("IsWindowArranged"))?;
        Some(std::mem::transmute::<
            unsafe extern "system" fn() -> isize,
            Arranged,
        >(proc))
    });
    query.is_some_and(|test| unsafe { test(hwnd).as_bool() })
}

/// Win32 consumes a size-prefixed, DWORD-aligned RGNDATA block, containing
/// y-sorted, non-overlapping RECTs immediately after the header.
fn continuous_region(w: i32, h: i32, r: i32) -> HRGN {
    use std::mem::align_of;
    const {
        assert!(align_of::<RGNDATAHEADER>() <= align_of::<u32>());
        assert!(align_of::<RECT>() <= align_of::<u32>());
        assert!(size_of::<RGNDATAHEADER>() % size_of::<u32>() == 0);
        assert!(size_of::<RECT>() % size_of::<u32>() == 0);
    }
    let bands = outline::bands(w, h, r);
    let header_len = size_of::<RGNDATAHEADER>();
    let region_len = bands.len() * size_of::<RECT>();
    let Ok(total) = u32::try_from(header_len + region_len) else {
        return HRGN::default();
    };
    let mut words = vec![0u32; total as usize / size_of::<u32>()];
    let header = words.as_mut_ptr().cast::<RGNDATAHEADER>();
    unsafe {
        header.write(RGNDATAHEADER {
            dwSize: header_len as u32,
            iType: RDH_RECTANGLES,
            nCount: bands.len() as u32,
            nRgnSize: region_len as u32,
            rcBound: RECT {
                left: 0,
                top: 0,
                right: w,
                bottom: h,
            },
        });
        let rects = header.add(1).cast::<RECT>();
        for (i, [left, top, right, bottom]) in bands.into_iter().enumerate() {
            rects.add(i).write(RECT {
                left,
                top,
                right,
                bottom,
            });
        }
        ExtCreateRegion(None, total, header.cast())
    }
}

impl Frame {
    fn hwnd(&self) -> HWND {
        HWND(self.handle as _)
    }

    fn layout(&self) -> Option<Layout> {
        let mut bounds = RECT::default();
        unsafe { GetClientRect(self.hwnd(), &mut bounds).ok()? };
        Some(self.for_bounds(bounds))
    }
    fn for_bounds(&self, bounds: RECT) -> Layout {
        Layout {
            header: self.header_height.load(Relaxed),
            ..Layout::new(self.hwnd(), bounds)
        }
    }
    fn update_outline(&self) {
        let hwnd = self.hwnd();
        if unsafe { IsIconic(hwnd).as_bool() } {
            return;
        }
        let Some(layout) = self.layout() else { return };
        let (w, h) = (layout.width, layout.height);
        let r = layout.px(CORNER).min(w / 2).min(h / 2);
        let outline = (self.enabled.load(Relaxed) && !layout.zoomed && !snapped(hwnd) && r > 0)
            .then_some((w, h, r));
        {
            // SetWindowRgn synchronously sends window position messages.
            let mut last = self.outline.lock().unwrap();
            if *last == outline {
                return;
            }
            *last = outline;
        }
        unsafe {
            // The region owns both the outer clip and physical input.
            let region = outline.map(|(w, h, r)| continuous_region(w, h, r));
            if region.is_some_and(|r| r.is_invalid()) || SetWindowRgn(hwnd, region, true) == 0 {
                // Windows only takes ownership on success.
                if let Some(region) = region.filter(|r| !r.is_invalid()) {
                    let _ = DeleteObject(region.into());
                }
                // Do not leave an outdated smaller clip on a larger window.
                let _ = SetWindowRgn(hwnd, None, true);
                *self.outline.lock().unwrap() = None;
            }
        }
    }
    fn redraw(&self, all: bool) {
        if self.mode == Mode::Web {
            return;
        }
        if let Some(layout) = self.layout() {
            let rect = layout.lamps();
            unsafe {
                let _ = InvalidateRect(
                    Some(self.hwnd()),
                    if all { None } else { Some(&rect) },
                    true,
                );
            }
        }
    }
    fn post(&self, cancel: bool) {
        if !self.enabled.load(Relaxed) {
            return;
        }
        unsafe {
            let _ = PostMessageW(
                Some(self.hwnd()),
                REPAINT,
                WPARAM(cancel as usize),
                LPARAM(0),
            );
        }
    }

    fn cancel(&self) {
        let captured = {
            let mut input = self.input.lock().unwrap();
            let captured = input.captured;
            *input = Input::new(input.active, Instant::now());
            captured
        };
        unsafe {
            if captured && GetCapture() == self.hwnd() {
                let _ = ReleaseCapture();
            }
            let _ = KillTimer(Some(self.hwnd()), SUBCLASS);
        }
    }

    fn animate(&self) {
        let now = Instant::now();
        let input = *self.input.lock().unwrap();
        let animating = [input.hover, input.pressure]
            .iter()
            .any(|t| t.value(now) != t.target);
        unsafe {
            if !animating || SetTimer(Some(self.hwnd()), SUBCLASS, 10, None) == 0 {
                let _ = KillTimer(Some(self.hwnd()), SUBCLASS);
            }
        }
        self.redraw(false);
    }
}

/// Attach on the window's owning thread, before showing it. Preserve the
/// original client dimensions so dialog template units remain valid.
pub fn attach(hwnd: HWND, dark: bool) -> Result<()> {
    attach_window(hwnd, dark, Mode::Native)
}

fn attach_window(hwnd: HWND, dark: bool, mode: Mode) -> Result<()> {
    if frame(hwnd).is_some() {
        set_dark(hwnd, dark);
        set_enabled(hwnd, true);
        return Ok(());
    }
    unsafe {
        let mut client = RECT::default();
        GetClientRect(hwnd, &mut client)?;
        let frame = Arc::new(Frame {
            handle: hwnd.0 as isize,
            mode,
            drag_height: AtomicI32::new(HEADER),
            header_height: AtomicI32::new(HEADER),
            enabled: AtomicBool::new(true),
            dark: AtomicBool::new(dark),
            printing: AtomicBool::new(false),
            outline: Mutex::new(None),
            image: Mutex::new(None),
            input: Mutex::new(Input::new(GetActiveWindow() == hwnd, Instant::now())),
        });
        if !SetWindowSubclass(hwnd, Some(procedure), SUBCLASS, 0).as_bool() {
            return Err(Error::from_win32());
        }
        FRAMES.lock().unwrap().push(frame.clone());
        custom_frame(hwnd);
        // Use the same shared PE resource in the taskbar, Alt+Tab and
        // Explorer. Unit test hosts need not contain a desktop icon.
        let instance = windows::Win32::Foundation::HINSTANCE(
            GetWindowLongPtrW(hwnd, GWLP_HINSTANCE) as *mut _,
        );
        if let Ok(icon) = LoadIconW(Some(instance), windows::core::PCWSTR(101 as *const u16)) {
            for size in [ICON_BIG, ICON_SMALL] {
                SendMessageW(
                    hwnd,
                    WM_SETICON,
                    Some(WPARAM(size as usize)),
                    Some(LPARAM(icon.0 as isize)),
                );
            }
        }
        SetWindowPos(
            hwnd,
            None,
            0,
            0,
            client.right,
            client.bottom,
            SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOACTIVATE | SWP_NOZORDER,
        )?;
        frame.update_outline();
        Ok(())
    }
}

fn custom_frame(hwnd: HWND) {
    unsafe {
        let style = GetWindowLongW(hwnd, GWL_STYLE);
        if style & WS_CAPTION.0 as i32 != 0 {
            SetWindowLongW(hwnd, GWL_STYLE, style & !(WS_CAPTION.0 as i32));
        }
        // The HWND region owns the whole silhouette. In particular, DWM
        // must not apply a second, smaller arc once a maximized window has
        // cleared its region on a monitor with a nonzero work-area offset.
        let _ = DwmExtendFrameIntoClientArea(
            hwnd,
            &MARGINS {
                cyTopHeight: 1,
                ..Default::default()
            },
        );
        for (attr, value) in [
            (DWMWA_NCRENDERING_POLICY, DWMNCRP_ENABLED.0 as u32),
            (DWMWA_BORDER_COLOR, DWMWA_COLOR_NONE),
            (DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_DONOTROUND.0 as u32),
        ] {
            let _ = DwmSetWindowAttribute(hwnd, attr, std::ptr::from_ref(&value).cast(), 4);
        }
    }
}

/// The shelf reuses its HWND for the borderless capture surface and editor.
pub fn set_enabled(hwnd: HWND, enabled: bool) {
    let Some(frame) = frame(hwnd) else { return };
    if frame.enabled.swap(enabled, Relaxed) == enabled {
        return;
    }
    frame.cancel();
    if enabled {
        custom_frame(hwnd);
    } else {
        // The shelf's full-screen capture window must cover every screen corner.
        unsafe {
            let _ = DwmExtendFrameIntoClientArea(hwnd, &MARGINS::default());
            let preference = DWMWCP_DONOTROUND;
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_WINDOW_CORNER_PREFERENCE,
                std::ptr::from_ref(&preference).cast(),
                4,
            );
        }
    }
    unsafe {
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
    frame.update_outline();
}

pub fn set_dark(hwnd: HWND, dark: bool) {
    if let Some(frame) = frame(hwnd) {
        if frame.dark.swap(dark, Relaxed) != dark {
            frame.post(false);
        }
    }
}

fn broadcast(flag: &AtomicBool, value: bool) {
    if flag.swap(value, Relaxed) != value {
        let frames = FRAMES.lock().unwrap().clone();
        for frame in frames {
            frame.post(true);
        }
    }
}

pub fn set_right(right: bool) {
    broadcast(&RIGHT, right);
}

pub fn set_reduced_motion(reduced: bool) {
    broadcast(&REDUCED, reduced);
}

fn pointer(frame: &Frame, lp: LPARAM, client: bool) -> Option<(Layout, POINT)> {
    let hwnd = frame.hwnd();
    let mut p = POINT {
        x: lp.0 as i16 as i32,
        y: (lp.0 >> 16) as i16 as i32,
    };
    let mut bounds = RECT::default();
    unsafe {
        if client && !ClientToScreen(hwnd, &mut p).as_bool() {
            return None;
        }
        GetWindowRect(hwnd, &mut bounds).ok()?;
    }
    p.x -= bounds.left;
    p.y -= bounds.top;
    Some((frame.for_bounds(bounds), p))
}

fn action(hwnd: HWND, button: u32) {
    unsafe {
        let command = match button {
            HTCLOSE => SC_CLOSE,
            HTMINBUTTON => SC_MINIMIZE,
            HTMAXBUTTON if IsZoomed(hwnd).as_bool() => SC_RESTORE,
            HTMAXBUTTON => SC_MAXIMIZE,
            _ => return,
        };
        let _ = PostMessageW(
            Some(hwnd),
            WM_SYSCOMMAND,
            WPARAM(command as usize),
            LPARAM(0),
        );
    }
}

unsafe extern "system" fn procedure(
    hwnd: HWND,
    msg: u32,
    wp: WPARAM,
    lp: LPARAM,
    _: usize,
    _: usize,
) -> LRESULT {
    let Some(frame) = frame(hwnd) else {
        return DefSubclassProc(hwnd, msg, wp, lp);
    };
    if msg == WM_NCDESTROY {
        frame.enabled.store(false, Relaxed);
        FRAMES.lock().unwrap().retain(|f| f.handle != frame.handle);
        let _ = RemoveWindowSubclass(hwnd, Some(procedure), SUBCLASS);
        frame.cancel();
        return DefSubclassProc(hwnd, msg, wp, lp);
    }
    if !frame.enabled.load(Relaxed) {
        return DefSubclassProc(hwnd, msg, wp, lp);
    }
    match msg {
        WM_NCCALCSIZE | WM_NCPAINT => return LRESULT(0),
        WM_WINDOWPOSCHANGING
            if lp.0 != 0 && IsZoomed(hwnd).as_bool() && !IsIconic(hwnd).as_bool() =>
        {
            // Win32 adjusts MINMAXINFO relative to the primary display. Use
            // the final target coordinates so a taller secondary screen
            // never gains extra pixels below its own work area.
            let result = DefSubclassProc(hwnd, msg, wp, lp);
            let pos = &mut *(lp.0 as *mut WINDOWPOS);
            if pos.flags.contains(SWP_NOSIZE) {
                return result;
            }
            let target = if pos.flags.contains(SWP_NOMOVE) {
                MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST)
            } else {
                let rect = RECT {
                    left: pos.x,
                    top: pos.y,
                    right: pos.x.saturating_add(pos.cx),
                    bottom: pos.y.saturating_add(pos.cy),
                };
                MonitorFromRect(&rect, MONITOR_DEFAULTTONEAREST)
            };
            let mut monitor = MONITORINFO {
                cbSize: size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            if GetMonitorInfoW(target, &mut monitor).as_bool() {
                let work = monitor.rcWork;
                pos.x = work.left;
                pos.y = work.top;
                pos.cx = work.right - work.left;
                pos.cy = work.bottom - work.top;
            }
            return result;
        }
        WM_NCHITTEST => {
            if let Some((layout, point)) = pointer(&frame, lp, false) {
                // Most physical events are already clipped by the OS. Explicit
                // non-client hit queries must not offer resize at a clear pixel.
                if frame
                    .outline
                    .lock()
                    .unwrap()
                    .is_some_and(|(w, h, r)| !outline::contains(w, h, r, point.x, point.y))
                {
                    return LRESULT(HTNOWHERE as isize);
                }
                let mut hit = layout.hit(point, frame.mode != Mode::Web);
                if hit == HTCLIENT
                    && frame.mode != Mode::Web
                    && point.y < layout.px(frame.drag_height.load(Relaxed))
                {
                    hit = HTCAPTION;
                }
                if hit == HTCAPTION {
                    let child = ChildWindowFromPointEx(
                        hwnd,
                        point,
                        CWP_SKIPINVISIBLE | CWP_SKIPTRANSPARENT,
                    );
                    if !child.is_invalid() && child != hwnd {
                        hit = HTCLIENT;
                    }
                }
                return LRESULT(hit as isize);
            }
        }
        WM_NCACTIVATE => {
            frame.input.lock().unwrap().active = wp.0 != 0;
            if wp.0 == 0 {
                frame.cancel();
            }
            frame.redraw(false);
            return DefSubclassProc(hwnd, msg, wp, LPARAM(-1));
        }
        REPAINT => {
            if wp.0 != 0 {
                frame.cancel();
                if frame.mode != Mode::Web {
                    SendMessageW(hwnd, LAYOUT_CHANGED, None, None);
                }
            }
            frame.redraw(wp.0 != 0);
            return LRESULT(0);
        }
        WM_PAINT if frame.mode == Mode::Native => {
            // Ask the page to redraw the full control group before blending.
            // A partial invalidation must not accumulate semi-transparent beads.
            let mut dirty = RECT::default();
            let repaint = frame.layout().is_some_and(|layout| {
                let group = layout.lamps();
                if GetUpdateRect(hwnd, Some(&mut dirty), false).as_bool()
                    && dirty.left < group.right
                    && dirty.right > group.left
                    && dirty.top < group.bottom
                    && dirty.bottom > 0
                {
                    let _ = InvalidateRect(Some(hwnd), Some(&group), true);
                    true
                } else {
                    false
                }
            });
            let result = DefSubclassProc(hwnd, msg, wp, lp);
            if repaint && frame.enabled.load(Relaxed) {
                let dc = GetDC(Some(hwnd));
                frame.paint(dc);
                ReleaseDC(Some(hwnd), dc);
            }
            return result;
        }
        WM_PRINT => {
            let flags = lp.0 & !(PRF_NONCLIENT as isize);
            let printing = frame.printing.swap(true, Relaxed);
            let result = DefSubclassProc(hwnd, msg, wp, LPARAM(flags));
            frame.printing.store(printing, Relaxed);
            if !printing && frame.mode != Mode::Web && flags & PRF_CLIENT as isize != 0 {
                frame.paint(HDC(wp.0 as _));
            }
            return result;
        }
        WM_PRINTCLIENT if frame.mode != Mode::Web && !frame.printing.load(Relaxed) => {
            let result = DefSubclassProc(hwnd, msg, wp, lp);
            frame.paint(HDC(wp.0 as _));
            return result;
        }
        WM_EXITSIZEMOVE => {
            let result = DefSubclassProc(hwnd, msg, wp, lp);
            frame.update_outline();
            return result;
        }
        WM_SIZE if wp.0 as u32 != SIZE_MINIMIZED => {
            frame.update_outline();
            let result = DefSubclassProc(hwnd, msg, wp, lp);
            frame.redraw(true);
            return result;
        }
        WM_DPICHANGED => {
            frame.cancel();
            let previous = GetDpiForWindow(hwnd);
            let mut before = RECT::default();
            let _ = GetWindowRect(hwnd, &mut before);
            let suggested = (lp.0 as *const RECT).as_ref().copied();
            let result = DefSubclassProc(hwnd, msg, wp, lp);
            // WebView hosts distinguish automatic placement from a user drag.
            if let Some(r) =
                suggested.filter(|_| frame.mode != Mode::Web && frame.enabled.load(Relaxed))
            {
                let mut after = RECT::default();
                if GetWindowRect(hwnd, &mut after).is_ok()
                    && after == before
                    && r != after
                    && previous == GetDpiForWindow(hwnd)
                {
                    let _ = SetWindowPos(
                        hwnd,
                        None,
                        r.left,
                        r.top,
                        r.right - r.left,
                        r.bottom - r.top,
                        SWP_NOACTIVATE | SWP_NOZORDER,
                    );
                }
            }
            frame.update_outline();
            frame.redraw(true);
            return result;
        }
        WM_NCLBUTTONDOWN | WM_NCLBUTTONDBLCLK => {
            if let Some((layout, point)) = pointer(&frame, lp, false) {
                if let Some(button) = layout
                    .button(point, false)
                    .filter(|_| frame.mode != Mode::Web)
                {
                    if layout.supported(button) && IsWindowEnabled(hwnd).as_bool() {
                        let _ = SetActiveWindow(hwnd);
                        SetCapture(hwnd);
                        if GetCapture() == hwnd {
                            // A tool can already be active on its UI thread, in
                            // which case SetActiveWindow emits no WM_NCACTIVATE.
                            let active = GetActiveWindow() == hwnd;
                            let mut input = frame.input.lock().unwrap();
                            input.active = active;
                            input.begin(button, Instant::now());
                            drop(input);
                            frame.animate();
                        }
                    }
                    return LRESULT(0);
                }
                if msg == WM_NCLBUTTONDBLCLK && wp.0 as u32 == HTCAPTION {
                    if layout.supported(HTMAXBUTTON) {
                        action(hwnd, HTMAXBUTTON);
                    }
                    return LRESULT(0);
                }
                if msg == WM_NCLBUTTONDOWN && IsWindowEnabled(hwnd).as_bool() {
                    // Without WS_CAPTION, some window classes swallow non-client
                    // mouse-down. Enter the standard Windows move/resize loop.
                    let command = match wp.0 as u32 {
                        HTCAPTION => Some(SC_MOVE + HTCAPTION),
                        edge @ HTLEFT..=HTBOTTOMRIGHT => Some(SC_SIZE + WMSZ_LEFT + edge - HTLEFT),
                        _ => None,
                    };
                    if let Some(command) = command {
                        let _ = SetActiveWindow(hwnd);
                        return SendMessageW(
                            hwnd,
                            WM_SYSCOMMAND,
                            Some(WPARAM(command as usize)),
                            Some(lp),
                        );
                    }
                }
            }
        }
        _ if frame.mode == Mode::Web => return DefSubclassProc(hwnd, msg, wp, lp),
        WM_NCMOUSEMOVE | WM_MOUSEMOVE | WM_LBUTTONUP | WM_NCLBUTTONUP => {
            let captured = frame.input.lock().unwrap().captured;
            if !captured && msg != WM_NCMOUSEMOVE {
                return DefSubclassProc(hwnd, msg, wp, lp);
            }
            if !captured {
                let _ = TrackMouseEvent(&mut TRACKMOUSEEVENT {
                    cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_LEAVE | TME_NONCLIENT,
                    hwndTrack: hwnd,
                    dwHoverTime: 0,
                });
            }
            if let Some((layout, point)) =
                pointer(&frame, lp, matches!(msg, WM_MOUSEMOVE | WM_LBUTTONUP))
            {
                let over = layout
                    .button(point, false)
                    .filter(|&button| layout.supported(button));
                let group = layout.button(point, true).is_some();
                if matches!(msg, WM_LBUTTONUP | WM_NCLBUTTONUP) {
                    let button = frame
                        .input
                        .lock()
                        .unwrap()
                        .finish(over, group, Instant::now());
                    let owned = GetCapture() == hwnd;
                    if owned {
                        let _ = ReleaseCapture();
                    }
                    frame.animate();
                    if let Some(button) = button.filter(|_| {
                        owned && GetActiveWindow() == hwnd && IsWindowEnabled(hwnd).as_bool()
                    }) {
                        action(hwnd, button);
                    }
                } else if frame
                    .input
                    .lock()
                    .unwrap()
                    .track(over, group, Instant::now())
                {
                    frame.animate();
                }
            }
            return LRESULT(0);
        }
        WM_NCMOUSELEAVE => {
            let mut input = frame.input.lock().unwrap();
            if !input.captured && input.hover.retarget(false, Instant::now()) {
                drop(input);
                frame.animate();
            }
            return LRESULT(0);
        }
        WM_TIMER if wp.0 == SUBCLASS => {
            frame.animate();
            return LRESULT(0);
        }
        WM_CANCELMODE | WM_CAPTURECHANGED | WM_SHOWWINDOW | WM_ENABLE => {
            let cancel = match msg {
                WM_CAPTURECHANGED => frame.input.lock().unwrap().captured,
                WM_SHOWWINDOW | WM_ENABLE => wp.0 == 0,
                _ => true,
            };
            if cancel {
                frame.cancel();
                frame.redraw(false);
            }
        }
        _ => {}
    }
    DefSubclassProc(hwnd, msg, wp, lp)
}
