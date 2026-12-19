use super::*;

type Color = [f32; 3];

fn rgb(hex: u32) -> Color {
    [
        (hex >> 16 & 255) as f32,
        (hex >> 8 & 255) as f32,
        (hex & 255) as f32,
    ]
}

fn mix(a: Color, b: Color, t: f32) -> Color {
    std::array::from_fn(|i| a[i] + (b[i] - a[i]) * t)
}

fn packed([r, g, b]: Color, alpha: f32) -> u32 {
    ((255. * alpha).round() as u32) << 24
        | (r.round() as u32) << 16
        | (g.round() as u32) << 8
        | b.round() as u32
}

fn pigment(button: u32, dark: bool) -> [Color; 3] {
    match (button, dark) {
        (HTCLOSE, true) => [0xff554c, 0xff6c63, 0x950907],
        (HTCLOSE, false) => [0xff6d64, 0xf78880, 0x950907],
        (HTMINBUTTON, true) => [0xffb400, 0xffd030, 0xa73d00],
        (HTMINBUTTON, false) => [0xffba24, 0xffd540, 0xa73d00],
        (_, true) => [0x0abc04, 0x50c43a, 0x1b6500],
        (_, false) => [0x60ce2f, 0x98da78, 0x1b6500],
    }
    .map(rgb)
}

fn symbol(button: u32, x: f32, y: f32) -> bool {
    match button {
        HTMINBUTTON => (x.abs() - 0.43).max(0.).powi(2) + y * y < 0.137_f32.powi(2),
        HTCLOSE => {
            let u = (x.abs() + y.abs()) * std::f32::consts::FRAC_1_SQRT_2;
            let v = (x.abs() - y.abs()) * std::f32::consts::FRAC_1_SQRT_2;
            (u - 0.455).max(0.).powi(2) + v * v < 0.139_f32.powi(2)
        }
        _ => x.abs().max(y.abs()) < 0.435 && (x + y).abs() > 0.205,
    }
}

#[derive(Clone, Copy, PartialEq)]
struct State {
    dark: bool,
    active: bool,
    hover: f32,
    pressure: f32,
    pressed: Option<u32>,
    layout: Layout,
}

/// Premultiplied BGRA. The header remains completely transparent except for
/// the three glass beads. DirectComposition and GDI use the same coverage.
pub struct LampImage {
    pub left: i32,
    pub width: i32,
    pub height: i32,
    pub pixels: Vec<u32>,
    state: State,
}

impl Frame {
    pub(super) fn image(&self) -> Option<Arc<LampImage>> {
        let layout = self.layout()?;
        let now = Instant::now();
        let input = *self.input.lock().unwrap();
        let state = State {
            layout,
            active: input.active,
            hover: input.hover.value(now),
            pressure: input.pressure.value(now),
            pressed: input.pressed,
            dark: self.dark.load(Relaxed),
        };
        let mut cache = self.image.lock().unwrap();
        if let Some(image) = cache.as_ref().filter(|image| image.state == state) {
            return Some(image.clone());
        }
        let rect = layout.lamps();
        let width = rect.right - rect.left;
        let height = rect.bottom;
        if width <= 0 || height <= 0 {
            return None;
        }
        let mut pixels = vec![0; (width * height) as usize];
        state.draw(&mut pixels, rect.left, width);
        let image = Arc::new(LampImage {
            left: rect.left,
            width,
            height,
            pixels,
            state,
        });
        *cache = Some(image.clone());
        Some(image)
    }

    pub(super) unsafe fn paint(&self, dc: HDC) {
        if dc.is_invalid() {
            return;
        }
        let Some(image) = self.image() else { return };
        let w = image.width;
        let h = image.height;
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w,
                biHeight: -h,
                biPlanes: 1,
                biBitCount: 32,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut data = std::ptr::null_mut();
        let Ok(bitmap) = CreateDIBSection(None, &info, DIB_RGB_COLORS, &mut data, None, 0) else {
            return;
        };
        let src = CreateCompatibleDC(None);
        if !src.is_invalid() {
            std::ptr::copy_nonoverlapping(
                image.pixels.as_ptr(),
                data.cast::<u32>(),
                image.pixels.len(),
            );
            let old = SelectObject(src, bitmap.into());
            let _ = AlphaBlend(
                dc,
                image.left,
                0,
                w,
                h,
                src,
                0,
                0,
                w,
                h,
                BLENDFUNCTION {
                    BlendOp: AC_SRC_OVER as u8,
                    SourceConstantAlpha: 255,
                    AlphaFormat: AC_SRC_ALPHA as u8,
                    BlendFlags: 0,
                },
            );
            SelectObject(src, old);
            let _ = DeleteDC(src);
        }
        let _ = DeleteObject(bitmap.into());
    }
}

