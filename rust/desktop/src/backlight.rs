use std::{
    cell::RefCell,
    io,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
        mpsc::{self, Receiver},
    },
    thread,
};

use prismglass_display::{
    BacklightReading, DisplayTarget, backlight_target, read_backlight, set_backlight,
};
use windows::{
    Win32::{
        Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, RECT, WPARAM},
        System::{LibraryLoader::GetModuleHandleW, SystemServices::SS_OWNERDRAW},
        UI::{
            Controls::{
                CDDS_PREPAINT, CDRF_SKIPDEFAULT, ICC_BAR_CLASSES, INITCOMMONCONTROLSEX,
                InitCommonControlsEx, NM_CUSTOMDRAW, NMCUSTOMDRAW, NMHDR, TBM_GETTHUMBRECT,
                TBM_SETPOS, TBM_SETRANGEMAX, TBS_NOTICKS, TRACKBAR_CLASSW,
            },
            HiDpi::GetDpiForWindow,
            Input::KeyboardAndMouse::{EnableWindow, GetFocus, IsWindowEnabled},
            WindowsAndMessaging::*,
        },
    },
    core::{PCWSTR, w},
};

use crate::{
    Result,
    app_center::paint::{self, Font},
    desktop::display_source,
    dock_settings_ui,
};

pub const OPEN: usize = 18;
const CLASS: PCWSTR = w!("PrismGlassRustBacklight");
const COMPLETE: u32 = WM_APP + 41;
const APPLY: usize = 301;
const REFRESH: usize = 302;
const HDR_CONTENT: usize = 304;
const TBM_GETPOS: u32 = WM_USER;

#[derive(Clone)]
struct Selection {
    source: String,
    path: String,
}

enum Request {
    Read(Selection),
    Apply(DisplayTarget, u8),
}

struct Readback {
    target: DisplayTarget,
    reading: BacklightReading,
    requested: Option<u8>,
}

fn resolve(selected: &Selection) -> std::result::Result<DisplayTarget, String> {
    let target = backlight_target(&selected.source).map_err(|error| error.to_string())?;
    if !target.path.eq_ignore_ascii_case(&selected.path) {
        return Err("所选屏幕的设备标识已变化，请重新打开背光设置。".into());
    }
    Ok(target)
}

fn perform(
    request: Request,
    generation: &AtomicU64,
    current: u64,
) -> std::result::Result<Readback, String> {
    let (target, requested) = match request {
        Request::Read(selection) => (resolve(&selection)?, None),
        Request::Apply(target, value) => (target, Some(value)),
    };
    let reading = if let Some(value) = requested {
        set_backlight(&target, value, || {
            if generation.load(Ordering::Acquire) == current {
                Ok(())
            } else {
                Err(io::Error::other("背光窗口或所选显示器已变化").into())
            }
        })
    } else {
        read_backlight(&target)
    }
    .map_err(|error| error.to_string())?;
    Ok(Readback {
        target,
        reading,
        requested,
    })
}

fn caption(window: HWND, text: &str) {
    let text: Vec<_> = text.encode_utf16().chain([0]).collect();
    unsafe {
        let _ = SetWindowTextW(window, PCWSTR(text.as_ptr()));
        let _ = windows::Win32::Graphics::Gdi::InvalidateRect(Some(window), None, true);
    }
}

// Keep the native trackbar's accessibility and exact keyboard/drag semantics.
// Only replace its ink, using its current thumb rectangle as the source of truth.
fn draw_level(hwnd: HWND, notice: &NMCUSTOMDRAW) -> Option<isize> {
    if notice.dwDrawStage != CDDS_PREPAINT {
        return None;
    }
    let slider = notice.hdr.hwndFrom;
    let dc = notice.hdc;
    let colors = dock_settings_ui::palette();
    let dpi = unsafe { GetDpiForWindow(hwnd) }.max(96) as i32;
    let px = |dip| (dip * dpi + 48) / 96;
    let mut thumb = RECT::default();
    let mut area = RECT::default();
    unsafe {
        GetClientRect(slider, &mut area).ok()?;
        SendMessageW(
            slider,
            TBM_GETTHUMBRECT,
            None,
            Some(LPARAM((&raw mut thumb) as isize)),
        );
    }
    dock_settings_ui::background(hwnd, slider, dc, area);
    let radius = px(9);
    let mid = area.bottom / 2;
    let x = ((thumb.left + thumb.right) / 2).clamp(radius, (area.right - radius).max(radius));
    let track = paint::rect(radius, mid - px(3), (area.right - 2 * radius).max(1), px(6));
    let active = unsafe { IsWindowEnabled(slider) }.as_bool();
    prismglass_display::rounded::paint_alpha(
        dc,
        track,
        px(3),
        Some(paint::rgb(colors.ink)),
        None,
        if active { 52 } else { 32 },
    );
    if active {
        paint::round(dc, RECT { right: x, ..track }, px(3), colors.accent, None);
    }
    let focused = unsafe { GetFocus() } == slider;
    paint::round(
        dc,
        paint::rect(x - radius, mid - radius, 2 * radius, 2 * radius),
        radius,
        if active { [252, 254, 255] } else { colors.line },
        Some(if focused {
            colors.ink
        } else if active {
            colors.accent
        } else {
            colors.top
        }),
    );
    Some(CDRF_SKIPDEFAULT as isize)
}

