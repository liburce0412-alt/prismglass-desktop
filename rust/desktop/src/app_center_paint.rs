use std::{fs::File, path::Path};

use windows::Win32::{
    Foundation::{COLORREF, HWND, RECT},
    Graphics::Gdi::*,
};
use windows::core::w;

use crate::{Result, startup::Theme};

pub type Color = [u8; 3];

#[derive(Clone, Copy)]
pub(crate) enum Face {
    Control,
    Disabled,
    Hover,
    Selected,
    Primary,
}

impl Face {
    pub(crate) fn button(disabled: bool, pressed: bool, primary: bool) -> Self {
        if disabled {
            Self::Disabled
        } else if pressed {
            Self::Selected
        } else if primary {
            Self::Primary
        } else {
            Self::Control
        }
    }
}

pub struct Palette {
    theme: Theme,
    pub top: Color,
    pub bottom: Color,
    pub panel: Color,
    pub edit: Color,
    pub line: Color,
    pub ink: Color,
    pub soft: Color,
    pub accent: Color,
    pub hover: Color,
    pub shade: Color,
    pub dialog: Color,
}

impl Palette {
    pub fn new(theme: Theme) -> Self {
        match theme {
            Theme::Sky => Self {
                theme,
                top: [241, 248, 255],
                bottom: [215, 231, 249],
                panel: [230, 240, 252],
                edit: [229, 239, 252],
                line: [180, 201, 226],
                ink: [22, 44, 73],
                soft: [52, 73, 104],
                accent: [20, 95, 197],
                hover: [211, 230, 251],
                shade: [164, 187, 216],
                dialog: [242, 248, 255],
            },
            Theme::Astro => Self {
                theme,
                top: [48, 57, 73],
                bottom: [89, 101, 120],
                panel: [57, 69, 87],
                edit: [61, 73, 91],
                line: [105, 120, 141],
                ink: [242, 246, 255],
                soft: [194, 205, 225],
                accent: [149, 204, 255],
                hover: [78, 93, 114],
                shade: [36, 45, 60],
                dialog: [67, 81, 102],
            },
        }
    }

    /// Paint directly over the sampled scene, including when a native child
    /// supplies its own DC. The focus ring stays independent of the tint.
    pub(crate) fn face(&self, dc: HDC, r: RECT, radius: i32, style: Face, focused: bool) -> Color {
        let sky = self.theme == Theme::Sky;
        let (color, opacity, ink) = match style {
            Face::Primary => (self.accent, 255, if sky { [255; 3] } else { [10, 34, 61] }),
            Face::Selected => (self.accent, if sky { 53 } else { 57 }, self.ink),
            Face::Hover => (self.accent, 32, self.ink),
            Face::Control | Face::Disabled => {
                let (tone, amount) = if sky {
                    ([255; 3], 41)
                } else {
                    ([199, 224, 255], 26)
                };
                if matches!(style, Face::Disabled) {
                    (tone, amount / 2, self.soft)
                } else {
                    (tone, amount, self.ink)
                }
            }
        };
        prismglass_display::rounded::paint_alpha(dc, r, radius, Some(rgb(color)), None, opacity);
        if focused {
            let edge = if matches!(style, Face::Primary) {
                ink
            } else {
                self.accent
            };
            prismglass_display::rounded::paint_stroked(dc, r, radius, None, Some((rgb(edge), 2)));
        }
        ink
    }

    /// A standard Windows Edit paints opaque glyph cells. Give the child and
    /// its rounded padding one matching colour derived from the local glass.
    pub(crate) fn field(&self, glass: Option<&GlassBackdrop>, bounds: RECT) -> Color {
        let Some(image) = glass else { return self.edit };
        let base = image.average(bounds);
        match self.theme {
            Theme::Sky => mix(base, [255; 3], 0.32),
            Theme::Astro => mix(base, [9, 21, 39], 0.22),
        }
    }

    pub(crate) fn edit_brush(&self, dc: HDC, field: Color) -> isize {
        unsafe {
            SetTextColor(dc, rgb(self.ink));
            SetBkColor(dc, rgb(field));
            SetDCBrushColor(dc, rgb(field));
            GetStockObject(DC_BRUSH).0 as isize
        }
    }
}

