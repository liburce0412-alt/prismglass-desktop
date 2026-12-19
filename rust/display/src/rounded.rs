//! Antialiased native controls over a GDI or sampled-glass background.
//! Each thread owns a bounded cache of tiny premultiplied nine-slice DIBs.
//! The window's size is never part of the key, so resizing needs no new DIB.
use std::{cell::RefCell, collections::VecDeque, mem::size_of, ptr::null_mut, slice};
use windows::Win32::{
    Foundation::{COLORREF, RECT},
    Graphics::Gdi::*,
};

const CAPACITY: usize = 40;
const MAX_CORNER: i32 = 128;
thread_local! {
    static TILES: RefCell<VecDeque<Tile>> = const { RefCell::new(VecDeque::new()) };
}

#[derive(Clone, Copy, PartialEq)]
struct Key {
    diameter: i32,
    fill: Option<COLORREF>,
    stroke: Option<(COLORREF, i32)>,
}

impl Key {
    fn corner(self) -> i32 {
        (self.diameter / 2).max(self.stroke.map_or(0, |(_, width)| width))
    }

    // Pixel centers are sampled on a 4 × 4 subpixel grid. The inner stroke
    // follows the same corner center; no unpremultiplied fringe remains.
    fn pixel(self, x: i32, y: i32) -> [u8; 4] {
        let radius = self.diameter * 4;
        let stroke = self.stroke.map_or(0, |(_, width)| width * 8);
        let mut sum = [0u32; 4];
        for j in [1, 3, 5, 7] {
            for i in [1, 3, 5, 7] {
                let (a, b) = (x * 8 + i, y * 8 + j);
                let dx = (radius - a).max(0);
                let dy = (radius - b).max(0);
                let square = dx * dx + dy * dy;
                if square > radius * radius {
                    continue;
                }
                let inner = (radius - stroke).max(0);
                let color = if a < stroke || b < stroke || square > inner * inner {
                    self.stroke.map(|(color, _)| color)
                } else {
                    self.fill
                };
                if let Some(COLORREF(value)) = color {
                    sum[0] += (value >> 16) & 255;
                    sum[1] += (value >> 8) & 255;
                    sum[2] += value & 255;
                    sum[3] += 255;
                }
            }
        }
        sum.map(|c| ((c + 8) / 16) as u8)
    }
}

struct Tile {
    key: Key,
    dc: HDC,
    bitmap: HBITMAP,
    previous: HGDIOBJ,
}

impl Tile {
    fn new(key: Key) -> Option<Self> {
        let pad = key.corner();
        let size = 2 * pad + 1;
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: size,
                biHeight: -size,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut data = null_mut();
        unsafe {
            let bitmap = CreateDIBSection(None, &info, DIB_RGB_COLORS, &mut data, None, 0).ok()?;
            let dc = CreateCompatibleDC(None);
            if dc.is_invalid() || data.is_null() {
                if !dc.is_invalid() {
                    let _ = DeleteDC(dc);
                }
                let _ = DeleteObject(bitmap.into());
                return None;
            }
            let pixels = slice::from_raw_parts_mut(data.cast::<[u8; 4]>(), (size * size) as usize);
            for y in 0..=pad {
                for x in 0..=pad {
                    let pixel = key.pixel(x, y);
                    for v in [y, size - 1 - y] {
                        for u in [x, size - 1 - x] {
                            pixels[(v * size + u) as usize] = pixel;
                        }
                    }
                }
            }
            let previous = SelectObject(dc, bitmap.into());
            if previous.is_invalid() {
                let _ = DeleteDC(dc);
                let _ = DeleteObject(bitmap.into());
                return None;
            }
            Some(Self {
                key,
                dc,
                bitmap,
                previous,
            })
        }
    }

