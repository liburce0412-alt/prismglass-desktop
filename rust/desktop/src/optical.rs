use std::{mem::size_of, time::Duration};

use serde_json::Value;
use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::{Direct3D::D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST, Direct3D11::*};
#[cfg(not(precompiled_optical_shader))]
use windows::core::s;

use super::{Graphics, Target, WallpaperTexture};
#[cfg(not(precompiled_optical_shader))]
use super::{blob_data, compile_shader};
use crate::{Result, startup::Theme};

#[path = "optical_live.rs"]
mod live;
pub use live::{
    CAPTURE_INTERVAL_MS, LiveBackdrop, LiveTexture, WallpaperSnapshot, WindowPreviewCapture,
};
pub(crate) use live::{WallpaperIdentity, wallpaper_snapshot_identity};

impl LiveTexture {
    pub(crate) fn into_monitor_wallpaper(self) -> WallpaperTexture {
        WallpaperTexture {
            view: self.view,
            mapping: [1., 1., 0., 0.],
            border: [0.; 3],
            tile: false,
        }
    }
}

#[cfg(test)]
#[path = "optical_review.rs"]
mod review;

type MaterialVectors = [[f32; 4]; 7];

const FIELDS: [[(&str, f32, f32); 4]; 7] = [
    [
        ("bevel", 2., 50.),
        ("refraction", 0., 2.5),
        ("ior", 1.05, 2.),
        ("dispersion", 0., 0.3),
    ],
    [
        ("blur", 0., 30.),
        ("diffusion", 0., 1.),
        ("saturation", 0., 4.),
        ("grain", 0., 0.06),
    ],
    [
        ("tintR", 0., 1.),
        ("tintG", 0., 1.),
        ("tintB", 0., 1.),
        ("tintOpacity", 0., 0.5),
    ],
    [
        ("reflection", 0., 0.6),
        ("highlight", 0., 0.4),
        ("shadow", 0., 0.3),
        ("", 0., 0.),
    ],
    [
        ("brightness", 0.25, 2.5),
        ("contrast", 0.25, 2.5),
        ("edge", 0., 2.5),
        ("power", 1., 6.),
    ],
    [
        ("opacity", 0., 1.),
        ("adaptive", 0., 1.),
        ("density", 0., 1.),
        ("tintMin", 0., 0.5),
    ],
    [
        ("tintMax", 0., 1.),
        ("", 0., 0.),
        ("", 0., 0.),
        ("", 0., 0.),
    ],
];

const fn rounded(
    shape: [f32; 4],
    body: [f32; 4],
    tint: [f32; 4],
    light: [f32; 3],
) -> MaterialVectors {
    [
        shape,
        body,
        tint,
        [light[0], light[1], light[2], 0.],
        [1., 1., 1., 2.6],
        [1., 0., 0., 0.],
        [0.22, 0., 0., 0.],
    ]
}

