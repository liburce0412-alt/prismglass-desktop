//! The screenshot editor uses image coordinates for marks, including text.
//! Resizing the window only changes the projection onto the preview.
use super::*;
use windows::Win32::Foundation::COLORREF;

pub(super) const COLORS: [[u8; 3]; 6] = [
    [255, 0, 0],
    [255, 215, 0],
    [50, 205, 50],
    [30, 144, 255],
    [0, 0, 0],
    [255, 255, 255],
];
pub(super) const WIDTHS: [i32; 3] = [4, 8, 12];

pub(super) fn color([r, g, b]: [u8; 3]) -> COLORREF {
    rgb(r, g, b)
}

fn project(point: Point, area: RECT, size: (u32, u32)) -> Point {
    Point {
        x: area.left
            + (i64::from(point.x) * i64::from(area.right - area.left) / i64::from(size.0)) as i32,
        y: area.top
            + (i64::from(point.y) * i64::from(area.bottom - area.top) / i64::from(size.1)) as i32,
    }
}

fn inset(mut rect: RECT, amount: i32) -> RECT {
    rect.left += amount;
    rect.right -= amount;
    rect.top += amount;
    rect.bottom -= amount;
    rect
}

pub(super) fn label(dc: HDC, rect: RECT, size: i32, value: &str, text: COLORREF) {
    if value.is_empty() {
        return;
    }
    unsafe {
        let font = make_font(size);
        let old = SelectObject(dc, font.into());
        SetBkMode(dc, TRANSPARENT);
        SetTextColor(dc, text);
        let mut chars: Vec<_> = value.encode_utf16().collect();
        let mut bounds = rect;
        DrawTextW(
            dc,
            &mut chars,
            &mut bounds,
            DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
        );
        SelectObject(dc, old);
        let _ = DeleteObject(font.into());
    }
}

fn pill(dc: HDC, rect: RECT, diameter: i32, fill: COLORREF, edge: COLORREF) {
    prismglass_display::rounded::paint(
        dc,
        rect,
        (diameter + 1) / 2,
        Some(fill),
        (fill != edge).then_some(edge),
    );
}

fn make_font(size: i32) -> HFONT {
    unsafe {
        CreateFontW(
            -size,
            0,
            0,
            0,
            FW_SEMIBOLD.0 as i32,
            0,
            0,
            0,
            DEFAULT_CHARSET,
            OUT_DEFAULT_PRECIS,
            CLIP_DEFAULT_PRECIS,
            CLEARTYPE_QUALITY,
            DEFAULT_PITCH.0 as u32,
            w!("Microsoft YaHei UI"),
        )
    }
}

impl Drop for Ui {
    fn drop(&mut self) {
        if !self.text_font.is_invalid() {
            let _ = unsafe { DeleteObject(self.text_font.into()) };
        }
    }
}

pub(super) struct Palette {
    pub canvas: COLORREF,
    pub bar: COLORREF,
    pub line: COLORREF,
    pub ink: COLORREF,
    pub accent: COLORREF,
    pub active: COLORREF,
    pub primary: COLORREF,
    pub muted: COLORREF,
}

impl Palette {
    pub fn new(dark: bool) -> Self {
        if dark {
            Self {
                canvas: rgb(14, 21, 33),
                bar: rgb(27, 38, 56),
                line: rgb(57, 76, 101),
                ink: rgb(242, 246, 255),
                accent: rgb(149, 204, 255),
                active: rgb(47, 74, 106),
                primary: rgb(35, 105, 193),
                muted: rgb(170, 188, 214),
            }
        } else {
            Self {
                canvas: rgb(218, 229, 241),
                bar: rgb(239, 246, 253),
                line: rgb(195, 211, 229),
                ink: rgb(22, 44, 73),
                accent: rgb(20, 95, 197),
                active: rgb(210, 229, 250),
                primary: rgb(20, 95, 197),
                muted: rgb(91, 110, 135),
            }
        }
    }
}

// Keep editor geometry, hit targets and preview projection on the same row model.
pub(super) struct Toolbar {
    left: i32,
    right: i32,
    width: i32,
}

impl Toolbar {
    pub fn new(hwnd: HWND) -> Self {
        let dpi = unsafe { GetDpiForWindow(hwnd) }.max(96) as i32;
        let (left, right) = chrome::header_insets(hwnd);
        let width = client(hwnd).right * 96 / dpi;
        Self {
            left: (left * 96 + dpi - 1) / dpi + 10,
            right: width - (right * 96 + dpi - 1) / dpi - 10,
            width,
        }
    }

    fn wrapped(&self) -> bool {
        self.right - self.left < 832
    }

    pub fn height(&self) -> i32 {
        if self.wrapped() { 83 } else { 43 }
    }

