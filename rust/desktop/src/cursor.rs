use std::{collections::VecDeque, io, time::Instant};

use windows::{
    Win32::{
        Foundation::{COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, POINT, SIZE, WPARAM},
        Graphics::Gdi::*,
        System::LibraryLoader::GetModuleHandleW,
        UI::WindowsAndMessaging::*,
    },
    core::{PCWSTR, w},
};

use crate::Result;

const CLASS: PCWSTR = w!("PrismGlassRustCursorTrail");
const GLOW_TIME: f32 = 0.17;
const RIBBON_TIME: f32 = 0.38;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CursorMode {
    #[default]
    Off,
    Particles,
    Stars,
    Ribbon,
}

type Pos = (f32, f32);

struct Spark {
    center: Pos,
    velocity: Pos,
    age: f32,
    life: f32,
    radius: f32,
    pale: bool,
}

struct Trace {
    center: Pos,
    age: f32,
}

#[derive(Default)]
struct Motion {
    previous: Option<(Pos, Instant)>,
    sparks: VecDeque<Spark>,
    traces: VecDeque<Trace>,
    halo: f32,
    random: u32,
}

impl Motion {
    fn step(&mut self, pointer: Pos, now: Instant, mode: CursorMode, scale: f32) -> bool {
        let Some((previous, last)) = self.previous.replace((pointer, now)) else {
            return false;
        };
        let dx = pointer.0 - previous.0;
        let dy = pointer.1 - previous.1;
        let distance = dx.hypot(dy);
        if distance > 320. * scale {
            self.traces.clear();
            self.sparks.clear();
            self.halo = 0.;
            return false;
        }

        let elapsed = now.saturating_duration_since(last).as_secs_f32();
        let dt = elapsed.min(0.05);
        self.halo = (self.halo - elapsed / GLOW_TIME).max(0.);
        self.traces.retain_mut(|point| {
            point.age += elapsed;
            point.age < RIBBON_TIME
        });
        self.sparks.retain_mut(|spark| {
            spark.age += elapsed;
            spark.center.0 += spark.velocity.0 * dt;
            spark.center.1 += spark.velocity.1 * dt;
            spark.velocity.0 *= 1. - 3. * dt;
            spark.velocity.1 += 9. * scale * dt;
            spark.age < spark.life
        });

        if distance > 1. {
            self.halo = 1.;
            if mode == CursorMode::Ribbon {
                if self.traces.is_empty() {
                    self.traces.push_back(Trace {
                        center: previous,
                        age: 0.,
                    });
                }
                if self.traces.len() == 32 {
                    self.traces.pop_front();
                }
                self.traces.push_back(Trace {
                    center: pointer,
                    age: 0.,
                });
            } else {
                let stars = mode == CursorMode::Stars;
                let count = ((distance / (scale * if stars { 10. } else { 5. })) as usize)
                    .clamp(1, if stars { 6 } else { 12 });
                for index in 1..=count {
                    self.random = self
                        .random
                        .wrapping_mul(1_664_525)
                        .wrapping_add(1_013_904_223);
                    let unit = |shift| ((self.random >> shift) & 255u32) as f32 / 255.;
                    let fraction = index as f32 / count as f32;
                    let jitter = |shift| unit(shift) - 0.5;
                    if self.sparks.len() == 64 {
                        self.sparks.pop_front();
                    }
                    self.sparks.push_back(Spark {
                        center: (
                            previous.0 + dx * fraction + jitter(0) * 4. * scale,
                            previous.1 + dy * fraction + jitter(8) * 4. * scale,
                        ),
                        velocity: (
                            (-dx / distance * 10. + jitter(8) * 20.) * scale,
                            (-dy / distance * 10. + jitter(16) * 20.) * scale,
                        ),
                        age: 0.,
                        life: if stars { 0.40 } else { 0.28 } + unit(16) * 0.20,
                        radius: (if stars { 1.7 } else { 0.8 } + unit(24) * 1.2) * scale,
                        pale: self.random % 3 == 0,
                    });
                }
            }
        }
        self.halo > 0. || !self.sparks.is_empty() || self.traces.len() > 1
    }