// Canonical 2.0.1 desktop material parameters from glass-materials.js.
pub const GLASS_STYLES: [(&str, &str); 10] = [
    ("A", "清透"),
    ("B", "柔雾"),
    ("C", "厚边"),
    ("D", "中性灰"),
    ("E", "棱彩"),
    ("F", "轻乳白"),
    ("G", "磨砂"),
    ("H", "暖晶"),
    ("I", "经典液态"),
    ("J", "Glasswork"),
];
const STYLES: [MaterialVectors; 10] = [
    rounded(
        [7., 0.82, 1.36, 0.005],
        [0.6, 0.08, 1.03, 0.],
        [0.80, 0.86, 0.94, 0.008],
        [0.12, 0.13, 0.10],
    ),
    rounded(
        [12., 0.62, 1.40, 0.006],
        [8.5, 0.86, 0.98, 0.],
        [0.83, 0.88, 0.95, 0.025],
        [0.15, 0.09, 0.09],
    ),
    rounded(
        [27., 1.58, 1.52, 0.018],
        [1.3, 0.16, 1.04, 0.],
        [0.55, 0.62, 0.74, 0.012],
        [0.28, 0.18, 0.17],
    ),
    rounded(
        [11., 0.93, 1.46, 0.003],
        [2.8, 0.38, 0.58, 0.],
        [0.28, 0.31, 0.37, 0.095],
        [0.18, 0.10, 0.12],
    ),
    rounded(
        [20., 1.42, 1.50, 0.14],
        [0.8, 0.10, 1.12, 0.],
        [0.76, 0.82, 0.95, 0.008],
        [0.20, 0.12, 0.12],
    ),
    rounded(
        [15., 0.72, 1.39, 0.008],
        [14., 0.94, 0.86, 0.],
        [0.94, 0.95, 0.98, 0.17],
        [0.16, 0.08, 0.08],
    ),
    rounded(
        [10., 0.60, 1.40, 0.005],
        [18., 0.96, 1.02, 0.025],
        [0.88, 0.91, 0.95, 0.035],
        [0.12, 0.08, 0.09],
    ),
    rounded(
        [16., 1.10, 1.48, 0.035],
        [1.1, 0.16, 1.04, 0.],
        [1., 0.67, 0.31, 0.065],
        [0.20, 0.12, 0.12],
    ),
    rounded(
        [30., 1., 1.46, 0.065],
        [2.2, 0.5, 1.16, 0.],
        [0.8, 0.86, 0.94, 0.],
        [0.38, 0.13, 0.1],
    ),
    [
        [40., 1., 1.46, 0.15],
        [2., 1., 1.8, 0.],
        [1., 1., 1., 0.],
        [0.18, 0.20, 0.12, 0.],
        [1.06, 1., 1.1, 2.6],
        [1., 1., 1., 0.06],
        [0.22, 1., 0., 0.],
    ],
];

#[derive(Clone, Debug, PartialEq)]
pub struct OpticalMaterial {
    pub key: String,
    pub name: String,
    values: MaterialVectors,
}

impl Default for OpticalMaterial {
    fn default() -> Self {
        Self::resolve("I", &Value::Null, &Value::Null)
    }
}

impl OpticalMaterial {
    pub fn parameter(&self, name: &str) -> Option<f32> {
        if name.is_empty() {
            return None;
        }
        FIELDS.iter().zip(self.values).find_map(|(fields, values)| {
            fields
                .iter()
                .zip(values)
                .find_map(|((field, _, _), value)| (*field == name).then_some(value))
        })
    }

    pub fn resolve(key: &str, overrides: &Value, presets: &Value) -> Self {
        let valid_preset = key.strip_prefix("user-").is_some_and(|suffix| {
            suffix.len() == 32
                && suffix
                    .bytes()
                    .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
        });
        let custom = valid_preset
            .then(|| presets.as_array())
            .flatten()
            .and_then(|rows| {
                rows.iter().take(64).find_map(|row| {
                    let index = style_index(row.get("baseStyle")?.as_str()?)?;
                    (row.get("id")?.as_str()? == key).then_some((row, index))
                })
            });
        let index = custom.map_or_else(|| style_index(key).unwrap_or(8), |(_, index)| index);
        let (base_key, base_name) = GLASS_STYLES[index];
        let mut values = STYLES[index];
        let parameters = if let Some((preset, _)) = custom {
            preset.get("parameters")
        } else {
            overrides.get(base_key)
        };
        if let Some(parameters) = parameters {
            for (row, fields) in values.iter_mut().zip(FIELDS) {
                for (value, (name, min, max)) in row.iter_mut().zip(fields) {
                    if let Some(number) = parameters
                        .get(name)
                        .and_then(Value::as_f64)
                        .filter(|_| !name.is_empty())
                    {
                        *value = number.clamp(f64::from(min), f64::from(max)) as f32;
                    }
                }
            }
        }
        let legacy = index == 8 && values == STYLES[index];
        if values[5][3] > values[6][0] {
            (values[5][3], values[6][0]) = (values[6][0], values[5][3]);
        }
        values[6][2] = flag(legacy);
        values[6][3] = flag(custom.is_some_and(|(row,_)| row["model"] == "serpantinum"));
        let name = custom
            .and_then(|(row, _)| row.get("name")?.as_str())
            .map(str::trim)
            .filter(|name| !name.is_empty());
        Self {
            key: custom.map_or(base_key, |_| key).into(),
            name: name.unwrap_or(base_name).chars().take(48).collect(),
            values,
        }
    }
}

fn style_index(key: &str) -> Option<usize> {
    GLASS_STYLES.iter().position(|(base, _)| *base == key)
}

