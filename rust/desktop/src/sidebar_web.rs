//! Original 2.0.1 scrollable inner pages over the Rust-composited glass.
//! The owner HWND controls visibility, positioning and motion. The browser
//! clips only its own content so there is no second native glass silhouette.
use super::*;
use crate::host::workspace::browser::{Browser, bundled};
use serde_json::{Value, json};
#[cfg(test)]
#[path = "sidebar_web_tests.rs"]
mod tests;
use windows::Win32::{
    Graphics::{
        Dwm::{DWMWA_BORDER_COLOR, DwmExtendFrameIntoClientArea, DwmSetWindowAttribute},
        Gdi::{BLACK_BRUSH, GetStockObject, HBRUSH},
    },
    UI::Controls::MARGINS,
};

const CLASS: PCWSTR = w!("PrismGlassRustSidebarPage");
const WEB_EVENT: u32 = WM_APP + 121;
// The page class reserves a pointer-sized slot at offset zero. GWLP_USERDATA
// remains the message destination, independent of DPI and window placement.
const CORNER_RADIUS: WINDOW_LONG_PTR_INDEX = WINDOW_LONG_PTR_INDEX(0);

fn outside_corner(rect: RECT, radius: i32, point: LPARAM) -> bool {
    // WM_NCHITTEST supplies signed screen coordinates on either monitor.
    let x = i32::from(point.0 as i16);
    let y = i32::from((point.0 >> 16) as i16);
    if x < rect.left || x >= rect.right || y < rect.top || y >= rect.bottom {
        return true;
    }
    // Use pixel centers, including the first and last pixel of each row.
    let dx = (radius - (x - rect.left).min(rect.right - x - 1)) as f64 - 0.5;
    let dy = (radius - (y - rect.top).min(rect.bottom - y - 1)) as f64 - 0.5;
    dx > 0. && dy > 0. && dx * dx + dy * dy > f64::from(radius).powi(2)
}

unsafe extern "system" fn page_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_NCHITTEST => {
                let radius = GetWindowLongPtrW(hwnd, CORNER_RADIUS) as i32;
                let mut rect = RECT::default();
                if radius > 0
                    && GetWindowRect(hwnd, &mut rect).is_ok()
                    && outside_corner(rect, radius, lp)
                {
                    return LRESULT(HTTRANSPARENT as isize);
                }
            }
            WEB_EVENT | WM_CLOSE => {
                if let Ok(owner) = GetWindow(hwnd, GW_OWNER) {
                    let id = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as usize;
                    let _ = PostMessageW(
                        Some(owner),
                        WM_COMMAND,
                        WPARAM(if msg == WEB_EVENT { id } else { CLOSE_PAGE }),
                        LPARAM(0),
                    );
                }
                return LRESULT(0);
            }
            WM_DWMCOMPOSITIONCHANGED | WM_DISPLAYCHANGE => {
                let _ = transparent(hwnd);
            }
            _ => {}
        }
        DefWindowProcW(hwnd, msg, wp, lp)
    }
}

fn transparent(hwnd: HWND) -> windows::core::Result<()> {
    unsafe {
        let margin = MARGINS {
            cxLeftWidth: -1,
            cxRightWidth: -1,
            cyTopHeight: -1,
            cyBottomHeight: -1,
        };
        DwmExtendFrameIntoClientArea(hwnd, &margin)?;
        let none = 0xfffffffe_u32;
        let _ = DwmSetWindowAttribute(hwnd, DWMWA_BORDER_COLOR, (&none as *const u32).cast(), 4);
    }
    Ok(())
}

pub(super) struct Page {
    // Browser::drop closes the controller before Native destroys its HWND.
    pub(super) view: Rc<Browser>,
    pub(super) popup: Native,
    pub(super) shown: bool,
    priming: bool,
    pub(super) requested: Option<&'static str>,
    pub(super) content: Option<&'static str>,
    bounds: RECT,
    dirty: bool,
    last: Option<Instant>,
    pending: Option<Instant>,
    theme: Option<Theme>,
    scale: f64,
    preferences: Option<(bool, u64, bool)>,
    pub(super) values: payload::Values,
    pub(super) files: files::Files,
}