pub fn rgb([r, g, b]: Color) -> COLORREF {
    COLORREF(u32::from(r) | u32::from(g) << 8 | u32::from(b) << 16)
}

pub fn rect(x: i32, y: i32, width: i32, height: i32) -> RECT {
    RECT {
        left: x,
        top: y,
        right: x + width,
        bottom: y + height,
    }
}

pub fn inset(r: RECT, margin: i32) -> RECT {
    RECT {
        left: r.left + margin,
        top: r.top + margin,
        right: r.right - margin,
        bottom: r.bottom - margin,
    }
}

pub struct Brush(pub HBRUSH);
impl Brush {
    pub fn new(color: Color) -> Self {
        Self(unsafe { CreateSolidBrush(rgb(color)) })
    }
}
impl Drop for Brush {
    fn drop(&mut self) {
        unsafe {
            let _ = DeleteObject(self.0.into());
        }
    }
}

pub struct Font(pub HFONT);
impl Font {
    pub fn new(height: i32, semibold: bool) -> Self {
        let weight = if semibold { FW_SEMIBOLD } else { FW_NORMAL };
        Self(unsafe {
            CreateFontW(
                -height.max(8),
                0,
                0,
                0,
                weight.0 as i32,
                0,
                0,
                0,
                DEFAULT_CHARSET,
                OUT_DEFAULT_PRECIS,
                CLIP_DEFAULT_PRECIS,
                CLEARTYPE_QUALITY,
                DEFAULT_PITCH.0 as u32,
                w!("Segoe UI"),
            )
        })
    }
}
impl Drop for Font {
    fn drop(&mut self) {
        unsafe {
            let _ = DeleteObject(self.0.into());
        }
    }
}

pub fn fill(dc: HDC, bounds: RECT, color: Color) {
    unsafe {
        FillRect(dc, &bounds, Brush::new(color).0);
    }
}

pub fn gradient(dc: HDC, bounds: RECT, top: Color, bottom: Color) {
    let vertex = |x, y, [r, g, b]: Color| TRIVERTEX {
        x,
        y,
        Red: u16::from(r) << 8,
        Green: u16::from(g) << 8,
        Blue: u16::from(b) << 8,
        Alpha: 0,
    };
    let vertices = [
        vertex(bounds.left, bounds.top, top),
        vertex(bounds.right, bounds.bottom, bottom),
    ];
    let pair = GRADIENT_RECT {
        UpperLeft: 0,
        LowerRight: 1,
    };
    if !unsafe {
        GradientFill(
            dc,
            &vertices,
            (&raw const pair).cast(),
            1,
            GRADIENT_FILL_RECT_V,
        )
        .as_bool()
    } {
        fill(dc, bounds, top);
    }
}

pub fn mix(top: Color, bottom: Color, amount: f32) -> Color {
    let amount = amount.clamp(0., 1.);
    std::array::from_fn(|index| {
        (f32::from(top[index]) * (1. - amount) + f32::from(bottom[index]) * amount).round() as u8
    })
}

struct Raster {
    dc: HDC,
    bitmap: HBITMAP,
    previous: HGDIOBJ,
    pixels: *mut u32,
    dimensions: [usize; 2],
}

pub(crate) struct GlassBackdrop(Raster);

impl GlassBackdrop {
    pub(crate) fn sample_bounds(&self, area: RECT, size: [i32; 2]) -> RECT {
        let axis = |v: i32, i: usize| {
            (i64::from(v) * self.0.dimensions[i] as i64 / i64::from(size[i].max(1))) as i32
        };
        RECT {
            left: axis(area.left, 0),
            top: axis(area.top, 1),
            right: axis(area.right, 0),
            bottom: axis(area.bottom, 1),
        }
    }