fn flag(value: bool) -> f32 {
    f32::from(u8::from(value))
}

#[derive(Clone, Copy)]
pub struct GlassScene<'a> {
    wallpaper: Option<&'a WallpaperTexture>,
    reference: &'a ID3D11ShaderResourceView,
    monitor: [f32; 4],
    dynamic: Option<&'a LiveTexture>,
    window: Option<&'a LiveTexture>,
}

impl<'a> GlassScene<'a> {
    pub fn new(
        wallpaper: Option<&'a WallpaperTexture>,
        reference: &'a ID3D11ShaderResourceView,
        monitor: [f32; 4],
    ) -> Self {
        Self {
            wallpaper,
            reference,
            monitor,
            dynamic: None,
            window: None,
        }
    }

    pub fn with_capture(
        mut self,
        dynamic: Option<&'a LiveTexture>,
        window: Option<&'a LiveTexture>,
    ) -> Self {
        self.dynamic = dynamic;
        self.window = window;
        self
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct GlassInput {
    // The pointer is always in desktop physical pixels, including negative monitor origins.
    pub cursor: [f32; 2],
    pub lean: [f32; 2],
    pub hover: f32,
    pub press: f32,
    pub seconds: f32,
    pub liquid: f32,
    pub direction: f32,
    pub accent: f32,
}

#[derive(Default)]
pub struct GlassMotion {
    pub input: GlassInput,
    velocity: [f32; 2],
    island: bool,
}

impl GlassMotion {
    pub fn island() -> Self {
        Self {
            island: true,
            ..Self::default()
        }
    }

    pub fn update(
        &mut self,
        bounds: [f32; 4],
        cursor: [f32; 2],
        pressed: bool,
        enabled: bool,
        theme: Theme,
        dt: Duration,
    ) -> (bool, bool) {
        let before = self.input;
        if !enabled {
            self.input = GlassInput::default();
            self.velocity = [0.; 2];
            return (before != self.input, false);
        }
        let [x, y, width, height] = bounds;
        let center = [x + width * 0.5, y + height * 0.5];
        let active =
            cursor[0] >= x && cursor[0] < x + width && cursor[1] >= y && cursor[1] < y + height;
        if active {
            if self.input.hover == 0. {
                let seed = (cursor[0].round() as i32).wrapping_add(cursor[1].round() as i32);
                self.input.accent = f32::from((seed & 1) as u8);
            }
            self.input.cursor = cursor;
        }
        let target = if active {
            [
                ((cursor[0] - center[0]) * 2. / width.max(1.)).clamp(-1., 1.),
                ((cursor[1] - center[1]) * 2. / height.max(1.)).clamp(-1., 1.),
            ]
        } else {
            [0.; 2]
        };
        let dt = dt.as_secs_f32().clamp(0.001, 0.034);
        for (axis, value) in target.into_iter().enumerate() {
            let distance = self.input.lean[axis] - value;
            let speed = self.velocity[axis];
            if self.island {
                let omega = 18.;
                let decay = (-omega * dt).exp();
                let impulse = speed + omega * distance;
                self.input.lean[axis] = value + (distance + impulse * dt) * decay;
                self.velocity[axis] = (speed - omega * impulse * dt) * decay;
            } else {
                let damping = 6.5;
                let frequency = 107.75f32.sqrt();
                let (sin, cos) = (frequency * dt).sin_cos();
                let sin = sin / frequency;
                let decay = (-damping * dt).exp();
                self.input.lean[axis] =
                    value + (distance * cos + (speed + damping * distance) * sin) * decay;
                self.velocity[axis] =
                    (speed * cos - (damping * speed + 150. * distance) * sin) * decay;
            }
            if (self.input.lean[axis] - value).abs() < 0.002 && self.velocity[axis].abs() < 0.025 {
                self.input.lean[axis] = value;
                self.velocity[axis] = 0.;
            }
        }
        let approach = |value: &mut f32, target: f32, speed: f32| {
            *value = target + (*value - target) * (-speed * dt).exp();
            if (*value - target).abs() < 0.002 {
                *value = target;
            }
        };
        approach(&mut self.input.hover, flag(active), 11.);
        approach(&mut self.input.press, flag(pressed && active), 20.);
        let aurora = theme == Theme::Astro && self.input.hover > 0.;
        if aurora {
            self.input.seconds = (self.input.seconds + dt) % 480.;
        }
        let animating = self.input.lean != target
            || self.velocity != [0.; 2]
            || self.input.hover != flag(active)
            || self.input.press != flag(pressed && active)
            || aurora;
        (before != self.input, animating)
    }
}

pub struct GlassFrame<'a> {
    pub scene: GlassScene<'a>,
    pub origin: [f32; 2],
    pub dpi_scale: f32,
    pub theme: Theme,
    pub material: &'a OpticalMaterial,
    pub motion: GlassInput,
    pub strength: f32,
    pub opacity: f32,
}

/// A modal loop suspends the desktop host. Keep the last GPU resources
/// alive without copying pixels or borrowing the host across window messages.
pub(crate) struct GlassSnapshot {
    wallpaper: Option<WallpaperTexture>,
    reference: ID3D11ShaderResourceView,
    monitor: [f32; 4],
    dynamic: Option<LiveTexture>,
    window: Option<LiveTexture>,
    dpi_scale: f32,
    theme: Theme,
    material: OpticalMaterial,
    strength: f32,
    opacity: f32,
}

impl GlassSnapshot {
    pub(crate) fn frame(&self, origin: [f32; 2]) -> GlassFrame<'_> {
        let scene = GlassScene::new(self.wallpaper.as_ref(), &self.reference, self.monitor)
            .with_capture(self.dynamic.as_ref(), self.window.as_ref());
        let mut frame = GlassFrame::new(scene, origin, self.dpi_scale, self.theme, &self.material);
        frame.strength = self.strength;
        frame.opacity = self.opacity;
        frame
    }
}