impl Page {
    pub(super) fn new(owner: HWND, root: &Path, right: bool) -> Result<Self> {
        let mut from = RECT::default();
        unsafe {
            GetWindowRect(owner, &mut from)?;
            let instance = HINSTANCE(GetModuleHandleW(None)?.0);
            if GetClassInfoW(Some(instance), CLASS, &mut WNDCLASSW::default()).is_err()
                && RegisterClassW(&WNDCLASSW {
                    lpfnWndProc: Some(page_proc),
                    cbWndExtra: size_of::<isize>() as i32,
                    hInstance: instance,
                    lpszClassName: CLASS,
                    hCursor: LoadCursorW(None, IDC_ARROW)?,
                    hbrBackground: HBRUSH(GetStockObject(BLACK_BRUSH).0),
                    ..Default::default()
                }) == 0
            {
                return Err(windows::core::Error::from_win32().into());
            }
            let hwnd = CreateWindowExW(
                WS_EX_TOOLWINDOW,
                CLASS,
                if right {
                    w!("PrismGlass 桌面空间")
                } else {
                    w!("PrismGlass 侧栏详情")
                },
                WS_POPUP | WS_CLIPCHILDREN,
                from.left,
                from.top,
                500,
                640,
                Some(owner),
                None,
                Some(instance),
                None,
            )?;
            let popup = Native(hwnd);
            transparent(hwnd)?;
            SetWindowLongPtrW(
                hwnd,
                GWLP_USERDATA,
                if right { RIGHT_PAGE } else { LEFT_PAGE } as isize,
            );
            let document = if right { "shelf.html" } else { "sidedock.html" };
            let view = Browser::attach(hwnd, hwnd, WEB_EVENT, root, document)?;
            // Load the shell styles with the document. The first measurement
            // and the accessibility font scales must see the same cascade.
            let html = std::str::from_utf8(bundled(document).ok_or("Missing sidebar page")?)?
                .replace(
                    "</head>",
                    r#"<link rel="stylesheet" href="sidebar-web.css"></head>"#,
                );
            view.resources
                .borrow_mut()
                .insert(document.into(), html.into_bytes());
            view.resources.borrow_mut().insert(
                "glass-renderer.js".into(),
                include_bytes!("sidebar_web.js").to_vec(),
            );
            view.resources.borrow_mut().insert(
                "sidebar-web.css".into(),
                concat!(
                    include_str!("material.css"),
                    "\n",
                    include_str!("sidebar_web.css")
                )
                .as_bytes()
                .to_vec(),
            );
            if !right {
                view.resources.borrow_mut().insert(
                    "assets/moon-albedo.jpg".into(),
                    include_bytes!("../assets/moon-albedo.jpg").to_vec(),
                );
            }
            Ok(Self {
                view,
                popup,
                shown: false,
                priming: false,
                requested: None,
                content: None,
                bounds: RECT::default(),
                dirty: true,
                last: None,
                pending: None,
                theme: None,
                scale: 0.,
                preferences: None,
                values: Default::default(),
                files: Default::default(),
            })
        }
    }

    pub(super) fn invalidate(&mut self) {
        self.dirty = true;
    }

    fn hide(&mut self) {
        if self.shown || self.priming {
            unsafe {
                let _ = ShowWindow(self.popup.0, SW_HIDE);
            }
            let _ = self.view.visible(false);
            self.shown = false;
            self.priming = false;
        }
    }