struct View {
    controls: [HWND; 6],
    font: Option<Font>,
    selection: Option<Selection>,
    readback: Option<(DisplayTarget, u8)>,
    pending: Option<Receiver<std::result::Result<Readback, String>>>,
    generation: Arc<AtomicU64>,
}

const STATUS: usize = 0;
const LEVEL: usize = 1;
const SELECTED: usize = 2;
const READ: usize = 3;
const SAVE: usize = 4;
const HDR: usize = 5;

impl View {
    fn position(&self) -> u8 {
        unsafe { SendMessageW(self.controls[LEVEL], TBM_GETPOS, None, None) }
            .0
            .clamp(0, 100) as u8
    }

    fn enable(&self) {
        let ready = self.pending.is_none();
        let position = self.position();
        let selection = match &self.readback {
            Some(_) => format!("{position}%"),
            None => "—".into(),
        };
        caption(self.controls[SELECTED], &selection);
        unsafe {
            let _ = EnableWindow(self.controls[READ], ready && self.selection.is_some());
            let _ = EnableWindow(self.controls[HDR], self.selection.is_some());
            let _ = EnableWindow(self.controls[LEVEL], ready && self.readback.is_some());
            let _ = EnableWindow(
                self.controls[SAVE],
                ready
                    && self
                        .readback
                        .as_ref()
                        .is_some_and(|(_, actual)| *actual != position),
            );
        }
    }

    fn cancel(&mut self) {
        self.generation.fetch_add(1, Ordering::AcqRel);
        self.pending.take();
        self.readback.take();
        self.selection.take();
        self.enable();
    }

    fn start(&mut self, hwnd: HWND, request: Request) -> Result<()> {
        if self.pending.is_some() {
            return Ok(());
        }
        let message = match &request {
            Request::Read(_) => "正在读取设备背光…",
            Request::Apply(_, _) => "正在应用并读取设备背光…",
        };
        let generation = self.generation.clone();
        let current = generation.load(Ordering::Acquire);
        let window = hwnd.0 as usize;
        let (send, receive) = mpsc::sync_channel(1);
        thread::Builder::new()
            .name("PrismGlass monitor backlight".into())
            .spawn(move || {
                let result = perform(request, &generation, current);
                if send.send(result).is_ok() && generation.load(Ordering::Acquire) == current {
                    let _ = unsafe {
                        PostMessageW(Some(HWND(window as _)), COMPLETE, WPARAM(0), LPARAM(0))
                    };
                }
            })?;
        self.pending = Some(receive);
        caption(self.controls[STATUS], message);
        self.enable();
        Ok(())
    }

    fn complete(&mut self, hwnd: HWND) {
        let Some(result) = self
            .pending
            .as_ref()
            .and_then(|channel| channel.try_recv().ok())
        else {
            return;
        };
        self.pending.take();
        match result {
            Ok(Readback {
                target,
                reading,
                requested,
            }) => {
                let status = match requested {
                    Some(value) if value != reading.value => {
                        format!(
                            "请求 {value}%，设备读回 {}% · {}",
                            reading.value,
                            reading.protocol.label()
                        )
                    }
                    _ => format!("设备读回 {}% · {}", reading.value, reading.protocol.label()),
                };
                caption(hwnd, &format!("{} · 物理背光", target.name));
                caption(self.controls[STATUS], &status);
                unsafe {
                    SendMessageW(
                        self.controls[LEVEL],
                        TBM_SETPOS,
                        Some(WPARAM(1)),
                        Some(LPARAM(isize::from(reading.value))),
                    );
                }
                self.readback = Some((target, reading.value));
            }
            Err(error) => {
                self.readback.take();
                caption(self.controls[STATUS], &error);
            }
        }
        self.enable();
    }

    fn resize(&mut self, hwnd: HWND) {
        let scale = f64::from(unsafe { GetDpiForWindow(hwnd) }.max(96)) / 96.;
        let font = Font::new((14. * scale).round() as i32, false);
        for (control, [x, y, width, height]) in self.controls.into_iter().zip([
            [24, 114, 412, 54],
            [22, 78, 416, 30],
            [84, 44, 292, 34],
            [214, 175, 102, 39],
            [324, 175, 112, 39],
            [24, 175, 166, 39],
        ]) {
            let [x, y, width, height] =
                [x, y, width, height].map(|dip| (f64::from(dip) * scale).round() as i32);
            unsafe {
                SendMessageW(control, WM_SETFONT, Some(WPARAM(font.0.0 as usize)), None);
                let _ = MoveWindow(control, x, y, width, height, true);
            }
        }
        self.font = Some(font);
    }
}

