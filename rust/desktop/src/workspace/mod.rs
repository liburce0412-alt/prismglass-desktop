//! Rust host for the bundled PrismGlass workbench. WebView2 callbacks only
//! enqueue messages. Dispatch, including modal Windows UI, runs in Host::input.
pub(crate) mod browser;
mod catalog;
mod dock_lyrics;
mod lyric_palette;
mod lyrics;
mod settings;
mod system;
pub(super) use dock_lyrics::LyricSurface;
pub(super) use lyric_palette::Palette;
mod live;

use super::{Host, Screen, Verification, on_input_desktop, size};
use crate::{Result, desktop::Action, startup::Theme};
use browser::Browser;
pub(super) use browser::MESSAGE;
use serde_json::{Value, json};
use std::{
    rc::Rc,
    time::{Duration, Instant},
};
pub(crate) use system::clipboard;
pub(super) use system::{Hotkey, is_launcher_hotkey, pause_for_power};
use windows::{
    Win32::{
        Foundation::{HWND, LPARAM, POINT, RECT, WPARAM},
        UI::WindowsAndMessaging::*,
    },
    core::{HSTRING, w},
};

pub(super) struct Workspace {
    browser: Rc<Browser>,
    apps: bool,
    section: String,
    monitor: String,
    settings_bounds: Option<(String, RECT)>,
    open: bool,
    interacting: bool,
    started: Instant,
    inactive: Option<Instant>,
    layout: Option<(RECT, RECT, Theme, bool, bool, u64)>,
    wallpaper_serial: u64,
    wallpaper_source: Option<(RECT, u64)>,
    live: live::Backdrop,
    updated: Instant,
    last_snapshot: Value,
    catalog: catalog::Catalog,
    weather: settings::Search,
    recognition: system::Recognition,
    updates: system::UpdateStatus,
}

impl Host<'_> {
    fn fallback_window(&mut self, index: usize, apps: bool) -> Result<()> {
        if apps {
            self.native_app_center(index)
        } else {
            self.tools.preferences(
                self.owner.0,
                &self.data_root,
                self.screens[index].display.work,
                self.theme,
                true,
            )
        }
    }

    pub(super) fn open_workspace(&mut self, index: usize, apps: bool) -> Result<()> {
        // Non-input desktops cannot host the Edge renderer. The native window
        // remains available there and on systems without the WebView2 runtime.
        if !on_input_desktop() || self.verification != Verification::None {
            return self.fallback_window(index, apps);
        }
        let result = (|| -> Result<Workspace> {
            let mut work = match self.workspace.take() {
                Some(existing) => existing,
                None => Workspace::new(self)?,
            };
            work.open(self, index, apps)?;
            Ok(work)
        })();
        match result {
            Ok(work) => {
                self.workspace = Some(work);
                self.timer.schedule(self.owner.0, super::INPUT_WAKE_MS)
            }
            Err(error) => {
                eprintln!("工作台使用原生窗口 · {error}");
                self.fallback_window(index, apps)
            }
        }
    }

    pub(super) fn toggle_workspace(&mut self) -> Result<()> {
        let mut pt = POINT::default();
        unsafe { GetCursorPos(&mut pt)? };
        if let Some(index) = self
            .at(pt)
            .or_else(|| self.screens.iter().position(|s| s.display.primary))
            && self.screens[index].cover.is_none()
        {
            self.toggle_app_center(index)?;
        }
        Ok(())
    }

    pub(super) fn toggle_app_center(&mut self, index: usize) -> Result<()> {
        if let Some(work) = &mut self.workspace
            && work.open
            && work.apps
            && !unsafe { IsIconic(work.browser.hwnd).as_bool() }
        {
            return work.close();
        }
        self.app_center(index)
    }

    pub(super) fn pump_workspace(&mut self, now: Instant) {
        let Some(mut work) = self.workspace.take() else {
            return;
        };
        if self.screens.is_empty() {
            let _ = work.close();
            self.workspace = Some(work);
            return;
        }
        let index = work.screen(self);
        match work.pump(self, index, now) {
            Ok(()) => self.workspace = Some(work),
            Err(error) => {
                eprintln!("工作台渲染失败 · {error}");
                if work.open {
                    let _ = self.fallback_window(index, work.apps);
                }
            }
        }
    }
}

