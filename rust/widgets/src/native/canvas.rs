use std::{
    ffi::c_void,
    io,
    ptr::{null, null_mut},
    slice,
};

use windows::{
    Win32::{
        Foundation::{COLORREF, POINT, RECT},
        Graphics::{Gdi::*, Imaging::*},
        System::Com::{
            CLSCTX_INPROC_SERVER, CoCreateInstance,
            StructuredStorage::{PROPVARIANT, PropVariantClear, PropVariantToUInt16WithDefault},
        },
    },
    core::{Interface, w},
};

pub(super) type Color = (u8, u8, u8);

pub(super) const TEXT: Color = (246, 248, 255);
pub(super) const MUTED: Color = (185, 203, 230);
pub(super) const BLUE: Color = (153, 207, 255);
pub(super) const WARM: Color = (255, 215, 166);
pub(super) const GREEN: Color = (157, 225, 193);

pub(super) fn pixel_bitmap(
    dc: Option<HDC>,
    width: i32,
    height: i32,
    pixels: &mut *mut c_void,
) -> windows::core::Result<HBITMAP> {
    let info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: width,
            biHeight: -height,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    unsafe { CreateDIBSection(dc, &info, DIB_RGB_COLORS, pixels, None, 0) }
}

pub(super) fn mix(a: Color, b: Color, t: f64) -> Color {
    let t = t.clamp(0.0, 1.0);
    let c = |i: u8, j: u8| (f64::from(i) * (1.0 - t) + f64::from(j) * t).round() as u8;
    (c(a.0, b.0), c(a.1, b.1), c(a.2, b.2))
}

pub(super) fn rgb(c: Color) -> COLORREF {
    COLORREF(u32::from(c.0) | u32::from(c.1) << 8 | u32::from(c.2) << 16)
}

pub(super) fn error(value: impl std::fmt::Display) -> io::Error {
    io::Error::other(value.to_string())
}

pub(super) struct Canvas {
    dc: HDC,
    scale_x: f64,
    scale_y: f64,
}

impl Canvas {
    pub(super) fn new(dc: HDC, width: i32, height: i32, unit: (i32, i32)) -> Self {
        Self {
            dc,
            scale_x: f64::from(width) / f64::from(unit.0),
            scale_y: f64::from(height) / f64::from(unit.1),
        }
    }
    fn x(&self, value: f64) -> i32 {
        (value * self.scale_x).round() as i32
    }
    fn y(&self, value: f64) -> i32 {
        (value * self.scale_y).round() as i32
    }
    pub(super) fn device(&self, width: f64, height: f64) -> (HDC, RECT) {
        (
            self.dc,
            RECT {
                left: 0,
                top: 0,
                right: self.x(width),
                bottom: self.y(height),
            },
        )
    }
    fn point(&self, value: (f64, f64)) -> POINT {
        POINT {
            x: self.x(value.0),
            y: self.y(value.1),
        }
    }

    pub(super) fn projected(
        &self,
        offset: (f64, f64),
        scale: (f64, f64),
        draw: impl FnOnce(&Self),
    ) {
        let nested = Self {
            dc: self.dc,
            scale_x: self.scale_x * scale.0,
            scale_y: self.scale_y * scale.1,
        };
        let saved = unsafe { SaveDC(self.dc) };
        unsafe {
            let _ = OffsetViewportOrgEx(self.dc, self.x(offset.0), self.y(offset.1), None);
        }
        draw(&nested);
        unsafe {
            let _ = RestoreDC(self.dc, saved);
        }
    }

    pub(super) fn fill(&self, x: f64, y: f64, w: f64, h: f64, color: Color) {
        let r = RECT {
            left: self.x(x),
            top: self.y(y),
            right: self.x(x + w),
            bottom: self.y(y + h),
        };
        unsafe {
            let b = CreateSolidBrush(rgb(color));
            FillRect(self.dc, &r, b);
            let _ = DeleteObject(b.into());
        }
    }