    fn average(&self, bounds: RECT) -> Color {
        let [width, height] = self.0.dimensions;
        let axis = |start: i32, end: i32, limit: usize| {
            [1, 3, 5].map(|t| (start + (end - start) * t / 6).clamp(0, limit as i32 - 1) as usize)
        };
        let columns = axis(bounds.left, bounds.right, width);
        let mut sums = [0u32; 3];
        for y in axis(bounds.top, bounds.bottom, height) {
            for x in columns {
                // This DIB is an immutable source after new(). Its dimensions
                // were checked at upload, and both sample axes are clamped.
                let pixel = unsafe { *self.0.pixels.add(y * width + x) };
                for (sum, shift) in sums.iter_mut().zip([16, 8, 0]) {
                    *sum += (pixel >> shift) & 255;
                }
            }
        }
        sums.map(|sum| ((sum + 4) / 9) as u8)
    }

    pub(crate) fn new(width: i32, height: i32, bgra: &[u8]) -> Option<Self> {
        if width <= 0 || height <= 0 || bgra.len() != width as usize * height as usize * 4 {
            return None;
        }
        let surface = Raster::new(HDC::default(), width, height)?;
        unsafe {
            std::ptr::copy_nonoverlapping(bgra.as_ptr(), surface.pixels.cast::<u8>(), bgra.len());
        }
        Some(Self(surface))
    }

    /// During a native resize the glass frame may be one tick behind the
    /// client. Keep a single transform even when painting a clipped child.
    pub(crate) fn paint_viewport(&self, dc: HDC, bounds: RECT) {
        let [sw, sh] = self.0.dimensions.map(|v| v as i32);
        let (w, h) = (bounds.right - bounds.left, bounds.bottom - bounds.top);
        if (w, h) == (sw, sh) {
            self.paint(dc, bounds, 0, 0);
        } else if w > 0 && h > 0 {
            unsafe {
                let saved = SaveDC(dc);
                SetStretchBltMode(dc, HALFTONE);
                let _ = StretchBlt(
                    dc,
                    bounds.left,
                    bounds.top,
                    w,
                    h,
                    Some(self.0.dc),
                    0,
                    0,
                    sw,
                    sh,
                    SRCCOPY,
                );
                let _ = RestoreDC(dc, saved);
            }
        }
    }

    /// Match the window's stretch transform exactly, including its sampling
    /// origin. A separate stretch per child would leave seams at tile edges.
    pub(crate) fn paint_child(&self, dc: HDC, bounds: RECT, source: RECT, size: [i32; 2]) {
        if size == self.0.dimensions.map(|n| n as i32) {
            self.paint(dc, bounds, source.left, source.top);
            return;
        }
        let x = bounds.left - source.left;
        let y = bounds.top - source.top;
        unsafe {
            let saved = SaveDC(dc);
            if saved == 0 {
                return;
            }
            IntersectClipRect(dc, bounds.left, bounds.top, bounds.right, bounds.bottom);
            self.paint_viewport(dc, RECT {
                left: x, top: y, right: x + size[0], bottom: y + size[1],
            });
            let _ = RestoreDC(dc, saved);
        }
    }

    pub(crate) fn paint(&self, dc: HDC, bounds: RECT, source_x: i32, source_y: i32) {
        unsafe {
            let _ = BitBlt(
                dc,
                bounds.left,
                bounds.top,
                bounds.right - bounds.left,
                bounds.bottom - bounds.top,
                Some(self.0.dc),
                source_x,
                source_y,
                SRCCOPY,
            );
        }
    }
}

impl Raster {
    fn new(template: HDC, width: i32, height: i32) -> Option<Self> {
        unsafe {
            let dc = CreateCompatibleDC(Some(template));
            if dc.is_invalid() {
                return None;
            }
            let info = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: width,
                    biHeight: -height,
                    biPlanes: 1,
                    biBitCount: 32,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut pixels = std::ptr::null_mut();
            let Ok(bitmap) =
                CreateDIBSection(Some(dc), &info, DIB_RGB_COLORS, &mut pixels, None, 0)
            else {
                let _ = DeleteDC(dc);
                return None;
            };
            let previous = SelectObject(dc, bitmap.into());
            Some(Self {
                dc,
                bitmap,
                previous,
                pixels: pixels.cast(),
                dimensions: [width as usize, height as usize],
            })
        }
    }