impl Workspace {
    fn new(host: &Host<'_>) -> Result<Self> {
        let browser = Browser::create(host.owner.0, &host.data_root)?;
        Ok(Self {
            browser,
            apps: false,
            section: "welcome".into(),
            monitor: String::new(),
            settings_bounds: None,
            open: false,
            interacting: false,
            started: Instant::now(),
            inactive: None,
            layout: None,
            wallpaper_serial: 0,
            wallpaper_source: None,
            live: Default::default(),
            updated: Instant::now(),
            last_snapshot: Value::Null,
            catalog: catalog::Catalog::new(&host.data_root)?,
            weather: Default::default(),
            recognition: Default::default(),
            updates: Default::default(),
        })
    }

    fn screen(&self, host: &Host<'_>) -> usize {
        let b = self.browser.bounds();
        let pt = POINT {
            x: (b.left + b.right) / 2,
            y: (b.top + b.bottom) / 2,
        };
        host.at(pt)
            .or_else(|| {
                host.screens
                    .iter()
                    .position(|s| s.display.id == self.monitor)
            })
            .unwrap_or(0)
    }

    fn open(&mut self, host: &Host<'_>, index: usize, apps: bool) -> Result<()> {
        let screen = &host.screens[index];
        self.remember_settings();
        self.started = Instant::now();
        self.open = true;
        self.apps = apps;
        self.inactive = None;
        self.interacting = false;
        self.place(screen)?;
        self.layout = None;
        self.update_wallpaper(host, screen)?;
        if self.browser.ready.get() {
            self.publish(host, index)?;
        }
        if self.browser.painted.get() {
            self.browser.reveal();
        } else {
            self.browser.prime();
        }
        Ok(())
    }

    fn remember_settings(&mut self) {
        let hwnd = self.browser.hwnd;
        if self.open
            && !self.apps
            && !self.monitor.is_empty()
            && unsafe { !IsIconic(hwnd).as_bool() && !IsZoomed(hwnd).as_bool() }
        {
            let mut bounds = RECT::default();
            if unsafe { GetWindowRect(hwnd, &mut bounds) }.is_ok() {
                self.settings_bounds = Some((self.monitor.clone(), bounds));
            }
        }
    }

    fn place(&self, screen: &Screen) -> Result<()> {
        let hwnd = self.browser.hwnd;
        let area = screen.display.work;
        let dock = screen.dock.bounds;
        unsafe {
            if IsZoomed(hwnd).as_bool() || IsIconic(hwnd).as_bool() {
                let _ = ShowWindow(hwnd, SW_RESTORE);
            }
            let mut window = RECT::default();
            GetWindowRect(hwnd, &mut window)?;
            let client = self.browser.bounds();
            let frame_x = window.right - window.left - (client.right - client.left);
            let frame_y = window.bottom - window.top - (client.bottom - client.top);
            let width = area.right - area.left;
            let height = area.bottom - area.top;
            let dip = |v: i32| (v * screen.dpi as i32 + 48) / 96;
            let mut w = ((width - dip(80)).clamp(dip(560), dip(1000)) + frame_x).min(width);
            let mut h = ((height - dip(100)).clamp(dip(420), dip(720)) + frame_y).min(height);
            let mut x = area.left + (width - w) / 2;
            let mut y = area.top + (height - h) / 2;
            if self.apps {
                use crate::dock::Edge;
                match (screen.settings.enabled, screen.settings.edge) {
                    (true, Edge::Bottom) => {
                        x = (dock.left + dock.right - w) / 2;
                        if dock.top - 16 > area.top {
                            h = h.min(dock.top - 16 - area.top);
                        }
                        y = dock.top - 16 - h;
                    }
                    (true, Edge::Left) => x = dock.right + 16,
                    (true, Edge::Right) => x = dock.left - 16 - w,
                    (false, _) => y = area.bottom - 16 - h,
                }
            } else if let Some((id, rect)) = &self.settings_bounds
                && *id == screen.display.id
            {
                w = (rect.right - rect.left).min(width);
                h = (rect.bottom - rect.top).min(height);
                x = rect.left;
                y = rect.top;
            }
            self.browser.place(
                x.clamp(area.left, area.right - w),
                y.clamp(area.top, area.bottom - h),
                w,
                h,
            )?;
        }
        Ok(())
    }

