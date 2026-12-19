use std::{cell::RefCell, collections::BTreeMap};

use windows::{
    Win32::Graphics::{
        Direct2D::{Common::*, *},
        DirectWrite::*,
        Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM,
    },
    core::{Result, w},
};
use windows_numerics::{Matrix3x2, Vector2};

use super::{
    canvas::{Canvas, Color, Raster},
    draw::{self, Frame, Playback},
    manager::Palette,
};
use crate::{Theme, WidgetKind as Kind};

#[path = "weather_scene.rs"]
mod weather_scene;

type Point = (f32, f32);
type Rgba = (u8, u8, u8, u8);
type Stops<'a> = &'a [(f32, Rgba)];

#[derive(Clone, Copy)]
pub(super) struct Ink {
    pub(super) title: Color,
    pub(super) detail: Color,
    pub(super) accent: Color,
}

impl From<Palette> for Ink {
    fn from(p: Palette) -> Self {
        Self {
            title: p.ink,
            detail: p.muted,
            accent: p.accent(),
        }
    }
}

fn tinted((r, g, b): Color, alpha: u8) -> Rgba {
    (r, g, b, alpha)
}

const PRISM: Stops = &[
    (0., (204, 249, 255, 190)),
    (0.35, (240, 251, 255, 215)),
    (0.66, (226, 205, 249, 130)),
    (1., (178, 207, 249, 92)),
];
const WARM: Stops = &[
    (0., (255, 255, 244, 255)),
    (0.4, (255, 224, 157, 250)),
    (1., (228, 146, 108, 245)),
];
const COOL: Stops = &[
    (0., (249, 255, 255, 255)),
    (0.4, (174, 230, 252, 250)),
    (1., (112, 145, 224, 228)),
];
const ROSE: Stops = &[
    (0., (255, 250, 255, 255)),
    (0.45, (225, 196, 240, 242)),
    (1., (167, 131, 211, 223)),
];

thread_local! {
    static ART: RefCell<Option<Renderer>> = const { RefCell::new(None) };
}

pub(super) fn release() {
    ART.with_borrow_mut(|cached| *cached = None);
}

pub(super) fn invalidate_backdrop(kind: Kind) {
    ART.with_borrow(|cached| {
        if let Some(renderer) = cached {
            renderer.backdrops.borrow_mut().remove(&kind);
        }
    });
}

pub(super) fn paint(canvas: &Canvas, kind: Kind, frame: &Frame<'_>) -> Option<Ink> {
    ART.with_borrow_mut(|cached| {
        if cached.is_none() {
            *cached = Renderer::new().ok();
        }
        let result = cached.as_ref()?.paint(canvas, kind, frame);
        if result.is_err() {
            *cached = None;
        }
        result.ok()
    })
}

#[derive(Clone, Copy)]
enum Segment {
    Line(Point),
    Curve(Point, Point, Point),
}

#[derive(Clone, Copy, Eq, PartialEq, Ord, PartialOrd)]
enum Face {
    Text,
    Number,
    Clock,
}

pub(super) struct Renderer {
    factory: ID2D1Factory,
    target: ID2D1DCRenderTarget,
    fonts: IDWriteFactory,
    format_cache: RefCell<BTreeMap<(u16, bool, Face), IDWriteTextFormat>>,
    bonsai_texture: RefCell<Option<ID2D1Bitmap>>,
    weather_texture: RefCell<Option<ID2D1Bitmap>>,
    backdrops: RefCell<BTreeMap<Kind, ID2D1Bitmap>>,
}

impl Renderer {
    fn new() -> Result<Self> {
        unsafe {
            let factory: ID2D1Factory = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
            let target = factory.CreateDCRenderTarget(&D2D1_RENDER_TARGET_PROPERTIES {
                pixelFormat: D2D1_PIXEL_FORMAT {
                    format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    alphaMode: D2D1_ALPHA_MODE_IGNORE,
                },
                dpiX: 96.,
                dpiY: 96.,
                ..Default::default()
            })?;
            target.SetAntialiasMode(D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
            target.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            let fonts = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
            Ok(Self {
                factory,
                target,
                fonts,
                format_cache: RefCell::new(BTreeMap::new()),
                bonsai_texture: RefCell::new(None),
                weather_texture: RefCell::new(None),
                backdrops: RefCell::default(),
            })
        }
    }

    fn paint(&self, canvas: &Canvas, kind: Kind, frame: &Frame<'_>) -> Result<Ink> {
        let (width, height) = (f64::from(frame.size.0), f64::from(frame.size.1));
        let (dc, rect) = canvas.device(width, height);
        let (x, y) = (
            rect.right as f32 / width as f32,
            rect.bottom as f32 / height as f32,
        );
        unsafe {
            self.target.BindDC(dc, &rect)?;
            self.target.SetTransform(&Matrix3x2::scale(x, y));
            self.target.BeginDraw();
        }
        let result = self.scene(kind, frame).and_then(|ink| {
            match kind {
                Kind::Bonsai | Kind::Tide | Kind::Orrery => {
                    draw::ambient_labels(self, kind, frame, ink)?
                }
                Kind::Clock | Kind::DigitalClock => draw::clock_labels(self, kind, frame, ink)?,
                _ => {}
            }
            Ok(ink)
        });
        unsafe { self.target.EndDraw(None, None)? };
        result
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
    ) -> Result<()> {
        self.write((x, y, width, size), value, color, center, Face::Text)
    }

    pub(super) fn display(
        &self,
        bounds: (f64, f64, f64, f64),
        value: &str,
        color: Color,
        center: bool,
    ) -> Result<()> {
        self.write(bounds, value, color, center, Face::Number)
    }

    pub(super) fn clock_digits(&self, value: u16, x: f64, color: Color) -> Result<()> {
        self.write(
            (x - 51., 42., 102., 68.),
            &format!("{value:02}"),
            color,
            true,
            Face::Clock,
        )
    }

    fn write(
        &self,
        (x, y, width, size): (f64, f64, f64, f64),
        value: &str,
        (r, g, b): Color,
        center: bool,
        face: Face,
    ) -> Result<()> {
        let format = self.font(size as u16, center, face)?;
        let value = value.encode_utf16().collect::<Vec<_>>();
        let brush = self.solid((r, g, b, 255))?;
        let bounds = D2D_RECT_F {
            left: x as f32,
            top: y as f32,
            right: (x + width) as f32,
            bottom: (y + size * 1.6) as f32,
        };
        unsafe {
            self.target.DrawText(
                &value,
                &format,
                &bounds,
                &brush,
                D2D1_DRAW_TEXT_OPTIONS_CLIP,
                DWRITE_MEASURING_MODE_NATURAL,
            )
        };
        Ok(())
    }

    fn font(&self, size: u16, center: bool, face: Face) -> Result<IDWriteTextFormat> {
        let key = (size, center, face);
        if let Some(format) = self.format_cache.borrow().get(&key) {
            return Ok(format.clone());
        }
        let format = unsafe {
            let (family, weight) = match face {
                Face::Text => (w!("Microsoft YaHei UI"), DWRITE_FONT_WEIGHT_MEDIUM),
                Face::Number => (w!("Segoe UI"), DWRITE_FONT_WEIGHT_LIGHT),
                Face::Clock => (w!("Segoe UI"), DWRITE_FONT_WEIGHT_SEMI_BOLD),
            };
            let format = self.fonts.CreateTextFormat(
                family,
                None::<&IDWriteFontCollection>,
                weight,
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                f32::from(size),
                w!("zh-CN"),
            )?;
            format.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
            if center {
                format.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER)?;
            }
            let ellipsis = self.fonts.CreateEllipsisTrimmingSign(&format)?;
            format.SetTrimming(
                &DWRITE_TRIMMING {
                    granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER,
                    delimiter: 0,
                    delimiterCount: 0,
                },
                &ellipsis,
            )?;
            format
        };
        self.format_cache.borrow_mut().insert(key, format.clone());
        Ok(format)
    }