    fn shape(&self, fill: Option<Color>, stroke: Option<(Color, f64)>, draw: impl FnOnce()) {
        unsafe {
            let brush = fill.map(|c| CreateSolidBrush(rgb(c)));
            let pen = stroke.map(|(c, w)| CreatePen(PS_SOLID, self.x(w).max(1), rgb(c)));
            let old_brush = SelectObject(
                self.dc,
                brush.map_or_else(|| GetStockObject(NULL_BRUSH), Into::into),
            );
            let old_pen = SelectObject(
                self.dc,
                pen.map_or_else(|| GetStockObject(NULL_PEN), Into::into),
            );
            draw();
            SelectObject(self.dc, old_brush);
            SelectObject(self.dc, old_pen);
            if let Some(brush) = brush {
                let _ = DeleteObject(brush.into());
            }
            if let Some(pen) = pen {
                let _ = DeleteObject(pen.into());
            }
        }
    }

    pub(super) fn round(
        &self,
        rect: (f64, f64, f64, f64),
        r: f64,
        fill: Option<Color>,
        edge: Option<Color>,
    ) {
        let (x, y, w, h) = rect;
        let bounds = RECT {
            left: self.x(x),
            top: self.y(y),
            right: self.x(x + w),
            bottom: self.y(y + h),
        };
        prismglass_display::rounded::paint_stroked(
            self.dc,
            bounds,
            self.x(r),
            fill.map(rgb),
            edge.map(|c| (rgb(c), self.x(1.).max(1))),
        );
    }

    pub(super) fn wash(
        &self,
        (x, y, width, height): (f64, f64, f64, f64),
        radius: f64,
        (color, alpha): (Color, u8),
    ) {
        let bounds = RECT {
            left: self.x(x),
            top: self.y(y),
            right: self.x(x + width),
            bottom: self.y(y + height),
        };
        prismglass_display::rounded::paint_alpha(
            self.dc,
            bounds,
            self.x(radius),
            Some(rgb(color)),
            None,
            alpha,
        );
    }

    pub(super) fn ellipse(
        &self,
        center: (f64, f64),
        radius: (f64, f64),
        fill: Option<Color>,
        edge: Option<Color>,
    ) {
        let (x, y) = center;
        let (w, h) = radius;
        if w == h && w <= 64. {
            self.round((x - w, y - h, w * 2., h * 2.), w.ceil(), fill, edge);
            return;
        }
        self.shape(fill, edge.map(|c| (c, 1.0)), || unsafe {
            let _ = Ellipse(
                self.dc,
                self.x(x - w),
                self.y(y - h),
                self.x(x + w),
                self.y(y + h),
            );
        });
    }

    pub(super) fn line(&self, points: &[(f64, f64)], width: f64, color: Color) {
        let points: Vec<_> = points.iter().map(|&p| self.point(p)).collect();
        self.shape(None, Some((color, width)), || unsafe {
            let _ = Polyline(self.dc, &points);
        });
    }

    pub(super) fn polygon(&self, points: &[(f64, f64)], fill: Color, edge: Option<Color>) {
        let points: Vec<_> = points.iter().map(|&p| self.point(p)).collect();
        self.shape(Some(fill), edge.map(|c| (c, 1.0)), || unsafe {
            let _ = Polygon(self.dc, &points);
        });
    }

    pub(super) fn text(
        &self,
        x: f64,
        y: f64,
        width: f64,
        size: f64,
        value: &str,
        color: Color,
        center: bool,
    ) {
        self.typeset(
            (x, y, width, size),
            value,
            color,
            center,
            (w!("Microsoft YaHei UI"), FW_SEMIBOLD),
        );
    }

    pub(super) fn display(
        &self,
        bounds: (f64, f64, f64, f64),
        value: &str,
        color: Color,
        center: bool,
    ) {
        self.typeset(
            bounds,
            value,
            color,
            center,
            (w!("Segoe UI Light"), FW_LIGHT),
        );
    }

    pub(super) fn icon(&self, x: f64, y: f64, glyph: &str, color: Color) {
        self.typeset(
            (x, y, 18., 14.),
            glyph,
            color,
            true,
            (w!("Segoe MDL2 Assets"), FW_NORMAL),
        );
    }

