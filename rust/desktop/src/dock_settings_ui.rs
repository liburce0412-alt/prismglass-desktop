use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    rc::Rc,
    time::{Duration, Instant},
};

use prismglass_display::chrome;
use windows::{
    Win32::{
        Foundation::{HINSTANCE, HWND, LPARAM, POINT, RECT, WPARAM},
        Graphics::Gdi::{
            ClientToScreen, DT_CENTER, DT_END_ELLIPSIS, DT_LEFT, DT_NOPREFIX, DT_WORDBREAK,
            DrawTextW, GetDC, GetStockObject, GetTextMetricsW, HDC, HGDIOBJ, MapWindowPoints,
            NULL_BRUSH, RDW_ALLCHILDREN, RDW_ERASE, RDW_INVALIDATE, RedrawWindow, ReleaseDC,
            SelectObject, SetBkMode, SetTextColor, TEXTMETRICW, TRANSPARENT,
        },
        System::LibraryLoader::GetModuleHandleW,
        UI::{
            Controls::{
                DRAWITEMSTRUCT, EM_GETLINECOUNT, EM_GETRECT, EM_SETSEL, ODS_DISABLED, ODS_FOCUS,
                ODS_SELECTED, ODT_LISTBOX, ODT_STATIC, SetWindowTheme, ShowScrollBar,
            },
            HiDpi::GetDpiForWindow,
            WindowsAndMessaging::*,
        },
    },
    core::{PCWSTR, w},
};

use crate::{
    Result,
    app_center::paint::{self, Face, Palette},
    desktop::{DockSettings, MAX_DOCK_OFFSET},
    startup::Theme,
};

pub const TOGGLE: usize = 14;
#[cfg(test)]
#[path = "native_surface_tests.rs"]
pub(crate) mod reviews;
pub const MARGIN: usize = 15;
const OFFSET_INPUT: u16 = 1001;
const OFFSET_LABEL: u16 = 1002;
const REPORT_TEXT: i32 = 1199;
const REFLOW_REPORT: u32 = WM_APP + 0x3f9;
pub(crate) const LEVEL_VALUE: usize = 1003;
pub(crate) const GROUP_TITLE: usize = 1004;
pub(crate) const STATUS: usize = 1005;
pub(crate) const EMPTY_WINDOWS: usize = 1006;

struct Sample {
    area: RECT,
    generation: u64,
    theme: Theme,
    at: Instant,
    image: Option<paint::GlassBackdrop>,
}

type DialogPaint = Rc<dyn Fn(RECT) -> Option<paint::GlassBackdrop>>;

thread_local! {
    static THEME: Cell<Theme> = const { Cell::new(Theme::Sky) };
    static GLASS: RefCell<HashMap<isize,Sample>>=RefCell::new(HashMap::new());
    static DIALOG_PAINT: RefCell<Option<DialogPaint>> = const { RefCell::new(None) };
}

// DialogBox runs its own message loop while the host is suspended. Keep the
// renderer for just that invocation, restoring a possible outer dialog.
pub(crate) fn dialog_backdrops(
    paint: impl Fn(RECT) -> Option<paint::GlassBackdrop> + 'static,
) -> impl Drop {
    struct Scope(Option<DialogPaint>);
    impl Drop for Scope {
        fn drop(&mut self) {
            DIALOG_PAINT.set(self.0.take());
        }
    }
    Scope(DIALOG_PAINT.replace(Some(Rc::new(paint))))
}

pub(crate) fn area(hwnd: HWND) -> Option<RECT> {
    unsafe {
        if !IsWindowVisible(hwnd).as_bool() || IsIconic(hwnd).as_bool() {
            return None;
        }
    }
    client_area(hwnd)
}

fn client_area(hwnd: HWND) -> Option<RECT> {
    unsafe {
        let mut frame = RECT::default();
        let mut origin = POINT::default();
        GetClientRect(hwnd, &mut frame).ok()?;
        ClientToScreen(hwnd, &mut origin).ok().ok()?;
        Some(paint::rect(origin.x, origin.y, frame.right, frame.bottom))
    }
}