impl<'a> GlassFrame<'a> {
    pub(crate) fn snapshot(&self) -> GlassSnapshot {
        GlassSnapshot {
            wallpaper: self.scene.wallpaper.cloned(),
            reference: self.scene.reference.clone(),
            monitor: self.scene.monitor,
            dynamic: self.scene.dynamic.cloned(),
            window: self.scene.window.cloned(),
            dpi_scale: self.dpi_scale,
            theme: self.theme,
            material: self.material.clone(),
            strength: self.strength,
            opacity: self.opacity,
        }
    }

    pub fn new(
        scene: GlassScene<'a>,
        origin: [f32; 2],
        dpi_scale: f32,
        theme: Theme,
        material: &'a OpticalMaterial,
    ) -> Self {
        Self {
            scene,
            origin,
            dpi_scale,
            theme,
            material,
            motion: GlassInput::default(),
            strength: 1.,
            opacity: 1.,
        }
    }
}

#[derive(Clone, Copy)]
pub struct GlassRegion {
    pub bounds: [f32; 4],
    radius: f32,
    flexible: bool,
    capsule: bool,
    physical_pixels: bool,
    opacity: f32,
    readability: f32,
    rim_strength: f32,
    theme_ink: bool,
    selected: bool,
    opaque_target: bool,
}

impl GlassRegion {
    /// Chrome clips each ordinary window. Keep lensPixel's two-DIP
    /// transparent margin and its antialiased edge outside the client.
    /// Symmetric padding keeps the physical sample origin unchanged.
    pub fn client_area(width: u32, height: u32, dpi_scale: f32) -> Self {
        let pad = 3. * dpi_scale.max(0.5);
        Self::rounded(
            [-pad, -pad, width as f32 + 2. * pad, height as f32 + 2. * pad],
            0.,
        )
    }

    pub fn dock(bounds: [f32; 4]) -> Self {
        let radius = 34_f32.min(bounds[2].min(bounds[3]) * 0.5);
        Self::rounded(bounds, radius).flexible().physical_pixels()
    }

    pub fn rounded(bounds: [f32; 4], radius_px: f32) -> Self {
        Self {
            bounds,
            radius: radius_px,
            flexible: false,
            capsule: false,
            physical_pixels: false,
            opacity: 1.,
            readability: 0.,
            rim_strength: 1.,
            theme_ink: false,
            selected: false,
            opaque_target: false,
        }
    }