    fn scene(&self, kind: Kind, f: &Frame<'_>) -> Result<Ink> {
        if kind == Kind::Weather {
            return self.weather(f);
        }
        let size = (f.size.0 as f32, f.size.1 as f32);
        let landscape = matches!(kind, Kind::Bonsai | Kind::Tide | Kind::Orrery);
        let (colors, ink, center, glow): ([Rgba; 3], Ink, Point, Rgba) = match (kind, f.data.theme)
        {
            (_, theme) if landscape => (
                if theme == Theme::Sky {
                    [
                        (88, 121, 158, 255),
                        (79, 113, 155, 255),
                        (73, 105, 150, 255),
                    ]
                } else {
                    [(23, 44, 91, 255), (20, 41, 84, 255), (27, 55, 108, 255)]
                },
                Ink {
                    title: (255, 250, 239),
                    detail: (233, 243, 251),
                    accent: (249, 252, 255),
                },
                match kind {
                    Kind::Bonsai => (102., 82.),
                    Kind::Tide => (168., 109.),
                    _ => (166., 60.),
                },
                match (kind, theme) {
                    (Kind::Bonsai, Theme::Sky) => (170, 225, 193, 72),
                    (Kind::Bonsai, _) => (132, 194, 178, 64),
                    (Kind::Tide, Theme::Sky) => (143, 221, 242, 82),
                    (Kind::Tide, _) => (105, 168, 236, 76),
                    (_, Theme::Sky) => (226, 197, 244, 68),
                    _ => (183, 151, 249, 79),
                },
            ),
            (_, theme) => (
                if theme == Theme::Sky {
                    [(47, 74, 97, 255), (27, 53, 75, 255), (18, 35, 59, 255)]
                } else {
                    [(50, 47, 75, 255), (33, 35, 67, 255), (22, 24, 51, 255)]
                },
                Ink {
                    title: (246, 248, 255),
                    detail: (186, 208, 231),
                    accent: (219, 238, 252),
                },
                (size.0 * 0.66, size.1 * 0.34),
                match kind {
                    Kind::Focus | Kind::Hourglass => (184, 134, 205, 80),
                    Kind::SunPath => (255, 175, 116, 66),
                    Kind::Clock | Kind::DigitalClock => (158, 208, 240, 68),
                    Kind::Moon | Kind::BreathingOrb => (129, 133, 242, 74),
                    _ => (176, 219, 255, 38),
                },
            ),
        };
        let palette = f.palette(kind);
        let ink = palette.map_or(ink, Ink::from);
        let divider = match kind {
            Kind::Bonsai
            | Kind::Tide
            | Kind::Orrery
            | Kind::SunPath
            | Kind::Hourglass
            | Kind::YearDots => Some(156.),
            Kind::Music => Some(128.),
            _ => None,
        };
        if let Some(image) = f.backdrop {
            self.backdrop(kind, image, size)?;
            if let (Some(y), Some(p)) = (divider, palette) {
                self.line((18., y), (size.0 - 18., y), tinted(p.ink, 43), 0.65)?;
            } else {
                self.footer(size.0, divider)?;
            }
        } else {
            self.glass(
                size,
                colors,
                center,
                glow,
                landscape.then_some((f.data.theme, f.scene_x)),
                divider,
            )?;
        }
        match kind {
            Kind::Tide => self.tide(f),
            Kind::Orrery => self.orrery(f),
            Kind::Bonsai => self.bonsai(f),
            Kind::Clock => self.clock(f),
            Kind::DigitalClock => {
                let brush =
                    self.solid(palette.map_or((246, 247, 250, 210), |p| tinted(p.ink, 210)))?;
                for y in [77., 101.] {
                    unsafe {
                        self.target
                            .FillEllipse(&ellipse((122., y), (2.4, 2.4)), &brush);
                    }
                }
                Ok(())
            }
            Kind::Music => self.music(f, ink),
            Kind::Focus => self.focus(f),
            Kind::SunPath => self.projected((0.8, 0.8), (24., -4.), || self.daylight(f)),
            Kind::Hourglass => self.projected((1., 0.92), (24., -12.), || self.hourglass(f)),
            _ if kind.photo().is_some() => self.photo(f, ink),
            _ => Ok(()),
        }?;
        if landscape {
            self.action_glass(
                match kind {
                    Kind::Tide => 104.,
                    Kind::Orrery => 73.,
                    _ => 96.,
                },
                f.data.theme,
            )?;
        }
        Ok(ink)
    }

    fn projected(
        &self,
        scale: Point,
        offset: Point,
        draw: impl FnOnce() -> Result<()>,
    ) -> Result<()> {
        unsafe {
            let mut base = Matrix3x2::default();
            self.target.GetTransform(&mut base);
            self.target.SetTransform(&Matrix3x2 {
                M11: base.M11 * scale.0,
                M22: base.M22 * scale.1,
                M31: base.M31 + base.M11 * offset.0,
                M32: base.M32 + base.M22 * offset.1,
                ..base
            });
            let result = draw();
            self.target.SetTransform(&base);
            result
        }
    }