unsafe extern "system" fn procedure(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        if msg == WM_NCCREATE {
            let create = &*(lp.0 as *const CREATESTRUCTW);
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, create.lpCreateParams as isize);
        }
        if msg == WM_NOTIFY
            && lp.0 != 0
            && wp.0 == 303
            && (*(lp.0 as *const NMHDR)).code == NM_CUSTOMDRAW
            && let Some(value) = draw_level(hwnd, &*(lp.0 as *const NMCUSTOMDRAW))
        {
            return LRESULT(value);
        }
        if let Some(result) = dock_settings_ui::paint_tool(hwnd, msg, wp, lp) {
            return LRESULT(result);
        }
        let Some(cell) = (GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const RefCell<View>).as_ref()
        else {
            return DefWindowProcW(hwnd, msg, wp, lp);
        };
        let Ok(mut view) = cell.try_borrow_mut() else {
            return DefWindowProcW(hwnd, msg, wp, lp);
        };
        let result = match msg {
            COMPLETE => {
                view.complete(hwnd);
                Ok(())
            }
            WM_HSCROLL => {
                view.enable();
                Ok(())
            }
            WM_CLOSE => {
                view.cancel();
                let _ = ShowWindow(hwnd, SW_HIDE);
                Ok(())
            }
            WM_DPICHANGED => {
                let rect = &*(lp.0 as *const RECT);
                let result = SetWindowPos(
                    hwnd,
                    None,
                    rect.left,
                    rect.top,
                    rect.right - rect.left,
                    rect.bottom - rect.top,
                    SWP_NOZORDER | SWP_NOACTIVATE,
                );
                view.resize(hwnd);
                result.map_err(Into::into)
            }
            WM_COMMAND => match wp.0 & 0xffff {
                HDR_CONTENT if view.selection.is_some() => {
                    crate::display_settings::open(hwnd, true)
                }
                REFRESH => {
                    if let Some(source) = view.selection.clone() {
                        view.start(hwnd, Request::Read(source))
                    } else {
                        Ok(())
                    }
                }
                APPLY => {
                    let position = view.position();
                    if let Some((target, _)) = view
                        .readback
                        .as_ref()
                        .filter(|(_, actual)| *actual != position)
                        .cloned()
                    {
                        view.start(hwnd, Request::Apply(target, position))
                    } else {
                        Ok(())
                    }
                }
                _ => Ok(()),
            },
            WM_NCDESTROY => {
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                drop(view);
                return DefWindowProcW(hwnd, msg, wp, lp);
            }
            _ => {
                drop(view);
                return DefWindowProcW(hwnd, msg, wp, lp);
            }
        };
        if let Err(error) = result {
            caption(view.controls[STATUS], &error.to_string());
        }
        LRESULT(0)
    }
}

pub struct BacklightWindow {
    pub(crate) hwnd: HWND,
    view: Box<RefCell<View>>,
}