    fn draw(&self, dc: HDC, r: RECT, opacity: u8) {
        let pad = self.key.corner();
        let axis = |start: i32, end: i32| {
            [
                (start, pad, 0, pad),
                (start + pad, end - start - 2 * pad, pad, 1),
                (end - pad, pad, pad + 1, pad),
            ]
        };
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: opacity,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };
        for (y, h, v, sh) in axis(r.top, r.bottom) {
            if h <= 0 {
                continue;
            }
            for (x, w, u, sw) in axis(r.left, r.right) {
                if w <= 0 || (self.key.fill.is_none() && u == pad && v == pad) {
                    continue;
                }
                unsafe {
                    let _ = AlphaBlend(dc, x, y, w, h, self.dc, u, v, sw, sh, blend);
                }
            }
        }
    }
}

impl Drop for Tile {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.dc, self.previous);
            let _ = DeleteObject(self.bitmap.into());
            let _ = DeleteDC(self.dc);
        }
    }
}

/// Paint an antialiased rounded rectangle with a one-pixel inner stroke.
/// All coordinates and the corner radius are physical pixels. The right
/// and bottom bounds are exclusive. Either color may be omitted.
pub fn paint(dc: HDC, bounds: RECT, radius: i32, fill: Option<COLORREF>, stroke: Option<COLORREF>) {
    paint_alpha(dc, bounds, radius, fill, stroke, 255);
}

/// Apply a translucent control face over the pixels already in the DC. Opacity
/// affects both the face and its thin outline, independently of edge coverage.
pub fn paint_alpha(
    dc: HDC,
    bounds: RECT,
    radius: i32,
    fill: Option<COLORREF>,
    stroke: Option<COLORREF>,
    opacity: u8,
) {
    draw(
        dc,
        bounds,
        radius,
        fill,
        stroke.map(|color| (color, 1)),
        opacity,
    );
}

/// As [paint], with the inner stroke width in physical pixels.
pub fn paint_stroked(
    dc: HDC,
    bounds: RECT,
    radius: i32,
    fill: Option<COLORREF>,
    stroke: Option<(COLORREF, i32)>,
) {
    draw(dc, bounds, radius, fill, stroke, 255);
}