fn dialog_background(hwnd: HWND, moving: bool) {
    let Some(render) = DIALOG_PAINT.with_borrow(Clone::clone) else {
        return;
    };
    let Some(rect) = client_area(hwnd) else {
        return;
    };
    let now = Instant::now();
    if moving
        && GLASS.with_borrow(|images| {
            images.get(&(hwnd.0 as isize)).is_some_and(|old| {
                now.saturating_duration_since(old.at) < Duration::from_millis(40)
            })
        })
    {
        return;
    }
    sample(hwnd, rect, 0, now, || render(rect));
}

pub(crate) fn sample(
    hwnd: HWND,
    area: RECT,
    generation: u64,
    now: Instant,
    read: impl FnOnce() -> Option<paint::GlassBackdrop>,
) {
    let key = hwnd.0 as isize;
    let theme = THEME.get();
    let stale = GLASS.with_borrow(|images| {
        images.get(&key).is_none_or(|old| {
            old.area != area
                || old.theme != theme
                || old.generation != generation
                    && now.saturating_duration_since(old.at) >= Duration::from_millis(250)
        })
    });
    if stale {
        let image = read();
        GLASS.with_borrow_mut(|images| {
            images.insert(
                key,
                Sample {
                    area,
                    generation,
                    theme,
                    at: now,
                    image,
                },
            )
        });
        unsafe {
            let _ = RedrawWindow(
                Some(hwnd),
                None,
                None,
                RDW_ALLCHILDREN | RDW_INVALIDATE | RDW_ERASE,
            );
        }
    }
}

pub(crate) fn palette() -> Palette {
    Palette::new(THEME.get())
}

fn field_color(hwnd: HWND, field: HWND, colors: &Palette) -> paint::Color {
    let mut area = RECT::default();
    let mut origin = POINT::default();
    unsafe {
        if GetClientRect(field, &mut area).is_err() {
            return colors.edit;
        }
        MapWindowPoints(Some(field), Some(hwnd), std::slice::from_mut(&mut origin));
    }
    GLASS.with_borrow(|images| {
        let image = images
            .get(&(hwnd.0 as isize))
            .filter(|sample| sample.theme == THEME.get())
            .and_then(|sample| sample.image.as_ref());
        colors.field(
            image,
            paint::rect(origin.x, origin.y, area.right, area.bottom),
        )
    })
}

pub(crate) fn background(hwnd: HWND, child: HWND, dc: HDC, rect: RECT) {
    let mut origin = POINT {
        x: rect.left,
        y: rect.top,
    };
    if child != hwnd {
        unsafe {
            MapWindowPoints(Some(child), Some(hwnd), std::slice::from_mut(&mut origin));
        }
    }
    let colors = palette();
    GLASS.with_borrow(|images| {
        if let Some(image) = images
            .get(&(hwnd.0 as isize))
            .filter(|entry| entry.theme == THEME.get())
            .and_then(|sample| sample.image.as_ref())
        {
            image.paint(dc, rect, origin.x, origin.y);
        } else {
            let mut parent = RECT::default();
            let _ = unsafe { GetClientRect(hwnd, &mut parent) };
            let tint = |v: i32| {
                paint::mix(
                    colors.top,
                    colors.bottom,
                    (v as f32 / parent.bottom.max(1) as f32).clamp(0., 1.),
                )
            };
            paint::gradient(
                dc,
                rect,
                tint(origin.y),
                tint(origin.y + rect.bottom - rect.top),
            );
        }
    });
}

pub(crate) fn set_theme(theme: Theme) {
    THEME.set(theme);
}

pub(crate) fn attach(hwnd: HWND) -> Result<()> {
    chrome::attach(hwnd, THEME.get() == Theme::Astro)?;
    chrome::set_header_height(hwnd, 44);
    chrome::set_drag_height(hwnd, 44);
    Ok(())
}

pub(crate) fn refresh_theme(hwnd: HWND) {
    chrome::set_dark(hwnd, THEME.get() == Theme::Astro);
    unsafe {
        let _ = RedrawWindow(
            Some(hwnd),
            None,
            None,
            RDW_ERASE | RDW_INVALIDATE | RDW_ALLCHILDREN,
        );
    }
}