    // Chromium suspends animation frames under a hidden HWND. Let the installed
    // page finish layout behind an invisible, non-activating window. Its first
    // visible frame always belongs to the requested card.
    fn prime(&mut self) -> Result<()> {
        unsafe {
            let hwnd = self.popup.0;
            let style = WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_LAYERED | WS_EX_TRANSPARENT;
            SetWindowLongPtrW(hwnd, GWL_EXSTYLE, style.0 as isize);
            SetLayeredWindowAttributes(
                hwnd,
                windows::Win32::Foundation::COLORREF(0),
                0,
                LWA_ALPHA,
            )?;
            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        }
        self.priming = true;
        self.view.visible(true)?;
        Ok(())
    }

    pub(super) fn close(&mut self, right: bool) {
        self.hide();
        self.pending = None;
        if self.requested.take().is_some() {
            self.values.levels.suspend();
            self.files = Default::default();
            self.content = None;
            let _ = self.view.send(json!({"type":"surface-hide"}));
            // 'open' toggles the active section in sidedock.js. Closing it
            // explicitly means clicking that same card will always open it.
            let _ = self.view.send(if right {
                json!({"type":"expanded","value":false})
            } else {
                json!({"type":"open","mode":"closed"})
            });
        }
    }

    fn place(&mut self, panel: Rect, right: bool, scale: f64) -> Result<()> {
        let r = pixels(panel);
        if r == self.bounds {
            return Ok(());
        }
        let w = r.right - r.left;
        let h = r.bottom - r.top;
        let radius = (if right { 26. } else { 28. } * scale).round() as isize;
        unsafe {
            // Resizing a region-clipped WebView can retain the old top corners
            // in the middle of its new client area. Only the native glass layer
            // owns a region. CSS clips the ink and hit testing skips its corners.
            SetWindowLongPtrW(self.popup.0, CORNER_RADIUS, radius);
            SetWindowPos(
                self.popup.0,
                None,
                r.left,
                r.top,
                w,
                h,
                SWP_NOACTIVATE | SWP_NOZORDER | SWP_NOCOPYBITS,
            )?;
        }
        self.view.resize()?;
        self.bounds = r;
        Ok(())
    }

    fn update(
        &mut self,
        right: bool,
        name: &'static str,
        panel: Rect,
        scale: f64,
        theme: Theme,
        reduced: bool,
        data: &SidebarData,
        root: &Path,
        now: Instant,
    ) -> Result<()> {
        if !self.view.ready.get() {
            return Ok(());
        }
        let changed = self.requested != Some(name);
        if changed {
            self.hide();
            self.files = Default::default();
            self.content = None;
            self.requested = Some(name);
            self.dirty = true;
        }
        self.place(panel, right, scale)?;
        if name == "manage" {
            self.files.poll(&self.view)?;
        }
        let preferences = (reduced, data.text_scale, data.locked);
        if self.theme != Some(theme) || self.preferences != Some(preferences) || self.scale != scale
        {
            self.view.send(json!({"type":"layout","scale":scale,"x":0,"y":0,"paused":true,
                "theme":if theme==Theme::Sky{"Sky"}else{"Astro"},"width":self.bounds.right-self.bounds.left,
                "height":self.bounds.bottom-self.bounds.top,"wallpaper":"native","wallpaperFile":"wallpaper.png"}))?;
            self.view.send(
                json!({"type":"preferences","snapshot":{"reducedMotion":reduced,
                "textScale":data.text_scale, "glassOpacity":100, "layoutLocked":data.locked}}),
            )?;
            if !right {
                self.view.send(json!({"type":"motion","paused":reduced}))?;
            }
            self.theme = Some(theme);
            self.scale = scale;
            self.preferences = Some(preferences);
        }
        if changed {
            self.prime()?;
            self.view.send(if right {
                json!({"type":"expanded","mode":name,"value":true,"pinned":true})
            } else {
                json!({"type":"open","mode":name})
            })?;
        }
        if self.dirty
            || self.last.is_none_or(|previous| {
                now.saturating_duration_since(previous) >= Duration::from_millis(550)
            })
        {
            self.values
                .publish(&self.view, right, name, root, data, self.dirty, now)?;
            self.last = Some(now);
            self.dirty = false;
        }
        Ok(())
    }

