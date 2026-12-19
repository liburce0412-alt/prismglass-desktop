use std::{ffi::c_void, io, ptr::null_mut, slice};

use windows::{
    Win32::{
        Foundation::{COLORREF, HWND, RECT},
        Graphics::Gdi::*,
    },
    core::w,
};

use crate::{Image, Point};

pub(super) fn other(error: impl std::fmt::Display) -> io::Error {
    io::Error::other(error.to_string())
}

pub(super) fn rgb(r: u8, g: u8, b: u8) -> COLORREF {
    COLORREF(u32::from(r) | u32::from(g) << 8 | u32::from(b) << 16)
}

fn bitmap_info(width: u32, height: u32) -> BITMAPINFO {
    BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: width as i32,
            biHeight: -(height as i32),
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    }
}

pub(super) struct Surface {
    width: u32,
    height: u32,
    bgrx: Vec<u8>,
}

impl Surface {
    pub(super) fn new(image: &Image) -> Self {
        let (width, height) = image.dimensions();
        let mut bgrx = image.rgba().to_vec();
        for pixel in bgrx.chunks_exact_mut(4) {
            pixel.swap(0, 2);
        }
        Self {
            width,
            height,
            bgrx,
        }
    }

    pub(super) fn draw(&self, dc: HDC, r: RECT) {
        let info = bitmap_info(self.width, self.height);
        // SAFETY: the buffer and its matching 32-bit bitmap description live through the call.
        unsafe {
            StretchDIBits(
                dc,
                r.left,
                r.top,
                r.right - r.left,
                r.bottom - r.top,
                0,
                0,
                self.width as i32,
                self.height as i32,
                Some(self.bgrx.as_ptr().cast()),
                &info,
                DIB_RGB_COLORS,
                SRCCOPY,
            )
        };
    }
}

struct ScreenDc(HDC);

impl ScreenDc {
    fn new() -> io::Result<Self> {
        let dc = unsafe { GetDC(None) };
        if dc.is_invalid() {
            Err(io::Error::last_os_error())
        } else {
            Ok(Self(dc))
        }
    }
}

impl Drop for ScreenDc {
    fn drop(&mut self) {
        unsafe { ReleaseDC(None, self.0) };
    }
}

pub(super) struct SurfaceDc {
    dc: HDC,
    bitmap: HBITMAP,
    previous: HGDIOBJ,
    bytes: *mut c_void,
    len: usize,
}

impl SurfaceDc {
    pub(super) fn backdrop(width: u32, height: u32, bgra: &[u8]) -> io::Result<Self> {
        let mut image = Self::new(HDC::default(), width, height)?;
        if image.len != bgra.len() {
            return Err(io::Error::other("截图工具玻璃尺寸不符"));
        }
        image.pixels().copy_from_slice(bgra);
        Ok(image)
    }

    pub(super) fn paint_at(&self, dc: HDC, rect: RECT, x: i32, y: i32) -> bool {
        unsafe {
            BitBlt(
                dc,
                rect.left,
                rect.top,
                rect.right - rect.left,
                rect.bottom - rect.top,
                Some(self.dc),
                x,
                y,
                SRCCOPY,
            )
            .is_ok()
        }
    }

    fn new(screen: HDC, width: u32, height: u32) -> io::Result<Self> {
        let len = crate::image::byte_len(width, height)?;
        let mut bytes = null_mut();
        let info = bitmap_info(width, height);
        unsafe {
            let bitmap = CreateDIBSection(Some(screen), &info, DIB_RGB_COLORS, &mut bytes, None, 0)
                .map_err(other)?;
            let dc = CreateCompatibleDC(Some(screen));
            if dc.is_invalid() || bytes.is_null() {
                let _ = DeleteObject(bitmap.into());
                if !dc.is_invalid() {
                    let _ = DeleteDC(dc);
                }
                return Err(io::Error::last_os_error());
            }
            let previous = SelectObject(dc, bitmap.into());
            if previous.is_invalid() {
                let _ = DeleteDC(dc);
                let _ = DeleteObject(bitmap.into());
                return Err(io::Error::last_os_error());
            }
            Ok(Self {
                dc,
                bitmap,
                previous,
                bytes,
                len,
            })
        }
    }

    fn pixels(&mut self) -> &mut [u8] {
        // SAFETY: access is exclusive, and GDI has finished any pending writes to this section.
        unsafe {
            let _ = GdiFlush();
            slice::from_raw_parts_mut(self.bytes.cast(), self.len)
        }
    }
}

impl Drop for SurfaceDc {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.dc, self.previous);
            let _ = DeleteDC(self.dc);
            let _ = DeleteObject(self.bitmap.into());
        }
    }
}

fn rgba(mut bgra: Vec<u8>, width: u32, height: u32) -> io::Result<Image> {
    for pixel in bgra.chunks_exact_mut(4) {
        pixel.swap(0, 2);
        pixel[3] = 255;
    }
    Image::from_rgba(width, height, bgra)
}