// The original controls keep their tab order, accessible names and keyboard actions.
// Paint before borrowing a window's View: updating a child can synchronously ask for colours.
pub(crate) fn paint_tool(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> Option<isize> {
    let colors = Palette::new(THEME.get());
    unsafe {
        match msg {
            WM_NCDESTROY => {
                GLASS.with_borrow_mut(|images| images.remove(&(hwnd.0 as isize)));
                None
            }
            WM_ERASEBKGND | WM_PRINTCLIENT => {
                let mut area = RECT::default();
                GetClientRect(hwnd, &mut area).ok()?;
                let dc = HDC(wp.0 as _);
                background(hwnd, hwnd, dc, area);
                let dpi = GetDpiForWindow(hwnd).max(96) as i32;
                let px = |dip| (dip * dpi + 48) / 96;
                let mut title = [0u16; 180];
                let n = GetWindowTextW(hwnd, &mut title);
                let title = String::from_utf16_lossy(&title[..n.max(0) as usize]);
                let caption = title.strip_prefix("PrismGlass ").unwrap_or(&title);
                paint::label(
                    dc,
                    paint::rect(px(82), 0, area.right - px(164), px(44)),
                    caption,
                    colors.ink,
                    px(16),
                    true,
                    DT_CENTER,
                );
                Some(1)
            }
            WM_CTLCOLORSTATIC | WM_CTLCOLOREDIT | WM_CTLCOLORLISTBOX if lp.0 != 0 => {
                let dc = HDC(wp.0 as _);
                let child = HWND(lp.0 as _);
                if msg == WM_CTLCOLOREDIT
                    || (msg == WM_CTLCOLORSTATIC && GetDlgCtrlID(child) == REPORT_TEXT)
                {
                    return Some(colors.edit_brush(dc, field_color(hwnd, child, &colors)));
                }
                let mut rect = RECT::default();
                GetClientRect(child, &mut rect).ok()?;
                background(hwnd, child, dc, rect);
                SetBkMode(dc, TRANSPARENT);
                SetTextColor(dc, paint::rgb(colors.ink));
                Some(GetStockObject(NULL_BRUSH).0 as isize)
            }
            WM_DRAWITEM if lp.0 != 0 => {
                let item = &*(lp.0 as *const DRAWITEMSTRUCT);
                let dpi = GetDpiForWindow(hwnd).max(96) as i32;
                let px = |dip| (dip * dpi + 48) / 96;
                background(hwnd, item.hwndItem, item.hDC, item.rcItem);
                if item.CtlType == ODT_LISTBOX {
                    draw_list_item(item, &colors, dpi);
                    return Some(1);
                }
                let mut label = [0; 128];
                let n = GetWindowTextW(item.hwndItem, &mut label);
                let id = item.CtlID as usize;
                if item.CtlType == ODT_STATIC {
                    let text = &mut label[..n.max(0) as usize];
                    match id {
                        EMPTY_WINDOWS => {
                            paint::label(
                                item.hDC,
                                item.rcItem,
                                &String::from_utf16_lossy(text),
                                colors.soft,
                                px(15),
                                false,
                                DT_CENTER,
                            );
                        }
                        LEVEL_VALUE | GROUP_TITLE => {
                            let (size, alignment) = if id == LEVEL_VALUE {
                                (30, DT_CENTER)
                            } else {
                                (16, DT_LEFT)
                            };
                            paint::label(
                                item.hDC,
                                item.rcItem,
                                &String::from_utf16_lossy(text),
                                colors.ink,
                                px(size),
                                true,
                                alignment,
                            );
                        }
                        _ => {
                            let font = paint::Font::new(px(14), false);
                            let old = SelectObject(item.hDC, font.0.into());
                            SetBkMode(item.hDC, TRANSPARENT);
                            SetTextColor(
                                item.hDC,
                                paint::rgb(if id == STATUS {
                                    colors.soft
                                } else {
                                    colors.ink
                                }),
                            );
                            let mut area = item.rcItem;
                            DrawTextW(
                                item.hDC,
                                text,
                                &mut area,
                                DT_LEFT | DT_NOPREFIX | DT_WORDBREAK | DT_END_ELLIPSIS,
                            );
                            SelectObject(item.hDC, old);
                        }
                    }
                    return Some(1);
                }
                let disabled = item.itemState.0 & ODS_DISABLED.0 != 0;
                let focused = item.itemState.0 & ODS_FOCUS.0 != 0;
                let pressed = item.itemState.0 & ODS_SELECTED.0 != 0;
                let primary = matches!(id, 1 | 3 | 5 | 301);
                let ink = colors.face(
                    item.hDC,
                    paint::inset(item.rcItem, 1),
                    px(11),
                    Face::button(disabled, pressed, primary),
                    focused,
                );
                paint::label(
                    item.hDC,
                    item.rcItem,
                    &String::from_utf16_lossy(&label[..n.max(0) as usize]),
                    ink,
                    px(14),
                    true,
                    DT_CENTER,
                );
                Some(1)
            }
            _ => None,
        }
    }
}

// Stage Manager retains the native multi-selection, scrolling, accessibility
// and keyboard behavior. Only the selected row needs a visible background.
fn draw_list_item(item: &DRAWITEMSTRUCT, colors: &Palette, dpi: i32) {
    if item.itemID == u32::MAX {
        return;
    }
    let index = Some(WPARAM(item.itemID as usize));
    // Both calls are synchronous on the control's thread. LBS_HASSTRINGS
    // guarantees that the length and text refer to the same UTF-16 row.
    let len = unsafe { SendMessageW(item.hwndItem, LB_GETTEXTLEN, index, None) }.0;
    if !(0..=65535).contains(&len) {
        return;
    }
    let mut text = vec![0u16; len as usize + 1];
    let n = unsafe {
        SendMessageW(
            item.hwndItem,
            LB_GETTEXT,
            index,
            Some(LPARAM(text.as_mut_ptr() as isize)),
        )
    }
    .0;
    if n < 0 || n > len {
        return;
    }
    let px = |dip| (dip * dpi + 48) / 96;
    let selected = item.itemState.0 & ODS_SELECTED.0 != 0;
    let focused = item.itemState.0 & ODS_FOCUS.0 != 0;
    if selected || focused {
        colors.face(
            item.hDC,
            paint::inset(item.rcItem, px(1)),
            px(8),
            if selected {
                Face::Selected
            } else {
                Face::Hover
            },
            focused,
        );
    }
    let mut label = item.rcItem;
    label.left += px(9);
    label.right -= px(9);
    paint::label(
        item.hDC,
        label,
        &String::from_utf16_lossy(&text[..n as usize]),
        colors.ink,
        px(14),
        selected,
        DT_LEFT,
    );
}

// Retain native Edit selection, IME and shortcuts. Its parent paints a rounded
// field behind a slightly inset text area, also used for read-only reports.
fn dialog_fields(hwnd: HWND, dc: Option<HDC>) {
    unsafe {
        let dpi = GetDpiForWindow(hwnd).max(96) as i32;
        let px = |dip| (dip * dpi + 48) / 96;
        let (dx, dy) = (px(9), px(6));
        let colors = palette();
        let focus = windows::Win32::UI::Input::KeyboardAndMouse::GetFocus();
        let mut item = GetWindow(hwnd, GW_CHILD);
        while let Ok(field) = item {
            item = GetWindow(field, GW_HWNDNEXT);
            let id = GetDlgCtrlID(field);
            if id != i32::from(OFFSET_INPUT) && !(1100..=REPORT_TEXT).contains(&id) {
                continue;
            }
            let mut bounds = RECT::default();
            if GetWindowRect(field, &mut bounds).is_err() {
                continue;
            }
            let mut at = POINT {
                x: bounds.left,
                y: bounds.top,
            };
            MapWindowPoints(None, Some(hwnd), std::slice::from_mut(&mut at));
            let (w, h) = (bounds.right - bounds.left, bounds.bottom - bounds.top);
            if let Some(dc) = dc {
                let edge = if focus == field {
                    colors.accent
                } else {
                    colors.line
                };
                paint::round(
                    dc,
                    paint::rect(at.x - dx, at.y - dy, w + 2 * dx, h + 2 * dy),
                    px(9),
                    field_color(hwnd, field, &colors),
                    Some(edge),
                );
            } else if w > 2 * dx && h > 2 * dy {
                let _ = SetWindowPos(
                    field,
                    None,
                    at.x + dx,
                    at.y + dy,
                    w - 2 * dx,
                    h - 2 * dy,
                    SWP_NOACTIVATE | SWP_NOZORDER,
                );
            }
        }
    }
}

fn dialog_surface(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> Option<isize> {
    #[cfg(test)]
    if let Some(result) = reviews::route(hwnd, msg) {
        return Some(result);
    }
    if msg == WM_INITDIALOG
        && let Err(error) = attach(hwnd)
    {
        eprintln!("PrismGlass 窗框初始化失败：{error}");
        let _ = unsafe { EndDialog(hwnd, -2) };
        return Some(1);
    }
    if msg == WM_INITDIALOG {
        dialog_fields(hwnd, None);
        dialog_background(hwnd, false);
    } else if matches!(msg, WM_WINDOWPOSCHANGED | WM_EXITSIZEMOVE) && area(hwnd).is_some() {
        let moving = msg == WM_WINDOWPOSCHANGED
            && lp.0 != 0
            && unsafe { (*(lp.0 as *const WINDOWPOS)).flags.contains(SWP_NOSIZE) };
        dialog_background(hwnd, moving);
    } else if msg == WM_COMMAND && matches!((wp.0 >> 16) as u32, EN_SETFOCUS | EN_KILLFOCUS) {
        unsafe {
            let _ = RedrawWindow(
                Some(hwnd),
                None,
                None,
                RDW_INVALIDATE | RDW_ERASE | RDW_ALLCHILDREN,
            );
        }
    }
    let result = paint_tool(hwnd, msg, wp, lp);
    if matches!(msg, WM_ERASEBKGND | WM_PRINTCLIENT) {
        dialog_fields(hwnd, Some(HDC(wp.0 as _)));
    }
    result
}

pub fn append_menu(menu: HMENU, settings: &DockSettings) -> Result<()> {
    let offset: Vec<_> = format!("此屏 Dock 边距…（{} 像素）", settings.edge_offset)
        .encode_utf16()
        .chain([0])
        .collect();
    let checked = if settings.enabled {
        MF_CHECKED
    } else {
        MF_UNCHECKED
    };
    unsafe {
        AppendMenuW(menu, MF_STRING | checked, TOGGLE, w!("启用此屏 Dock"))?;
        AppendMenuW(menu, MF_STRING, MARGIN, PCWSTR(offset.as_ptr()))?;
    }
    Ok(())
}

pub fn changed(
    owner: HWND,
    settings: &DockSettings,
    command: usize,
) -> Result<Option<DockSettings>> {
    let mut next = settings.clone();
    match command {
        TOGGLE => next.enabled = !next.enabled,
        MARGIN => {
            let Some(offset) = edit_margin(owner, settings.edge_offset)? else {
                return Ok(None);
            };
            next.edge_offset = offset;
        }
        _ => return Ok(None),
    }
    Ok(Some(next))
}

fn dword(words: &mut Vec<u16>, value: u32) {
    words.extend([value as u16, (value >> 16) as u16]);
}

fn text(words: &mut Vec<u16>, value: &str) {
    words.extend(value.encode_utf16().chain([0]));
}

// Measure the native Edit at full width. A scrollbar can itself add a wrapped
// line, so measuring with it visible would leave a redundant gutter.
fn fit_report_scrollbar(field: HWND) {
    unsafe {
        let dc = GetDC(Some(field));
        if dc.is_invalid() {
            return;
        }
        let font = SendMessageW(field, WM_GETFONT, None, None);
        let previous = SelectObject(dc, HGDIOBJ(font.0 as _));
        let mut metrics = TEXTMETRICW::default();
        let measured = GetTextMetricsW(dc, &mut metrics).as_bool();
        if !previous.is_invalid() {
            SelectObject(dc, previous);
        }
        ReleaseDC(Some(field), dc);
        if !measured || metrics.tmHeight <= 0 {
            return;
        }
        let _ = ShowScrollBar(field, SB_VERT, false);
        let mut rect = RECT::default();
        SendMessageW(
            field,
            EM_GETRECT,
            None,
            Some(LPARAM((&raw mut rect) as isize)),
        );
        let lines = SendMessageW(field, EM_GETLINECOUNT, None, None).0 as i32;
        if lines > (rect.bottom - rect.top) / metrics.tmHeight {
            let _ = ShowScrollBar(field, SB_VERT, true);
        }
    }
}

pub(crate) fn show_text(owner: HWND, title: &str, value: &str) -> Result<()> {
    let mut words = Vec::new();
    dword(
        &mut words,
        (WS_POPUP | WS_SYSMENU | WS_CAPTION).0 | (DS_MODALFRAME | DS_SETFONT | DS_CENTER) as u32,
    );
    dword(&mut words, 0);
    words.extend([2, 0, 0, 300, 188, 0, 0]);
    text(&mut words, title);
    words.push(10);
    text(&mut words, "Microsoft YaHei UI");
    let base = (WS_CHILD | WS_VISIBLE | WS_TABSTOP).0;
    for (style, at, id, class, label) in [
        (
            base | WS_VSCROLL.0 | (ES_MULTILINE | ES_READONLY | ES_AUTOVSCROLL) as u32,
            [12, 21, 276, 130],
            REPORT_TEXT as u16,
            0x81,
            "",
        ),
        (
            base | BS_OWNERDRAW as u32,
            [218, 158, 70, 19],
            IDOK.0 as u16,
            0x80,
            "复制全部",
        ),
    ] {
        if words.len() % 2 != 0 {
            words.push(0);
        }
        dword(&mut words, style);
        dword(&mut words, 0);
        words.extend(at);
        words.extend([id, 0xffff, class]);
        text(&mut words, label);
        words.push(0);
    }
    let buffer: Vec<u32> = words
        .chunks(2)
        .map(|w| u32::from(w[0]) | u32::from(*w.get(1).unwrap_or(&0)) << 16)
        .collect();
    let wide: Vec<_> = value
        .replace("\r\n", "\n")
        .replace('\n', "\r\n")
        .encode_utf16()
        .chain([0])
        .collect();
    unsafe extern "system" fn proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> isize {
        if let Some(result) = dialog_surface(hwnd, msg, wp, lp) {
            return result;
        }
        unsafe {
            match msg {
                WM_INITDIALOG => {
                    if let Ok(field) = GetDlgItem(Some(hwnd), REPORT_TEXT) {
                        let style = if THEME.get() == Theme::Astro {
                            w!("DarkMode_Explorer")
                        } else {
                            w!("Explorer")
                        };
                        let _ = SetWindowTheme(field, style, PCWSTR::null());
                        let _ = SetWindowTextW(field, PCWSTR(lp.0 as _));
                        fit_report_scrollbar(field);
                    }
                    1
                }
                WM_DPICHANGED => {
                    // Let the dialog manager scale both the font and controls first.
                    let _ = PostMessageW(Some(hwnd), REFLOW_REPORT, WPARAM(0), LPARAM(0));
                    0
                }
                REFLOW_REPORT => {
                    if let Ok(field) = GetDlgItem(Some(hwnd), REPORT_TEXT) {
                        fit_report_scrollbar(field);
                    }
                    1
                }
                WM_COMMAND if (wp.0 & 0xffff) == IDOK.0 as usize => {
                    if let Ok(field) = GetDlgItem(Some(hwnd), REPORT_TEXT) {
                        SendMessageW(field, EM_SETSEL, Some(WPARAM(0)), Some(LPARAM(-1)));
                        SendMessageW(field, WM_COPY, None, None);
                    }
                    1
                }
                WM_COMMAND if (wp.0 & 0xffff) == IDCANCEL.0 as usize => {
                    let _ = EndDialog(hwnd, 0);
                    1
                }
                _ => 0,
            }
        }
    }
    match unsafe {
        DialogBoxIndirectParamW(
            Some(HINSTANCE(GetModuleHandleW(None)?.0)),
            buffer.as_ptr().cast(),
            Some(owner),
            Some(proc),
            LPARAM(wide.as_ptr() as isize),
        )
    } {
        -1 => Err(windows::core::Error::from_win32().into()),
        -2 => Err("无法创建工具窗口的玻璃标题栏".into()),
        _ => Ok(()),
    }
}

pub(crate) fn edit_fields(
    owner: HWND,
    caption: &str,
    fields: &[(&str, String)],
) -> Result<Option<Vec<String>>> {
    if fields.is_empty() || fields.len() > 16 {
        return Err("设置项数量无效".into());
    }
    let bottom = 22 + 21 * fields.len() as u16;
    let mut words = Vec::new();
    dword(
        &mut words,
        (WS_POPUP | WS_SYSMENU | WS_CAPTION).0 | (DS_MODALFRAME | DS_SETFONT | DS_CENTER) as u32,
    );
    dword(&mut words, 0);
    words.extend([2 * fields.len() as u16 + 2, 0, 0, 238, bottom + 32, 0, 0]);
    text(&mut words, caption);
    words.push(10);
    text(&mut words, "Microsoft YaHei UI");
    let child = (WS_CHILD | WS_VISIBLE).0;
    let mut control = |style, position: [u16; 4], id, class, label: &str| {
        if words.len() % 2 != 0 {
            words.push(0);
        }
        dword(&mut words, style);
        dword(&mut words, 0);
        words.extend(position);
        words.extend([id, 0xffff, class]);
        text(&mut words, label);
        words.push(0);
    };
    for (i, (label, initial)) in fields.iter().enumerate() {
        let y = 22 + 21 * i as u16;
        control(
            child | windows::Win32::System::SystemServices::SS_OWNERDRAW.0,
            [12, y + 2, 107, 14],
            0xffff,
            0x82,
            label,
        );
        control(
            child | WS_TABSTOP.0 | ES_AUTOHSCROLL as u32,
            [124, y, 102, 15],
            1100 + i as u16,
            0x81,
            initial,
        );
    }
    control(
        child | WS_TABSTOP.0 | BS_OWNERDRAW as u32,
        [171, bottom + 3, 55, 19],
        IDOK.0 as u16,
        0x80,
        "保存",
    );
    control(
        child | WS_TABSTOP.0 | BS_OWNERDRAW as u32,
        [110, bottom + 3, 55, 19],
        IDCANCEL.0 as u16,
        0x80,
        "取消",
    );
    let template: Vec<u32> = words
        .chunks(2)
        .map(|w| u32::from(w[0]) | u32::from(*w.get(1).unwrap_or(&0)) << 16)
        .collect();
    let mut values: Vec<String> = fields.iter().map(|(_, v)| v.clone()).collect();
    unsafe extern "system" fn proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> isize {
        if let Some(result) = dialog_surface(hwnd, msg, wp, lp) {
            return result;
        }
        unsafe {
            match msg {
                WM_INITDIALOG => {
                    SetWindowLongPtrW(hwnd, GWLP_USERDATA, lp.0);
                    1
                }
                WM_COMMAND if (wp.0 & 0xffff) == IDOK.0 as usize => {
                    let values = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut Vec<String>;
                    if let Some(values) = values.as_mut() {
                        for (i, v) in values.iter_mut().enumerate() {
                            let mut buffer = [0u16; 512];
                            let n = GetDlgItemTextW(hwnd, 1100 + i as i32, &mut buffer) as usize;
                            *v = String::from_utf16_lossy(&buffer[..n]);
                        }
                        let _ = EndDialog(hwnd, 1);
                    }
                    1
                }
                WM_COMMAND if (wp.0 & 0xffff) == IDCANCEL.0 as usize => {
                    let _ = EndDialog(hwnd, 0);
                    1
                }
                _ => 0,
            }
        }
    }
    let result = unsafe {
        DialogBoxIndirectParamW(
            Some(HINSTANCE(GetModuleHandleW(None)?.0)),
            template.as_ptr().cast(),
            Some(owner),
            Some(proc),
            LPARAM((&raw mut values) as isize),
        )
    };
    match result {
        -1 => Err(windows::core::Error::from_win32().into()),
        -2 => Err("无法创建工具窗口的玻璃标题栏".into()),
        0 => Ok(None),
        _ => Ok(Some(values)),
    }
}

fn template() -> Vec<u32> {
    let mut words = Vec::new();
    let frame =
        (WS_POPUP | WS_SYSMENU | WS_CAPTION).0 | (DS_MODALFRAME | DS_SETFONT | DS_CENTER) as u32;
    dword(&mut words, frame);
    dword(&mut words, 0);
    words.extend([4, 0, 0, 208, 83, 0, 0]);
    text(&mut words, "Dock 边距");
    words.push(10);
    text(&mut words, "Microsoft YaHei UI");

    let child = (WS_CHILD | WS_VISIBLE).0;
    let button = child | WS_TABSTOP.0 | BS_OWNERDRAW as u32;
    let edit = child | WS_TABSTOP.0 | ES_NUMBER as u32 | ES_AUTOHSCROLL as u32;
    // Win32's standard button, edit, and static classes use ordinals 0x80, 0x81, and 0x82.
    for (style, position, id, class, label) in [
        (
            child | windows::Win32::System::SystemServices::SS_OWNERDRAW.0,
            [12, 26, 135, 20],
            OFFSET_LABEL,
            0x82,
            "距当前工作区停靠边（0–200 像素）",
        ),
        (edit, [149, 24, 47, 16], OFFSET_INPUT, 0x81, ""),
        (button, [141, 52, 55, 19], IDOK.0 as u16, 0x80, "保存"),
        (button, [80, 52, 55, 19], IDCANCEL.0 as u16, 0x80, "取消"),
    ] {
        if words.len() % 2 != 0 {
            words.push(0);
        }
        dword(&mut words, style);
        dword(&mut words, 0);
        words.extend(position);
        words.extend([id, 0xffff, class]);
        text(&mut words, label);
        words.push(0);
    }
    // A standard DLGTEMPLATE and its control records start at DWORD boundaries.
    words
        .chunks(2)
        .map(|pair| u32::from(pair[0]) | (u32::from(*pair.get(1).unwrap_or(&0)) << 16))
        .collect()
}

unsafe extern "system" fn dialog(hwnd: HWND, message: u32, wp: WPARAM, lp: LPARAM) -> isize {
    if let Some(result) = dialog_surface(hwnd, message, wp, lp) {
        return result;
    }
    unsafe {
        match message {
            WM_INITDIALOG => {
                let _ = SetDlgItemInt(hwnd, i32::from(OFFSET_INPUT), lp.0 as u32, false);
                1
            }
            WM_COMMAND => match wp.0 & 0xffff {
                id if id == IDOK.0 as usize => {
                    let mut value = [0u16; 8];
                    let length =
                        GetDlgItemTextW(hwnd, i32::from(OFFSET_INPUT), &mut value) as usize;
                    let offset = String::from_utf16_lossy(&value[..length])
                        .parse::<u32>()
                        .ok()
                        .filter(|offset| *offset <= MAX_DOCK_OFFSET && length < value.len() - 1);
                    if let Some(offset) = offset {
                        let _ = EndDialog(hwnd, offset as isize + 1);
                    } else {
                        let _ = SetDlgItemTextW(
                            hwnd,
                            i32::from(OFFSET_LABEL),
                            w!("请输入 0 到 200 的整数"),
                        );
                    }
                    1
                }
                id if id == IDCANCEL.0 as usize => {
                    let _ = EndDialog(hwnd, 0);
                    1
                }
                _ => 0,
            },
            _ => 0,
        }
    }
}

fn edit_margin(owner: HWND, margin: u32) -> Result<Option<u32>> {
    let buffer = template();
    let result = unsafe {
        let instance = HINSTANCE(GetModuleHandleW(None)?.0);
        DialogBoxIndirectParamW(
            Some(instance),
            buffer.as_ptr().cast(),
            Some(owner),
            Some(dialog),
            LPARAM(margin as isize),
        )
    };
    match result {
        -1 => Err(windows::core::Error::from_win32().into()),
        -2 => Err("无法创建工具窗口的玻璃标题栏".into()),
        0 => Ok(None),
        value => Ok(Some((value - 1) as u32)),
    }
}