    fn interpolate(&mut self, from: &Self) {
        let [src_w, src_h] = from.dimensions;
        let [dst_w, dst_h] = self.dimensions;
        let (input, output) = unsafe {
            let _ = GdiFlush();
            (
                std::slice::from_raw_parts(from.pixels, src_w * src_h),
                std::slice::from_raw_parts_mut(self.pixels, dst_w * dst_h),
            )
        };
        let sample = |length: usize, count: usize| {
            (0..length)
                .map(|index| {
                    let at = index * (count - 1) * 256 / (length - 1).max(1);
                    (at / 256, (at / 256 + 1).min(count - 1), (at % 256) as u32)
                })
                .collect::<Vec<_>>()
        };
        let mix = |one: u32, two: u32, amount: u32| (one * (256 - amount) + two * amount) >> 8;
        let x_axis = sample(dst_w, src_w);
        for (row, (upper, lower, vertical)) in
            output.chunks_exact_mut(dst_w).zip(sample(dst_h, src_h))
        {
            let top = &input[upper * src_w..][..src_w];
            let bottom = &input[lower * src_w..][..src_w];
            for (pixel, &(left, right, horizontal)) in row.iter_mut().zip(&x_axis) {
                *pixel = [0, 8, 16].into_iter().fold(0, |output, shift| {
                    let byte = |value: u32| (value >> shift) & 255;
                    let one = mix(byte(top[left]), byte(top[right]), horizontal);
                    let two = mix(byte(bottom[left]), byte(bottom[right]), horizontal);
                    output | (mix(one, two, vertical) << shift)
                });
            }
        }
    }
}

impl Drop for Raster {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.dc, self.previous);
            let _ = DeleteObject(self.bitmap.into());
            let _ = DeleteDC(self.dc);
        }
    }
}

pub fn softened(dc: HDC, bounds: RECT, paint: impl FnOnce(HDC)) {
    let width = bounds.right - bounds.left;
    let height = bounds.bottom - bounds.top;
    let (small_width, small_height) = ((width / 18).max(1), (height / 18).max(1));
    let Some(mut full) = Raster::new(dc, width, height) else {
        return;
    };
    let Some(small) = Raster::new(dc, small_width, small_height) else {
        return;
    };
    unsafe {
        let _ = SetViewportOrgEx(full.dc, -bounds.left, -bounds.top, None);
        paint(full.dc);
        let _ = SetViewportOrgEx(full.dc, 0, 0, None);
        SetStretchBltMode(small.dc, HALFTONE);
        if !StretchBlt(
            small.dc,
            0,
            0,
            small_width,
            small_height,
            Some(full.dc),
            0,
            0,
            width,
            height,
            SRCCOPY,
        )
        .as_bool()
        {
            return;
        }
        full.interpolate(&small);
        let _ = AlphaBlend(
            dc,
            bounds.left,
            bounds.top,
            width,
            height,
            full.dc,
            0,
            0,
            width,
            height,
            BLENDFUNCTION {
                BlendOp: AC_SRC_OVER as u8,
                BlendFlags: 0,
                SourceConstantAlpha: 84,
                AlphaFormat: 0,
            },
        );
    }
}

pub fn round(dc: HDC, r: RECT, radius: i32, fill_color: Color, outline: Option<Color>) {
    prismglass_display::rounded::paint(dc, r, radius, Some(rgb(fill_color)), outline.map(rgb));
}

pub fn label(
    dc: HDC,
    mut r: RECT,
    value: &str,
    color: Color,
    size: i32,
    bold: bool,
    align: DRAW_TEXT_FORMAT,
) {
    let font = Font::new(size, bold);
    let mut text: Vec<_> = value.encode_utf16().collect();
    if text.is_empty() {
        return;
    }
    unsafe {
        let before = SelectObject(dc, font.0.into());
        SetBkMode(dc, TRANSPARENT);
        SetTextColor(dc, rgb(color));
        DrawTextW(
            dc,
            &mut text,
            &mut r,
            DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX | align,
        );
        SelectObject(dc, before);
    }
}