pub fn capture(r: RECT) -> io::Result<Image> {
    let width = u32::try_from(r.right - r.left).map_err(other)?;
    let height = u32::try_from(r.bottom - r.top).map_err(other)?;
    let screen = ScreenDc::new()?;
    let mut dib = SurfaceDc::new(screen.0, width, height)?;
    unsafe {
        BitBlt(
            dib.dc,
            0,
            0,
            width as i32,
            height as i32,
            Some(screen.0),
            r.left,
            r.top,
            SRCCOPY | CAPTUREBLT,
        )
    }
    .map_err(other)?;
    rgba(dib.pixels().to_vec(), width, height)
}

#[cfg(test)]
pub(super) fn window_proof(hwnd: HWND, transparent: Option<COLORREF>) -> io::Result<Image> {
    use windows::Win32::{
        Foundation::{LPARAM, WPARAM},
        UI::WindowsAndMessaging::{
            GetWindowRect, PRF_CHILDREN, PRF_CLIENT, PRF_ERASEBKGND, PRF_NONCLIENT, SendMessageW,
            WM_PRINT,
        },
    };
    let mut frame = RECT::default();
    unsafe { GetWindowRect(hwnd, &mut frame) }.map_err(other)?;
    let width = u32::try_from(frame.right - frame.left).map_err(other)?;
    let height = u32::try_from(frame.bottom - frame.top).map_err(other)?;
    let mut dib = SurfaceDc::new(HDC::default(), width, height)?;
    unsafe {
        SendMessageW(
            hwnd,
            WM_PRINT,
            Some(WPARAM(dib.dc.0 as usize)),
            Some(LPARAM(
                (PRF_NONCLIENT | PRF_CLIENT | PRF_ERASEBKGND | PRF_CHILDREN) as isize,
            )),
        );
    }
    let mut image = rgba(dib.pixels().to_vec(), width, height)?;
    if let Some(key) = transparent {
        for pixel in image.rgba_mut().chunks_exact_mut(4) {
            if rgb(pixel[0], pixel[1], pixel[2]) == key {
                pixel[3] = 0;
            }
        }
    }
    Ok(image)
}

#[cfg(test)]
pub(super) fn capture_fixture(hwnd: HWND) -> io::Result<(Image, RECT)> {
    use windows::Win32::{
        Foundation::{LPARAM, POINT, WPARAM},
        UI::WindowsAndMessaging::{
            GetClientRect, SMTO_ABORTIFHUNG, SendMessageTimeoutW, WM_PRINTCLIENT,
        },
    };
    let mut bounds = RECT::default();
    let mut origin = POINT::default();
    unsafe {
        GetClientRect(hwnd, &mut bounds).map_err(other)?;
        if !ClientToScreen(hwnd, &mut origin).as_bool() {
            return Err(io::Error::last_os_error());
        }
    }
    let width = u32::try_from(bounds.right).map_err(other)?;
    let height = u32::try_from(bounds.bottom).map_err(other)?;
    let mut dib = SurfaceDc::new(HDC::default(), width, height)?;
    let mut painted = 0;
    if unsafe {
        SendMessageTimeoutW(
            hwnd,
            WM_PRINTCLIENT,
            WPARAM(dib.dc.0 as usize),
            LPARAM(0),
            SMTO_ABORTIFHUNG,
            2000,
            Some(&mut painted),
        )
    }
    .0 == 0
        || painted != 1
    {
        return Err(io::Error::other("native capture fixture did not paint"));
    }
    let image = rgba(dib.pixels().to_vec(), width, height)?;
    Ok((
        image,
        RECT {
            left: origin.x,
            top: origin.y,
            right: origin.x + width as i32,
            bottom: origin.y + height as i32,
        },
    ))
}

pub(super) fn clipboard_bitmap(bitmap: HBITMAP) -> io::Result<Image> {
    let screen = ScreenDc::new()?;
    let mut desc = BITMAP::default();
    let read = unsafe {
        GetObjectW(
            bitmap.into(),
            std::mem::size_of::<BITMAP>() as i32,
            Some((&mut desc as *mut BITMAP).cast()),
        )
    };
    if read <= 0 {
        return Err(io::Error::last_os_error());
    }
    let width = u32::try_from(desc.bmWidth).map_err(other)?;
    let height = u32::try_from(desc.bmHeight).map_err(other)?;
    let mut data = vec![0; crate::image::byte_len(width, height)?];
    let mut info = bitmap_info(width, height);
    let rows = unsafe {
        GetDIBits(
            screen.0,
            bitmap,
            0,
            height,
            Some(data.as_mut_ptr().cast()),
            &mut info,
            DIB_RGB_COLORS,
        )
    };
    if rows != height as i32 {
        return Err(io::Error::last_os_error());
    }
    rgba(data, width, height)
}