    fn backdrop(&self, kind: Kind, image: &Raster, (width, height): Point) -> Result<()> {
        let bounds = D2D_RECT_F {
            left: 0.,
            top: 0.,
            right: width,
            bottom: height,
        };
        // Animated hands, sand and waves redraw independently from the
        // desktop sample. Upload a background only after its pixels change.
        let mut cache = self.backdrops.borrow_mut();
        let texture = match cache.entry(kind) {
            std::collections::btree_map::Entry::Occupied(item) => item.into_mut(),
            std::collections::btree_map::Entry::Vacant(item) => item.insert(self.bitmap(image)?),
        };
        unsafe {
            self.target.Clear(Some(&rgba((0, 0, 0, 255))));
            self.target.DrawBitmap(
                &*texture,
                Some(&bounds),
                1.,
                D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
                None,
            );
        }
        Ok(())
    }

    fn glass(
        &self,
        (w, h): Point,
        colors: [Rgba; 3],
        center: Point,
        glow: Rgba,
        scene: Option<(Theme, f32)>,
        divider: Option<f32>,
    ) -> Result<()> {
        unsafe { self.target.Clear(Some(&rgba(colors[2]))) };
        let tint = self.linear(
            (19., 7.),
            (w - 38., h - 5.),
            &[(0., colors[0]), (0.48, colors[1]), (1., colors[2])],
        )?;
        let film = D2D1_ROUNDED_RECT {
            rect: D2D_RECT_F {
                left: 0.,
                top: 0.,
                right: w,
                bottom: h,
            },
            radiusX: 23.,
            radiusY: 23.,
        };
        let glow_fill = self.radial(
            center,
            (w * 0.52, h * 0.54),
            (0., 0.),
            &[(0., glow), (1., transparent(glow))],
        )?;
        let rim = self.linear(
            (19., 5.),
            (w - 56., h - 1.),
            &[
                (0., (239, 249, 255, 118)),
                (0.36, (229, 251, 255, 68)),
                (0.65, (185, 222, 248, 22)),
                (1., (201, 229, 252, 72)),
            ],
        )?;
        let inner = D2D1_ROUNDED_RECT {
            rect: D2D_RECT_F {
                left: 1.35,
                top: 1.35,
                right: w - 1.35,
                bottom: h - 1.35,
            },
            radiusX: 21.7,
            radiusY: 21.7,
        };
        unsafe {
            self.target.FillRoundedRectangle(&film, &tint);
        }
        if let Some((theme, origin)) = scene {
            self.landscape(theme, origin)?;
        }
        unsafe {
            self.target.FillRoundedRectangle(&film, &glow_fill);
            if scene.is_some() {
                rim.SetOpacity(0.38);
                self.target
                    .DrawRoundedRectangle(&inner, &rim, 3.1, None::<&ID2D1StrokeStyle>);
                rim.SetOpacity(1.0);
            }
            self.target
                .DrawRoundedRectangle(&inner, &rim, 0.8, None::<&ID2D1StrokeStyle>);
        }
        self.footer(w, divider)
    }

    fn footer(&self, w: f32, divider: Option<f32>) -> Result<()> {
        if let Some(y) = divider {
            let (left, right) = ((202, 229, 252, 85), (202, 229, 252, 15));
            let footer = self.linear((18., y), (w - 19., y), &[(0., left), (1., right)])?;
            unsafe {
                self.target.DrawLine(
                    v((18., y)),
                    v((w - 18., y)),
                    &footer,
                    0.65,
                    None::<&ID2D1StrokeStyle>,
                );
            }
        }
        Ok(())
    }

    fn landscape(&self, theme: Theme, origin: f32) -> Result<()> {
        let sky = theme == Theme::Sky;
        if sky {
            self.halo((47., 112.), (144., 33.), (250, 229, 215, 54))?;
        } else {
            let aurora = self.linear(
                (73., 117.),
                (240., 21.),
                &[
                    (0., (85, 85, 219, 0)),
                    (0.37, (77, 125, 234, 30)),
                    (0.7, (55, 226, 222, 72)),
                    (1., (84, 143, 247, 0)),
                ],
            )?;
            let veil = self.path(
                (49., 126.),
                &[Segment::Curve((145., 112.), (214., 94.), (246., 14.))],
                false,
            )?;
            unsafe {
                for (width, opacity) in [(27., 0.12), (19., 0.24), (13., 0.34), (6., 0.30)] {
                    aurora.SetOpacity(opacity);
                    self.target
                        .DrawGeometry(&veil, &aurora, width, None::<&ID2D1StrokeStyle>);
                }
            }
            for (x, y, a) in [
                (29., 31., 100),
                (53., 48., 76),
                (88., 28., 54),
                (123., 38., 63),
                (150., 68., 48),
                (185., 25., 109),
                (211., 41., 69),
                (232., 68., 97),
            ] {
                let dot = self.solid((208, 230, 251, a))?;
                unsafe {
                    self.target
                        .FillEllipse(&ellipse((x, y), (0.55, 0.55)), &dot)
                };
            }
        }
        for layer in 0..3 {
            let index = layer as f32;
            let y_at = |x: f32| {
                let p = (origin + x) * (0.019 - index * 0.0026) + index * 1.8;
                103. + index * 18. + p.sin() * (7. + index * 3.) + (p * 2.3 + index).sin() * 4.6
            };
            let mut outline: Vec<_> = (0..8)
                .map(|i| {
                    let dx = 244. / 8.;
                    let x = i as f32 * dx;
                    let next = x + dx;
                    let slope = |at| (y_at(at + 0.25) - y_at(at - 0.25)) * 2.;
                    Segment::Curve(
                        (x + dx / 3., y_at(x) + slope(x) * dx / 3.),
                        (next - dx / 3., y_at(next) - slope(next) * dx / 3.),
                        (next, y_at(next)),
                    )
                })
                .collect();
            outline.extend([Segment::Line((244., 196.)), Segment::Line((0., 196.))]);
            let ridge = self.path((0., y_at(0.)), &outline, true)?;
            let color = if sky {
                [
                    (118, 155, 192, 158),
                    (60, 96, 150, 165),
                    (133, 167, 206, 147),
                ][layer]
            } else {
                [(12, 36, 86, 111), (7, 30, 73, 143), (18, 42, 96, 167)][layer]
            };
            let brush = self.linear(
                (30., 93. + index * 13.),
                (131., 190.),
                &[
                    (0., color),
                    (0.65, (color.0, color.1, color.2, color.3 / 2)),
                    (1., transparent(color)),
                ],
            )?;
            unsafe {
                self.target
                    .FillGeometry(&ridge, &brush, None::<&ID2D1Brush>)
            };
        }
        Ok(())
    }

