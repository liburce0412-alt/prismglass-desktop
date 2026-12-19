use std::{
    cell::RefCell,
    path::PathBuf,
    sync::{
        atomic::{AtomicU32, Ordering},
        mpsc::{self, Receiver, TryRecvError},
    },
    thread,
    time::{Duration, Instant},
};

use windows::{
    Win32::{
        Foundation::{
            CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, HANDLE, HINSTANCE, HWND, LPARAM,
            LRESULT, POINT, RECT, WPARAM,
        },
        Graphics::{
            Direct3D11::ID3D11ShaderResourceView,
            Gdi::{
                BeginPaint, ClientToScreen, EndPaint, GetMonitorInfoW, MONITOR_DEFAULTTONEAREST,
                MONITORINFO, MonitorFromWindow, PAINTSTRUCT, ScreenToClient,
            },
        },
        System::{LibraryLoader::GetModuleHandleW, Threading::CreateMutexW},
        UI::{
            HiDpi::{
                DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetDpiForWindow,
                SetThreadDpiAwarenessContext,
            },
            Input::KeyboardAndMouse::{
                ReleaseCapture, SetCapture, TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent, VK_DOWN,
                VK_ESCAPE, VK_LEFT, VK_RETURN, VK_RIGHT, VK_SPACE, VK_TAB, VK_UP,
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
    app_center::PIN_CHANGED,
    backlight,
    desktop::{
        Action, DesktopFrame, DockSettings, clock, display_key, launch_shortcut, stable_key,
    },
    display_settings,
    dock::Edge,
    dock_settings_ui,
    graphics::{Composition, Graphics, Target, WallpaperTexture},
    preferences,
    preview_verification::{self, Replay},
    startup::{Stage, Startup, Theme},
    tray::{TRAY_MESSAGE, Tray},
    updates::{self, Updates},
    wallpaper::{self, Wallpaper},
    weather::WEATHER_UPDATED,
};

const TIMER: usize = 1;
const CLOCK_TIMER: usize = 2;
const WM_MOUSELEAVE: u32 = 0x02a3;
const FOCUS_MESSAGE: u32 = WM_APP + 17;
const NIN_KEYSELECT: u32 = NIN_SELECT + 1;
static EXPLORER_RESTART: AtomicU32 = AtomicU32::new(0);

enum Event {
    Repaint,
    Resize,
    Moved,
    PinsChanged,
    WeatherUpdated,
    DisplayChanged,
    UpdateComplete,
    Tick,
    Clock,
    Replay,
    Theme,
    Pointer(Option<(f64, f64)>),
    Press((f64, f64)),
    Release((f64, f64)),
    Menu(Option<(f64, f64)>),
    Command(usize),
    TrayMenu((i32, i32)),
    TrayOpen,
    ExplorerRestart,
    Focus(i32),
    Activate,
    Cancel(bool),
}

fn coordinates(lparam: LPARAM) -> (f64, f64) {
    (
        f64::from(lparam.0 as i16),
        f64::from((lparam.0 >> 16) as i16),
    )
}

unsafe extern "system" fn procedure(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        let events = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const RefCell<Vec<Event>>;
        let event = match msg {
            PIN_CHANGED => Some(Event::PinsChanged),
            WEATHER_UPDATED => Some(Event::WeatherUpdated),
            WM_DISPLAYCHANGE => Some(Event::DisplayChanged),
            preferences::COMMAND => Some(Event::Command(wp.0)),
            updates::COMPLETE => Some(Event::UpdateComplete),
            FOCUS_MESSAGE => Some(Event::TrayOpen),
            TRAY_MESSAGE => match lp.0 as u16 as u32 {
                WM_CONTEXTMENU | WM_RBUTTONUP => {
                    let (x, y) = coordinates(LPARAM(wp.0 as isize));
                    Some(Event::TrayMenu((x as i32, y as i32)))
                }
                NIN_SELECT | NIN_KEYSELECT | WM_LBUTTONUP => Some(Event::TrayOpen),
                _ => None,
            },
            message if message != 0 && message == EXPLORER_RESTART.load(Ordering::Relaxed) => {
                Some(Event::ExplorerRestart)
            }
            WM_PAINT => {
                let mut paint = PAINTSTRUCT::default();
                let _ = BeginPaint(hwnd, &mut paint);
                let _ = EndPaint(hwnd, &paint);
                Some(Event::Repaint)
            }
            WM_ERASEBKGND => return LRESULT(1),
            WM_SIZE => Some(Event::Resize),
            WM_MOVE => Some(Event::Moved),
            WM_DPICHANGED => {
                if let Some(bounds) = (lp.0 as *const RECT).as_ref() {
                    let _ = SetWindowPos(
                        hwnd,
                        None,
                        bounds.left,
                        bounds.top,
                        bounds.right - bounds.left,
                        bounds.bottom - bounds.top,
                        SWP_NOZORDER | SWP_NOACTIVATE,
                    );
                }
                Some(Event::Moved)
            }
            WM_TIMER if wp.0 == TIMER => Some(Event::Tick),
            WM_TIMER if wp.0 == CLOCK_TIMER => Some(Event::Clock),
            WM_MOUSEMOVE => {
                let _ = TrackMouseEvent(&mut TRACKMOUSEEVENT {
                    cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_LEAVE,
                    hwndTrack: hwnd,
                    dwHoverTime: 0,
                });
                Some(Event::Pointer(Some(coordinates(lp))))
            }
            WM_MOUSELEAVE => Some(Event::Pointer(None)),
            WM_LBUTTONDOWN => Some(Event::Press(coordinates(lp))),
            WM_LBUTTONUP => Some(Event::Release(coordinates(lp))),
            WM_CONTEXTMENU => {
                if lp.0 == -1 {
                    Some(Event::Menu(None))
                } else {
                    let (x, y) = coordinates(lp);
                    let mut point = POINT {
                        x: x as i32,
                        y: y as i32,
                    };
                    let _ = ScreenToClient(hwnd, &mut point);
                    Some(Event::Menu(Some((f64::from(point.x), f64::from(point.y)))))
                }
            }
            WM_COMMAND if lp.0 == 0 => Some(Event::Command(wp.0 & 0xffff)),
            WM_CANCELMODE | WM_CAPTURECHANGED => Some(Event::Cancel(false)),
            WM_KEYDOWN if wp.0 == VK_SPACE.0 as usize => Some(Event::Replay),
            WM_KEYDOWN if wp.0 == b'T' as usize => Some(Event::Theme),
            WM_KEYDOWN if wp.0 == b'M' as usize => Some(Event::Menu(None)),
            WM_KEYDOWN if wp.0 == VK_RETURN.0 as usize => Some(Event::Activate),
            WM_KEYDOWN
                if [VK_TAB, VK_RIGHT, VK_DOWN]
                    .iter()
                    .any(|key| wp.0 == key.0 as usize) =>
            {
                Some(Event::Focus(1))
            }
            WM_KEYDOWN if [VK_LEFT, VK_UP].iter().any(|key| wp.0 == key.0 as usize) => {
                Some(Event::Focus(-1))
            }
            WM_KEYDOWN if wp.0 == VK_ESCAPE.0 as usize => Some(Event::Cancel(true)),
            WM_DESTROY => {
                PostQuitMessage(0);
                return LRESULT(0);
            }
            _ => return DefWindowProcW(hwnd, msg, wp, lp),
        };
        if let (Some(queue), Some(event)) = (events.as_ref(), event) {
            queue.borrow_mut().push(event);
        }
        LRESULT(0)
    }
}

struct Window(HWND);

struct Instance(HANDLE);

impl Drop for Instance {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

fn instance_key(path: &std::path::Path) -> u64 {
    let resolved = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_owned());
    let name = resolved.to_string_lossy();
    stable_key(
        &name
            .strip_prefix(r"\\?\")
            .unwrap_or(&name)
            .replace('/', "\\")
            .to_lowercase(),
    )
}

fn activate_existing(class: PCWSTR) -> Result<()> {
    for _ in 0..60 {
        if let Ok(window) = unsafe { FindWindowW(class, None) } {
            unsafe {
                let mut pid = 0;
                GetWindowThreadProcessId(window, Some(&mut pid));
                let _ = AllowSetForegroundWindow(pid);
                PostMessageW(Some(window), FOCUS_MESSAGE, WPARAM(0), LPARAM(0))?;
            }
            println!("PrismGlass 已打开");
            return Ok(());
        }
        thread::sleep(Duration::from_millis(50));
    }
    Err("已有 PrismGlass 桌面实例正在启动".into())
}

impl Drop for Window {
    fn drop(&mut self) {
        unsafe {
            if IsWindow(Some(self.0)).as_bool() {
                SetWindowLongPtrW(self.0, GWLP_USERDATA, 0);
                let _ = DestroyWindow(self.0);
            }
        }
    }
}

fn client(hwnd: HWND) -> Result<(u32, u32)> {
    let mut bounds = RECT::default();
    unsafe {
        GetClientRect(hwnd, &mut bounds)?;
    }
    Ok((
        (bounds.right - bounds.left).max(0) as u32,
        (bounds.bottom - bounds.top).max(0) as u32,
    ))
}

struct Preview {
    graphics: Graphics,
    surface: Composition,
    frame: Target,
    wallpaper: ID3D11ShaderResourceView,
    clean_wallpaper: Option<WallpaperTexture>,
    incoming_wallpaper: Option<(Receiver<std::result::Result<Wallpaper, String>>, Instant)>,
    fixture_wallpaper: bool,
    startup: Startup,
    started: Instant,
    theme: Theme,
    reduced: bool,
    animation: bool,
    data_root: PathBuf,
    monitor: String,
    dpi: u32,
    settings: DockSettings,
    desktop: DesktopFrame,
    clock: String,
    pointer: Option<(f64, f64)>,
    focus: Option<usize>,
    press: Option<(usize, (f64, f64))>,
    wave: f64,
    last_motion: Instant,
    verification: Option<Replay>,
    input_enabled: bool,
    launcher_signaled: bool,
    tools: Tools,
    updates: Updates,
    tray: Option<Tray>,
}

impl Preview {
    fn present(&mut self) -> Result<bool> {
        let shot = self.startup.shot(self.started.elapsed().as_secs_f32());
        let desktop = self.desktop_frame();
        self.graphics.draw(
            &self.frame,
            &self.wallpaper,
            self.clean_wallpaper.as_ref(),
            self.theme,
            shot,
            &desktop,
        )?;
        self.graphics
            .draw_preview_controls(&self.surface, &self.frame)?;
        self.graphics.present(&self.surface, &self.frame)?;
        self.desktop = desktop;
        self.input_enabled = shot.handoff > 0.02;
        if self.input_enabled && !self.launcher_signaled {
            self.graphics.acknowledge(&self.surface)?;
            prismglass_launch::signal_ready("prismglass-desktop");
            self.launcher_signaled = true;
        }
        Ok(shot.handoff == 1.)
    }

    fn desktop_frame(&self) -> DesktopFrame {
        if self.verification.is_some() {
            return DesktopFrame::owned_replay_fixture(
                self.frame.width, self.frame.height, self.dpi, self.clock.clone(),
            );
        }
        DesktopFrame::new(
            self.frame.width,
            self.frame.height,
            self.dpi,
            &self.settings,
            self.clock.clone(),
            self.pointer,
            self.wave,
            self.focus,
        )
    }

    fn animate(&mut self, hwnd: HWND) -> Result<()> {
        if !self.animation {
            self.last_motion = Instant::now();
            if unsafe { SetTimer(Some(hwnd), TIMER, 16, None) } == 0 {
                return Err(windows::core::Error::from_win32().into());
            }
            self.animation = true;
        }
        Ok(())
    }

    fn progress(&mut self, hwnd: HWND, stage: Stage) -> Result<()> {
        let elapsed = self.started.elapsed().as_secs_f32();
        self.startup.advance(stage, elapsed);
        let (percent, label) = stage.display();
        let title: Vec<_> = format!("PrismGlass 桌面预览 · {label} {percent}%")
            .encode_utf16()
            .chain([0])
            .collect();
        unsafe {
            SetWindowTextW(hwnd, PCWSTR(title.as_ptr()))?;
        }
        println!("{elapsed:.3}s {percent}% {label}");
        self.present()?;
        Ok(())
    }

    fn prepare_wallpaper(&mut self, hwnd: HWND) -> Result<()> {
        self.progress(hwnd, Stage::Graphics)?;
        if self.fixture_wallpaper {
            return self.wallpaper_ready(hwnd, None);
        }
        let monitor = wallpaper::monitor(hwnd)?;
        let (completed, incoming) = mpsc::sync_channel(1);
        thread::Builder::new()
            .name("PrismGlass wallpaper".into())
            .spawn(move || {
                let result = wallpaper::load(monitor).map_err(|error| error.to_string());
                let _ = completed.send(result);
            })?;
        self.incoming_wallpaper = Some((incoming, Instant::now() + Duration::from_secs(2)));
        self.animate(hwnd)
    }

    fn poll_wallpaper(&mut self, hwnd: HWND) -> Result<()> {
        let Some((reply, deadline)) = &self.incoming_wallpaper else {
            return Ok(());
        };
        let loaded = match reply.try_recv() {
            Ok(Ok(wall)) => Some(wall),
            Err(TryRecvError::Empty) if Instant::now() < *deadline => return Ok(()),
            Ok(Err(reason)) => {
                eprintln!("Clean wallpaper fallback: {reason}");
                None
            }
            Err(_) => {
                eprintln!("Clean wallpaper fallback: Windows sample preparation did not complete");
                None
            }
        };
        self.incoming_wallpaper = None;
        self.wallpaper_ready(hwnd, loaded)
    }

    fn wallpaper_ready(&mut self, hwnd: HWND, loaded: Option<Wallpaper>) -> Result<()> {
        self.clean_wallpaper = match loaded {
            Some(wall) => {
                let origin = wall.origin;
                let texture = self.graphics.upload_wallpaper(wall)?;
                println!("Wallpaper ready: {origin}");
                Some(texture)
            }
            None => {
                println!("Wallpaper ready: {}", if self.fixture_wallpaper { "isolated reference" } else { "Windows desktop color" });
                None
            }
        };
        self.progress(hwnd, Stage::Wallpaper)?;
        // Warm the desktop scene before allowing the first input on reveal.
        let mut ready = Startup::new(true);
        for stage in [
            Stage::Graphics,
            Stage::Wallpaper,
            Stage::Surfaces,
            Stage::Ready,
        ] {
            ready.advance(stage, 0.);
        }
        let desktop = self.desktop_frame();
        self.graphics.draw(
            &self.frame,
            &self.wallpaper,
            self.clean_wallpaper.as_ref(),
            self.theme,
            ready.shot(0.),
            &desktop,
        )?;
        self.progress(hwnd, Stage::Surfaces)?;
        self.graphics.acknowledge(&self.surface)?;
        self.progress(hwnd, Stage::Ready)?;
        self.animate(hwnd)
    }

    fn replay(&mut self, hwnd: HWND, theme: Theme) -> Result<()> {
        self.started = Instant::now();
        self.startup = Startup::new(self.reduced);
        self.theme = theme;
        prismglass_display::chrome::set_dark(hwnd, theme == Theme::Astro);
        self.tools.preferences_theme(theme);
        self.wallpaper = self.graphics.initial_backdrop(theme, self.fixture_wallpaper)?;
        self.incoming_wallpaper = None;
        self.clean_wallpaper = None;
        self.present()?;
        self.prepare_wallpaper(hwnd)
    }

    fn input_ready(&self) -> bool {
        self.input_enabled
    }

    fn change_settings(&mut self, hwnd: HWND, next: DockSettings) -> Result<()> {
        if let Err(error) = next.save(&self.data_root, &self.monitor) {
            let message: Vec<_> = format!("无法保存 Dock 设置\n{error}")
                .encode_utf16()
                .chain([0])
                .collect();
            unsafe {
                MessageBoxW(
                    Some(hwnd),
                    PCWSTR(message.as_ptr()),
                    w!("PrismGlass"),
                    MB_OK | MB_ICONERROR,
                );
            }
            return Ok(());
        }
        self.settings = next;
        if self.press.take().is_some()
            && unsafe { windows::Win32::UI::Input::KeyboardAndMouse::GetCapture() } == hwnd
        {
            unsafe { ReleaseCapture()? };
        }
        self.focus = None;
        self.pointer = None;
        self.wave = 0.;
        self.present()?;
        Ok(())
    }

    fn move_display(&mut self, hwnd: HWND) -> Result<()> {
        let monitor = display_key(hwnd)?;
        let dpi = unsafe { GetDpiForWindow(hwnd) }.max(96);
        if self.monitor != monitor {
            self.monitor = monitor;
            self.dpi = dpi;
            if self.verification.is_none() {
                self.settings = load_settings(&self.data_root, &self.monitor);
                self.replay(hwnd, self.theme)?;
            } else {
                self.present()?;
            }
        } else if self.dpi != dpi {
            self.dpi = dpi;
            self.present()?;
        }
        Ok(())
    }

    fn perform(&mut self, hwnd: HWND, action: Action) -> Result<()> {
        match action {
            Action::AppCenter => {
                let Some(layout) = self.desktop.layout.as_ref() else {
                    return Ok(());
                };
                let icon = self
                    .desktop
                    .order
                    .iter()
                    .position(|action| *action == Action::AppCenter)
                    .unwrap_or(0);
                let placement = layout.popup(
                    self.desktop.slots[icon].icon,
                    515. * layout.scale,
                    458. * layout.scale,
                );
                let mut position = POINT {
                    x: placement.left as i32,
                    y: placement.top as i32,
                };
                unsafe {
                    ClientToScreen(hwnd, &mut position).ok()?;
                }
                let bounds = crate::dock::Rect {
                    left: position.x.into(),
                    top: position.y.into(),
                    right: f64::from(position.x) + placement.width(),
                    bottom: f64::from(position.y) + placement.height(),
                };
                self.tools
                    .apps(hwnd, &self.data_root, &self.monitor, bounds, self.theme)
            }
            Action::Shortcut(index) => launch_shortcut(hwnd, &self.settings.shortcuts[index]),
            Action::Replay => self.replay(hwnd, self.theme),
            Action::Theme => self.replay(
                hwnd,
                if self.theme == Theme::Astro {
                    Theme::Sky
                } else {
                    Theme::Astro
                },
            ),
            Action::Settings => self.command(hwnd, preferences::OPEN),
            _ => {
                if let Err(error) = action.launch() {
                    let message: Vec<_> = format!("无法打开{}\n{error}", action.label())
                        .encode_utf16()
                        .chain([0])
                        .collect();
                    unsafe {
                        MessageBoxW(
                            Some(hwnd),
                            PCWSTR(message.as_ptr()),
                            w!("PrismGlass"),
                            MB_OK | MB_ICONERROR,
                        );
                    }
                }
                Ok(())
            }
        }
    }

    fn menu(
        &mut self,
        hwnd: HWND,
        pointer: Option<(f64, f64)>,
        screen: Option<(i32, i32)>,
    ) -> Result<()> {
        let Some(layout) = &self.desktop.layout else {
            return Ok(());
        };
        let item = pointer
            .and_then(|(x, y)| self.desktop.hit(x, y))
            .or(self.focus)
            .unwrap_or(self.desktop.slots.len() - 1);
        let location = layout.popup(
            self.desktop.slots[item].icon,
            164. * layout.scale,
            215. * layout.scale,
        );
        let mut position = POINT {
            x: location.left.round() as i32,
            y: location.top.round() as i32,
        };
        let choices = [
            (Edge::Bottom, w!("停靠在底部")),
            (Edge::Left, w!("停靠在左侧")),
            (Edge::Right, w!("停靠在右侧")),
        ];
        unsafe {
            let menu = CreatePopupMenu()?;
            let result = (|| -> Result<()> {
                AppendMenuW(menu, MF_STRING, preferences::OPEN, w!("设置…"))?;
                AppendMenuW(menu, MF_SEPARATOR, 0, None)?;
                for (index, (edge, label)) in choices.iter().enumerate() {
                    let flags = if self.settings.edge == *edge {
                        MF_STRING | MF_CHECKED
                    } else {
                        MF_STRING
                    };
                    AppendMenuW(menu, flags, index + 1, *label)?;
                }
                dock_settings_ui::append_menu(menu, &self.settings)?;
                AppendMenuW(menu, MF_SEPARATOR, 0, None)?;
                AppendMenuW(menu, MF_STRING, 4, w!("截图…"))?;
                AppendMenuW(menu, MF_STRING, 5, w!("截图晾绳"))?;
                AppendMenuW(menu, MF_STRING, 6, w!("天气与城市设置…"))?;
                display_settings::append_menu(menu, hwnd)?;
                AppendMenuW(menu, MF_STRING, backlight::OPEN, w!("物理背光…"))?;
                AppendMenuW(menu, MF_STRING, 12, w!("应用中心…"))?;
                AppendMenuW(menu, MF_SEPARATOR, 0, None)?;
                updates::append_menu(menu)?;
                AppendMenuW(menu, MF_STRING, 9, w!("退出预览"))?;
                if let Some((x, y)) = screen {
                    position = POINT { x, y };
                    let _ = SetForegroundWindow(hwnd);
                } else {
                    ClientToScreen(hwnd, &mut position).ok()?;
                }
                let _ =
                    TrackPopupMenuEx(menu, TPM_RIGHTBUTTON.0, position.x, position.y, hwnd, None);
                PostMessageW(Some(hwnd), WM_NULL, WPARAM(0), LPARAM(0))?;
                Ok(())
            })();
            let _ = DestroyMenu(menu);
            result?;
        }
        Ok(())
    }

    fn command(&mut self, hwnd: HWND, selected: usize) -> Result<()> {
        match selected {
            1..=3 => {
                let mut next = self.settings.clone();
                next.edge = [Edge::Bottom, Edge::Left, Edge::Right][selected - 1];
                self.change_settings(hwnd, next)?;
            }
            4 | 5 => {
                if let Err(error) = self.tools.shelf(&self.data_root, selected == 4) {
                    let message: Vec<_> = format!("截图晾绳无法开启\n{error}")
                        .encode_utf16()
                        .chain([0])
                        .collect();
                    unsafe {
                        MessageBoxW(
                            Some(hwnd),
                            PCWSTR(message.as_ptr()),
                            w!("PrismGlass"),
                            MB_OK | MB_ICONERROR,
                        );
                    }
                }
            }
            6 => {
                if let Err(error) = self.tools.weather(hwnd, &self.data_root, None) {
                    let message: Vec<_> = format!("无法打开天气\n{error}")
                        .encode_utf16()
                        .chain([0])
                        .collect();
                    unsafe {
                        MessageBoxW(
                            Some(hwnd),
                            PCWSTR(message.as_ptr()),
                            w!("PrismGlass"),
                            MB_OK | MB_ICONERROR,
                        );
                    }
                }
            }
            12 => self.perform(hwnd, Action::AppCenter)?,
            preferences::OPEN | backlight::OPEN => {
                let mut monitor = MONITORINFO {
                    cbSize: size_of::<MONITORINFO>() as u32,
                    ..Default::default()
                };
                unsafe {
                    GetMonitorInfoW(
                        MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST),
                        &mut monitor,
                    )
                    .ok()?;
                }
                if selected == preferences::OPEN {
                    self.tools.preferences(
                        hwnd,
                        &self.data_root,
                        monitor.rcWork,
                        self.theme,
                        false,
                    )?;
                } else {
                    self.tools
                        .backlight(hwnd, hwnd, &self.monitor, monitor.rcWork)?;
                }
            }
            preferences::THEME => self.perform(hwnd, Action::Theme)?,
            display_settings::OPEN | display_settings::GENERAL => {
                display_settings::open(hwnd, selected == display_settings::OPEN)?;
            }
            dock_settings_ui::TOGGLE | dock_settings_ui::MARGIN => {
                if let Some(next) = dock_settings_ui::changed(hwnd, &self.settings, selected)? {
                    self.change_settings(hwnd, next)?;
                }
            }
            updates::STATUS | updates::CHECK => {
                self.updates.request(hwnd, selected == updates::CHECK)?
            }
            9 => unsafe {
                PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0))?;
            },
            _ => {}
        }
        Ok(())
    }

    fn motion(&mut self) -> bool {
        let next = f64::from(
            self.pointer
                .is_some_and(|(x, y)| self.desktop.follows(x, y))
                && self.press.is_none()
                && !self.reduced,
        );
        let elapsed = self.last_motion.elapsed().as_secs_f64();
        self.last_motion = Instant::now();
        self.wave += (next - self.wave) * (1. - (-elapsed * 23.).exp());
        if (next - self.wave).abs() < 0.005 {
            self.wave = next;
            true
        } else {
            false
        }
    }

    fn acknowledge_owned_replay(&mut self, hwnd: HWND) -> Result<()> {
        let (phase, acknowledgement) = match self.verification {
            Some(Replay::FirstPresentation) => (Replay::FirstPresentation, "first-ack"),
            Some(Replay::SecondPresentation) => (Replay::SecondPresentation, "second-ack"),
            _ => return Err("preview-verify phase=replay-input code=presented-before-verified-release".into()),
        };
        self.graphics.acknowledge(&self.surface).map_err(|error| {
            let hresult = error.downcast_ref::<windows::core::Error>()
                .map(|error| format!(" HRESULT=0x{:08X}", error.code().0 as u32)).unwrap_or_default();
            format!("preview-verify phase={acknowledgement} code=composition-ack-failed{hresult}")
        })?;
        println!("{:.3}s 桌面揭示完成", self.started.elapsed().as_secs_f32());
        if phase == Replay::SecondPresentation {
            self.verification = Some(Replay::Complete);
            unsafe { PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0)) }
                .map_err(|_| "preview-verify phase=shutdown code=close-message-failed")?;
            return Ok(());
        }

        let index = self.desktop.order.iter().position(|action| *action == Action::Replay)
            .ok_or("preview-verify phase=replay-slot code=fixture-action-missing")?;
        let (x, y) = self.desktop.slots.get(index)
            .and_then(preview_verification::client_center)
            .ok_or("preview-verify phase=replay-slot code=fixture-slot-missing-or-unencodable")?;
        if self.desktop.hit(f64::from(x), f64::from(y)) != Some(index) {
            return Err("preview-verify phase=replay-slot code=fixture-center-not-hittable".into());
        }
        let position = LPARAM((u32::from(x as u16) | (u32::from(y as u16) << 16)) as isize);
        self.verification = Some(Replay::OwnPress((x, y)));
        // These messages target only the verifier's own window. Do not move
        // the cursor, switch desktops, invoke a shell action, or ask for capture.
        unsafe {
            PostMessageW(Some(hwnd), WM_LBUTTONDOWN, WPARAM(0), position)
                .map_err(|_| "preview-verify phase=replay-input code=post-press-failed")?;
            PostMessageW(Some(hwnd), WM_LBUTTONUP, WPARAM(0), position)
                .map_err(|_| "preview-verify phase=replay-input code=post-release-failed")?;
        }
        Ok(())
    }

    fn event(&mut self, hwnd: HWND, event: Event) -> Result<()> {
        match event {
            Event::Resize => {
                let (width, height) = client(hwnd)?;
                if width == 0
                    || height == 0
                    || (width, height) == (self.frame.width, self.frame.height)
                {
                    return Ok(());
                }
                self.surface.resize(width, height)?;
                self.frame = self.graphics.target(width, height)?;
                self.present()?;
            }
            Event::UpdateComplete if self.verification.is_none() => self.updates.finish(hwnd),
            Event::DisplayChanged => {
                self.tools.display_topology_changed();
                self.move_display(hwnd)?;
            }
            Event::Moved => self.move_display(hwnd)?,
            Event::PinsChanged if self.verification.is_none() => {
                self.settings = load_settings(&self.data_root, &self.monitor);
                self.present()?;
            }
            Event::WeatherUpdated if self.verification.is_none() => {
                self.tools
                    .sync_widgets(&self.data_root, self.theme, self.reduced)?
            }
            Event::Repaint => {
                self.present()?;
            }
            Event::Tick if self.animation => {
                self.poll_wallpaper(hwnd)?;
                let still = self.motion();
                if self.present()? && still {
                    unsafe {
                        KillTimer(Some(hwnd), TIMER)?;
                    }
                    self.animation = false;
                    if self.verification.is_some() {
                        self.acknowledge_owned_replay(hwnd)?;
                    }
                }
            }
            Event::Clock => {
                let next = clock();
                if next.0 != self.clock {
                    self.clock = next.0;
                    self.present()?;
                }
                unsafe {
                    SetTimer(Some(hwnd), CLOCK_TIMER, next.1.max(10), None);
                }
            }
            Event::Replay if self.verification.is_none() => self.replay(hwnd, self.theme)?,
            Event::Theme if self.verification.is_none() => self.perform(hwnd, Action::Theme)?,
            Event::Pointer(pointer) if self.input_ready() => {
                let on_dock = pointer.is_some_and(|(x, y)| self.desktop.follows(x, y));
                let old = self.pointer;
                self.pointer = pointer.filter(|_| on_dock);
                if self.pointer.is_some() {
                    self.focus = None;
                }
                if old != self.pointer {
                    if self.reduced {
                        self.present()?;
                    } else {
                        self.animate(hwnd)?;
                    }
                }
            }
            Event::Press((x, y)) if self.input_ready() => {
                let index = self.desktop.hit(x, y);
                if let Some(verification) = self.verification.as_mut() {
                    if verification.owned_press(x, y) {
                        let index = index.filter(|i| self.desktop.order.get(*i) == Some(&Action::Replay))
                            .ok_or("preview-verify phase=replay-input code=owned-press-missed-replay")?;
                        self.press = Some((index, (x, y)));
                    }
                } else if let Some(index) = index {
                    self.press = Some((index, (x, y)));
                    unsafe { SetCapture(hwnd); }
                }
            }
            Event::Release((x, y)) => {
                if let Some(verification) = self.verification.as_mut() {
                    if verification.owned_release(x, y) {
                        let from = self.press.take().map(|(index, _)| index);
                        if from.is_none() || from != self.desktop.hit(x, y)
                            || from.and_then(|index| self.desktop.order.get(index)) != Some(&Action::Replay)
                        {
                            return Err("preview-verify phase=replay-input code=owned-release-missed-replay".into());
                        }
                        println!("Win32 hit-test replay at owned fixture slot");
                        self.perform(hwnd, Action::Replay)?;
                    }
                    return Ok(());
                }
                if let Some((from, (down_x, down_y))) = self.press.take() {
                    unsafe {
                        ReleaseCapture()?;
                    }
                    if let Some(to) = self.desktop.hit(x, y) {
                        if from == to {
                            if (x - down_x).hypot(y - down_y) < 8. {
                                self.perform(hwnd, self.desktop.order[from])?;
                            }
                        } else if (x - down_x).hypot(y - down_y) >= 8. {
                            let mut next = self.settings.clone();
                            let indices = from.min(to)..=from.max(to);
                            if from < to {
                                next.order[indices].rotate_left(1);
                            } else {
                                next.order[indices].rotate_right(1);
                            }
                            self.change_settings(hwnd, next)?;
                        }
                    }
                }
            }
            Event::Focus(direction) if self.input_ready() && self.settings.enabled => {
                let max = self.desktop.slots.len();
                if max > 0 {
                    self.focus = Some(self.focus.map_or(0, |index| {
                        (index as i32 + direction).rem_euclid(max as i32) as usize
                    }));
                    self.present()?;
                }
            }
            Event::Activate if self.verification.is_none() && self.input_ready() && self.settings.enabled => {
                if let Some(index) = self.focus {
                    self.perform(hwnd, self.desktop.order[index])?;
                }
            }
            Event::Menu(pointer) if self.verification.is_none() && self.input_ready() => self.menu(hwnd, pointer, None)?,
            Event::Command(command) if self.verification.is_none() && self.input_ready() => self.command(hwnd, command)?,
            Event::TrayMenu(position) if self.input_ready() => {
                self.menu(hwnd, None, Some(position))?
            }
            Event::TrayOpen => unsafe {
                let _ = ShowWindowAsync(hwnd, SW_RESTORE);
                if !SetForegroundWindow(hwnd).as_bool() {
                    let _ = FlashWindowEx(&FLASHWINFO {
                        cbSize: size_of::<FLASHWINFO>() as u32,
                        hwnd,
                        dwFlags: FLASHW_TRAY,
                        uCount: 2,
                        dwTimeout: 0,
                    });
                }
            },
            Event::ExplorerRestart => {
                if let Some(tray) = &self.tray {
                    tray.add();
                }
            }
            Event::Cancel(close) => {
                if self.press.take().is_some() {
                    if unsafe { windows::Win32::UI::Input::KeyboardAndMouse::GetCapture() } == hwnd
                    {
                        unsafe {
                            ReleaseCapture()?;
                        }
                    }
                    self.present()?;
                } else if close {
                    unsafe {
                        PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0))?;
                    }
                }
            }
            _ => {}
        }
        Ok(())
    }
}

