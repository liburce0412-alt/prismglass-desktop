//! Hit testing and drawing use the same projected positions for each card.
use super::*;

struct Controls {
    close: RECT,
    copy: RECT,
    open: RECT,
}

impl Ui {
    pub(super) fn paint_shelf_button(
        &self,
        draw: &DRAWITEMSTRUCT,
        label: &str,
        focus: bool,
    ) -> bool {
        if self.glass.borrow().is_none() {
            return false;
        }
        let dc = draw.hDC;
        let r = draw.rcItem;
        let scale = self.scale(draw.hwndItem);
        let d = r.bottom - r.top;
        // This HWND uses a color key. Clip before painting so the four corners
        // remain fully transparent and do not absorb any desktop pixels.
        let painted = unsafe {
            let mut point = [POINT::default()];
            if !LPtoDP(dc, &mut point).as_bool() {
                return false;
            }
            let origin = point[0];
            let clip = CreateRoundRectRgn(
                origin.x + r.left,
                origin.y + r.top,
                origin.x + r.right + 1,
                origin.y + r.bottom + 1,
                d,
                d,
            );
            if clip.is_invalid() {
                return false;
            }
            let saved = SaveDC(dc);
            let ok = saved != 0
                && ExtSelectClipRgn(dc, Some(clip), RGN_AND) != RGN_ERROR
                && self.paint_glass(draw.hwndItem, dc, r);
            if saved != 0 {
                let _ = RestoreDC(dc, saved);
            }
            let _ = DeleteObject(clip.into());
            ok
        };
        if painted {
            let p = markup::Palette::new(self.options.dark);
            if focus {
                prismglass_display::rounded::paint(dc, r, d / 2, None, Some(p.accent));
            }
            markup::label(dc, r, scale(14), label, p.ink);
        }
        painted
    }

    fn controls(&self, hwnd: HWND, card: RECT) -> Controls {
        let scale = self.scale(hwnd);
        let center = (card.left + card.right) / 2;
        let button = |x, y, w, h| RECT {
            left: x,
            top: y,
            right: x + scale(w),
            bottom: y + scale(h),
        };
        let row = card.bottom + scale(6);
        Controls {
            close: button(card.left + scale(3), card.top + scale(3), 20, 20),
            copy: button(center - scale(72), row, 69, 26),
            open: button(center + scale(3), row, 69, 26),
        }
    }

    pub(super) fn hover(&mut self, hwnd: HWND, point: Point) {
        let bounds = self.card_bounds(hwnd);
        let next = self
            .hovered
            .filter(|&index| {
                let Some(&card) = bounds.get(index) else {
                    return false;
                };
                let controls = self.controls(hwnd, card);
                contains(card, point)
                    || contains(
                        RECT {
                            left: controls.copy.left,
                            top: card.bottom,
                            right: controls.open.right,
                            bottom: controls.open.bottom,
                        },
                        point,
                    )
            })
            .or_else(|| bounds.iter().rposition(|rect| contains(*rect, point)));
        if self.hovered != next {
            self.hovered = next;
            repaint(hwnd);
        }
    }

    pub(super) fn hover_action(&self, hwnd: HWND, point: Point) -> Option<(usize, i32)> {
        let index = self.hovered?;
        let bounds = self.card_bounds(hwnd);
        let controls = self.controls(hwnd, *bounds.get(index)?);
        [(controls.close, 5), (controls.copy, 1), (controls.open, 2)]
            .into_iter()
            .find_map(|(rect, action)| contains(rect, point).then_some((index, action)))
    }

    fn paint_controls(&self, hwnd: HWND, dc: HDC, card: RECT) {
        let scale = self.scale(hwnd);
        let controls = self.controls(hwnd, card);
        let palette = markup::Palette::new(self.options.dark);
        let edge = palette.line;
        let paper = palette.bar;
        let ink = palette.ink;
        gdi::pill(dc, controls.close, scale(20), paper, edge);
        markup::label(dc, controls.close, scale(16), "×", ink);
        for (rect, title) in [(controls.copy, "复制"), (controls.open, "打开")] {
            let fill = if contains(rect, self.cursor) {
                palette.active
            } else {
                paper
            };
            gdi::pill(dc, rect, scale(26), fill, edge);
            markup::label(dc, rect, scale(12), title, ink);
        }
    }