    fn close(&mut self) -> Result<()> {
        self.remember_settings();
        self.open = false;
        self.inactive = None;
        self.weather.cancel();
        self.recognition.clear();
        self.catalog.cancel_drag();
        self.live.stop(&self.browser)?;
        self.browser.hide();
        self.browser
            .send(json!({"type":"visibility", "visible":false}))?;
        self.browser
            .send(json!({"type":"npu-result","busy":false,"text":""}))
    }

    fn update_wallpaper(&mut self, host: &Host<'_>, screen: &Screen) -> Result<()> {
        let bounds = screen.display.bounds;
        let source = (bounds, screen.wallpaper_generation);
        if self.monitor == screen.display.id && self.wallpaper_source == Some(source) {
            return Ok(());
        }
        let png = wallpaper_png(host, screen, bounds)?;
        self.browser
            .resources
            .borrow_mut()
            .insert("wallpaper.png".into(), png);
        self.monitor = screen.display.id.clone();
        self.wallpaper_source = Some(source);
        self.wallpaper_serial += 1;
        Ok(())
    }
}

fn wallpaper_png(host: &Host<'_>, screen: &Screen, bounds: RECT) -> Result<Vec<u8>> {
    let (width, height) = size(bounds);
    if width == 0 || height == 0 || u64::from(width) * u64::from(height) > 35_389_440 {
        return Err("工作台背景尺寸无效".into());
    }
    // Feed the original WebGL material a clean monitor sample, without an
    // extra layer of refraction or transient foreground content.
    let mut frame = screen.window_glass(bounds, host.theme);
    frame.scene = frame.scene.with_capture(None, None);
    frame.strength = 0.;
    frame.opacity = 1.;
    let rect = crate::graphics::GlassRegion::rounded(
        [-12., -12., width as f32 + 24., height as f32 + 24.],
        0.,
    );
    let mut pixels = host.graphics.glass_bgra(width, height, &frame, &[rect])?;
    for p in pixels.chunks_exact_mut(4) {
        p.swap(0, 2);
        p[3] = 255;
    }
    screen.lyric_palette.borrow_mut().wallpaper(
        screen.wallpaper_generation,
        &pixels,
        width,
        height,
        bounds == screen.display.bounds,
    );
    encode_png(width, height, &pixels, png::Compression::NoCompression)
}

impl Workspace {
    fn publish_layout(&mut self, host: &Host<'_>, screen: &Screen) -> Result<()> {
        let area = screen.display.bounds;
        let bounds = self.browser.bounds();
        let maximized = unsafe { IsZoomed(self.browser.hwnd).as_bool() };
        let key = (
            area,
            bounds,
            host.theme,
            host.reduced,
            maximized,
            self.wallpaper_serial,
        );
        if self.layout == Some(key) {
            return Ok(());
        }
        self.layout = Some(key);
        let (w, h) = size(area);
        self.browser.send(json!({"type":"layout", "width":bounds.right-bounds.left,
            "height":bounds.bottom-bounds.top,"sceneWidth":w,"sceneHeight":h,
            "originX":bounds.left-area.left, "originY":bounds.top-area.top,
            "theme":theme_name(host.theme), "paused":host.reduced, "maximized":maximized,
            "wallpaper":self.wallpaper_serial,"wallpaperFile":"wallpaper.png"}))
    }

    fn publish(&mut self, host: &Host<'_>, index: usize) -> Result<()> {
        self.browser
            .send(json!({"type":"visibility","visible":true}))?;
        self.browser.send(
            json!({"type":"active","active":unsafe{GetForegroundWindow()}==self.browser.hwnd}),
        )?;
        self.publish_layout(host, &host.screens[index])?;
        self.snapshot(host, index, true)?;
        self.publish_weather(host)?;
        self.publish_system(host)?;
        self.publish_lyrics(host, index)?;
        self.browser.send(json!({"type":"page","page":if self.apps {"apps"} else {"settings"},"section":self.section}))?;
        if self.apps {
            self.catalog.show(&self.browser)?;
        }
        Ok(())
    }