    fn typeset(
        &self,
        (x, y, width, size): (f64, f64, f64, f64),
        value: &str,
        color: Color,
        center: bool,
        (family, weight): (windows::core::PCWSTR, FONT_WEIGHT),
    ) {
        // DrawTextW probes the buffer even for a zero character count.
        // An empty Rust Vec has no readable first character.
        if value.is_empty() || width <= 0. || size <= 0. {
            return;
        }
        let mut text: Vec<_> = value.encode_utf16().take(220).collect();
        let mut rect = RECT {
            left: self.x(x),
            top: self.y(y),
            right: self.x(x + width),
            bottom: self.y(y + size * 1.65),
        };
        unsafe {
            let font = CreateFontW(
                -self.y(size),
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
                ANTIALIASED_QUALITY,
                DEFAULT_PITCH.0 as u32,
                family,
            );
            let old = SelectObject(self.dc, font.into());
            SetBkMode(self.dc, TRANSPARENT);
            SetTextColor(self.dc, rgb(color));
            DrawTextW(
                self.dc,
                &mut text,
                &mut rect,
                DT_SINGLELINE
                    | DT_NOPREFIX
                    | DT_END_ELLIPSIS
                    | if center { DT_CENTER } else { DT_LEFT },
            );
            SelectObject(self.dc, old);
            let _ = DeleteObject(font.into());
        }
    }

    pub(super) fn button(&self, x: f64, y: f64, w: f64, h: f64, label: &str) {
        self.round(
            (x, y, w, h),
            10.0,
            Some((65, 86, 122)),
            Some((129, 152, 182)),
        );
        self.text(
            x + 4.0,
            y + (h - 14.0) * 0.5,
            w - 8.0,
            12.0,
            label,
            TEXT,
            true,
        );
    }

    pub(super) fn image(&self, image: &Raster, rect: (f64, f64, f64, f64), alpha: u8) {
        let (x, y, w, h) = rect;
        let factor = (w / f64::from(image.width)).min(h / f64::from(image.height));
        let (iw, ih) = (
            f64::from(image.width) * factor,
            f64::from(image.height) * factor,
        );
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: alpha,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };
        unsafe {
            let _ = AlphaBlend(
                self.dc,
                self.x(x + (w - iw) * 0.5),
                self.y(y + (h - ih) * 0.5),
                self.x(iw),
                self.y(ih),
                image.dc,
                0,
                0,
                image.width,
                image.height,
                blend,
            );
        }
    }
}

pub(super) struct Raster {
    pub(super) width: i32,
    pub(super) height: i32,
    dc: HDC,
    bitmap: HBITMAP,
    old: HGDIOBJ,
    bytes: *mut u8,
}

impl Raster {
    pub(super) fn backdrop(width: i32, height: i32, bgra: &[u8]) -> io::Result<Self> {
        let mut image = Self::empty(width, height)?;
        image.pixels().copy_from_slice(bgra);
        Ok(image)
    }