    fn bounds(&self, pointer: Pos, scale: f32) -> Option<Bounds> {
        let mut low = pointer;
        let mut high = pointer;
        for center in self
            .sparks
            .iter()
            .map(|spark| spark.center)
            .chain(self.traces.iter().map(|point| point.center))
        {
            low = (low.0.min(center.0), low.1.min(center.1));
            high = (high.0.max(center.0), high.1.max(center.1));
        }
        let margin = 23. * scale;
        let x = (low.0 - margin).floor() as i32;
        let y = (low.1 - margin).floor() as i32;
        // Round allocations up so ordinary motion can reuse the small local bitmap.
        let bucket = |value: f32| (value.max(64.) as usize).div_ceil(64) * 64;
        let width = bucket((high.0 + margin).ceil() - x as f32);
        let height = bucket((high.1 + margin).ceil() - y as f32);
        (width <= 1024 && height <= 1024).then_some(Bounds {
            x,
            y,
            width,
            height,
        })
    }

    fn draw(
        &self,
        mut frame: Frame<'_>,
        pointer: Pos,
        mode: CursorMode,
        tint: [u8; 3],
        scale: f32,
    ) {
        frame.bytes.fill(0);
        if self.halo > 0. {
            frame.dot(
                (pointer.0 + 4. * scale, pointer.1 + 6. * scale),
                15. * scale,
                25. * self.halo,
                tint,
                true,
            );
        }
        for (a, b) in self.traces.iter().zip(self.traces.iter().skip(1)) {
            let fade = (1. - a.age / RIBBON_TIME).max(0.);
            let width = scale * (0.35 + fade * 0.9);
            frame.line(a.center, b.center, width * 3., tint, 32. * fade);
            frame.line(a.center, b.center, width, tint, 195. * fade);
        }
        for p in &self.sparks {
            let live = (1. - p.age / p.life).max(0.);
            let core = p.radius * (0.4 + 0.6 * live);
            let alpha = live * live * 186.;
            let tint = if p.pale {
                tint.map(|channel| channel / 2 + 127)
            } else {
                tint
            };
            frame.dot(p.center, 3.1 * core, alpha * 0.24, tint, true);
            if mode == CursorMode::Stars {
                frame.star(p.center, core, alpha, tint);
            } else {
                frame.dot(p.center, core, alpha, tint, false);
            }
        }
    }
}

#[derive(Clone, Copy, Debug)]
struct Bounds {
    x: i32,
    y: i32,
    width: usize,
    height: usize,
}

struct Frame<'a> {
    bounds: Bounds,
    bytes: &'a mut [u8],
}

impl Frame<'_> {
    fn paint(&mut self, low: Pos, high: Pos, tint: [u8; 3], coverage: impl Fn(Pos) -> f32) {
        let Bounds {
            x,
            y,
            width,
            height,
        } = self.bounds;
        let span = |a: f32, b: f32, offset: i32, size: usize| {
            ((a.floor() as i32 - offset).max(0) as usize).min(size)
                ..((b.ceil() as i32 - offset).max(0) as usize).min(size)
        };
        let rows = span(low.1, high.1, y, height);
        let columns = span(low.0, high.0, x, width);
        for row in rows {
            for column in columns.clone() {
                let alpha = coverage((x as f32 + column as f32 + 0.5, y as f32 + row as f32 + 0.5))
                    .clamp(0., 255.) as u16;
                if alpha == 0 {
                    continue;
                }
                let at = (row * width + column) * 4;
                let left = 255 - alpha;
                for (position, color) in tint.into_iter().rev().enumerate() {
                    let channel = &mut self.bytes[at + position];
                    *channel =
                        ((u16::from(*channel) * left + u16::from(color) * alpha + 127) / 255) as u8;
                }
                self.bytes[at + 3] =
                    (alpha + (u16::from(self.bytes[at + 3]) * left + 127) / 255) as u8;
            }
        }
    }

    fn dot(&mut self, center: Pos, radius: f32, alpha: f32, tint: [u8; 3], soft: bool) {
        let edge = radius + 1.;
        self.paint(
            (center.0 - edge, center.1 - edge),
            (center.0 + edge, center.1 + edge),
            tint,
            |p| {
                let distance = (p.0 - center.0).hypot(p.1 - center.1);
                alpha
                    * if soft {
                        (1. - distance / radius).max(0.).powi(2)
                    } else {
                        (radius + 0.5 - distance).clamp(0., 1.)
                    }
            },
        );
    }

    fn line(&mut self, a: Pos, b: Pos, radius: f32, tint: [u8; 3], alpha: f32) {
        let edge = radius + 1.;
        let (dx, dy) = (b.0 - a.0, b.1 - a.1);
        let length = (dx * dx + dy * dy).max(0.01);
        self.paint(
            (a.0.min(b.0) - edge, a.1.min(b.1) - edge),
            (a.0.max(b.0) + edge, a.1.max(b.1) + edge),
            tint,
            |p| {
                let x = p.0 - a.0;
                let y = p.1 - a.1;
                let fraction = ((x * dx + y * dy) / length).clamp(0., 1.);
                alpha * (radius + 0.5 - (x - dx * fraction).hypot(y - dy * fraction)).clamp(0., 1.)
            },
        );
    }

    fn star(&mut self, center: Pos, radius: f32, alpha: f32, tint: [u8; 3]) {
        let tip = radius * 1.85;
        let waist = radius * 0.43;
        let slope = waist / (tip - waist);
        let edge = tip + 1.;
        self.paint(
            (center.0 - edge, center.1 - edge),
            (center.0 + edge, center.1 + edge),
            tint,
            |p| {
                let x = (p.0 - center.0).abs();
                let y = (p.1 - center.1).abs();
                let (long, short) = (x.max(y), x.min(y));
                alpha * ((tip - long) * slope - short + 0.5).clamp(0., 1.)
            },
        );
    }
}

