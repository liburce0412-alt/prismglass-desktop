//! The normal desktop uses the installed Dock's interruptible lyric renderer.
//! HWND ownership, image sampling and icon acknowledgements stay in Rust.
use super::*;
use crate::{
    dock::Edge,
    host::{Native, pixels},
};
use windows::{
    Win32::{
        Foundation::{COLORREF, HINSTANCE, LRESULT},
        Graphics::{
            Dwm::{DWMWA_BORDER_COLOR, DwmExtendFrameIntoClientArea, DwmSetWindowAttribute},
            Gdi::{BLACK_BRUSH, CreateRectRgn, DeleteObject, GetStockObject, HBRUSH, SetWindowRgn},
        },
        UI::Controls::MARGINS,
    },
    core::PCWSTR,
};

const CLASS: PCWSTR = w!("PrismGlassRustDockLyrics");
const FLAGS: WINDOW_EX_STYLE = WINDOW_EX_STYLE(WS_EX_TOOLWINDOW.0 | WS_EX_NOACTIVATE.0);
const HEARTBEAT: Duration = Duration::from_millis(530);

fn transparent(hwnd: HWND) -> windows::core::Result<()> {
    unsafe {
        let margins = MARGINS {
            cxLeftWidth: -1,
            cxRightWidth: -1,
            cyTopHeight: -1,
            cyBottomHeight: -1,
        };
        DwmExtendFrameIntoClientArea(hwnd, &margins)?;
        let none = 0xfffffffe_u32;
        let _ = DwmSetWindowAttribute(hwnd, DWMWA_BORDER_COLOR, (&none as *const u32).cast(), 4);
    }
    Ok(())
}

unsafe extern "system" fn window_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_MOUSEACTIVATE => return LRESULT(MA_NOACTIVATE as isize),
            WM_DWMCOMPOSITIONCHANGED | WM_DISPLAYCHANGE => {
                let _ = transparent(hwnd);
            }
            WM_CLOSE => return LRESULT(0),
            _ => {}
        }
        DefWindowProcW(hwnd, msg, wp, lp)
    }
}

fn placement(screen: &Screen) -> Result<(RECT, RECT)> {
    let dock = screen.view.layout.as_ref().ok_or("Dock 布局未就绪")?;
    let area = dock.work;
    let band = dock.window;
    // Recover the 26 px glass sampling margin expected by desktop.js. A side
    // Dock opens a horizontal capsule into the work area, never off screen.
    let w = if dock.edge == Edge::Bottom {
        band.width()
    } else {
        (720. * dock.scale).min(1200.)
    };
    let w = w.min(area.width() - 52.).max(1.);
    let h = (76. * dock.scale).min(area.height() - 52.).max(1.);
    let x = match dock.edge {
        Edge::Bottom => (band.left + band.right - w) / 2.,
        Edge::Left => band.left,
        Edge::Right => band.right - w,
    }
    .clamp(area.left, area.right - w);
    let y = if dock.edge == Edge::Bottom {
        band.bottom - h
    } else {
        (band.top + band.bottom - h) / 2.
    }
    .clamp(area.top, area.bottom - h);
    let mut card = pixels(crate::dock::Rect {
        left: x,
        top: y,
        right: x + w,
        bottom: y + h,
    });
    let display = screen.display.bounds;
    let frame = RECT {
        left: (card.left - 26).max(display.left),
        top: (card.top - 26).max(display.top),
        right: (card.right + 26).min(display.right),
        bottom: (card.bottom + 26).min(display.bottom),
    };
    card.left -= frame.left;
    card.right -= frame.left;
    card.top -= frame.top;
    card.bottom -= frame.top;
    Ok((frame, card))
}

// Keep borrowed cues on the fast path. Serialise the line, style and palette
// only on a cue/settings change or when the WebView lease needs refreshing.
struct LastLine {
    visible: bool,
    paused: bool,
    text: String,
    next: String,
    gap: bool,
    preset: usize,
    appearance: Value,
}

pub(in crate::host) struct LyricSurface {
    // Close the controller before destroying the borrowed window.
    view: Rc<Browser>,
    window: Native,
    bounds: RECT,
    card: RECT,
    live: live::Backdrop,
    shown: bool,
    primed: bool,
    sent: Instant,
    entered: Instant,
    last_ack: Instant,
    alpha: u8,
    last: Option<LastLine>,
    preferences: Value,
    layout: Option<(RECT, RECT, Theme, bool)>,
    wallpaper: u64,
    clip: Option<RECT>,
    dismiss: bool,
}

