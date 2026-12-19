use super::*;
use crate::WeatherSky;

impl Renderer {
    pub(super) fn weather(&self, frame: &Frame<'_>) -> Result<Ink> {
        use WeatherSky::*;
        let sample = frame.weather;
        let ready = sample.is_some_and(|weather| weather.ready);
        let sky = sample
            .filter(|_| ready)
            .map_or(Unknown, |weather| weather.sky);
        let current_time = frame.now as i64;
        let solar = frame.daylight.filter(|day| {
            sample.is_some_and(|sample| day.city == sample.city)
                && day.expires_ms > current_time
                && day.sunset_ms > day.sunrise_ms
                && (current_time - day.sunrise_ms).abs() < 86_400_000
        });
        let night = solar.map_or_else(
            || {
                sample
                    .and_then(|weather| weather.night)
                    .unwrap_or(!(6..19).contains(&frame.local.wHour))
            },
            |sun| current_time < sun.sunrise_ms || current_time >= sun.sunset_ms,
        );
        let sun = solar.map_or(0.65, |day| {
            ((current_time - day.sunrise_ms) as f32 / (day.sunset_ms - day.sunrise_ms) as f32)
                .clamp(0., 1.)
        });
        let twilight = solar.is_some() && !night && !(0.08..=0.9).contains(&sun);
        let time = if ready && !frame.data.reduced_motion {
            frame.elapsed as f32
        } else {
            0.
        };
        let area = D2D1_ROUNDED_RECT {
            rect: D2D_RECT_F {
                left: 2.,
                top: 2.,
                right: 242.,
                bottom: 194.,
            },
            radiusX: 22.,
            radiusY: 22.,
        };
        let (base, rim) = match frame.data.theme {
            Theme::Sky => ((44, 74, 109, 255), (211, 238, 254, 191)),
            Theme::Astro => ((24, 32, 67, 255), (180, 207, 255, 182)),
        };
        if let Some(image) = frame.backdrop {
            self.backdrop(Kind::Weather, image, (244., 196.))?;
        } else {
            unsafe {
                self.target.Clear(Some(&rgba(base)));
            }
        }
        if let Some(atlas) = frame.picture {
            let (column, row) = match sky {
                Clear if night => (1., 2.),
                Clear => (0., 0.),
                Cloud => (1., 0.),
                Rain => (0., 1.),
                Snow => (1., 1.),
                Fog | Unknown => (0., 2.),
            };
            let (width, height) = (atlas.width as f32 / 2., atlas.height as f32 / 3.);
            let scale = (240. / width).max(192. / height) * (1.028 + 0.01 * (time / 16.).sin());
            let mut transform = Matrix3x2::scale(scale, scale);
            transform.M31 = 122. - (column + 0.5) * width * scale + 1.5 * (time / 8.).sin();
            transform.M32 = 98. - (row + 0.5) * height * scale;
            let mut texture = self.weather_texture.borrow_mut();
            if texture.is_none() {
                *texture = Some(self.bitmap(atlas)?);
            }
            let field = unsafe {
                self.target.CreateBitmapBrush(
                    texture.as_ref().unwrap(),
                    None,
                    Some(&D2D1_BRUSH_PROPERTIES {
                        opacity: if sky == Unknown {
                            0.3
                        } else if night && sky != Clear {
                            0.53
                        } else {
                            0.98
                        },
                        transform,
                    }),
                )?
            };
            unsafe {
                self.target.FillRoundedRectangle(&area, &field);
            }
        }
        if ready && matches!(sky, Clear | Cloud | Snow | Fog) {
            let radiance = (0.9 + 0.1 * (time * 0.7).sin()) * if sky == Clear { 1. } else { 0.58 };
            let color = if night {
                (172, 211, 255, (70. * radiance) as u8)
            } else if twilight {
                (255, 174, 119, (131. * radiance) as u8)
            } else {
                (255, 240, 200, (105. * radiance) as u8)
            };
            let origin = (if night { 198. } else { 44. + sun * 156. }, 31.);
            let light = self.radial(
                origin,
                (91., 92.),
                (0., 0.),
                &[(0., color), (1., transparent(color))],
            )?;
            unsafe {
                self.target.FillRoundedRectangle(&area, &light);
            }
        }
        if ready && matches!(sky, Rain | Snow) {
            self.precipitation(time, sky == Snow)?;
        }
        let shadow = self.linear(
            (14., 117.),
            (215., 24.),
            &[
                (0., (4, 15, 31, 218)),
                (0.57, (8, 23, 43, 146)),
                (1., (4, 17, 41, 15)),
            ],
        )?;
        let floor = self.linear(
            (120., 120.),
            (120., 196.),
            &[(0., (8, 18, 40, 0)), (1., (3, 12, 29, 201))],
        )?;
        let outline = self.linear(
            (9., 2.),
            (242., 191.),
            &[(0., rim), (0.48, (204, 226, 255, 55)), (1., rim)],
        )?;
        unsafe {
            self.target.FillRoundedRectangle(&area, &shadow);
            self.target.FillRoundedRectangle(&area, &floor);
            self.target
                .DrawRoundedRectangle(&area, &outline, 0.8, None::<&ID2D1StrokeStyle>);
        }
        let ink = Ink {
            title: (247, 250, 255),
            detail: (216, 235, 255),
            accent: (193, 232, 255),
        };
        let title = sample.map_or("天气", |weather| weather.city.as_str());
        self.text(20., 16., 202., 15., title, ink.title, false)?;
        if let Some(data) = sample.filter(|weather| weather.temperature.is_some()) {
            let temperature = data.temperature.unwrap();
            self.display(
                (17., 43., 185., 53.),
                &format!("{temperature:.0}°"),
                ink.title,
                false,
            )?;
            let label = if data.expired {
                "最近样本".to_owned()
            } else if night {
                format!("夜间 · {}", data.condition)
            } else {
                data.condition.to_owned()
            };
            self.text(20., 108., 201., 14., &label, ink.title, false)?;
            let degree =
                |value: Option<f64>| value.map_or_else(|| "—".to_owned(), |v| format!("{v:.0}°"));
            let humidity = data
                .humidity
                .map_or_else(|| "—".to_owned(), |v| format!("{v:.0}%"));
            let range = format!(
                "高 {}   低 {}   湿度 {humidity}",
                degree(data.high),
                degree(data.low)
            );
            self.text(20., 136., 207., 11., &range, ink.detail, false)?;
        } else {
            self.text(20., 80., 201., 14., "等待天气数据", ink.title, false)?;
        }
        let status = sample.map_or("点击选择城市", |data| {
            if data.source.is_empty() {
                data.status
            } else {
                &data.source
            }
        });
        self.line((20., 158.), (224., 158.), (206, 236, 251, 74), 0.65)?;
        self.text(20., 169., 148., 10., status, ink.detail, false)?;
        if let Some(data) = sample.filter(|data| !data.source.is_empty()) {
            self.text(159., 169., 66., 10., data.status, ink.accent, false)?;
        }
        Ok(ink)
    }

    fn precipitation(&self, time: f32, snow: bool) -> Result<()> {
        let colors = [
            self.solid((228, 249, 255, 155))?,
            self.solid((201, 234, 251, 89))?,
        ];
        for i in 0..20 {
            let seed = i as f32;
            let speed = if snow {
                18. + (seed % 4.) * 3.
            } else {
                102. + (seed % 6.) * 7.
            };
            let y = 12. + (time * speed + 47. * seed) % 165.;
            let x = 16. + (37. * seed + 33.) % 207.;
            if snow {
                let drift = (y * 0.028 + seed).sin() * 7.;
                let radius = 0.65 + (seed % 3.) * 0.49;
                unsafe {
                    self.target
                        .FillEllipse(&ellipse((x + drift, y), (radius, radius)), &colors[i % 2]);
                }
            } else {
                let start = (x - y * 0.045, y);
                self.line(start, (start.0 - 2.0, y + 11.), (185, 222, 246, 96), 0.8)?;
            }
        }
        Ok(())
    }
}