    fn action_glass(&self, w: f32, theme: Theme) -> Result<()> {
        let shape = D2D1_ROUNDED_RECT {
            rect: D2D_RECT_F {
                left: 15.,
                top: 162.,
                right: 15. + w,
                bottom: 188.,
            },
            radiusX: 13.,
            radiusY: 13.,
        };
        let fill = self.linear(
            (22., 164.),
            (60., 189.),
            &[
                (
                    0.,
                    (219, 244, 255, if theme == Theme::Sky { 38 } else { 52 }),
                ),
                (1., (78, 120, 179, 25)),
            ],
        )?;
        let edge = self.linear(
            (21., 165.),
            (15. + w, 188.),
            &[
                (0., (238, 252, 255, 139)),
                (0.38, (209, 236, 255, 58)),
                (1., (180, 218, 251, 0)),
            ],
        )?;
        unsafe {
            self.target.FillRoundedRectangle(&shape, &fill);
            self.target
                .DrawRoundedRectangle(&shape, &edge, 0.6, None::<&ID2D1StrokeStyle>);
        }
        Ok(())
    }

    fn reflected_light(&self, origin: Point, size: f32, color: Rgba) -> Result<()> {
        let (x, y) = origin;
        self.halo(origin, (size * 0.64, 12.), color)?;
        for (i, flip) in [1., -1., 1., -1.].into_iter().enumerate() {
            let phase = i as f32 * 1.6;
            let shimmer = self.linear(
                (x - size, y),
                (x + size, y),
                &[
                    (0., transparent(color)),
                    (0.26, transparent(color)),
                    (0.5, (color.0, color.1, color.2, color.3.saturating_add(62))),
                    (0.72, color),
                    (1., transparent(color)),
                ],
            )?;
            let beam = self.path(
                (x - size, y + flip * 12. + phase),
                &[Segment::Curve(
                    (x - size * 0.45, y + flip * 7. - phase),
                    (x + size * 0.32, y - flip * 10. + phase),
                    (x + size, y - flip * 5. - phase),
                )],
                false,
            )?;
            unsafe {
                self.target.DrawGeometry(
                    &beam,
                    &shimmer,
                    if i == 0 { 1.1 } else { 0.54 },
                    None::<&ID2D1StrokeStyle>,
                )
            };
        }
        Ok(())
    }

    fn clock(&self, f: &Frame<'_>) -> Result<()> {
        let center = (122., 98.);
        let radius = 82.;
        let palette = f.palette(Kind::Clock);
        let face_colors = if let Some(p) = palette {
            let (color, alpha) = p.control_tint();
            [
                (0., tinted(color, alpha / 2)),
                (0.72, tinted(color, alpha)),
                (1., tinted(p.ink, 14)),
            ]
        } else {
            [
                (0., (19, 43, 69, 153)),
                (0.72, (20, 37, 64, 190)),
                (1., (144, 188, 219, 54)),
            ]
        };
        let outline = self.linear(
            (73., 40.),
            (171., 145.),
            &[
                (0., (230, 251, 255, 182)),
                (0.45, (177, 212, 238, 55)),
                (1., (229, 237, 252, 98)),
            ],
        )?;
        let face = self.radial(center, (radius, radius), (0., 0.), &face_colors)?;
        unsafe {
            self.target
                .FillEllipse(&ellipse(center, (radius, radius)), &face);
            self.target.DrawEllipse(
                &ellipse(center, (radius, radius)),
                &outline,
                1.4,
                None::<&ID2D1StrokeStyle>,
            );
            self.target.DrawEllipse(
                &ellipse(center, (76., 76.)),
                &self.solid(palette.map_or((255, 255, 255, 35), |p| tinted(p.ink, 35)))?,
                0.6,
                None::<&ID2D1StrokeStyle>,
            );
        }
        let dial = |length: f32, angle: f32| {
            (
                center.0 + length * angle.sin(),
                center.1 - length * angle.cos(),
            )
        };
        let tau = std::f32::consts::TAU;
        for tick in 0..60 {
            let major = tick % 5 == 0;
            let angle = tick as f32 * tau / 60.;
            self.line(
                dial(if major { 71. } else { 74. }, angle),
                dial(77., angle),
                tinted(
                    palette.map_or((237, 246, 255), |p| p.ink),
                    if major { 185 } else { 65 },
                ),
                if major { 1.2 } else { 0.6 },
            )?;
        }
        let secs = f32::from(f.local.wSecond)
            + if f.data.reduced_motion {
                0.
            } else {
                f32::from(f.local.wMilliseconds) / 1000.
            };
        let mins = f32::from(f.local.wMinute) + secs / 60.;
        let hrs = f32::from(f.local.wHour % 12) + mins / 60.;
        self.line(
            center,
            dial(37., hrs * tau / 12.),
            palette.map_or((250, 251, 255, 255), |p| tinted(p.ink, 255)),
            4.5,
        )?;
        self.line(
            center,
            dial(56., mins * tau / 60.),
            palette.map_or((229, 246, 255, 251), |p| tinted(p.ink, 251)),
            2.5,
        )?;
        self.line(
            dial(-10., secs * tau / 60.),
            dial(65., secs * tau / 60.),
            palette.map_or((255, 177, 151, 255), |p| tinted(p.accent(), 255)),
            1.1,
        )?;
        if let Some(p) = palette {
            unsafe {
                self.target.FillEllipse(
                    &ellipse(center, (3.6, 3.6)),
                    &self.solid(tinted(p.ink, 255))?,
                );
                self.target.FillEllipse(
                    &ellipse(center, (2., 2.)),
                    &self.solid(tinted(p.accent(), 255))?,
                );
            }
            Ok(())
        } else {
            self.sphere(center, 3.6, WARM)
        }
    }