    fn button(&self, id: i32) -> (i32, i32, i32, i32) {
        let (start, end, row) = if self.wrapped() {
            (10, self.width - 10, 46)
        } else {
            (self.left + 558, self.right, 6)
        };
        match id {
            110..=112 => (self.left + (id - 110) * 52, 6, 50, 31),
            113 => (self.left + 156, 6, 63, 31),
            120..=125 => (self.left + 238 + (id - 120) * 32, 7, 29, 29),
            130..=132 => (self.left + 444 + (id - 130) * 34, 6, 32, 31),
            114 | 115 => (start + (id - 114) * 52, row, 50, 31),
            117 => (end - 148, row, 52, 31),
            116 => (end - 91, row, 91, 31),
            _ => (0, 0, 0, 0),
        }
    }
}

impl Ui {
    pub(super) fn markup_button(&self, hwnd: HWND, id: i32) -> (i32, i32, i32, i32) {
        Toolbar::new(hwnd).button(id)
    }

    pub(super) fn update_tools(&self) {
        if let Mode::Editor(edit) = &self.mode {
            for &(id, button) in self.buttons.iter().filter(|(id, _)| *id >= 110) {
                let enabled = match id {
                    114 => edit.editor.can_undo(),
                    115 => edit.editor.can_redo(),
                    _ => true,
                };
                let _ = unsafe { EnableWindow(button, enabled) };
                repaint(button);
            }
        }
    }

    pub(super) fn position_text(&self, hwnd: HWND) {
        let Mode::Editor(edit) = &self.mode else {
            let _ = unsafe { ShowWindow(self.text, SW_HIDE) };
            return;
        };
        let Some(point) = edit.typing else {
            let _ = unsafe { ShowWindow(self.text, SW_HIDE) };
            return;
        };
        let size = edit.pixels.dimensions();
        let area = fit(self.canvas(hwnd), size.0, size.1);
        let at = project(point, area, size);
        let scale = self.scale(hwnd);
        let width = (area.right - area.left).min(scale(320)).max(scale(120));
        let height = self.typing_size(hwnd) * 3 / 2 + scale(6);
        let x = at.x.min(area.right - width).max(area.left);
        let y = at.y.min(area.bottom - height).max(area.top);
        unsafe {
            let _ = MoveWindow(self.text, x, y, width, height, false);
            let _ = ShowWindow(self.text, SW_SHOWNA);
        }
    }

    fn typing_size(&self, hwnd: HWND) -> i32 {
        let scale = self.scale(hwnd);
        let Mode::Editor(edit) = &self.mode else {
            return scale(18);
        };
        let (w, h) = edit.pixels.dimensions();
        let area = fit(self.canvas(hwnd), w, h);
        (32 * (area.bottom - area.top) / h as i32).clamp(scale(14), scale(40))
    }

    pub(super) fn start_text(&mut self, hwnd: HWND, point: Point) {
        let Mode::Editor(edit) = &mut self.mode else {
            return;
        };
        edit.typing = Some(point);
        let new = make_font(self.typing_size(hwnd));
        unsafe {
            let _ = SetWindowTextW(self.text, w!(""));
            SendMessageW(
                self.text,
                WM_SETFONT,
                Some(WPARAM(new.0 as _)),
                Some(LPARAM(1)),
            );
            if !self.text_font.is_invalid() {
                let _ = DeleteObject(self.text_font.into());
            }
            self.text_font = new;
            self.position_text(hwnd);
            let _ = SetFocus(Some(self.text));
        }
    }

    pub(super) fn finish_text(&mut self, hwnd: HWND, commit: bool) -> io::Result<()> {
        let Mode::Editor(edit) = &mut self.mode else {
            return Ok(());
        };
        let Some(at) = edit.typing.take() else {
            return Ok(());
        };
        let mut text = [0u16; 181];
        let len = unsafe { GetWindowTextW(self.text, &mut text) } as usize;
        let text = String::from_utf16_lossy(&text[..len]);
        let _ = unsafe { ShowWindow(self.text, SW_HIDE) };
        if commit && !text.trim().is_empty() {
            edit.editor.add_styled(Annotation::Text(at, text), edit.ink);
            edit.refresh()?;
            self.update_tools();
        }
        repaint(hwnd);
        Ok(())
    }