struct Bitmap {
    dc: HDC,
    dib: HBITMAP,
    prior: HGDIOBJ,
    bytes: *mut u8,
    size: (usize, usize),
}

impl Bitmap {
    fn new(width: usize, height: usize) -> Result<Self> {
        unsafe {
            let dc = CreateCompatibleDC(None);
            if dc.is_invalid() {
                return Err(io::Error::last_os_error().into());
            }
            let mut bitmap = Self {
                dc,
                dib: HBITMAP::default(),
                prior: HGDIOBJ::default(),
                bytes: std::ptr::null_mut(),
                size: (width, height),
            };
            let info = BITMAPINFO {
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
            };
            let mut bytes = std::ptr::null_mut();
            bitmap.dib = CreateDIBSection(Some(dc), &info, DIB_RGB_COLORS, &mut bytes, None, 0)?;
            bitmap.bytes = bytes.cast();
            bitmap.prior = SelectObject(dc, bitmap.dib.into());
            if bitmap.bytes.is_null() || bitmap.prior.is_invalid() {
                return Err(io::Error::last_os_error().into());
            }
            Ok(bitmap)
        }
    }

    fn frame(&mut self, bounds: Bounds) -> Frame<'_> {
        let (width, height) = self.size;
        let bytes = unsafe { std::slice::from_raw_parts_mut(self.bytes, width * height * 4) };
        Frame { bounds, bytes }
    }
}

impl Drop for Bitmap {
    fn drop(&mut self) {
        unsafe {
            if !self.prior.is_invalid() {
                SelectObject(self.dc, self.prior);
            }
            if !self.dib.is_invalid() {
                let _ = DeleteObject(self.dib.into());
            }
            let _ = DeleteDC(self.dc);
        }
    }
}

struct Layer {
    hwnd: HWND,
    visible: bool,
    bitmap: Option<Bitmap>,
}

unsafe extern "system" fn procedure(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_NCHITTEST => LRESULT(HTTRANSPARENT as isize),
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        _ => unsafe { DefWindowProcW(hwnd, msg, wp, lp) },
    }
}

impl Layer {
    fn new() -> Result<Self> {
        unsafe {
            let instance = HINSTANCE(GetModuleHandleW(None)?.0);
            let class = WNDCLASSW {
                hInstance: instance,
                lpszClassName: CLASS,
                lpfnWndProc: Some(procedure),
                ..Default::default()
            };
            if RegisterClassW(&class) == 0
                && io::Error::last_os_error().raw_os_error() != Some(1410)
            {
                return Err(io::Error::last_os_error().into());
            }
            let hwnd = CreateWindowExW(
                WS_EX_LAYERED
                    | WS_EX_TRANSPARENT
                    | WS_EX_NOACTIVATE
                    | WS_EX_TOOLWINDOW
                    | WS_EX_TOPMOST,
                CLASS,
                w!("PrismGlass · Pointer Trail"),
                WS_POPUP,
                0,
                0,
                1,
                1,
                None,
                None,
                Some(instance),
                None,
            )?;
            Ok(Self {
                hwnd,
                bitmap: None,
                visible: false,
            })
        }
    }