    fn music(&self, f: &Frame<'_>, ink: Ink) -> Result<()> {
        let palette = f.palette(Kind::Music);
        let jacket = rounded((16., 46., 74., 104.), 10.);
        self.halo((44., 102.), (36., 13.), (152, 154, 240, 90))?;
        if let Some(cover) = f.picture {
            self.bitmap_inside(cover, &jacket, true)?;
        } else {
            let glass = self.linear(
                (17., 45.),
                (76., 110.),
                &[
                    (0., (155, 114, 176, 232)),
                    (0.5, (82, 69, 143, 195)),
                    (1., (41, 47, 102, 166)),
                ],
            )?;
            let groove = self.solid((221, 231, 255, 110))?;
            let core = self.solid((227, 184, 230, 208))?;
            unsafe {
                self.target.FillRoundedRectangle(&jacket, &glass);
                for r in [9., 14., 18.] {
                    self.target.DrawEllipse(
                        &ellipse((45., 75.), (r, r)),
                        &groove,
                        0.55,
                        None::<&ID2D1StrokeStyle>,
                    );
                }
                self.target
                    .FillEllipse(&ellipse((45., 75.), (2.8, 2.8)), &core);
            }
        }
        let edge = self.linear((17., 45.), (74., 104.), PRISM)?;
        unsafe {
            self.target
                .DrawRoundedRectangle(&jacket, &edge, 0.72, None::<&ID2D1StrokeStyle>);
        }
        self.text(18., 14., 172., 13., "当前曲目", ink.title, false)?;
        if let Some(media) = f.media {
            self.text(86., 43., 144., 16., &media.title, ink.title, false)?;
            if !media.artist.is_empty() {
                self.text(86., 65., 144., 11., &media.artist, ink.detail, false)?;
            }
            let state_color = if media.state == Playback::Playing {
                palette.map_or((164, 232, 202), Palette::success)
            } else {
                ink.detail
            };
            let dot = self.solid((state_color.0, state_color.1, state_color.2, 237))?;
            unsafe {
                self.target
                    .FillEllipse(&ellipse((88.5, 90.), (2.1, 2.1)), &dot);
            }
            self.text(96., 83., 132., 11., media.state.label(), state_color, false)?;
            if let Some(label) = media.control() {
                let play = rounded((84., 104., 147., 123.), 9.5);
                let fill =
                    self.solid(palette.map_or((160, 179, 237, 53), |p| tinted(p.accent(), 39)))?;
                unsafe {
                    self.target.FillRoundedRectangle(&play, &fill);
                    self.target
                        .DrawRoundedRectangle(&play, &edge, 0.52, None::<&ID2D1StrokeStyle>);
                }
                self.text(87., 105., 57., 11., label, ink.title, true)?;
            }
        } else {
            self.text(86., 60., 134., 14., "等待播放", ink.detail, false)?;
        }
        let volume = f
            .volume
            .map_or_else(|| "声音设置".to_owned(), |v| format!("音量 {v}%"));
        self.text(18., 135., 130., 11., &volume, ink.detail, false)?;
        if f.volume.is_some() {
            self.display((151., 129., 36., 19.), "−", ink.title, true)?;
            self.display((194., 129., 36., 19.), "+", ink.title, true)?;
        }
        Ok(())
    }

    fn photo(&self, f: &Frame<'_>, ink: Ink) -> Result<()> {
        let (w, h) = (f.size.0 as f32, f.size.1 as f32);
        let frame = rounded((5., 5., w - 5., h - 5.), 20.);
        if let Some(photo) = f.picture {
            self.bitmap_inside(photo, &frame, f.photo_empty)?;
        }
        if f.photo_empty {
            let haze = self.linear(
                (4., h * 0.52),
                (4., h),
                &[(0., (13, 27, 52, 0)), (1., (11, 22, 47, 210))],
            )?;
            unsafe {
                self.target.FillRoundedRectangle(&frame, &haze);
            }
            self.text(
                20.,
                f64::from(h) - 33.,
                f64::from(w) - 40.,
                13.,
                "＋ 添加照片",
                ink.title,
                false,
            )?;
        }
        let rim = self.linear(
            (6., 6.),
            (w - 10., h - 8.),
            &[
                (0., (236, 248, 255, 194)),
                (0.44, (196, 230, 253, 62)),
                (
                    1.,
                    if f.data.theme == Theme::Sky {
                        (185, 227, 253, 114)
                    } else {
                        (191, 169, 245, 129)
                    },
                ),
            ],
        )?;
        unsafe {
            self.target
                .DrawRoundedRectangle(&frame, &rim, 0.72, None::<&ID2D1StrokeStyle>);
        }
        Ok(())
    }

    fn bitmap_inside(&self, image: &Raster, frame: &D2D1_ROUNDED_RECT, crop: bool) -> Result<()> {
        let bounds = frame.rect;
        let (w, h) = (bounds.right - bounds.left, bounds.bottom - bounds.top);
        let (iw, ih) = (image.width as f32, image.height as f32);
        let scale = if crop {
            (w / iw).max(h / ih)
        } else {
            (w / iw).min(h / ih)
        };
        let mut transform = Matrix3x2::scale(scale, scale);
        transform.M31 = bounds.left + (w - iw * scale) * 0.5;
        transform.M32 = bounds.top + (h - ih * scale) * 0.5;
        let bitmap = self.bitmap(image)?;
        let mut clipped = *frame;
        if !crop {
            clipped.rect = D2D_RECT_F {
                left: transform.M31,
                top: transform.M32,
                right: transform.M31 + iw * scale,
                bottom: transform.M32 + ih * scale,
            };
        }
        unsafe {
            let brush = self.target.CreateBitmapBrush(
                &bitmap,
                None,
                Some(&D2D1_BRUSH_PROPERTIES {
                    opacity: 1.,
                    transform,
                }),
            )?;
            self.target.FillRoundedRectangle(&clipped, &brush);
        }
        Ok(())
    }