impl LyricSurface {
    fn new(host: &Host<'_>, screen: &Screen, now: Instant) -> Result<Self> {
        let (bounds, card) = placement(screen)?;
        let (w, h) = size(bounds);
        let instance: HINSTANCE = host.instance;
        let window = unsafe {
            if GetClassInfoW(Some(instance), CLASS, &mut WNDCLASSW::default()).is_err()
                && RegisterClassW(&WNDCLASSW {
                    hInstance: instance,
                    lpfnWndProc: Some(window_proc),
                    lpszClassName: CLASS,
                    hCursor: LoadCursorW(None, IDC_ARROW)?,
                    hbrBackground: HBRUSH(GetStockObject(BLACK_BRUSH).0),
                    ..Default::default()
                }) == 0
            {
                return Err(windows::core::Error::from_win32().into());
            }
            Native(CreateWindowExW(
                FLAGS | WS_EX_LAYERED | WS_EX_TRANSPARENT,
                CLASS,
                w!("PrismGlass Dock 歌词"),
                WS_POPUP | WS_CLIPCHILDREN,
                bounds.left,
                bounds.top,
                w as i32,
                h as i32,
                Some(host.owner.0),
                None,
                Some(instance),
                None,
            )?)
        };
        transparent(window.0)?;
        let view = Browser::attach(
            window.0,
            host.owner.0,
            MESSAGE,
            &host.data_root,
            "index.html",
        )?;
        let mut resources = view.resources.borrow_mut();
        resources.insert("wallpaper.png".into(), wallpaper_png(host, screen, bounds)?);
        resources.insert("desktop.js".into(),[
            include_bytes!("../../../../src/LiquidDesktop/desktop.js").as_slice(),
            b"\ndocument.addEventListener('click',()=>window.chrome.webview.postMessage('dock-restore'));"
        ].concat());
        drop(resources);
        Ok(Self {
            view,
            window,
            bounds,
            card,
            live: Default::default(),
            shown: false,
            primed: false,
            sent: now,
            entered: now,
            last_ack: now,
            alpha: 255,
            last: None,
            preferences: Value::Null,
            layout: None,
            wallpaper: screen.wallpaper_generation,
            clip: None,
            dismiss: false,
        })
    }

    pub(in crate::host) fn shown_window(&self) -> Option<HWND> {
        self.shown.then_some(self.window.0)
    }
    pub(in crate::host) fn visible_bounds(&self) -> Option<RECT> {
        let mut r = self.clip?;
        r.left += self.bounds.left;
        r.right += self.bounds.left;
        r.top += self.bounds.top;
        r.bottom += self.bounds.top;
        self.shown.then_some(r)
    }

    fn prime(&mut self, now: Instant) -> Result<()> {
        let hwnd = self.window.0;
        unsafe {
            let style = FLAGS | WS_EX_LAYERED | WS_EX_TRANSPARENT;
            SetWindowLongPtrW(hwnd, GWL_EXSTYLE, style.0 as isize);
            SetLayeredWindowAttributes(hwnd, COLORREF(0), 0, LWA_ALPHA)?;
            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        }
        self.view.visible(true)?;
        self.primed = true;
        self.entered = now;
        self.last_ack = now;
        Ok(())
    }

    fn reveal(&mut self) -> Result<()> {
        let hwnd = self.window.0;
        unsafe {
            SetLayeredWindowAttributes(hwnd, COLORREF(0), 255, LWA_ALPHA)?;
            SetWindowLongPtrW(hwnd, GWL_EXSTYLE, FLAGS.0 as isize);
            transparent(hwnd)?;
            SetWindowPos(
                hwnd,
                Some(HWND_TOPMOST),
                0,
                0,
                0,
                0,
                SWP_SHOWWINDOW | SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_FRAMECHANGED,
            )?;
        }
        self.shown = true;
        Ok(())
    }

    fn hide(&mut self, screen: &Screen, now: Instant) -> Result<()> {
        if self.primed {
            unsafe {
                let _ = ShowWindow(self.window.0, SW_HIDE);
            }
            self.view.visible(false)?;
            self.live.stop(&self.view)?;
            self.primed = false;
            self.shown = false;
            self.entered = now;
        }
        self.last = None;
        self.alpha = 255;
        screen.dock.surface.set_opacity(1.)?;
        if screen.dock_visible && screen.cover.is_none() {
            screen.dock.show()?;
        }
        Ok(())
    }