fn draw(
    dc: HDC,
    bounds: RECT,
    radius: i32,
    fill: Option<COLORREF>,
    stroke: Option<(COLORREF, i32)>,
    opacity: u8,
) {
    let short = (bounds.right - bounds.left).min(bounds.bottom - bounds.top);
    if short < 1 || dc.is_invalid() || opacity == 0 {
        return;
    }
    let diameter = if short == 1 {
        0
    } else {
        radius.max(0).saturating_mul(2).min(short)
    };
    let stroke = stroke.filter(|(_, w)| *w > 0);
    if fill.is_none() && stroke.is_none() {
        return;
    }
    let (fill, stroke) = match stroke {
        Some((color, w)) if w > short / 2 => (Some(color), None),
        _ => (fill, stroke),
    };
    let key = Key {
        diameter,
        fill,
        stroke,
    };
    if key.corner() <= MAX_CORNER
        && TILES
            .try_with(|cache| {
                let Ok(mut cache) = cache.try_borrow_mut() else {
                    return false;
                };
                let tile = if let Some(index) = cache.iter().position(|tile| tile.key == key) {
                    cache.remove(index)
                } else {
                    Tile::new(key)
                };
                let Some(tile) = tile else {
                    return false;
                };
                tile.draw(dc, bounds, opacity);
                if cache.len() == CAPACITY {
                    cache.pop_back();
                }
                cache.push_front(tile);
                true
            })
            .unwrap_or(false)
    {
        return;
    }
    // Preserve native painting under resource pressure or for unusually
    // large shapes, without keeping oversized bitmaps in the control cache.
    // A faint overlay becoming fully opaque could hide its own label.
    if opacity < 128 {
        return;
    }
    unsafe {
        let saved = SaveDC(dc);
        let pen = stroke.map(|(color, w)| CreatePen(PS_SOLID, w, color));
        SelectObject(dc, pen.map_or_else(|| GetStockObject(NULL_PEN), Into::into));
        if let Some(color) = fill {
            SelectObject(dc, GetStockObject(DC_BRUSH));
            SetDCBrushColor(dc, color);
        } else {
            SelectObject(dc, GetStockObject(NULL_BRUSH));
        }
        let _ = RoundRect(
            dc,
            bounds.left,
            bounds.top,
            bounds.right,
            bounds.bottom,
            diameter,
            diameter,
        );
        let _ = RestoreDC(dc, saved);
        if let Some(pen) = pen {
            let _ = DeleteObject(pen.into());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tiles_have_premultiplied_edges_and_a_transparent_center_when_unfilled() {
        let key = Key {
            diameter: 21,
            fill: Some(COLORREF(0x0000ff)),
            stroke: None,
        };
        assert_eq!(key.pixel(0, 0), [0; 4]);
        assert_eq!(key.pixel(10, 10), [0, 0, 255, 255]);
        assert!((0..10).any(|x| {
            let [b, g, r, a] = key.pixel(x, 0);
            b == 0 && g == 0 && a == r && (1..255).contains(&a)
        }));
        let ring = Key {
            fill: None,
            stroke: Some((COLORREF(0x00ff00), 2)),
            ..key
        };
        assert_eq!(ring.pixel(10, 0), [0, 255, 0, 255]);
        assert_eq!(ring.pixel(10, 2), [0; 4]);
        assert_eq!(ring.pixel(10, 10), [0; 4]);
    }

    #[test]
    fn native_nine_slice_preserves_corners_and_exclusive_bounds() {
        let background = COLORREF(0x18304a);
        let accent = COLORREF(0xe49522);
        let base = Tile::new(Key {
            diameter: 64,
            fill: Some(background),
            stroke: None,
        })
        .unwrap();
        for (w, h) in [(33, 22), (21, 21), (31, 23), (22, 24), (1, 1)] {
            let r = RECT {
                left: 15,
                top: 18,
                right: 15 + w,
                bottom: 18 + h,
            };
            let mut clear = r;
            clear.right += 1;
            clear.bottom += 1;
            paint(base.dc, clear, 0, Some(background), None);
            paint(base.dc, r, 12, Some(accent), None);
            unsafe {
                assert_eq!(GetPixel(base.dc, 15 + w / 2, 18 + h / 2), accent, "{w}×{h}");
                assert_eq!(GetPixel(base.dc, r.right, 18 + h / 2), background);
                assert_eq!(GetPixel(base.dc, 15 + w / 2, r.bottom), background);
                if w > 1 {
                    assert_eq!(GetPixel(base.dc, 15, 18), background);
                    for y in 18..r.bottom {
                        assert_eq!(GetPixel(base.dc, 15 + w / 2, y), accent);
                    }
                }
            }
        }
    }

    #[test]
    fn translucent_faces_preserve_the_underlying_scene_and_reuse_the_tile() {
        let base = Tile::new(Key {
            diameter: 64,
            fill: Some(COLORREF(0)),
            stroke: None,
        })
        .unwrap();
        let r = RECT {
            left: 12,
            top: 16,
            right: 52,
            bottom: 48,
        };
        let white = Some(COLORREF(0xffffff));
        let center = || unsafe { GetPixel(base.dc, 32, 32) };
        paint_alpha(base.dc, r, 8, white, None, 0);
        assert_eq!(center(), COLORREF(0));
        paint_alpha(base.dc, r, 8, white, None, 64);
        assert_eq!(center(), COLORREF(0x404040));
        assert_eq!(unsafe { GetPixel(base.dc, r.left, r.top) }, COLORREF(0));
        let count = TILES.with_borrow(|cache| cache.len());
        paint_alpha(base.dc, r, 8, white, None, 128);
        assert_eq!(TILES.with_borrow(|cache| cache.len()), count);
        let c = center().0;
        assert!((159..=161).contains(&(c & 255)) && c == (c & 255) * 0x010101);
    }
}
