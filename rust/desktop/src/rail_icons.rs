use std::{cell::RefCell, collections::BTreeMap};
use windows::{
    Win32::{
        Graphics::Direct2D::{Common::D2D_SIZE_F, ID2D1DeviceContext5, ID2D1SvgDocument},
        UI::Shell::SHCreateMemStream,
    },
    core::Interface,
};
use windows_numerics::Matrix3x2;

use crate::graphics::Graphics;

const DRAWINGS: &str = include_str!("../assets/rail-icons.svg");
const CONTROLS: &str = include_str!("../../../src/LiquidDesktop/control-icons.svg");
// The two original dial paths use 72 × 80 and 52 × 52 view boxes, respectively.
const WIFI_RING: &str = r#"<path d="M12 56 A28 28 0 1 1 60 56" stroke-width="5"/><g fill="currentColor" stroke="none"><circle cx="22" cy="66" r="3.3"/><circle cx="31" cy="71" r="3.3"/><circle cx="42" cy="71" r="3.3"/><circle cx="51" cy="66" r="3.3"/></g>"#;
const QUOTA_RING: &str = r#"<path d="M10 40A21 21 0 1 1 42 40" stroke-width="3" stroke-opacity="0.13"/><g fill="currentColor" fill-opacity="0.35" stroke="none"><circle cx="17" cy="45" r="1.6"/><circle cx="23" cy="47" r="1.6"/><circle cx="29" cy="47" r="1.6"/><circle cx="35" cy="45" r="1.6"/></g>"#;
const LEFT: [&str; 8] = [
    "wifi", "weather", "music", "focus", "folders", "system", "tools", "life",
];
const RIGHT: [&str; 8] = [
    "",
    "desktop",
    "notes",
    "tasks",
    "countdown",
    "links",
    "calculator",
    "",
];

pub(crate) struct Icons {
    context: Option<ID2D1DeviceContext5>,
    light: std::cell::Cell<bool>,
    cache: RefCell<BTreeMap<(bool, &'static str, bool), Option<ID2D1SvgDocument>>>,
}

impl Icons {
    pub(crate) fn new(gfx: &Graphics) -> Self {
        Self {
            context: gfx.d2d.cast().ok(),
            light: std::cell::Cell::new(false),
            cache: RefCell::new(BTreeMap::new()),
        }
    }

    pub(crate) fn set_light(&self, light: bool) {
        if self.light.replace(light) != light {
            self.cache.borrow_mut().clear();
        }
    }

    pub(crate) fn draw(&self, right: bool, i: usize, center: [f32; 2], size: f32) -> bool {
        let Some(&name) = (if right { RIGHT } else { LEFT }).get(i) else {
            return false;
        };
        self.paint(false, name, center, size, true)
    }

    pub(crate) fn control(&self, name: &'static str, center: [f32; 2], size: f32) -> bool {
        self.control_with_state(name, center, size, true)
    }

    pub(crate) fn dial(&self, quota: bool, center: [f32; 2], scale: f32) -> bool {
        let (name, extent) = if quota {
            ("quota-ring", 54.)
        } else {
            ("wifi-ring", 80.)
        };
        self.paint(false, name, center, extent * scale, true)
    }

    pub(crate) fn control_with_state(
        &self,
        name: &'static str,
        center: [f32; 2],
        size: f32,
        enabled: bool,
    ) -> bool {
        self.paint(true, name, center, size, enabled)
    }

    fn paint(
        &self,
        control: bool,
        name: &'static str,
        center: [f32; 2],
        size: f32,
        enabled: bool,
    ) -> bool {
        let Some(context) = &self.context else {
            return false;
        };
        if name.is_empty() {
            return false;
        }
        let mut cache = self.cache.borrow_mut();
        let document = cache.entry((control, name, enabled)).or_insert_with(|| {
            let paths = if name == "wifi-ring" {
                WIFI_RING
            } else if name == "quota-ring" {
                QUOTA_RING
            } else if control {
                let tag = format!("<symbol id=\"{name}\" ");
                CONTROLS.split_once(&tag)?.1.split_once('>')?.1.split_once("</symbol>")?.0
            } else {
                let tag = format!("<g id=\"{name}\">");
                DRAWINGS.split_once(&tag)?.1.split_once("</g>")?.0
            };
            let color = if self.light.get() { if matches!(name,"wifi-ring"|"wifi") {"#1768df"} else {"#162c49"} }
                else if matches!(name, "wifi-ring" | "wifi") { "#f7fbff" } else { "#ffffff" };
            let view_box = match name { "wifi-ring" => "-4 0 80 80", "quota-ring" => "0 0 52 52", _ => "0 0 24 24" };
            let stroke_width = if control { 1.8 } else if name == "wifi" { 3.2 } else { 1.7 };
            let opacity = if enabled { 1. } else { 0.4 };
            let xml = format!("<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"{view_box}\" width=\"24\" height=\"24\" fill=\"none\" stroke=\"{color}\" stroke-opacity=\"{opacity}\" stroke-width=\"{stroke_width}\" stroke-linecap=\"round\" stroke-linejoin=\"round\">{}</svg>", paths.replace("currentColor", color));
            unsafe {
                let stream = SHCreateMemStream(Some(xml.as_bytes()))?;
                context.CreateSvgDocument(&stream, D2D_SIZE_F { width: 24., height: 24. }).ok()
            }
        });
        let Some(svg) = document.as_ref() else {
            return false;
        };
        unsafe {
            let mut previous = Matrix3x2::default();
            context.GetTransform(&mut previous);
            context.SetTransform(&Matrix3x2 {
                M11: size / 24.,
                M12: 0.,
                M21: 0.,
                M22: size / 24.,
                M31: center[0] - size * 0.5,
                M32: center[1] - size * 0.5,
            });
            context.DrawSvgDocument(svg);
            context.SetTransform(&previous);
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_original_drawings_reach_the_native_glass_ink_layer() {
        let gfx = Graphics::new().unwrap();
        let icons = Icons::new(&gfx);
        let target = gfx.target(14 * 32, 36).unwrap();
        gfx.paint_overlay(&target, || {
            unsafe {
                gfx.d2d.Clear(None);
            }
            Ok(())
        })
        .unwrap();
        let mut slot = 0;
        gfx.paint_glass_ink(&target, 1., || {
            for (right, names) in [(false, LEFT), (true, RIGHT)] {
                for (i, name) in names
                    .iter()
                    .enumerate()
                    .filter(|(_, name)| !name.is_empty())
                {
                    assert!(
                        icons.draw(right, i, [16. + 32. * slot as f32, 18.], 24.),
                        "{name}"
                    );
                    slot += 1;
                }
            }
            Ok(())
        })
        .unwrap();
        let mut pixels = Vec::new();
        gfx.read_pixels(&target, &gfx.capture_buffer(&target).unwrap(), &mut pixels)
            .unwrap();
        for tile in 0..slot {
            let white = pixels
                .chunks_exact(target.width as usize * 4)
                .flat_map(|row| row[tile * 128..(tile + 1) * 128].chunks_exact(4))
                .filter(|p| p[0] > 210 && p[1] > 210 && p[2] > 210 && p[3] > 210)
                .count();
            assert!(white > 12, "missing white artwork in native tile {tile}");
        }
    }
}