    fn paint_card(&self, hwnd: HWND, dc: HDC, index: usize, rect: RECT) {
        let scale = self.scale(hwnd);
        let pressed = self.drag.as_ref().is_some_and(|d| d.index == index);
        let edge = if pressed {
            rgb(115, 175, 237)
        } else {
            rgb(255, 255, 255)
        };
        gdi::pill(dc, rect, scale(32), rgb(241, 243, 248), edge);
        if let Some((image, _, _)) = &self.thumbs[index] {
            let frame = RECT {
                left: rect.left + scale(4),
                top: rect.top + scale(4),
                right: rect.right - scale(4),
                bottom: rect.bottom - scale(4),
            };
            unsafe {
                let saved = SaveDC(dc);
                let clip = CreateRoundRectRgn(
                    frame.left,
                    frame.top,
                    frame.right + 1,
                    frame.bottom + 1,
                    scale(24),
                    scale(24),
                );
                if !clip.is_invalid() {
                    ExtSelectClipRgn(dc, Some(clip), RGN_AND);
                    let _ = DeleteObject(clip.into());
                }
                image.draw(dc, frame);
                let _ = RestoreDC(dc, saved);
            }
        }
        let x = (rect.left + rect.right) / 2;
        let metal = RECT {
            left: x - scale(4),
            right: x + scale(5),
            top: rect.top - scale(14),
            bottom: rect.top + scale(12),
        };
        gdi::pill(dc, metal, scale(7), rgb(201, 201, 201), rgb(157, 157, 157));
        gdi::pill(
            dc,
            RECT {
                left: metal.left + scale(1),
                right: x + scale(1),
                top: metal.top + scale(1),
                bottom: metal.bottom - scale(1),
            },
            scale(3),
            rgb(235, 235, 235),
            rgb(228, 228, 228),
        );
        gdi::pill(
            dc,
            RECT {
                left: x - scale(2),
                right: x + scale(3),
                top: rect.top - scale(6),
                bottom: rect.top - scale(4),
            },
            scale(2),
            rgb(116, 116, 116),
            rgb(126, 126, 126),
        );
    }

    pub(super) fn paint_line(&self, hwnd: HWND, dc: HDC) {
        let scale = self.scale(hwnd);
        let bounds = client(hwnd);
        let loads = self.positions();
        let (left, right) = self.anchors(hwnd);
        let y = scale(10);
        gdi::pen(dc, scale(2), rgb(224, 213, 201), || unsafe {
            let _ = MoveToEx(dc, 0, y, None);
            let _ = LineTo(dc, left, y);
            for step in 1..=90 {
                let x = f64::from(step) / 90.0;
                let _ = LineTo(
                    dc,
                    left + (f64::from(right - left) * x).round() as i32,
                    y + scale(rope_height(x, loads.iter().copied()).round() as i32),
                );
            }
            let _ = LineTo(dc, bounds.right, y);
        });
        let cards = self.card_bounds(hwnd);
        let top = self.drag.as_ref().map(|d| d.index).or(self.hovered);
        for (index, &rect) in cards.iter().enumerate() {
            if Some(index) != top {
                self.paint_card(hwnd, dc, index, rect);
            }
        }
        if let Some(index) = top.filter(|&i| i < cards.len()) {
            self.paint_card(hwnd, dc, index, cards[index]);
            if self.drag.is_none() {
                self.paint_controls(hwnd, dc, cards[index]);
            }
        }
        if (!self.hover_open || cards.is_empty()) && !self.status.is_empty() {
            let caption = RECT {
                left: scale(16),
                right: (bounds.right - scale(16)).min(scale(536)),
                top: bounds.bottom - scale(29),
                bottom: bounds.bottom - scale(2),
            };
            gdi::caption(
                dc,
                caption,
                scale(13),
                &self.status,
                None,
                self.options.dark,
            );
        }
    }
}