impl BacklightWindow {
    #[cfg(test)]
    pub(crate) fn review_loading(&self) -> Result<()> {
        self.refresh_theme();
        let dpi = unsafe { GetDpiForWindow(self.hwnd) }.max(96) as i32;
        let px = |v| (v * dpi + 48) / 96;
        unsafe {
            SetWindowPos(
                self.hwnd,
                None,
                750,
                120,
                px(460),
                px(241),
                SWP_NOACTIVATE | SWP_NOZORDER,
            )?;
            let mut view = self.view.borrow_mut();
            view.resize(self.hwnd);
            view.enable();
            caption(view.controls[STATUS], "正在读取设备背光…");
            drop(view);
            let _ = ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
        }
        Ok(())
    }
    pub fn new(owner: HWND) -> Result<Self> {
        unsafe {
            InitCommonControlsEx(&INITCOMMONCONTROLSEX {
                dwSize: size_of::<INITCOMMONCONTROLSEX>() as u32,
                dwICC: ICC_BAR_CLASSES,
            })
            .ok()?;
            let instance = HINSTANCE(GetModuleHandleW(None)?.0);
            if GetClassInfoW(Some(instance), CLASS, &mut WNDCLASSW::default()).is_err()
                && RegisterClassW(&WNDCLASSW {
                    lpfnWndProc: Some(procedure),
                    hInstance: instance,
                    lpszClassName: CLASS,
                    hCursor: LoadCursorW(None, IDC_ARROW)?,
                    ..Default::default()
                }) == 0
            {
                return Err(windows::core::Error::from_win32().into());
            }
            let view = Box::new(RefCell::new(View {
                controls: [HWND::default(); 6],
                font: None,
                selection: None,
                readback: None,
                pending: None,
                generation: Arc::new(AtomicU64::new(0)),
            }));
            let hwnd = CreateWindowExW(
                WS_EX_CONTROLPARENT,
                CLASS,
                w!("PrismGlass 物理背光"),
                WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX | WS_CLIPCHILDREN,
                CW_USEDEFAULT,
                CW_USEDEFAULT,
                460,
                241,
                Some(owner),
                None,
                Some(instance),
                Some((&*view as *const RefCell<View>).cast()),
            )?;
            let window = Self { hwnd, view };
            dock_settings_ui::attach(hwnd)?;
            let button = WS_TABSTOP | WINDOW_STYLE(BS_OWNERDRAW as u32);
            let children = [
                (
                    w!("Static"),
                    w!(""),
                    WINDOW_STYLE(SS_OWNERDRAW.0),
                    dock_settings_ui::STATUS,
                ),
                (
                    TRACKBAR_CLASSW,
                    w!("背光亮度"),
                    WS_TABSTOP | WINDOW_STYLE(TBS_NOTICKS),
                    303,
                ),
                (
                    w!("Static"),
                    w!(""),
                    WINDOW_STYLE(SS_OWNERDRAW.0),
                    dock_settings_ui::LEVEL_VALUE,
                ),
                (w!("Button"), w!("重新读取"), button, REFRESH),
                (w!("Button"), w!("应用背光"), button, APPLY),
                (w!("Button"), w!("HDR 内容亮度…"), button, HDR_CONTENT),
            ];
            for (index, (kind, text, style, id)) in children.into_iter().enumerate() {
                let control = CreateWindowExW(
                    WINDOW_EX_STYLE(0),
                    kind,
                    text,
                    WS_CHILD | WS_VISIBLE | style,
                    0,
                    0,
                    1,
                    1,
                    Some(hwnd),
                    Some(HMENU(id as _)),
                    Some(instance),
                    None,
                )?;
                window.view.borrow_mut().controls[index] = control;
            }
            {
                let mut view = window.view.borrow_mut();
                let slider = view.controls[LEVEL];
                SendMessageW(slider, TBM_SETRANGEMAX, Some(WPARAM(1)), Some(LPARAM(100)));
                view.resize(hwnd);
                view.enable();
            }
            Ok(window)
        }
    }

    pub fn show(&self, display: HWND, path: &str, work: RECT) -> Result<()> {
        let mut view = self.view.borrow_mut();
        view.cancel();
        let selection = Selection {
            source: display_source(display)?,
            path: path.to_owned(),
        };
        view.selection = Some(selection.clone());
        caption(self.hwnd, "PrismGlass 物理背光");
        caption(view.controls[STATUS], "正在读取设备背光…");
        let dpi = f64::from(unsafe { GetDpiForWindow(display) }.max(96)) / 96.;
        let width = (460. * dpi).round() as i32;
        let height = (241. * dpi).round() as i32;
        drop(view);
        unsafe {
            if IsIconic(self.hwnd).as_bool() {
                let _ = ShowWindow(self.hwnd, SW_RESTORE);
            }
            SetWindowPos(
                self.hwnd,
                None,
                (work.left + (work.right - work.left - width) / 2).max(work.left),
                (work.top + (work.bottom - work.top - height) / 2).max(work.top),
                width,
                height,
                SWP_NOZORDER | SWP_SHOWWINDOW,
            )?;
            let _ = SetForegroundWindow(self.hwnd);
        }
        let mut view = self.view.borrow_mut();
        view.resize(self.hwnd);
        view.start(self.hwnd, Request::Read(selection))
    }

    pub fn refresh_theme(&self) {
        dock_settings_ui::refresh_theme(self.hwnd);
    }

    pub fn handles(&self, msg: &MSG) -> bool {
        unsafe {
            IsWindowVisible(self.hwnd).as_bool()
                && (msg.hwnd == self.hwnd || IsChild(self.hwnd, msg.hwnd).as_bool())
                && IsDialogMessageW(self.hwnd, msg).as_bool()
        }
    }

    pub fn topology_changed(&self) {
        self.view.borrow_mut().cancel();
        caption(self.hwnd, "PrismGlass 物理背光");
        caption(
            self.view.borrow().controls[STATUS],
            "显示器连接已变化。请从对应屏幕重新打开背光。",
        );
    }
}

impl Drop for BacklightWindow {
    fn drop(&mut self) {
        self.view.borrow().generation.fetch_add(1, Ordering::AcqRel);
        let _ = unsafe { DestroyWindow(self.hwnd) };
    }
}