    fn bitmap(&self, image: &Raster) -> Result<ID2D1Bitmap> {
        let size = D2D_SIZE_U {
            width: image.width as u32,
            height: image.height as u32,
        };
        let properties = D2D1_BITMAP_PROPERTIES {
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
            },
            dpiX: 96.,
            dpiY: 96.,
        };
        unsafe {
            self.target.CreateBitmap(
                size,
                Some(image.premultiplied_bgra().as_ptr().cast()),
                size.width * 4,
                &properties,
            )
        }
    }

    fn focus(&self, f: &Frame<'_>) -> Result<()> {
        let timer = &f.data.focus;
        let elapsed = (1. - timer.remaining_ms(f.now) as f32 / (timer.duration() as f32 * 1000.))
            .clamp(0., 1.);
        let palette = f.palette(Kind::Focus);
        let track = self.solid(palette.map_or((217, 229, 255, 85), |p| tinted(p.ink, 40)))?;
        let progress =
            self.solid(palette.map_or((101, 178, 253, 254), |p| tinted(p.accent(), 255)))?;
        let edge = self.solid(palette.map_or((226, 238, 255, 102), |p| tinted(p.ink, 40)))?;
        let primary = palette.map_or((112, 174, 250, 74), |p| tinted(p.accent(), 39));
        let secondary = palette.map_or((215, 232, 255, 37), |p| {
            let (color, a) = p.control_tint();
            tinted(color, a)
        });
        unsafe {
            self.target
                .FillRoundedRectangle(&rounded((16., 117., 228., 121.), 2.), &track);
            if elapsed > 0. {
                self.target.FillRoundedRectangle(
                    &rounded((16., 117., 16. + 212. * elapsed, 121.), 2.),
                    &progress,
                );
            }
            for (x, rgba) in [(16., primary), (129., secondary)] {
                let rect = rounded((x, 146., x + 99., 178.), 10.);
                self.target.FillRoundedRectangle(&rect, &self.solid(rgba)?);
                self.target
                    .DrawRoundedRectangle(&rect, &edge, 0.9, None::<&ID2D1StrokeStyle>);
            }
        }
        Ok(())
    }

    fn daylight(&self, f: &Frame<'_>) -> Result<()> {
        let arc = Segment::Curve((43., 14.), (201., 14.), (213., 132.));
        let path = self.path((31., 132.), &[arc], true)?;
        let arch = self.path((31., 132.), &[arc], false)?;
        let sky = self.linear(
            (95., 38.),
            (177., 138.),
            &[
                (0., (252, 200, 180, 103)),
                (0.53, (191, 171, 238, 51)),
                (1., (125, 197, 249, 22)),
            ],
        )?;
        let light = self.linear((36., 132.), (212., 82.), PRISM)?;
        unsafe {
            self.target.FillGeometry(&path, &sky, None::<&ID2D1Brush>);
            self.target
                .DrawGeometry(&arch, &light, 1.0, None::<&ID2D1StrokeStyle>);
            self.target.DrawLine(
                v((31., 132.)),
                v((213., 132.)),
                &light,
                0.65,
                None::<&ID2D1StrokeStyle>,
            );
        }
        for i in 0..9 {
            let x = 40. + i as f32 * 20.5;
            self.line(
                (x, 132.),
                (x, if i % 4 == 0 { 137. } else { 134.5 }),
                (212, 231, 247, 111),
                0.7,
            )?;
        }
        if let Some(progress) = f.daylight.and_then(|value| value.progress(f.now as i64)) {
            let p = progress as f32;
            let center = (
                34. + 176. * p,
                131. - 87. * (std::f32::consts::PI * p).sin(),
            );
            self.halo(center, (28., 28.), (255, 203, 141, 114))?;
            self.sphere(center, 10.5, WARM)?;
        }
        Ok(())
    }

    fn hourglass(&self, f: &Frame<'_>) -> Result<()> {
        let timer = &f.data.hourglass;
        let remaining =
            (timer.remaining_ms(f.now) as f32 / (timer.duration() as f32 * 1000.)).clamp(0., 1.);
        self.halo((149., 142.), (54., 13.), (184, 157, 245, 92))?;
        let frame = self.path(
            (112., 43.),
            &[
                Segment::Line((187., 43.)),
                Segment::Curve((184., 66.), (161., 77.), (153., 91.)),
                Segment::Curve((160., 104.), (182., 113.), (187., 139.)),
                Segment::Line((112., 139.)),
                Segment::Curve((117., 113.), (139., 104.), (146., 91.)),
                Segment::Curve((138., 77.), (115., 66.), (112., 43.)),
            ],
            true,
        )?;
        let glass = self.linear(
            (113., 58.),
            (185., 118.),
            &[
                (0., (239, 238, 255, 95)),
                (0.34, (201, 225, 255, 23)),
                (0.78, (196, 179, 239, 42)),
                (1., (235, 226, 255, 101)),
            ],
        )?;
        let rim = self.linear((114., 41.), (186., 140.), PRISM)?;
        unsafe {
            self.target
                .FillGeometry(&frame, &glass, None::<&ID2D1Brush>);
            self.target
                .DrawGeometry(&frame, &rim, 1.15, None::<&ID2D1StrokeStyle>);
        }
        let sand = self.linear((149., 48.), (151., 136.), WARM)?;
        let peak = 135. - 31. * (1. - remaining);
        let depth = 86. - 35. * remaining.sqrt();
        if remaining > 0. {
            let w = ((86. - depth) * 0.7).clamp(2., 25.);
            let upper = self.path(
                (149.5 - w, depth),
                &[
                    Segment::Curve((130., 74.), (140., 81.), (149.5, 89.)),
                    Segment::Curve((159., 81.), (169., 74.), (149.5 + w, depth)),
                ],
                true,
            )?;
            unsafe { self.target.FillGeometry(&upper, &sand, None::<&ID2D1Brush>) };
        }
        if remaining < 1. {
            let lower = self.path(
                (119., 136.),
                &[
                    Segment::Curve((135., 133.), (143., peak), (149.5, peak)),
                    Segment::Curve((156., peak), (166., 133.), (180., 136.)),
                ],
                true,
            )?;
            unsafe { self.target.FillGeometry(&lower, &sand, None::<&ID2D1Brush>) };
        }
        if timer.running() {
            self.line((149.5, 89.), (149.5, peak), (255, 226, 182, 113), 0.65)?;
        }
        for y in [42., 140.] {
            unsafe {
                self.target
                    .FillEllipse(&ellipse((149.5, y), (38., 3.4)), &glass);
                self.target.DrawEllipse(
                    &ellipse((149.5, y), (38., 3.4)),
                    &rim,
                    0.65,
                    None::<&ID2D1StrokeStyle>,
                );
            }
        }
        Ok(())
    }

    fn tide(&self, f: &Frame<'_>) -> Result<()> {
        let timer = &f.data.tide;
        let phase =
            draw::scene_seconds(60, timer.remaining_ms(f.now), f.data.reduced_motion) as f32;
        let t = phase * std::f32::consts::FRAC_PI_4;
        let surge = t.sin() * 8.5;
        let side = (t + 1.6).sin() * 4.5;
        let crest = |offset: f32| {
            [
                Segment::Curve(
                    (55., 76. + surge + offset),
                    (92., 135. + side + offset),
                    (141., 120. + side + offset),
                ),
                Segment::Curve(
                    (182., 116. + side + offset),
                    (217., 93. + surge + offset),
                    (244., 105. + offset),
                ),
            ]
        };
        let start = (0., 116. + surge * 0.28);
        let top = crest(0.);
        let water = self.path(
            start,
            &[
                top[0],
                top[1],
                Segment::Line((244., 196.)),
                Segment::Line((0., 196.)),
            ],
            true,
        )?;
        let sky = f.data.theme == Theme::Sky;
        let depth = self.linear(
            (120., 106.),
            (112., 198.),
            &[
                (0., (106, 205, 255, 119)),
                (0.25, (18, 124, 196, 126)),
                (
                    0.61,
                    if sky {
                        (34, 140, 199, 96)
                    } else {
                        (13, 91, 171, 138)
                    },
                ),
                (1., (17, 65, 122, 68)),
            ],
        )?;
        unsafe {
            self.target
                .FillGeometry(&water, &depth, None::<&ID2D1Brush>)
        };
        for (offset, width, strength) in [(0., 1.25, 247u8), (2.4, 0.73, 156), (5.0, 0.54, 96)] {
            let edge = self.path((start.0, start.1 + offset), &crest(offset), false)?;
            let muted = (u16::from(strength) * 2 / 3) as u8;
            let light = self.linear(
                (9., 106.),
                (237., 95.),
                &[
                    (0., (151, 219, 248, muted)),
                    (0.22, (253, 251, 255, strength)),
                    (0.5, (125, 215, 250, strength / 2)),
                    (0.72, (221, 253, 255, strength)),
                    (1., (187, 214, 253, muted)),
                ],
            )?;
            unsafe {
                self.target
                    .DrawGeometry(&edge, &light, width, None::<&ID2D1StrokeStyle>)
            };
        }
        self.reflected_light((144. + surge * 0.9, 151.), 107., (134, 252, 253, 111))?;
        let glint = self.solid((177, 236, 255, 111))?;
        for (x, y, r) in [
            (31., 131., 0.75),
            (49., 137., 0.57),
            (62., 129., 1.0),
            (108., 140., 0.67),
            (181., 128., 1.4),
            (189., 120., 0.66),
            (219., 126., 0.81),
        ] {
            unsafe {
                self.target.DrawEllipse(
                    &ellipse((x, y), (r, r)),
                    &glint,
                    0.45,
                    None::<&ID2D1StrokeStyle>,
                )
            };
        }
        Ok(())
    }

    fn orrery(&self, f: &Frame<'_>) -> Result<()> {
        let center = (174., 82.);
        let timer = &f.data.focus;
        let elapsed = draw::scene_seconds(
            timer.duration(),
            timer.remaining_ms(f.now),
            f.data.reduced_motion,
        ) as f32;
        self.reflected_light((172., 153.), 66., (250, 208, 163, 79))?;
        self.halo(center, (44., 37.), (248, 186, 115, 89))?;
        let stand = self.path(
            (128., 134.),
            &[
                Segment::Line((219., 134.)),
                Segment::Line((219., 144.)),
                Segment::Curve((211., 155.), (136., 155.), (128., 144.)),
            ],
            true,
        )?;
        let metal = self.linear(
            (128., 144.),
            (219., 144.),
            &[
                (0., (121, 130, 145, 244)),
                (0.18, (231, 220, 197, 248)),
                (0.36, (255, 229, 174, 251)),
                (0.69, (151, 154, 170, 244)),
                (0.88, (229, 228, 211, 247)),
                (1., (93, 109, 131, 245)),
            ],
        )?;
        let base = self.linear(
            (138., 128.),
            (215., 140.),
            &[
                (0., (229, 234, 240, 251)),
                (0.53, (163, 181, 204, 239)),
                (1., (238, 230, 213, 226)),
            ],
        )?;
        let edge = self.solid((251, 235, 199, 212))?;
        unsafe {
            self.target
                .FillGeometry(&stand, &metal, None::<&ID2D1Brush>);
            self.target
                .FillEllipse(&ellipse((173.5, 134.), (45.5, 7.4)), &base);
            self.target.DrawEllipse(
                &ellipse((173.5, 134.), (45.5, 7.4)),
                &edge,
                0.65,
                None::<&ID2D1StrokeStyle>,
            );
        }
        self.line((174., 135.), (174., 82.), (255, 219, 163, 226), 2.0)?;
        self.line((173.4, 134.), (173.4, 82.), (255, 246, 216, 232), 0.65)?;
        let mut nodes = Vec::with_capacity(3);
        for (i, ((rx, ry), period)) in [
            ((40., 13.), 60.),
            ((51., 20.), 300.),
            ((61., 24.), timer.duration() as f32),
        ]
        .into_iter()
        .enumerate()
        {
            let tilt = [-8.0f32, -20.0, -31.0][i].to_radians();
            let axis = self.linear(
                (119., 34.),
                (221., 131.),
                &[
                    (0., (223, 175, 117, 122)),
                    (0.44, (255, 221, 167, 238)),
                    (
                        0.68,
                        if i == 0 {
                            (209, 230, 248, 193)
                        } else {
                            (255, 248, 212, 212)
                        },
                    ),
                    (1., (214, 171, 136, 127)),
                ],
            )?;
            unsafe {
                let ellipse = self
                    .factory
                    .CreateEllipseGeometry(&ellipse(center, (rx, ry)))?;
                let transform = Matrix3x2::rotation_around(tilt.to_degrees(), v(center));
                let ring = self
                    .factory
                    .CreateTransformedGeometry(&ellipse, &transform)?;
                self.target.DrawGeometry(
                    &ring,
                    &axis,
                    if i == 0 { 0.58 } else { 0.94 },
                    None::<&ID2D1StrokeStyle>,
                );
            }
            let angle = (i + 1) as f32 * 2.15 + elapsed * std::f32::consts::TAU / period.max(1.);
            let (sin, cos) = angle.sin_cos();
            let (sn, cs) = tilt.sin_cos();
            nodes.push((
                center.0 + rx * cos * cs - ry * sin * sn,
                center.1 + rx * cos * sn + ry * sin * cs,
            ));
        }
        self.sphere(center, 16.2, WARM)?;
        for (index, center) in nodes.into_iter().enumerate() {
            self.sphere(center, [4.7, 6.6, 6.4][index], [COOL, ROSE, WARM][index])?;
        }
        for (x, y, r) in [(216., 39., 2.2), (132., 43., 1.4), (219., 111., 1.5)] {
            self.line((x - r, y), (x + r, y), (231, 238, 255, 128), 0.65)?;
            self.line((x, y - r), (x, y + r), (231, 238, 255, 128), 0.65)?;
        }
        Ok(())
    }

    fn bonsai(&self, f: &Frame<'_>) -> Result<()> {
        let artwork = f.picture.ok_or_else(|| {
            windows::core::Error::from_hresult(windows::Win32::Foundation::E_FAIL)
        })?;
        let total = f.data.tasks.len();
        let done = f.data.tasks.iter().filter(|task| task.done).count();
        let progress = done as f32 / total.max(1) as f32;
        let start = f.bonsai_settle;
        let motion = (start * 9.5).sin() * start;
        let height = 104. + 10. * progress + total.min(10) as f32 * 0.36 + motion * 4.;
        let width = height * artwork.width as f32 / artwork.height as f32;
        let center = 177. + motion * 0.8;
        let baseline = 150.;
        let light = if f.data.theme == Theme::Sky {
            (169, 251, 232, 94)
        } else {
            (105, 225, 254, 108)
        };
        self.reflected_light((177., 145.), 65., light)?;
        let mut cached = self.bonsai_texture.borrow_mut();
        if cached.is_none() {
            *cached = Some(self.bitmap(artwork)?);
        }
        if let Some(texture) = cached.as_ref() {
            let rect = D2D_RECT_F {
                left: center - width / 2.,
                top: baseline - height,
                right: center + width / 2.,
                bottom: baseline,
            };
            unsafe {
                self.target.DrawBitmap(
                    texture,
                    Some(&rect),
                    1.,
                    D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
                    None,
                );
            }
        }
        Ok(())
    }

    fn path(&self, start: Point, segments: &[Segment], closed: bool) -> Result<ID2D1PathGeometry> {
        unsafe {
            let path = self.factory.CreatePathGeometry()?;
            let sink = path.Open()?;
            sink.BeginFigure(
                v(start),
                if closed {
                    D2D1_FIGURE_BEGIN_FILLED
                } else {
                    D2D1_FIGURE_BEGIN_HOLLOW
                },
            );
            for segment in segments {
                match *segment {
                    Segment::Line(point) => sink.AddLine(v(point)),
                    Segment::Curve(a, b, end) => sink.AddBezier(&D2D1_BEZIER_SEGMENT {
                        point1: v(a),
                        point2: v(b),
                        point3: v(end),
                    }),
                }
            }
            sink.EndFigure(if closed {
                D2D1_FIGURE_END_CLOSED
            } else {
                D2D1_FIGURE_END_OPEN
            });
            sink.Close()?;
            Ok(path)
        }
    }

    fn sphere(&self, center: Point, r: f32, stops: Stops) -> Result<()> {
        let gradient = self.radial(center, (r, r), (-r * 0.35, -r * 0.4), stops)?;
        let rim = self.solid((250, 252, 255, 118))?;
        unsafe {
            self.target.FillEllipse(&ellipse(center, (r, r)), &gradient);
            self.target.DrawEllipse(
                &ellipse(center, (r, r)),
                &rim,
                0.57,
                None::<&ID2D1StrokeStyle>,
            );
        }
        Ok(())
    }

    fn line(&self, a: Point, b: Point, color: Rgba, weight: f32) -> Result<()> {
        let brush = self.solid(color)?;
        unsafe {
            self.target
                .DrawLine(v(a), v(b), &brush, weight, None::<&ID2D1StrokeStyle>)
        };
        Ok(())
    }

    fn halo(&self, center: Point, radii: Point, color: Rgba) -> Result<()> {
        let paint = self.radial(
            center,
            radii,
            (0., 0.),
            &[(0., color), (1., transparent(color))],
        )?;
        unsafe { self.target.FillEllipse(&ellipse(center, radii), &paint) };
        Ok(())
    }

    fn solid(&self, c: Rgba) -> Result<ID2D1SolidColorBrush> {
        unsafe { self.target.CreateSolidColorBrush(&rgba(c), None) }
    }

    fn stops(&self, stops: Stops) -> Result<ID2D1GradientStopCollection> {
        let gradient: Vec<_> = stops
            .iter()
            .map(|&(position, c)| D2D1_GRADIENT_STOP {
                position,
                color: rgba(c),
            })
            .collect();
        unsafe {
            self.target.CreateGradientStopCollection(
                &gradient,
                D2D1_GAMMA_2_2,
                D2D1_EXTEND_MODE_CLAMP,
            )
        }
    }

    fn linear(&self, a: Point, b: Point, stops: Stops) -> Result<ID2D1LinearGradientBrush> {
        let stops = self.stops(stops)?;
        unsafe {
            self.target.CreateLinearGradientBrush(
                &D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
                    startPoint: v(a),
                    endPoint: v(b),
                },
                None,
                &stops,
            )
        }
    }

    fn radial(
        &self,
        center: Point,
        radii: Point,
        offset: Point,
        stops: Stops,
    ) -> Result<ID2D1RadialGradientBrush> {
        let stops = self.stops(stops)?;
        unsafe {
            self.target.CreateRadialGradientBrush(
                &D2D1_RADIAL_GRADIENT_BRUSH_PROPERTIES {
                    center: v(center),
                    gradientOriginOffset: v(offset),
                    radiusX: radii.0,
                    radiusY: radii.1,
                },
                None,
                &stops,
            )
        }
    }
}

fn rgba((r, g, b, a): Rgba) -> D2D1_COLOR_F {
    D2D1_COLOR_F {
        r: f32::from(r) / 255.,
        g: f32::from(g) / 255.,
        b: f32::from(b) / 255.,
        a: f32::from(a) / 255.,
    }
}

fn transparent((r, g, b, _): Rgba) -> Rgba {
    (r, g, b, 0)
}
fn v((x, y): Point) -> Vector2 {
    Vector2 { X: x, Y: y }
}
fn ellipse(center: Point, radii: Point) -> D2D1_ELLIPSE {
    D2D1_ELLIPSE {
        point: v(center),
        radiusX: radii.0,
        radiusY: radii.1,
    }
}

fn rounded((left, top, right, bottom): (f32, f32, f32, f32), radius: f32) -> D2D1_ROUNDED_RECT {
    D2D1_ROUNDED_RECT {
        rect: D2D_RECT_F {
            left,
            top,
            right,
            bottom,
        },
        radiusX: radius,
        radiusY: radius,
    }
}
