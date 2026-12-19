//! Portable, GPU-independent resolution of native shader uniforms.
use serde_json::Value;

pub(super) type MaterialVectors = [[f32; 4]; 7];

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
    pub(super) values: MaterialVectors,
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
        let pearl = custom.is_some_and(|(row, _)| row["model"] == "serpantinum");
        let legacy = index == 8 && values == STYLES[index] && !pearl;
        if values[5][3] > values[6][0] {
            (values[5][3], values[6][0]) = (values[6][0], values[5][3]);
        }
        values[6][2] = f32::from(u8::from(legacy));
        // A saved Serpantinum model replaces the base shader, rather than
        // adding a second model. In particular J contributes its numerical
        // defaults but must not select the Glasswork refraction/blur branches.
        if pearl {
            values[6][1] = 0.;
            values[6][3] = 1.;
        }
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