    fn shape(&mut self, text: &str) -> Result<()> {
        let poly: [[f64; 2]; 4] = serde_json::from_str(text)?;
        let (w, h) = size(self.bounds);
        let x = f64::from(self.card.left - 26);
        let y = f64::from(self.card.top - 26);
        let r = RECT {
            left: ((poly[0][0] + x).floor() as i32).max(0),
            top: ((poly[0][1] + y).floor() as i32).max(0),
            right: ((poly[2][0] + x).ceil() as i32).min(w as i32),
            bottom: ((poly[2][1] + y).ceil() as i32).min(h as i32),
        };
        if self.clip == Some(r) || r.right <= r.left || r.bottom <= r.top {
            return Ok(());
        }
        unsafe {
            let region = CreateRectRgn(r.left, r.top, r.right, r.bottom);
            if region.is_invalid() {
                return Err(windows::core::Error::from_win32().into());
            }
            if SetWindowRgn(self.window.0, Some(region), false) == 0 {
                let _ = DeleteObject(region.into());
                return Err("Dock 歌词裁剪失败".into());
            }
        }
        self.clip = Some(r);
        Ok(())
    }

    fn pump(&mut self, host: &Host<'_>, index: usize, now: Instant, want: bool) -> Result<bool> {
        let screen = &host.screens[index];
        if !screen.dock_visible || screen.cover.is_some() {
            if self.primed {
                self.hide(screen, now)?;
            }
            return Ok(false);
        }
        if want && !self.primed {
            self.prime(now)?;
        }
        let previous_alpha = self.alpha;
        let messages = self.view.messages.take();
        for msg in messages {
            match msg.as_str() {
                "ready" => {
                    self.view.ready.set(true);
                    self.layout = None;
                    self.last = None;
                }
                "painted" => self.view.painted.set(true),
                "dock-restore" if self.shown => self.dismiss = true,
                "optical-reset" | "optical-ready" => self.live.stop(&self.view)?,
                s if s.starts_with("optical-ack:") => self.live.acknowledge(&s[12..]),
                s if s.starts_with("error:") => return Err(msg.into()),
                s if s.starts_with("dock-shape:") => self.shape(&s[11..])?,
                s if s.starts_with("dock-icons:") => {
                    let Some((sequence, alpha)) = s[11..].split_once(':') else {
                        continue;
                    };
                    let (sequence, alpha) = (sequence.parse::<u32>()?, alpha.parse::<u8>()?);
                    self.last_ack = now;
                    self.alpha = alpha;
                    self.view
                        .send(json!({"type":"dock-icons-ack","sequence":sequence,"alpha":alpha}))?;
                }
                _ => {}
            }
        }
        if !want && !self.primed {
            return Ok(false);
        }
        if !self.view.ready.get() || !self.view.painted.get() {
            if now.saturating_duration_since(self.entered) > Duration::from_secs(10) {
                return Err("Dock 歌词启动超时".into());
            }
            if !want {
                self.hide(screen, now)?;
                return Ok(false);
            }
        }
        if !self.view.ready.get() {
            return Ok(true);
        }
        let (bounds, card) = placement(screen)?;
        if self.bounds != bounds || self.card != card {
            let (w, h) = size(bounds);
            unsafe {
                SetWindowPos(
                    self.window.0,
                    None,
                    bounds.left,
                    bounds.top,
                    w as i32,
                    h as i32,
                    SWP_NOZORDER | SWP_NOACTIVATE,
                )?;
            }
            self.view.resize()?;
            self.bounds = bounds;
            self.card = card;
            self.wallpaper = 0;
            self.clip = None;
        }
        if screen.wallpaper_generation != self.wallpaper {
            self.wallpaper = screen.wallpaper_generation;
            self.view
                .resources
                .borrow_mut()
                .insert("wallpaper.png".into(), wallpaper_png(host, screen, bounds)?);
            self.view.send(json!({"type":"wallpaper","version":format!("{}-{}-{}",self.wallpaper,bounds.left,bounds.top)}))?;
        }
        let paused = host.reduced || !host.display_awake;
        let layout = (bounds, card, host.theme, paused);
        if self.layout != Some(layout) {
            let (width, height) = size(bounds);
            let (w, h) = size(card);
            self.view.send(
                json!({"type":"layout","width":width,"height":height,"theme":theme_name(host.theme),
                "paused":paused,"cards":[{"name":"Dock","x":card.left,"y":card.top,"w":w,"h":h,
                "r":(h as f64*0.45).min(43.)}]}),
            )?;
            self.layout = Some(layout);
        }
        if self.preferences != host.appearance.data {
            self.preferences = host.appearance.data.clone();
            self.view
                .send(json!({"type":"preferences","snapshot":self.preferences}))?;
        }
        self.live.refresh(&self.view, host, screen, now)?;
        let due = now.saturating_duration_since(self.sent) >= HEARTBEAT;
        let settings = &host.island.lyric_settings;
        let current = host.island.current_lyric(now);
        let fallback;
        let (text, next, gap) = if let Some(cue) = &current {
            (cue.text, cue.next.as_deref().unwrap_or_default(), cue.gap)
        } else {
            fallback = host.island.dock_track_label();
            (fallback.as_str(), "", false)
        };
        let changed = self.last.as_ref().is_none_or(|line| {
            line.visible != want
                || line.paused != paused
                || line.text != text
                || line.next != next
                || line.gap != gap
                || line.preset != settings.preset
                || line.appearance != settings.appearance
        });
        if changed || due {
            self.view.send(json!({
                "type":"lyrics","show":want,"motionPaused":paused,"current":text,"next":next,"gap":gap,
                "appearance":settings.style(),
                "palette":screen.lyric_palette.borrow_mut().snapshot(&host.island)
            }))?;
            if changed {
                self.last = Some(LastLine {
                    visible: want,
                    paused,
                    text: text.into(),
                    next: next.into(),
                    gap,
                    preset: settings.preset,
                    appearance: settings.appearance.clone(),
                });
            }
            self.sent = now;
        }
        if !want && (self.alpha == 255 || !self.shown) {
            self.hide(screen, now)?;
            return Ok(false);
        }
        if self.view.painted.get() && self.clip.is_some() && self.alpha < 255 && !self.shown {
            self.reveal()?;
        }
        if self.shown {
            if now.saturating_duration_since(self.last_ack) > Duration::from_millis(2300) {
                return Err("Dock 歌词停止应答".into());
            }
            if self.alpha == 0 {
                if unsafe { IsWindowVisible(screen.dock.window.0).as_bool() } {
                    screen.dock.hide();
                }
            } else {
                if previous_alpha != self.alpha {
                    screen
                        .dock
                        .surface
                        .set_opacity(f32::from(self.alpha) / 255.)?;
                }
                if !unsafe { IsWindowVisible(screen.dock.window.0).as_bool() } {
                    screen.dock.show()?;
                }
            }
        }
        Ok(!self.shown || self.alpha != 0 || !want)
    }
}