    pub fn with_rim_strength(mut self, strength: f32) -> Self {
        self.rim_strength = strength;
        self
    }
    pub fn with_opacity(mut self, opacity: f32) -> Self {
        self.opacity = opacity.clamp(0., 1.);
        self
    }
    pub fn with_readability(mut self, strength: f32) -> Self {
        self.readability = strength.clamp(0., 1.);
        self
    }

    /// Preserve the selected material and adapt only the light behind theme text.
    pub fn with_theme_ink(mut self) -> Self {
        self.theme_ink = true;
        self
    }

    pub fn selected(mut self) -> Self {
        self.selected = true;
        self.with_theme_ink()
    }

    /// Ordinary GDI windows require the scene and lens in the same bitmap.
    pub fn over_scene(mut self) -> Self {
        self.opaque_target = true;
        self
    }

    pub fn capsule(mut self) -> Self {
        self.capsule = true;
        self
    }

    pub fn flexible(mut self) -> Self {
        self.flexible = true;
        self
    }

    pub fn physical_pixels(mut self) -> Self {
        self.physical_pixels = true;
        self
    }

    fn optical_scale(&self, dpi_scale: f32) -> f32 {
        if self.physical_pixels { 1. } else { dpi_scale.max(0.5) }
    }
}

#[repr(C)]
struct Constants {
    panel: [f32; 4],
    geometry: [f32; 4],
    surface: [f32; 4],
    scene_domain: [f32; 4],
    image_transform: [f32; 4],
    image_border: [f32; 4],
    interaction: [f32; 4],
    pointer: [f32; 4],
    liquid: [f32; 4],
    material: MaterialVectors,
    dynamic_rect: [f32; 4],
    window_rect: [f32; 4],
    treatment: [f32; 4],
}

impl Constants {
    fn for_region(frame: &GlassFrame<'_>, region: &GlassRegion) -> Self {
        let [x, y, w, h] = region.bounds;
        let [left, top, width, height] = frame.scene.monitor;
        let night = frame.theme == Theme::Astro;
        let [red, green, blue] = frame.scene.wallpaper.map_or([0.; 3], |image| image.border);
        let motion = frame.motion;
        let origin = [frame.origin[0] - left, frame.origin[1] - top];
        Self {
            panel: [
                origin[0] + x + w * 0.5,
                origin[1] + y + h * 0.5,
                w * 0.5,
                h * 0.5,
            ],
            geometry: [
                region.radius,
                region.optical_scale(frame.dpi_scale),
                flag(!region.flexible),
                flag(region.capsule),
            ],
            surface: [
                frame.strength.clamp(0., 1.),
                frame.opacity.clamp(0., 1.) * region.opacity,
                region.readability,
                region.rim_strength,
            ],
            scene_domain: [
                origin[0],
                origin[1],
                width.max(1.).recip(),
                height.max(1.).recip(),
            ],
            image_transform: frame
                .scene
                .wallpaper
                .map_or([1., 1., 0., 0.], |image| image.mapping),
            image_border: [
                red,
                green,
                blue,
                flag(frame.scene.wallpaper.is_some_and(|image| image.tile)),
            ],
            interaction: [flag(night), motion.hover, motion.press, motion.seconds],
            pointer: [
                motion.cursor[0] - left,
                motion.cursor[1] - top,
                motion.lean[0],
                motion.lean[1],
            ],
            liquid: [
                motion.liquid,
                motion.direction,
                motion.accent,
                flag(night && frame.scene.wallpaper.is_some()),
            ],
            material: frame.material.values,
            dynamic_rect: capture_area(frame.scene.dynamic, left, top),
            window_rect: capture_area(frame.scene.window, left, top),
            treatment: [
                flag(region.theme_ink),
                flag(region.selected),
                flag(region.opaque_target),
                frame.dpi_scale,
            ],
        }
    }
}

fn capture_area(layer: Option<&LiveTexture>, left: f32, top: f32) -> [f32; 4] {
    layer.map_or([0.; 4], |capture| {
        let bounds = capture.bounds;
        [
            bounds.left as f32 - left,
            bounds.top as f32 - top,
            1. / (bounds.right - bounds.left).max(1) as f32,
            1. / (bounds.bottom - bounds.top).max(1) as f32,
        ]
    })
}

pub(super) struct Pipeline {
    pixel: ID3D11PixelShader,
    constants: ID3D11Buffer,
    rasterizer: ID3D11RasterizerState,
    blend: ID3D11BlendState,
}