    fn reveal(&mut self) -> Result<()> {
        if !self.shown && self.content.is_some() && self.content == self.requested {
            unsafe {
                let hwnd = self.popup.0;
                SetWindowLongPtrW(hwnd, GWL_EXSTYLE, WS_EX_TOOLWINDOW.0 as isize);
                SetWindowPos(
                    hwnd,
                    Some(HWND_TOPMOST),
                    0,
                    0,
                    0,
                    0,
                    SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW | SWP_FRAMECHANGED,
                )?;
                transparent(hwnd)?;
            }
            self.priming = false;
            self.shown = true;
            self.pending = None;
        }
        Ok(())
    }
}

pub(super) fn name(right: bool, i: usize, both: bool) -> Option<&'static str> {
    match (right, i) {
        (false, 0 | BATTERY) if both => Some("both"),
        (false, 0) => Some("network"),
        (false, BATTERY) => Some("battery"),
        (false, 1) => Some("weather"),
        (false, 2) => Some("music"),
        (false, 3) => Some("focus"),
        (false, 4) => Some("folders"),
        (false, 5) => Some("system"),
        (false, 6) => Some("tools"),
        (false, 7) => Some("life"),
        (false, CALENDAR) => Some("calendar"),
        (true, 0) => Some("quota"),
        (true, 2) => Some("notes"),
        (true, 3) => Some("tasks"),
        (true, 4) => Some("countdown"),
        (true, 5) => Some("links"),
        (true, MANAGE) => Some("manage"),
        _ => None,
    }
}

impl Rail {
    pub(super) fn embedded_panel(&self) -> bool {
        self.web_root.is_some()
            && !self.forms.is_editing()
            && self
                .selected
                .and_then(|i| name(self.right, i, self.both))
                .is_some()
    }

    pub(super) fn sync_page(
        &mut self,
        data: &SidebarData,
        theme: Theme,
        reduced: bool,
        now: Instant,
    ) {
        let Some(root) = self.web_root.as_deref() else {
            return;
        };
        let current = self.selected.and_then(|i| name(self.right, i, self.both));
        let was = self.page.as_ref().is_some_and(|page| page.shown);
        let view = current
            .zip(self.panel())
            .filter(|_| self.visible && self.target && !self.forms.is_editing());
        if let Some((name, panel)) = view {
            let result = (|| -> Result<()> {
                if self.page.is_none() {
                    self.page = Some(Page::new(self.layer.window.0, root, self.right)?);
                }
                if let Some(page) = &mut self.page {
                    if page.shown && page.requested != Some(name) {
                        page.hide();
                    }
                    if !page.shown
                        && now.saturating_duration_since(*page.pending.get_or_insert(now))
                            > Duration::from_secs(8)
                    {
                        return Err("侧栏页面未在 8 秒内就绪".into());
                    }
                    if self.opened >= 0.995 {
                        if !data.sample {
                            page.values.levels.refresh(name, &self.web_display, now);
                        }
                        page.update(
                            self.right, name, panel, self.scale, theme, reduced, data, root, now,
                        )?;
                        page.reveal()?;
                    }
                }
                Ok(())
            })();
            if let Err(error) = result {
                eprintln!("Sidebar · {error} · using native controls");
                self.calendar_unavailable();
                self.web_root = None;
                self.page = None;
                self.page_height = None;
                self.dirty = true;
            }
        } else if let Some(page) = &mut self.page {
            page.close(self.right);
        }
        self.dirty |= was != self.page.as_ref().is_some_and(|page| page.shown);
    }

    pub(super) fn accept_geometry(&mut self, message: &Value) {
        let Some(page) = self.page.as_mut() else {
            return;
        };
        if page.requested.is_none() || message["mode"].as_str() != page.requested {
            return;
        }
        if let Some(height) = message["height"]
            .as_f64()
            .filter(|v| (204.0..=640.).contains(v))
            && !self.right
            && self.page_height != Some(height)
        {
            self.page_height = Some(height);
            self.dirty = true;
        }
    }
}