impl Host<'_> {
    // Keep a warm controller across short hover interruptions. A renderer
    // failure restores the native layer before using the DirectWrite fallback.
    pub(in crate::host) fn lyric_overlay(&mut self, index: usize, now: Instant) -> Option<bool> {
        let screen = &mut self.screens[index];
        let want = screen.media_in_dock() && screen.dock_visible && screen.cover.is_none();
        if screen.dock_lyrics.is_none()
            && (!want
                || self.verification != Verification::None
                || screen.lyric_retry.is_some_and(|until| now < until)
                || screen.dock_media_layer.is_some()
                || !on_input_desktop())
        {
            return None;
        }
        let existing = screen.dock_lyrics.take();
        let result = (|| -> Result<(LyricSurface, bool)> {
            let mut layer = match existing {
                Some(view) => view,
                None => LyricSurface::new(self, &self.screens[index], now)?,
            };
            let animation = layer.pump(self, index, now, want)?;
            Ok((layer, animation))
        })();
        let screen = &mut self.screens[index];
        match result {
            Ok((mut layer, animating)) => {
                if layer.dismiss {
                    screen.dock_media = false;
                    screen.dock_icons_until = Some(now + Duration::from_millis(650));
                    layer.dismiss = false;
                }
                if want {
                    screen.tip.take();
                    screen.preview.take();
                }
                if layer.primed
                    || now.saturating_duration_since(layer.entered) < Duration::from_secs(8)
                {
                    screen.dock_lyrics = Some(layer);
                }
                Some(animating)
            }
            Err(error) => {
                let _ = screen.dock.surface.set_opacity(1.);
                if screen.dock_visible && screen.cover.is_none() {
                    let _ = screen.dock.show();
                }
                screen.lyric_retry = Some(now + Duration::from_secs(20));
                eprintln!("Dock 歌词使用原生绘制 · {error}");
                None
            }
        }
    }
}