    fn hide(&mut self) {
        if self.visible {
            unsafe {
                let _ = ShowWindow(self.hwnd, SW_HIDE);
            }
            self.visible = false;
        }
    }

    fn present(&mut self, bounds: Bounds, draw: impl FnOnce(Frame<'_>)) -> Result<()> {
        let (width, height) = (bounds.width, bounds.height);
        if self
            .bitmap
            .as_ref()
            .is_none_or(|bitmap| bitmap.size != (width, height))
        {
            self.bitmap = Some(Bitmap::new(width, height)?);
        }
        let bitmap = self.bitmap.as_mut().expect("cursor frame allocated");
        draw(bitmap.frame(bounds));
        let at = POINT {
            x: bounds.x,
            y: bounds.y,
        };
        let size = SIZE {
            cx: width as i32,
            cy: height as i32,
        };
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: 255,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };
        unsafe {
            let _ = GdiFlush();
            UpdateLayeredWindow(
                self.hwnd,
                None,
                Some(&at),
                Some(&size),
                Some(bitmap.dc),
                Some(&POINT::default()),
                COLORREF(0),
                Some(&blend),
                ULW_ALPHA,
            )?;
            if !self.visible {
                SetWindowPos(
                    self.hwnd,
                    Some(HWND_TOPMOST),
                    0,
                    0,
                    0,
                    0,
                    SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW,
                )?;
                self.visible = true;
            }
        }
        Ok(())
    }
}

impl Drop for Layer {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyWindow(self.hwnd);
        }
    }
}

#[derive(Default)]
pub(super) struct CursorTrail {
    mode: CursorMode,
    motion: Motion,
    layer: Option<Layer>,
}

impl CursorTrail {
    pub(super) fn pause(&mut self) {
        self.mode = CursorMode::Off;
        self.motion = Motion::default();
        self.layer = None;
    }

    pub(super) fn update(
        &mut self,
        mode: CursorMode,
        tint: [u8; 3],
        pointer: Option<POINT>,
        scale: f32,
    ) -> Result<bool> {
        let Some(pointer) = pointer.filter(|_| mode != CursorMode::Off) else {
            self.pause();
            return Ok(false);
        };
        let mut info = CURSORINFO {
            cbSize: std::mem::size_of::<CURSORINFO>() as u32,
            ..Default::default()
        };
        if unsafe { GetCursorInfo(&mut info) }.is_err() || info.flags.0 & CURSOR_SHOWING.0 == 0 {
            self.pause();
            return Ok(false);
        }
        self.sample(mode, tint, pointer, scale, Instant::now())
    }

    fn sample(
        &mut self,
        mode: CursorMode,
        tint: [u8; 3],
        pointer: POINT,
        scale: f32,
        time: Instant,
    ) -> Result<bool> {
        if mode != self.mode {
            self.pause();
            self.mode = mode;
        }
        let scale = scale.clamp(0.75, 3.);
        let pointer = (pointer.x as f32, pointer.y as f32);
        let bounds = self
            .motion
            .step(pointer, time, mode, scale)
            .then(|| self.motion.bounds(pointer, scale))
            .flatten();
        let Some(bounds) = bounds else {
            if let Some(layer) = &mut self.layer {
                layer.hide();
            }
            return Ok(false);
        };
        if self.layer.is_none() {
            self.layer = Some(Layer::new()?);
        }
        let layer = self.layer.as_mut().expect("cursor layer created");
        if let Err(error) = layer.present(bounds, |frame| {
            self.motion.draw(frame, pointer, mode, tint, scale)
        }) {
            self.pause();
            return Err(error);
        }
        Ok(true)
    }
}

#[cfg(test)]
#[path = "cursor_tests.rs"]
pub(crate) mod tests;