    /// Native EDIT and LISTBOX controls request a persistent brush. Keep their
    /// background in parent coordinates, including the original optical sample.
    pub(super) fn field_brush(&self, ((r, g, b), opacity): (Color, u8)) -> io::Result<HBRUSH> {
        let field = Self::empty(self.width, self.height)?;
        self.paint_at(field.dc, 0, 0, self.width, self.height);
        let mut sample = Self::empty(1, 1)?;
        sample.pixels().copy_from_slice(&[b, g, r, 255]);
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: opacity,
            AlphaFormat: 0,
        };
        unsafe {
            AlphaBlend(
                field.dc,
                0,
                0,
                self.width,
                self.height,
                sample.dc,
                0,
                0,
                1,
                1,
                blend,
            )
            .ok()
            .map_err(error)?;
            SelectObject(field.dc, field.old);
            let brush = CreatePatternBrush(field.bitmap);
            if brush.is_invalid() {
                return Err(io::Error::last_os_error());
            }
            Ok(brush)
        }
    }

    pub(super) fn paint_at(&self, dc: HDC, x: i32, y: i32, width: i32, height: i32) {
        unsafe {
            let _ = BitBlt(dc, 0, 0, width, height, Some(self.dc), x, y, SRCCOPY);
        }
    }

    pub(super) fn premultiplied_bgra(&self) -> &[u8] {
        unsafe { slice::from_raw_parts(self.bytes, (self.width * self.height * 4) as usize) }
    }

    fn empty(width: i32, height: i32) -> io::Result<Self> {
        let mut address: *mut c_void = null_mut();
        unsafe {
            let bitmap = pixel_bitmap(None, width, height, &mut address).map_err(error)?;
            let dc = CreateCompatibleDC(None);
            if dc.is_invalid() || address.is_null() {
                let _ = DeleteObject(bitmap.into());
                if !dc.is_invalid() {
                    let _ = DeleteDC(dc);
                }
                return Err(io::Error::last_os_error());
            }
            let old = SelectObject(dc, bitmap.into());
            let bytes = address.cast();
            Ok(Self {
                width,
                height,
                dc,
                bitmap,
                old,
                bytes,
            })
        }
    }

    fn pixels(&mut self) -> &mut [u8] {
        // SAFETY: the bitmap DIB owns this contiguous, exclusively borrowed BGRA section.
        unsafe {
            let _ = GdiFlush();
            slice::from_raw_parts_mut(self.bytes, (self.width * self.height * 4) as usize)
        }
    }

    pub(super) fn decode(bytes: &[u8], limit: u32) -> io::Result<Self> {
        Self::decode_part(bytes, limit, None)
    }

    pub(super) fn garden(index: i32) -> io::Result<Self> {
        Self::decode_part(
            include_bytes!("../../../desktop/assets/garden-atlas.png"),
            218,
            Some(WICRect {
                X: index % 12 * 184,
                Y: index / 12 * 218,
                Width: 184,
                Height: 218,
            }),
        )
    }

    fn decode_part(bytes: &[u8], limit: u32, area: Option<WICRect>) -> io::Result<Self> {
        unsafe {
            let factory: IWICImagingFactory =
                CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)
                    .map_err(error)?;
            let stream = factory.CreateStream().map_err(error)?;
            stream.InitializeFromMemory(bytes).map_err(error)?;
            let decoder = factory
                .CreateDecoderFromStream(&stream, null(), WICDecodeMetadataCacheOnLoad)
                .map_err(error)?;
            let frame = decoder.GetFrame(0).map_err(error)?;
            let mut source: IWICBitmapSource = frame.cast().map_err(error)?;
            let mut width = 0;
            let mut height = 0;
            frame.GetSize(&mut width, &mut height).map_err(error)?;
            if let Some(area) = area {
                let clip = factory.CreateBitmapClipper().map_err(error)?;
                clip.Initialize(&source, &area).map_err(error)?;
                source = clip.cast().map_err(error)?;
                source.GetSize(&mut width, &mut height).map_err(error)?;
            }
            if width.min(height) == 0
                || width.max(height) > 12_000
                || u64::from(width) * u64::from(height) > 24_000_000
                || width.max(height) > 4 * width.min(height)
            {
                return Err(io::Error::other(
                    "请选择不超过 2400 万像素、长宽比在 1:4 至 4:1 之间的照片",
                ));
            }
            let orientation = orientation(&frame);
            let transform = match orientation {
                2 => WICBitmapTransformFlipHorizontal,
                3 => WICBitmapTransformRotate180,
                4 => WICBitmapTransformFlipVertical,
                5 => WICBitmapTransformOptions(
                    WICBitmapTransformRotate90.0 | WICBitmapTransformFlipHorizontal.0,
                ),
                6 => WICBitmapTransformRotate90,
                7 => WICBitmapTransformOptions(
                    WICBitmapTransformRotate270.0 | WICBitmapTransformFlipHorizontal.0,
                ),
                8 => WICBitmapTransformRotate270,
                _ => WICBitmapTransformRotate0,
            };
            if transform != WICBitmapTransformRotate0 {
                let rotated = factory.CreateBitmapFlipRotator().map_err(error)?;
                rotated.Initialize(&source, transform).map_err(error)?;
                source = rotated.cast().map_err(error)?;
                source.GetSize(&mut width, &mut height).map_err(error)?;
            }
            let factor = (f64::from(limit) / f64::from(width.max(height))).min(1.0);
            let (w, h) = (
                (f64::from(width) * factor).round().max(1.0) as i32,
                (f64::from(height) * factor).round().max(1.0) as i32,
            );
            let scaler = factory.CreateBitmapScaler().map_err(error)?;
            scaler
                .Initialize(&source, w as u32, h as u32, WICBitmapInterpolationModeFant)
                .map_err(error)?;
            let converter = factory.CreateFormatConverter().map_err(error)?;
            converter
                .Initialize(
                    &scaler,
                    &GUID_WICPixelFormat32bppPBGRA,
                    WICBitmapDitherTypeNone,
                    None,
                    0.0,
                    WICBitmapPaletteTypeCustom,
                )
                .map_err(error)?;
            let mut image = Self::empty(w, h)?;
            converter
                .CopyPixels(null(), w as u32 * 4, image.pixels())
                .map_err(error)?;
            Ok(image)
        }
    }

    pub(super) fn tinted(&self, r: u8, g: u8, b: u8) -> io::Result<Self> {
        let mut next = Self::empty(self.width, self.height)?;
        let input =
            unsafe { slice::from_raw_parts(self.bytes, (self.width * self.height * 4) as usize) };
        for (pixel, orig) in next.pixels().chunks_exact_mut(4).zip(input.chunks_exact(4)) {
            for (channel, weight) in [b, g, r].into_iter().enumerate() {
                pixel[channel] = (u16::from(orig[channel]) * u16::from(weight) / 255) as u8;
            }
            pixel[3] = orig[3];
        }
        Ok(next)
    }

    pub(super) fn moon(&self, light: f64, waxing: bool) -> io::Result<Self> {
        let mut out = Self::empty(self.width, self.height)?;
        let input =
            unsafe { slice::from_raw_parts(self.bytes, (self.width * self.height * 4) as usize) };
        for (index, (pixel, source)) in out
            .pixels()
            .chunks_exact_mut(4)
            .zip(input.chunks_exact(4))
            .enumerate()
        {
            let x = ((index as i32 % self.width) as f64 + 0.5) * 2.0 / f64::from(self.width) - 1.0;
            let y = ((index as i32 / self.width) as f64 + 0.5) * 2.0 / f64::from(self.height) - 1.0;
            let limb = (1.0 - y * y).max(0.0).sqrt();
            let face = if waxing { x } else { -x };
            if x.abs() <= limb {
                let amount = if face >= limb * (1.0 - 2.0 * light) {
                    1.0
                } else {
                    0.29
                };
                pixel[0] = (f64::from(source[0]) * amount) as u8;
                pixel[1] = (f64::from(source[1]) * amount) as u8;
                pixel[2] = (f64::from(source[2]) * amount) as u8;
                pixel[3] = 255;
            } else {
                pixel.fill(0);
            }
        }
        Ok(out)
    }
}