impl Pipeline {

    fn new(device: &ID3D11Device) -> Result<Self> {
        #[cfg(precompiled_optical_shader)]
        let shader_bytecode =
            include_bytes!(concat!(env!("OUT_DIR"), "/optical-ps.cso")).as_slice();
        #[cfg(not(precompiled_optical_shader))]
        let pixel = compile_shader(
            include_bytes!("optical.hlsl"),
            s!("optical.hlsl"),
            s!("lensPixel"),
            s!("ps_4_0"),
        )?;
        #[cfg(not(precompiled_optical_shader))]
        let shader_bytecode = blob_data(&pixel);
        unsafe {
            let mut shader = None;
            device.CreatePixelShader(
                shader_bytecode,
                None::<&ID3D11ClassLinkage>,
                Some(&mut shader),
            )?;
            let mut constants = None;
            device.CreateBuffer(
                &D3D11_BUFFER_DESC {
                    ByteWidth: size_of::<Constants>() as u32,
                    Usage: D3D11_USAGE_DEFAULT,
                    BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
                    ..Default::default()
                },
                None,
                Some(&mut constants),
            )?;
            let mut rasterizer = None;
            device.CreateRasterizerState(
                &D3D11_RASTERIZER_DESC {
                    FillMode: D3D11_FILL_SOLID,
                    CullMode: D3D11_CULL_NONE,
                    ScissorEnable: true.into(),
                    DepthClipEnable: true.into(),
                    ..Default::default()
                },
                Some(&mut rasterizer),
            )?;
            let mut blend = None;
            let mut state = D3D11_BLEND_DESC::default();
            state.RenderTarget[0] = D3D11_RENDER_TARGET_BLEND_DESC {
                BlendEnable: true.into(),
                SrcBlend: D3D11_BLEND_ONE,
                DestBlend: D3D11_BLEND_INV_SRC_ALPHA,
                BlendOp: D3D11_BLEND_OP_ADD,
                SrcBlendAlpha: D3D11_BLEND_ONE,
                DestBlendAlpha: D3D11_BLEND_INV_SRC_ALPHA,
                BlendOpAlpha: D3D11_BLEND_OP_ADD,
                RenderTargetWriteMask: D3D11_COLOR_WRITE_ENABLE_ALL.0 as u8,
            };
            device.CreateBlendState(&state, Some(&mut blend))?;
            Ok(Self {
                pixel: shader.ok_or("D3D11 glass shader is unavailable")?,
                constants: constants.ok_or("D3D11 glass constants are unavailable")?,
                rasterizer: rasterizer.ok_or("D3D11 glass clipping is unavailable")?,
                blend: blend.ok_or("D3D11 glass alpha blend is unavailable")?,
            })
        }
    }
}

