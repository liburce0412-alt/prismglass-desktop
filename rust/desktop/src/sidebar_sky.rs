use super::*;
use prismglass_widgets::{WeatherSky, WeatherTile};
use std::cell::OnceCell;
use windows::Win32::{
    Graphics::{
        Direct2D::{D2D1_BRUSH_PROPERTIES, D2D1_ELLIPSE, ID2D1Bitmap1},
        Imaging::{
            GUID_WICPixelFormat32bppPBGRA, IWICPalette, WICBitmapDitherTypeNone,
            WICBitmapPaletteTypeCustom, WICDecodeMetadataCacheOnDemand,
        },
    },
    System::SystemInformation::GetLocalTime,
    UI::Shell::SHCreateMemStream,
};
use windows_numerics::{Matrix3x2, Vector2};

const ATLAS: &[u8] = include_bytes!("../../../src/LiquidDesktop/weather-scenes.png");

#[derive(Default)]
pub(super) struct Sky {
    atlas: OnceCell<Option<ID2D1Bitmap1>>,
    pub(super) time: f32,
    elapsed: f64,
}

fn load(gfx: &Graphics) -> Result<ID2D1Bitmap1> {
    unsafe {
        let factory = crate::graphics::imaging_factory()?;
        let stream = SHCreateMemStream(Some(ATLAS)).ok_or("无法读取天气场景")?;
        let decoder = factory.CreateDecoderFromStream(
            &stream,
            std::ptr::null(),
            WICDecodeMetadataCacheOnDemand,
        )?;
        let source = decoder.GetFrame(0)?;
        let converted = factory.CreateFormatConverter()?;
        converted.Initialize(
            &source,
            &GUID_WICPixelFormat32bppPBGRA,
            WICBitmapDitherTypeNone,
            None::<&IWICPalette>,
            0.,
            WICBitmapPaletteTypeCustom,
        )?;
        Ok(gfx.d2d.CreateBitmapFromWicBitmap(&converted, None)?)
    }
}

fn cell(sky: WeatherSky, night: bool) -> (f32, f32) {
    use WeatherSky::*;
    match sky {
        Clear if night => (1., 2.),
        Clear => (0., 0.),
        Cloud => (1., 0.),
        Rain => (0., 1.),
        Snow => (1., 1.),
        Fog | Unknown => (0., 2.),
    }
}

impl Sky {
    pub(super) fn advance(&mut self, dt: f64) -> bool {
        self.elapsed += dt;
        if self.elapsed < 1. / 30. {
            return false;
        }
        self.time += self.elapsed as f32;
        self.elapsed = 0.;
        true
    }
    pub(super) fn reset(&mut self) {
        self.elapsed = 0.;
        self.time = 0.;
    }
    pub(super) fn paint(
        &self,
        gfx: &Graphics,
        p: Rect,
        s: f64,
        tile: Option<&WeatherTile>,
    ) -> Result<()> {
        use WeatherSky::*;
        let photo = area(
            p.left + 22. * s,
            p.top + 75. * s,
            p.width() - 44. * s,
            284. * s,
        );
        let radius = (20. * s) as f32;
        let field = D2D1_ROUNDED_RECT {
            rect: bounds(photo),
            radiusX: radius,
            radiusY: radius,
        };
        let current = tile.filter(|value| value.ready);
        let sky = current.map_or(Unknown, |w| w.sky);
        let night = current
            .and_then(|w| w.night)
            .unwrap_or_else(|| !(6..19).contains(&unsafe { GetLocalTime() }.wHour));
        let t = self.time;
        let backing = gfx.brush(color([0.11, 0.20, 0.35], 0.62))?;
        unsafe {
            gfx.d2d.FillRoundedRectangle(&field, &backing);
        }
        if let Some(atlas) = self.atlas.get_or_init(|| load(gfx).ok()) {
            let size = unsafe { atlas.GetSize() };
            let (w, h) = (size.width / 2., size.height / 3.);
            let (column, row) = cell(sky, night);
            let zoom = (photo.width() as f32 / w).max(photo.height() as f32 / h)
                * (1.028 + 0.01 * (t / 16.).sin());
            let mut transform = Matrix3x2::scale(zoom, zoom);
            transform.M31 = ((photo.left + photo.right) * 0.5) as f32 - (column + 0.5) * w * zoom
                + 1.5 * (t / 8.).sin();
            transform.M32 = ((photo.top + photo.bottom) * 0.5) as f32 - (row + 0.5) * h * zoom;
            let opacity = if sky == Unknown {
                0.30
            } else if night && sky != Clear {
                0.48
            } else {
                0.98
            };
            unsafe {
                let brush = gfx.d2d.CreateBitmapBrush(
                    atlas,
                    None,
                    Some(&D2D1_BRUSH_PROPERTIES { opacity, transform }),
                )?;
                gfx.d2d.FillRoundedRectangle(&field, &brush);
            }
        }
        let shade = gfx.brush(color([0.04, 0.11, 0.18], 0.18))?;
        unsafe {
            gfx.d2d.FillRoundedRectangle(&field, &shade);
        }
        if matches!(sky, Rain | Snow) {
            let scatter = gfx.brush(color([1.; 3], 0.52))?;
            let [x, y, w, h] =
                [photo.left, photo.top, photo.width(), photo.height()].map(|v| v as f32);
            let s = s as f32;
            for i in 0..62 {
                let phase = (i as f32 * 0.783 + t * if sky == Rain { 1.1 } else { 0.18 }).fract();
                let a = Vector2 {
                    X: x + radius
                        + (i as f32 * 0.53821).fract() * (w - radius * 2.)
                        + (i as f32 + 1.37 * t).sin() * 5. * s,
                    Y: y + 9. * s + phase * (h - 18. * s),
                };
                unsafe {
                    if sky == Rain {
                        gfx.d2d.DrawLine(
                            a,
                            Vector2 {
                                X: a.X - 2. * s,
                                Y: a.Y + 7. * s,
                            },
                            &scatter,
                            s * 0.8,
                            None,
                        );
                    } else {
                        gfx.d2d.FillEllipse(
                            &D2D1_ELLIPSE {
                                point: a,
                                radiusX: 1.7 * s,
                                radiusY: 1.7 * s,
                            },
                            &scatter,
                        );
                    }
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn weather_uses_six_distinct_tiles_and_reduced_motion_resets_the_clock() {
        use WeatherSky::*;
        let mut sky = Sky::default();
        let cells = [
            (Clear, false),
            (Cloud, false),
            (Rain, false),
            (Snow, false),
            (Fog, true),
            (Clear, true),
        ]
        .map(|(state, night)| cell(state, night));
        assert_eq!(
            cells,
            [(0., 0.), (1., 0.), (0., 1.), (1., 1.), (0., 2.), (1., 2.)]
        );
        assert!(sky.advance(0.04));
        sky.reset();
        assert_eq!(sky.time, 0.);
    }
}