fn orientation(frame: &IWICBitmapFrameDecode) -> u16 {
    let Ok(reader) = (unsafe { frame.GetMetadataQueryReader() }) else {
        return 1;
    };
    let mut property = PROPVARIANT::default();
    // WIC's JPEG APP1 metadata uses TIFF's EXIF orientation tag 274.
    let raw = unsafe { reader.GetMetadataByName(w!("/app1/ifd/{ushort=274}"), &mut property) };
    let value = if raw.is_ok() {
        unsafe { PropVariantToUInt16WithDefault(&property, 1) }
    } else {
        1
    };
    let _ = unsafe { PropVariantClear(&mut property) };
    value
}

#[cfg(test)]
pub(super) fn own_window_pixels(
    hwnd: windows::Win32::Foundation::HWND,
) -> io::Result<(u32, u32, Vec<u8>)> {
    captured_window(hwnd, false)
}

#[cfg(test)]
pub(super) fn captured_window(
    hwnd: windows::Win32::Foundation::HWND,
    presented: bool,
) -> io::Result<(u32, u32, Vec<u8>)> {
    use windows::Win32::{
        Foundation::{LPARAM, WPARAM},
        Graphics::Dwm::DwmFlush,
        UI::WindowsAndMessaging::{
            GA_ROOT, GW_CHILD, GetAncestor, GetClientRect, GetWindow, GetWindowRect,
            GetWindowThreadProcessId, IsWindowVisible, PRF_CHILDREN, PRF_CLIENT, PRF_ERASEBKGND,
            PRF_NONCLIENT, SendMessageW, WM_PRINT, WM_PRINTCLIENT, WindowFromPoint,
        },
    };
    let mut bounds = RECT::default();
    let with_frame = unsafe { GetWindow(hwnd, GW_CHILD) }.is_ok();
    if with_frame {
        unsafe { GetWindowRect(hwnd, &mut bounds) }.map_err(error)?;
        bounds.right -= bounds.left;
        bounds.bottom -= bounds.top;
    } else {
        unsafe { GetClientRect(hwnd, &mut bounds) }.map_err(error)?;
    }
    let mut capture = Raster::empty(bounds.right, bounds.bottom)?;
    if presented {
        let owns_area = || unsafe {
            let mut pid = 0;
            GetWindowThreadProcessId(hwnd, Some(&mut pid));
            pid == std::process::id()
                && IsWindowVisible(hwnd).as_bool()
                && (12..bounds.bottom).step_by(48).all(|dy| {
                    (12..bounds.right).step_by(48).all(|dx| {
                        let point = POINT {
                            x: bounds.left + dx,
                            y: bounds.top + dy,
                        };
                        GetAncestor(WindowFromPoint(point), GA_ROOT) == hwnd
                    })
                })
        };
        unsafe { DwmFlush() }.map_err(error)?;
        if !owns_area() {
            return Err(error("测试窗口被遮挡"));
        }
        unsafe {
            let screen = GetDC(None);
            let copied = BitBlt(
                capture.dc,
                0,
                0,
                bounds.right,
                bounds.bottom,
                Some(screen),
                bounds.left,
                bounds.top,
                SRCCOPY | CAPTUREBLT,
            );
            ReleaseDC(None, screen);
            copied.map_err(error)?;
        }
        if !owns_area() {
            return Err(error("测试窗口已被遮挡"));
        }
    } else {
        unsafe {
            SendMessageW(
                hwnd,
                if with_frame { WM_PRINT } else { WM_PRINTCLIENT },
                Some(WPARAM(capture.dc.0 as usize)),
                Some(LPARAM(
                    (PRF_NONCLIENT | PRF_CHILDREN | PRF_CLIENT | PRF_ERASEBKGND) as isize,
                )),
            );
        }
    }
    let mut bytes = capture.pixels().to_vec();
    let region = unsafe { CreateRectRgn(0, 0, 0, 0) };
    let has_shape = !region.is_invalid() && unsafe { GetWindowRgn(hwnd, region) } != RGN_ERROR;
    for (index, row) in bytes
        .chunks_exact_mut(bounds.right as usize * 4)
        .enumerate()
    {
        let mut inside = 0..bounds.right;
        if has_shape {
            let contains = |x: &i32| unsafe { PtInRegion(region, *x, index as i32).as_bool() };
            inside.start = inside.clone().find(&contains).unwrap_or(inside.end);
            inside.end = inside
                .clone()
                .rev()
                .find(&contains)
                .map_or(inside.start, |right| right + 1);
        }
        for (x, pixel) in row.chunks_exact_mut(4).enumerate() {
            if inside.contains(&(x as i32)) {
                pixel.swap(0, 2);
                pixel[3] = 255;
            } else {
                pixel.copy_from_slice(&[18, 26, 42, 255]);
            }
        }
    }
    if !region.is_invalid() {
        let _ = unsafe { DeleteObject(region.into()) };
    }
    Ok((bounds.right as u32, bounds.bottom as u32, bytes))
}

impl Drop for Raster {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.dc, self.old);
            let _ = DeleteDC(self.dc);
            let _ = DeleteObject(self.bitmap.into());
        }
    }
}