impl Graphics {
    pub fn draw_glass_layer(
        &self,
        target: &Target,
        frame: &GlassFrame<'_>,
        regions: &[GlassRegion],
    ) -> Result<()> {
        let pipeline = self.optical.get_or_init(|| {
            let started = std::time::Instant::now();
            Pipeline::new(&self.device).map(|pipeline| {
                let shader = if cfg!(precompiled_optical_shader) { "precompiled DXBC" } else { "runtime HLSL" };
                println!(
                    "Optical glass · {} · {shader} · {:.1} ms setup · screen-aligned texture sampling",
                    self.backend,
                    started.elapsed().as_secs_f64() * 1000.
                );
                pipeline
            }).map_err(|error| error.to_string())
        }).as_ref().map_err(|error| error.clone())?;
        let scene = frame
            .scene
            .wallpaper
            .map_or(frame.scene.reference, |image| &image.view);
        let context = &self.context;
        unsafe {
            context.ClearState();
            context.ClearRenderTargetView(&target.rtv, &[0.; 4]);
            context.OMSetRenderTargets(
                Some(&[Some(target.rtv.clone())]),
                None::<&ID3D11DepthStencilView>,
            );
            context.OMSetBlendState(&pipeline.blend, None, u32::MAX);
            context.RSSetState(&pipeline.rasterizer);
            context.RSSetViewports(Some(&[D3D11_VIEWPORT {
                Width: target.width as f32,
                Height: target.height as f32,
                MaxDepth: 1.,
                ..Default::default()
            }]));
            context.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            context.VSSetShader(&self.vs, None);
            context.PSSetShader(&pipeline.pixel, None);
            context.PSSetConstantBuffers(0, Some(&[Some(pipeline.constants.clone())]));
            context.PSSetSamplers(0, Some(&[Some(self.sampler.clone())]));
            context.PSSetShaderResources(
                0,
                Some(&[
                    Some(scene.clone()),
                    frame.scene.dynamic.map(|capture| capture.view.clone()),
                    frame.scene.window.map(|capture| capture.view.clone()),
                ]),
            );
            for region in regions {
                let [x, y, w, h] = region.bounds;
                if w <= 0. || h <= 0. {
                    continue;
                }
                let pad = if region.flexible {
                    26. * region.optical_scale(frame.dpi_scale) + frame.motion.liquid.abs()
                } else {
                    2.
                };
                let bounds = RECT {
                    left: (x - pad).floor().max(0.) as i32,
                    top: (y - pad).floor().max(0.) as i32,
                    right: (x + w + pad).ceil().min(target.width as f32) as i32,
                    bottom: (y + h + pad).ceil().min(target.height as f32) as i32,
                };
                if bounds.left >= bounds.right || bounds.top >= bounds.bottom {
                    continue;
                }
                let constants = Constants::for_region(frame, region);
                context.RSSetScissorRects(Some(&[bounds]));
                context.UpdateSubresource(
                    &pipeline.constants,
                    0,
                    None,
                    (&constants as *const Constants).cast(),
                    0,
                    0,
                );
                context.Draw(3, 0);
            }
            context.OMSetRenderTargets(None, None::<&ID3D11DepthStencilView>);
            context.PSSetShaderResources(0, Some(&[None, None, None]));
        }
        Ok(())
    }

    pub fn glass_bgra(
        &self,
        width: u32,
        height: u32,
        frame: &GlassFrame<'_>,
        regions: &[GlassRegion],
    ) -> Result<Vec<u8>> {
        let target = self.target(width, height)?;
        self.draw_glass_layer(&target, frame, regions)?;
        let mut pixels = Vec::new();
        self.read_pixels(&target, &self.capture_buffer(&target)?, &mut pixels)?;
        Ok(pixels)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn styles_follow_legacy_and_clamp_a_user_preset() {
        let id = "user-0123456789abcdef0123456789abcdef";
        let presets = json!([{
            "id": id, "name": "  测试自定义  ", "baseStyle": "J",
            "parameters": {"refraction":12, "blur":-5, "tintMin":0.47,"tintMax":0.1,"brightness":"1.5"}
        }]);
        let selected = OpticalMaterial::resolve(id, &Value::Null, &presets);
        assert_eq!(selected.key, id);
        assert_eq!(selected.name, "测试自定义");
        assert_eq!(selected.values[0][1], 2.5);
        assert_eq!(selected.values[1][0], 0.);
        assert_eq!(selected.values[4][0], 1.06);
        assert_eq!(selected.values[5][3], 0.1);
        assert_eq!(selected.values[6], [0.47, 1., 0., 0.]);
        assert_eq!(OpticalMaterial::default().values[6][2], 1.);
        assert_eq!(
            OpticalMaterial::resolve("I", &json!({"I":{"blur":9.}}), &Value::Null).values[6][2],
            0.
        );
    }

    #[test]
    fn pointer_follows_last_position_and_reduced_motion_resets_it() {
        let mut movement = GlassMotion::default();
        let bounds = [-450., 100., 400., 200.];
        let delta = Duration::from_millis(16);
        let left = [-369., 182.];
        let right = [-180., 142.];
        assert_eq!(
            movement.update(bounds, left, false, true, Theme::Sky, delta),
            (true, true)
        );
        assert_eq!(movement.input.cursor, left);
        assert!(movement.input.lean[0] < 0.);
        assert_eq!(
            movement.update(bounds, right, true, true, Theme::Sky, delta),
            (true, true)
        );
        assert_eq!(movement.input.cursor, right);
        assert!(movement.input.press > 0.);
        assert_eq!(
            movement.update(bounds, right, true, false, Theme::Sky, delta),
            (true, false)
        );
        assert_eq!(movement.input, GlassInput::default());
    }
}