    fn pump(&mut self, host: &mut Host<'_>, index: usize, now: Instant) -> Result<()> {
        let messages = self.browser.messages.take();
        for text in messages {
            match text.as_str() {
                "ready" => {
                    self.browser.ready.set(true);
                    self.layout = None;
                    self.publish(host, index)?;
                }
                "painted" => {
                    self.browser.painted.set(true);
                    if self.open {
                        self.browser.reveal();
                    }
                }
                "deactivate" | "activate" => {
                    let active = text == "activate";
                    self.inactive = (!active && self.apps && !self.interacting).then_some(now);
                    self.browser
                        .send(json!({"type":"active","active":active}))?;
                }
                "optical-reset" | "optical-ready" => self.live.stop(&self.browser)?,
                other if other.starts_with("optical-ack:") => self.live.acknowledge(&other[12..]),
                other if other.starts_with("error:") => return Err(other.to_string().into()),
                other if other.starts_with("action:lyrics-") => {
                    if let Err(error) = self.lyric_action(host, index, &other[7..]) {
                        self.browser
                            .send(json!({"type":"action-error","message":error.to_string()}))?;
                    }
                }
                _ => {
                    let Ok(message) = serde_json::from_str::<Value>(&text) else {
                        continue;
                    };
                    let action = message["action"].as_str().unwrap_or("");
                    if let Err(error) = self.dispatch(host, index, action, &message) {
                        let scope = match action {
                            "apps" => "apps",
                            "settings" => "settings",
                            _ => "desktop",
                        };
                        self.browser.send(
                            json!({"type":"error","scope":scope,"message":error.to_string()}),
                        )?;
                    }
                }
            }
        }
        if !self.open {
            return Ok(());
        }
        if !self.browser.painted.get()
            && now.saturating_duration_since(self.started) > Duration::from_secs(10)
        {
            return Err("工作台渲染超时".into());
        }
        if !self.browser.ready.get() {
            return Ok(());
        }
        if let Some(lost) = self.inactive
            && now.saturating_duration_since(lost) >= Duration::from_millis(100)
        {
            self.inactive = None;
            let foreground = unsafe { GetForegroundWindow() };
            if self.apps
                && !self.interacting
                && !foreground.is_invalid()
                && foreground != self.browser.hwnd
                && !unsafe { IsIconic(self.browser.hwnd) }.as_bool()
                && !host.screens.iter().any(|s| s.dock.window.0 == foreground)
            {
                return self.close();
            }
        }
        self.catalog.poll(&self.browser)?;
        self.weather.poll(&self.browser)?;
        self.recognition.poll(&self.browser)?;
        self.updates.poll(&self.browser)?;
        if unsafe { IsIconic(self.browser.hwnd) }.as_bool() {
            return self.live.stop(&self.browser);
        }
        let screen = &host.screens[index];
        self.update_wallpaper(host, screen)?;
        self.publish_layout(host, screen)?;
        let failed = self.live.error.is_some();
        self.live.refresh(&self.browser, host, screen, now)?;
        if failed != self.live.error.is_some() {
            self.publish_runtime(host)?;
        }
        if now.saturating_duration_since(self.updated) > Duration::from_secs(1) {
            self.updated = now;
            if !self.apps {
                self.snapshot(host, index, false)?;
                self.publish_lyrics(host, index)?;
            }
        }
        Ok(())
    }