impl State {
    fn draw(&self, pixels: &mut [u32], left: i32, stride: i32) {
        let hover = self.hover;
        let pressure = self.pressure;
        let pearl = if self.dark {
            [0.37, 0.38, 0.41]
        } else {
            [0.86, 0.87, 0.90]
        }
        .map(|x| x * 255.);
        let pearl_ink = [0.23, 0.24, 0.27].map(|x| x * 255.);
        let white = rgb(0xffffff);
        for (index, button) in BUTTONS.into_iter().enumerate() {
            let enabled = self.layout.supported(button);
            let [top, bottom, ink] = pigment(button, self.dark);
            let center = self.layout.raster_center(index);
            let scale = if self.pressed == Some(button) {
                1. + 0.12 * pressure
            } else {
                1.
            };
            let diameter = self.layout.px(DIAMETER);
            let radius = diameter as f32 * 0.5 * scale;
            // Keep odd diameters centred on a pixel, even diameters between pixels.
            let half = (diameter % 2) as f32 * 0.5;
            let extent = radius.ceil() as i32 + 1;
            let color = if !enabled {
                0.
            } else if self.active {
                1.
            } else {
                hover
            };
            for y in (center.y - extent).max(0)..(center.y + extent).min(self.layout.top()) {
                let row = y * stride;
                let start = (center.x - extent).max(left);
                let end = (center.x + extent).min(left + stride);
                for x in start..end {
                    let pixel = &mut pixels[(row + x - left) as usize];
                    let bg = [0.; 3];
                    // Integrate both the glass silhouette and the symbol at the
                    // same subpixel positions, including at fractional DPI.
                    let mut coverage = 0;
                    let mut mark = 0;
                    let mut face = [0.; 3];
                    for sy in 0..4 {
                        let v = ((y - center.y) as f32 + (sy as f32 + 0.5) / 4. - half) / radius;
                        let t = (0.5 + 0.68 * v).clamp(0., 1.);
                        let weight = t * t * (3. - 2. * t);
                        let tint = mix(top, bottom, weight);
                        let gray_tint = mix(pearl, white, 0.08 * weight);
                        for sx in 0..4 {
                            let u =
                                ((x - center.x) as f32 + (sx as f32 + 0.5) / 4. - half) / radius;
                            let distance = u * u + v * v;
                            if distance > 1. {
                                continue;
                            }
                            coverage += 1;
                            if symbol(button, u, v) {
                                mark += 1;
                            }
                            let rim = ((distance - 0.72) * 5.).clamp(0., 1.);
                            let shade = rim * (0.085 + u * u * if self.dark { 0.21 } else { 0.49 });
                            let light = rim * v.powi(4) * if self.dark { 0.75 } else { 0.16 };
                            let glass = mix(mix(tint, ink, shade), white, light);
                            let gray = mix(mix(gray_tint, pearl_ink, shade), white, light * 0.74);
                            let sample = mix(mix(bg, gray, 0.60), mix(bg, glass, 0.98), color);
                            for i in 0..3 {
                                face[i] += sample[i];
                            }
                        }
                    }

                    if coverage > 0 {
                        let body = face.map(|c| c / 16.);
                        let alpha = (0.6 + 0.38 * color) * coverage as f32 / 16.;
                        let glyph = if enabled {
                            hover * mark as f32 / 16.
                        } else {
                            0.
                        };
                        *pixel = packed(mix(body, ink, glyph), alpha + (1. - alpha) * glyph);
                    }
                }
            }
        }
    }
}