fn load_settings(root: &std::path::Path, monitor: &str) -> DockSettings {
    match DockSettings::load(root, monitor) {
        Ok(settings) => settings,
        Err(error) => {
            eprintln!("无法读取 Dock 设置：{error}");
            DockSettings::default()
        }
    }
}

pub fn run(
    theme: Theme,
    reduced: bool,
    verify: bool,
    data_root: PathBuf,
    fixture_wallpaper: bool,
) -> Result<()> {
    let events = RefCell::new(Vec::<Event>::new());
    let started = Instant::now();
    let key = instance_key(&data_root);
    let class: Vec<_> = format!("PrismGlassRustPreview-{key:016x}")
        .encode_utf16()
        .chain([0])
        .collect();
    let class = PCWSTR(class.as_ptr());
    let mutex: Vec<_> = format!("Local\\PrismGlassDesktop-{key:016x}")
        .encode_utf16()
        .chain([0])
        .collect();
    let _instance = unsafe {
        let instance = Instance(CreateMutexW(None, false, PCWSTR(mutex.as_ptr()))?);
        if GetLastError() == ERROR_ALREADY_EXISTS {
            if verify {
                return Err("preview-verify phase=setup code=existing-window-not-owned".into());
            }
            return activate_existing(class);
        }
        instance
    };
    let (window, reduced) = unsafe {
        SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        EXPLORER_RESTART.store(
            RegisterWindowMessageW(w!("TaskbarCreated")),
            Ordering::Relaxed,
        );
        let instance = HINSTANCE(GetModuleHandleW(None)?.0);
        let cursor = LoadCursorW(None, IDC_ARROW)?;
        if RegisterClassW(&WNDCLASSW {
            lpfnWndProc: Some(procedure),
            hInstance: instance,
            hCursor: cursor,
            lpszClassName: class,
            ..Default::default()
        }) == 0
        {
            return Err(windows::core::Error::from_win32().into());
        }
        let window = Window(CreateWindowExW(
            WS_EX_NOREDIRECTIONBITMAP,
            class,
            w!("PrismGlass 桌面预览"),
            WS_OVERLAPPEDWINDOW,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            1090,
            665,
            None,
            None,
            Some(instance),
            None,
        )?);
        SetWindowLongPtrW(
            window.0,
            GWLP_USERDATA,
            (&events as *const RefCell<Vec<Event>>) as isize,
        );
        let mut user_animations = BOOL(1);
        SystemParametersInfoW(
            SPI_GETCLIENTAREAANIMATION,
            0,
            Some((&mut user_animations as *mut BOOL).cast()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )?;
        (window, reduced || !user_animations.as_bool())
    };
    let hwnd = window.0;
    prismglass_display::chrome::set_reduced_motion(reduced);
    if !verify && let Ok(appearance) = crate::appearance::Appearance::load(&data_root) {
        prismglass_display::chrome::set_right(appearance.data["trafficLights"] == "right");
    }
    prismglass_display::chrome::attach_composed(hwnd, theme == Theme::Astro)?;
    let (width, height) = client(hwnd)?;
    let graphics = Graphics::new()?;
    println!(
        "{} · Direct2D/DirectWrite · DirectComposition",
        graphics.backend
    );
    let surface = graphics.compose(hwnd, width, height)?;
    let frame = graphics.target(width, height)?;
    let wallpaper = graphics.initial_backdrop(theme, fixture_wallpaper)?;
    let monitor = display_key(hwnd)?;
    let dpi = unsafe { GetDpiForWindow(hwnd) }.max(96);
    let settings = if verify { DockSettings::default() } else { load_settings(&data_root, &monitor) };
    let tray = if verify { None } else { Tray::new(hwnd).ok() };
    let (time, next) = clock();
    let desktop = if verify {
        DesktopFrame::owned_replay_fixture(width, height, dpi, time.clone())
    } else {
        DesktopFrame::new(width, height, dpi, &settings, time.clone(), None, 0., None)
    };
    let mut preview = Preview {
        graphics,
        surface,
        frame,
        wallpaper,
        startup: Startup::new(reduced),
        clean_wallpaper: None,
        incoming_wallpaper: None,
        fixture_wallpaper,
        started,
        theme,
        reduced,
        animation: false,
        data_root,
        monitor,
        dpi,
        settings,
        desktop,
        clock: time,
        pointer: None,
        focus: None,
        press: None,
        wave: 0.,
        last_motion: started,
        verification: verify.then_some(Replay::FirstPresentation),
        input_enabled: false,
        launcher_signaled: false,
        tools: Tools::default(),
        updates: Updates::default(),
        tray,
    };
    preview.present()?;
    unsafe {
        let _ = ShowWindow(hwnd, SW_SHOW);
        SetTimer(Some(hwnd), CLOCK_TIMER, next.max(10), None);
    }
    preview.prepare_wallpaper(hwnd)?;

    let mut msg = MSG::default();
    loop {
        let status = unsafe { GetMessageW(&mut msg, None, 0, 0) }.0;
        if status < 0 {
            return Err(windows::core::Error::from_win32().into());
        }
        if status == 0 {
            break;
        }
        if !preview.tools.handles(&msg) {
            unsafe {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        for event in events.take() {
            preview.event(hwnd, event)?;
        }
    }
    if verify && preview.verification != Some(Replay::Complete) {
        return Err("preview-verify phase=shutdown code=exited-before-second-ack".into());
    }
    Ok(())
}

#[cfg(test)]
mod verification_tests {
    use super::*;

    #[test]
    fn normal_preview_excludes_menu_replay_but_owned_fixture_hitmap_includes_it() {
        let mut stored = DockSettings::default();
        assert!(!stored.order.contains(&Action::Replay));
        stored.order.push(Action::Replay);
        let ordinary = DesktopFrame::new(1070, 610, 96, &stored, String::new(), None, 0., None);
        assert!(!ordinary.order.contains(&Action::Replay), "real pins still exclude menu-only Replay");
        for dpi in [96, 144, 192] {
            let fixture = DesktopFrame::owned_replay_fixture(1070, 610, dpi, String::new());
            assert_eq!(fixture.order, vec![Action::Replay]);
            let (x, y) = preview_verification::client_center(&fixture.slots[0]).unwrap();
            let selected = fixture.hit(f64::from(x), f64::from(y)).unwrap();
            assert_eq!(fixture.order[selected], Action::Replay);
        }
    }
}