    fn dispatch(
        &mut self,
        host: &mut Host<'_>,
        index: usize,
        action: &str,
        msg: &Value,
    ) -> Result<()> {
        match action {
            "close" => self.close()?,
            "window" if self.open => {
                let hwnd = self.browser.hwnd;
                let value = match msg["command"].as_str() {
                    Some("minimize") => SC_MINIMIZE,
                    Some("zoom") if unsafe { IsZoomed(hwnd).as_bool() } => SC_RESTORE,
                    Some("zoom") => SC_MAXIMIZE,
                    Some("resize") => {
                        use windows::Win32::UI::Input::KeyboardAndMouse::{
                            GetAsyncKeyState, ReleaseCapture, VK_LBUTTON,
                        };
                        let side = msg["side"]
                            .as_u64()
                            .filter(|&v| (1..=8).contains(&v))
                            .ok_or("无效窗口边缘")?;
                        // The WebView receives the first mouse-down. Resume
                        // the native resize loop at its actual screen point,
                        // including negative coordinates on a left monitor.
                        unsafe {
                            if GetAsyncKeyState(i32::from(VK_LBUTTON.0)) < 0
                                && !IsZoomed(hwnd).as_bool()
                            {
                                let mut point = POINT::default();
                                GetCursorPos(&mut point)?;
                                let pos = (point.x as u16 as u32) | ((point.y as u16 as u32) << 16);
                                let _ = ReleaseCapture();
                                PostMessageW(
                                    Some(hwnd),
                                    WM_NCLBUTTONDOWN,
                                    WPARAM((HTLEFT + side as u32 - 1) as usize),
                                    LPARAM(pos as isize),
                                )?;
                            }
                        }
                        return Ok(());
                    }
                    _ => return Ok(()),
                };
                unsafe {
                    PostMessageW(Some(hwnd), WM_SYSCOMMAND, WPARAM(value as usize), LPARAM(0))?;
                }
            }
            "interaction" => self.interacting = msg["active"] == true,
            "page" | "section" => {
                if action == "page" {
                    let apps = msg["page"] == "apps";
                    if apps != self.apps {
                        self.remember_settings();
                        self.apps = apps;
                        if !unsafe { IsZoomed(self.browser.hwnd).as_bool() } {
                            self.place(&host.screens[index])?;
                            self.publish_layout(host, &host.screens[index])?;
                        }
                        if apps {
                            self.catalog.show(&self.browser)?;
                        }
                    }
                }
                if let Some(section) = msg["section"].as_str() {
                    self.section = section.into();
                }
                if self.apps || self.section != "npu" {
                    self.recognition.clear();
                }
                if self.apps || self.section != "weather" {
                    self.weather.cancel();
                }
                if !self.apps {
                    self.publish_runtime(host)?;
                }
            }
            "apps" => self.app_action(host, index, msg)?,
            "settings" => {
                self.apply(host, index, &msg["changes"])?;
                self.snapshot(host, index, true)?;
                self.browser
                    .send(json!({"type":"saved","scope":"settings","message":"已保存"}))?;
            }
            "photos" => self.photos(host, index, msg)?,
            "weather-search" | "weather-search-others" => self.weather.start(msg)?,
            "weather-cancel" | "weather-cancel-others" => self.weather.cancel(),
            "weather-select" => self.select_weather(host, msg)?,
            "desktop-command" => {
                let command = msg["id"].as_u64().ok_or("缺少操作")? as usize;
                if matches!(command, 4..=8 | 416 | 417 | 511 | 515..=518 |
                    crate::addons::SHELF_SETTINGS | crate::backlight::OPEN | crate::island::DOCK_LRC
                    | crate::display_settings::OPEN | crate::display_settings::GENERAL)
                {
                    host.settings_owner = Some(self.browser.hwnd);
                    let result = host.command(index, command);
                    host.settings_owner = None;
                    result?;
                }
            }
            _ => self.system_action(host, index, action, msg)?,
        }
        Ok(())
    }
}

fn theme_name(theme: Theme) -> &'static str {
    if theme == Theme::Astro {
        "Astro"
    } else {
        "Sky"
    }
}

fn encode_png(
    width: u32,
    height: u32,
    pixels: &[u8],
    compression: png::Compression,
) -> Result<Vec<u8>> {
    let mut result = Vec::new();
    let mut encoder = png::Encoder::new(&mut result, width, height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.set_compression(compression);
    encoder.write_header()?.write_image_data(pixels)?;
    Ok(result)
}