pub(super) fn rasterize_text(
    image: &mut Image,
    point: Point,
    text: &str,
    color: [u8; 3],
) -> io::Result<()> {
    let (width, height) = image.dimensions();
    if point.x < 0 || point.y < 0 || point.x as u32 >= width || point.y as u32 >= height {
        return Ok(());
    }
    let text: Vec<_> = text.encode_utf16().take(180).collect();
    if text.is_empty() {
        return Ok(());
    }
    let area = (
        (width - point.x as u32).min(text.len() as u32 * 36),
        (height - point.y as u32).min(44),
    );
    let screen = ScreenDc::new()?;
    let mut dib = SurfaceDc::new(screen.0, area.0, area.1)?;
    dib.pixels().fill(0);
    unsafe {
        let font = CreateFontW(
            -32,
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
            ANTIALIASED_QUALITY,
            DEFAULT_PITCH.0 as u32,
            w!("Microsoft YaHei UI"),
        );
        if font.is_invalid() {
            return Err(io::Error::last_os_error());
        }
        let previous = SelectObject(dib.dc, font.into());
        SetBkMode(dib.dc, TRANSPARENT);
        SetTextColor(dib.dc, rgb(255, 255, 255));
        let result = TextOutW(dib.dc, 0, 0, &text).ok().map_err(other);
        SelectObject(dib.dc, previous);
        let _ = DeleteObject(font.into());
        result?;
    }
    let pixels = dib.pixels();
    let output = image.rgba_mut();
    for y in 0..area.1 as usize {
        for x in 0..area.0 as usize {
            let src = (y * area.0 as usize + x) * 4;
            let alpha = u32::from(pixels[src]);
            if alpha == 0 {
                continue;
            }
            let dst = ((point.y as usize + y) * width as usize + point.x as usize + x) * 4;
            for (base, ink) in output[dst..dst + 3].iter_mut().zip(color) {
                *base = ((u32::from(*base) * (255 - alpha) + u32::from(ink) * alpha) / 255) as u8;
            }
            output[dst + 3] = output[dst + 3].max(alpha as u8);
        }
    }
    Ok(())
}

pub(super) fn fill(dc: HDC, rect: RECT, color: COLORREF) {
    unsafe {
        let brush = CreateSolidBrush(color);
        FillRect(dc, &rect, brush);
        let _ = DeleteObject(brush.into());
    }
}

pub(super) fn pill(dc: HDC, r: RECT, radius: i32, fill: COLORREF, edge: COLORREF) {
    unsafe {
        let saved = SaveDC(dc);
        SelectObject(dc, GetStockObject(DC_BRUSH));
        SelectObject(dc, GetStockObject(DC_PEN));
        SetDCBrushColor(dc, fill);
        SetDCPenColor(dc, edge);
        let _ = RoundRect(dc, r.left, r.top, r.right, r.bottom, radius, radius);
        let _ = RestoreDC(dc, saved);
    }
}

pub(super) fn caption(
    dc: HDC,
    rect: RECT,
    height: i32,
    text: &str,
    button: Option<(bool, bool, bool)>,
    dark: bool,
) {
    if text.is_empty() {
        return;
    }
    let p = super::markup::Palette::new(dark);
    let (active, disabled, focus) = button.unwrap_or_default();
    let mut bounds = rect;
    let font = unsafe {
        CreateFontW(
            -height,
            0,
            0,
            0,
            if active { FW_SEMIBOLD } else { FW_NORMAL }.0 as i32,
            0,
            0,
            0,
            DEFAULT_CHARSET,
            OUT_DEFAULT_PRECIS,
            CLIP_DEFAULT_PRECIS,
            ANTIALIASED_QUALITY,
            DEFAULT_PITCH.0 as u32,
            w!("Microsoft YaHei UI"),
        )
    };
    let mut chars: Vec<_> = text.encode_utf16().collect();
    unsafe {
        let saved = SaveDC(dc);
        SelectObject(dc, font.into());
        if button.is_none() {
            let mut measured = bounds;
            DrawTextW(
                dc,
                &mut chars,
                &mut measured,
                DT_CALCRECT | DT_SINGLELINE | DT_NOPREFIX,
            );
            bounds.right = bounds.right.min(measured.right + 2 * height);
        }
        let tint = if active { p.primary } else { p.bar };
        let edge = if focus {
            p.accent
        } else if active {
            p.primary
        } else {
            p.line
        };
        pill(dc, bounds, (bounds.bottom - bounds.top).max(1), tint, edge);
        SetBkMode(dc, TRANSPARENT);
        SetTextColor(
            dc,
            if disabled {
                p.muted
            } else if active {
                rgb(255, 255, 255)
            } else {
                p.ink
            },
        );
        bounds.left += height / 2;
        bounds.right -= height / 2;
        DrawTextW(
            dc,
            &mut chars,
            &mut bounds,
            DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX | DT_END_ELLIPSIS,
        );
        let _ = RestoreDC(dc, saved);
        let _ = DeleteObject(font.into());
    }
}

pub(super) fn pen(dc: HDC, width: i32, color: COLORREF, draw: impl FnOnce()) {
    unsafe {
        let pen = CreatePen(PS_SOLID, width, color);
        let old_pen = SelectObject(dc, pen.into());
        let old_brush = SelectObject(dc, GetStockObject(NULL_BRUSH));
        draw();
        SelectObject(dc, old_brush);
        SelectObject(dc, old_pen);
        let _ = DeleteObject(pen.into());
    }
}

pub(super) fn repaint(hwnd: HWND) {
    unsafe {
        let _ = InvalidateRect(Some(hwnd), None, false);
    }
}