pub fn glow(dc: HDC, r: RECT, phase: u32, tone: Color) {
    // The original Astro surface uses sparse points spaced across the glass.
    let width = (r.right - r.left).max(1);
    let height = (r.bottom - r.top).max(1);
    for index in 1..=43_u32 {
        let x = (index.wrapping_mul(493) + phase) as i32 % width + r.left;
        let y = (index.wrapping_mul(307) + phase) as i32 % height + r.top;
        if index % 7 == 0 {
            round(
                dc,
                rect(x - 1, y - 1, 5, 5),
                3,
                [tone[0] / 2, tone[1] / 2, tone[2] / 2],
                None,
            );
        }
        let _ = unsafe { SetPixel(dc, x, y, rgb(tone)) };
    }
}

pub fn capture(window: HWND, path: &Path) -> Result<()> {
    capture_surface(window, path, false)
}

#[cfg(test)]
pub fn capture_children(window: HWND, path: &Path) -> Result<()> {
    capture_surface(window, path, true)
}

fn capture_surface(window: HWND, path: &Path, children: bool) -> Result<()> {
    use windows::Win32::{
        Foundation::{LPARAM, WPARAM},
        UI::WindowsAndMessaging::{
            GetClientRect, PRF_CHILDREN, PRF_CLIENT, PRF_ERASEBKGND, SendMessageW, WM_PRINT,
            WM_PRINTCLIENT,
        },
    };
    let mut bounds = RECT::default();
    unsafe {
        GetClientRect(window, &mut bounds)?;
    }
    let [width, height] = [bounds.right, bounds.bottom];
    if !(1..=8192).contains(&width) || !(1..=8192).contains(&height) {
        return Err("应用中心窗口没有可捕获的客户区。".into());
    }
    unsafe {
        let dc = CreateCompatibleDC(None);
        if dc.is_invalid() {
            return Err("无法建立测试画布。".into());
        }
        let result = (|| -> Result<Vec<u8>> {
            let info = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: width,
                    biHeight: -height,
                    biPlanes: 1,
                    biBitCount: 32,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut bits = std::ptr::null_mut();
            let bitmap = CreateDIBSection(Some(dc), &info, DIB_RGB_COLORS, &mut bits, None, 0)?;
            let before = SelectObject(dc, bitmap.into());
            let region = CreateRectRgn(0, 0, width, height);
            if GetWindowRgn(window, region) != RGN_ERROR {
                SelectClipRgn(dc, Some(region));
            }
            let _ = DeleteObject(region.into());
            let _ = RedrawWindow(
                Some(window),
                None,
                None,
                RDW_INVALIDATE | RDW_ALLCHILDREN | RDW_UPDATENOW,
            );
            let (message, flags) = if children {
                (WM_PRINT, PRF_CLIENT | PRF_CHILDREN | PRF_ERASEBKGND)
            } else {
                (WM_PRINTCLIENT, 0)
            };
            SendMessageW(
                window,
                message,
                Some(WPARAM(dc.0 as usize)),
                Some(LPARAM(flags as isize)),
            );
            let _ = GdiFlush();
            let bytes =
                std::slice::from_raw_parts(bits.cast::<u8>(), width as usize * height as usize * 4);
            let pixels: Vec<_> = bytes
                .chunks_exact(4)
                .flat_map(|bgra| [bgra[2], bgra[1], bgra[0]])
                .collect();
            SelectObject(dc, before);
            let _ = DeleteObject(bitmap.into());
            if pixels.iter().all(|&channel| channel == 0) {
                return Err("Windows 未返回应用中心的实际窗口画面。".into());
            }
            Ok(pixels)
        })();
        let _ = DeleteDC(dc);
        let pixels = result?;
        let mut encoder = png::Encoder::new(File::create(path)?, width as u32, height as u32);
        encoder.set_color(png::ColorType::Rgb);
        encoder.set_depth(png::BitDepth::Eight);
        encoder.write_header()?.write_image_data(&pixels)?;
    }
    Ok(())
}