    pub(super) fn draw_markup_button(&self, draw: &DRAWITEMSTRUCT, edit: &Edit, label_text: &str) {
        let id = draw.CtlID as i32;
        let dc = draw.hDC;
        let area = draw.rcItem;
        let scale = self.scale(draw.hwndItem);
        let focused = draw.itemState.0 & ODS_FOCUS.0 != 0;
        let pressed = draw.itemState.0 & ODS_SELECTED.0 != 0;
        let disabled = draw.itemState.0 & ODS_DISABLED.0 != 0;
        let p = Palette::new(self.options.dark);
        if !self.paint_glass(draw.hwndItem, dc, area) {
            gdi::fill(dc, area, p.bar);
        }
        if (120..=125).contains(&id) {
            let swatch = COLORS[(id - 120) as usize];
            let diameter = area.right.min(area.bottom);
            let selected = edit.ink.color == swatch;
            if selected || focused {
                let edge = if focused { p.ink } else { p.accent };
                pill(dc, area, diameter, edge, edge);
                pill(dc, inset(area, scale(2)), diameter, p.bar, p.bar);
            }
            let tone = color(swatch);
            pill(
                dc,
                inset(area, scale(if pressed { 6 } else { 4 })),
                diameter,
                tone,
                if id >= 124 { p.line } else { tone },
            );
            return;
        }
        let selected = match id {
            110..=113 => {
                edit.tool
                    == [Tool::Arrow, Tool::Rectangle, Tool::Text, Tool::Mosaic][(id - 110) as usize]
            }
            130..=132 => edit.ink.width == WIDTHS[(id - 130) as usize],
            _ => false,
        };
        let text = if disabled {
            p.muted
        } else if pressed || id == 116 {
            rgb(255, 255, 255)
        } else {
            p.ink
        };
        if pressed || id == 116 {
            pill(dc, area, scale(16), p.primary, p.primary);
        } else if selected {
            prismglass_display::rounded::paint_alpha(dc, area, scale(8), Some(p.accent), None, 39);
        }
        if focused {
            prismglass_display::rounded::paint(dc, area, scale(8), None, Some(p.accent));
        }
        if focused && id == 116 {
            pill(dc, inset(area, scale(2)), scale(12), p.primary, text);
        }
        if (130..=132).contains(&id) {
            let d = scale(WIDTHS[(id - 130) as usize]);
            let x = (area.right - d) / 2;
            let y = (area.bottom - d) / 2;
            pill(
                dc,
                RECT {
                    left: x,
                    top: y,
                    right: x + d,
                    bottom: y + d,
                },
                d,
                text,
                text,
            );
        } else {
            label(dc, area, scale(14), label_text, text);
        }
    }

    pub(super) fn paint_editor(&self, hwnd: HWND, dc: HDC, edit: &Edit) {
        let scale = self.scale(hwnd);
        let bounds = client(hwnd);
        let p = Palette::new(self.options.dark);
        let toolbar = Toolbar::new(hwnd);
        let bar = scale(toolbar.height());
        // Draw the editor surround once. The source image and marks below
        // stay fully opaque and never incorporate the desktop texture.
        if !self.paint_glass(hwnd, dc, bounds) {
            gdi::fill(dc, bounds, p.canvas);
            gdi::fill(
                dc,
                RECT {
                    bottom: bar,
                    ..bounds
                },
                p.bar,
            );
        }
        prismglass_display::rounded::paint_alpha(
            dc,
            RECT {
                top: bar - 1,
                bottom: bar,
                ..bounds
            },
            0,
            Some(p.ink),
            None,
            36,
        );
        for split in [228, 435, 551] {
            if split == 551 && toolbar.wrapped() {
                break;
            }
            let left = scale(toolbar.left + split);
            prismglass_display::rounded::paint_alpha(
                dc,
                RECT {
                    left,
                    top: scale(12),
                    right: left + 1,
                    bottom: scale(31),
                },
                0,
                Some(p.ink),
                None,
                39,
            );
        }
        let size = edit.pixels.dimensions();
        let area = fit(self.canvas(hwnd), size.0, size.1);
        edit.preview.draw(dc, area);
        if let Some(from) = edit.from {
            let Some(to) = self.image_point(hwnd, self.cursor, false) else {
                return;
            };
            if from == to {
                return;
            }
            let start = project(from, area, size);
            let end = project(to, area, size);
            let line = (edit.ink.width * (area.right - area.left) / size.0 as i32).max(1);
            let ink = if edit.tool == Tool::Mosaic {
                rgb(255, 255, 255)
            } else {
                color(edit.ink.color)
            };
            unsafe {
                let saved = SaveDC(dc);
                IntersectClipRect(dc, area.left, area.top, area.right, area.bottom);
                gdi::pen(dc, line, ink, || {
                    if edit.tool == Tool::Arrow {
                        let _ = MoveToEx(dc, start.x, start.y, None);
                        let _ = LineTo(dc, end.x, end.y);
                        for head in edit.ink.arrow_heads(from, to) {
                            let arrow = project(head, area, size);
                            let _ = MoveToEx(dc, end.x, end.y, None);
                            let _ = LineTo(dc, arrow.x, arrow.y);
                        }
                    } else {
                        let r = Region::between(start, end);
                        let _ = Rectangle(dc, r.left, r.top, r.right, r.bottom);
                    }
                });
                let _ = RestoreDC(dc, saved);
            }
        }
        if !self.status.is_empty() {
            gdi::caption(
                dc,
                RECT {
                    left: scale(16),
                    right: bounds.right - scale(16),
                    top: bounds.bottom - scale(42),
                    bottom: bounds.bottom - scale(10),
                },
                scale(13),
                &self.status,
                None,
                self.options.dark,
            );
        }
    }
}
