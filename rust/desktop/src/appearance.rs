use std::{fs, io, path::Path};

use serde_json::{Value, json};
use windows::{
    Win32::{Foundation::HWND, System::Com::CoCreateGuid, UI::WindowsAndMessaging::*},
    core::PCWSTR,
};

use crate::{
    Result,
    addons::{CursorMode, PointerTheme},
    desktop::save_bytes,
    graphics::{GLASS_STYLES, OpticalMaterial},
};

pub const MATERIAL: usize = 410;
pub const OPTICS: usize = 411;
pub const CURSOR: usize = 412;
pub const POINTER: usize = 413;
pub const LIVE: usize = 414;
pub const SIDES: usize = 415;
pub const WALLPAPERS: usize = 416;
pub const INTEGRATIONS: usize = 417;
pub const MOTION: usize = 418;
pub const COLORS: usize = 419;
pub const LIGHT: usize = 422;

#[derive(Clone)]
pub struct Appearance {
    pub material: OpticalMaterial,
    pub strength: f32,
    pub opacity: f32,
    pub cursor: CursorMode,
    pub pointer: PointerTheme,
    pub pointer_size: u16,
    pub live: bool,
    pub reduced: bool,
    pub(crate) data: Value,
}

fn percent(data: &Value, key: &str, default: u64, max: u64) -> u64 {
    data[key].as_u64().unwrap_or(default).min(max)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn restores_per_screen_settings_and_preserves_unknown_keys() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        assert_eq!(Appearance::load(root).unwrap().sides("new"), [true; 4]);
        let data = json!({"theme":"Sky","sidebars":{"screen1":{"left":false,"rightAutoHide":false}},"glassStrength":999,"future":{"care":2}});
        crate::desktop::save_json(&root.join("appearance.json"), &data).unwrap();
        let mut prefs = Appearance::load(root).unwrap();
        assert_eq!(prefs.strength, 1.);
        assert_eq!(prefs.sides("screen1"), [false, true, true, false]);
        prefs.set_theme(crate::startup::Theme::Astro, root).unwrap();
        let reopened = Appearance::load(root).unwrap();
        assert_eq!(reopened.theme(), crate::startup::Theme::Astro);
        assert_eq!(reopened.data["future"], data["future"]);
        fs::write(root.join("appearance.json"), b"[]").unwrap();
        assert!(Appearance::load(root).is_err());
        assert_eq!(fs::read(root.join("appearance.json")).unwrap(), b"[]");
    }
}

const TRAILS: &[(&str, CursorMode)] = &[
    ("关闭", CursorMode::Off),
    ("粒子", CursorMode::Particles),
    ("星光", CursorMode::Stars),
    ("丝带", CursorMode::Ribbon),
];
const POINTERS: &[(&str, PointerTheme)] = &[
    ("Windows", PointerTheme::Windows),
    ("圆润深色", PointerTheme::RoundedDark),
    ("圆润浅色", PointerTheme::RoundedLight),
    ("macOS", PointerTheme::MacOs),
];

impl Appearance {
    pub(crate) fn parse(data: Value) -> Result<Self> {
        if !data.is_object() || data.get("sidebars").is_some_and(|s|
            s.as_object().is_none_or(|screens| screens.values().any(|v| !v.is_object()))) {
            return Err("桌面外观设置格式无效".into());
        }
        let style = data["glassStyle"].as_str().unwrap_or("");
        Ok(Self {
            material: OpticalMaterial::resolve(
                style,
                &data["glassOverrides"],
                &data["glassPresets"],
            ),
            strength: percent(&data, "glassStrength", 100, 100) as f32 / 100.,
            opacity: percent(&data, "glassOpacity", 100, 100) as f32 / 100.,
            cursor: TRAILS
                .get(percent(&data, "cursorTrail", 0, u64::MAX) as usize)
                .unwrap_or(&TRAILS[0])
                .1,
            pointer: POINTERS
                .get(percent(&data, "pointerTheme", 0, u64::MAX) as usize)
                .unwrap_or(&POINTERS[0])
                .1,
            pointer_size: percent(&data, "pointerSize", 100, 200).max(50) as u16,
            live: data["liveGlassBackground"].as_bool().unwrap_or(false),
            reduced: data["reducedMotion"].as_bool().unwrap_or(false),
            data,
        })
    }

    pub fn load(root: &Path) -> Result<Self> {
        let file = root.join("appearance.json");
        let data = match fs::File::open(&file) {
            Ok(source) => crate::appearance_file::decode(source)?,
            Err(error) if error.kind() == io::ErrorKind::NotFound => json!({}),
            Err(error) => return Err(error.into()),
        };
        Self::parse(data)
    }

    pub fn save(&self, root: &Path) -> Result<()> {
        save_bytes(&root.join("appearance.json"), &crate::appearance_file::encode(&self.data)?)
    }

    pub fn theme(&self) -> crate::startup::Theme {
        if self.data["theme"].as_str() == Some("Astro") {
            crate::startup::Theme::Astro
        } else {
            crate::startup::Theme::Sky
        }
    }
    pub fn set_theme(&mut self, theme: crate::startup::Theme, root: &Path) -> Result<()> {
        let mut next = self.data.clone();
        next["theme"] = json!(if theme == crate::startup::Theme::Sky {
            "Sky"
        } else {
            "Astro"
        });
        save_bytes(&root.join("appearance.json"), &crate::appearance_file::encode(&next)?)?;
        self.data = next;
        Ok(())
    }

    pub fn sides(&self, display: &str) -> [bool; 4] {
        let config = &self.data["sidebars"][display];
        let enabled = config["enabled"] != false;
        ["left", "right", "leftAutoHide", "rightAutoHide"]
            .map(|key| (enabled || key.ends_with("AutoHide")) && config[key].as_bool().unwrap_or(true))
    }

    pub fn edit(&self, owner: HWND, command: usize, display: &str) -> Result<Option<Self>> {
        let mut data = self.data.clone();
        match command {
            MATERIAL => {
                let mut choices: Vec<(String, String)> = GLASS_STYLES
                    .iter()
                    .map(|(key, name)| (key.to_string(), format!("{key}  ·  {name}")))
                    .collect();
                if let Some(rows) = data["glassPresets"].as_array() {
                    for row in rows.iter().take(64) {
                        if let (Some(id), Some(name)) = (row["id"].as_str(), row["name"].as_str()) {
                            choices.push((id.into(), name.chars().take(48).collect()));
                        }
                    }
                }
                let Some(index) = menu(
                    owner,
                    &choices
                        .iter()
                        .map(|(id, name)| (name.as_str(), id == &self.material.key))
                        .collect::<Vec<_>>(),
                )?
                else {
                    return Ok(None);
                };
                data["glassStyle"] = json!(choices[index].0);
            }
            OPTICS | COLORS | LIGHT => {
                let key = &self.material.key;
                let custom = data["glassPresets"]
                    .as_array()
                    .and_then(|rows| rows.iter().find(|row| row["id"].as_str() == Some(key)));
                let base = custom
                    .and_then(|p| p["baseStyle"].as_str())
                    .unwrap_or(key)
                    .to_string();
                let mut parameters = custom
                    .map(|p| &p["parameters"])
                    .unwrap_or(&data["glassOverrides"][&base])
                    .clone();
                if !parameters.is_object() {
                    parameters = json!({});
                }
                let controls: &[(&str, &str, f64, f64)] = match command {
                    COLORS => &[
                        ("饱和度", "saturation", 0., 4.),
                        ("红色分量", "tintR", 0., 1.),
                        ("绿色分量", "tintG", 0., 1.),
                        ("蓝色分量", "tintB", 0., 1.),
                        ("着色不透明度", "tintOpacity", 0., 0.5),
                        ("最低着色", "tintMin", 0., 0.5),
                        ("最高着色", "tintMax", 0., 1.),
                        ("颗粒感", "grain", 0., 0.06),
                        ("密度", "density", 0., 1.),
                        ("扩散", "diffusion", 0., 1.),
                    ],
                    LIGHT => &[
                        ("折射率", "ior", 1.05, 2.),
                        ("高光", "highlight", 0., 0.4),
                        ("阴影", "shadow", 0., 0.3),
                        ("反射", "reflection", 0., 0.6),
                        ("亮度", "brightness", 0.25, 2.5),
                        ("对比度", "contrast", 0.25, 2.5),
                        ("边缘", "edge", 0., 2.5),
                        ("边缘指数", "power", 1., 6.),
                        ("材质混合", "opacity", 0., 1.),
                        ("自适应", "adaptive", 0., 1.),
                    ],
                    _ => &[
                        ("强度（%）", "glassStrength", 0., 100.),
                        ("不透明度（%）", "glassOpacity", 0., 100.),
                        ("边缘宽度", "bevel", 2., 50.),
                        ("折射", "refraction", 0., 2.5),
                        ("色散", "dispersion", 0., 0.30),
                        ("模糊", "blur", 0., 30.),
                    ],
                };
                let mut fields = vec![("另存预设名称（选填）", String::new())];
                for &(label, name, _, _) in controls {
                    let value = match name {
                        "glassStrength" => format!("{:.0}", self.strength * 100.),
                        "glassOpacity" => format!("{:.0}", self.opacity * 100.),
                        _ => self
                            .material
                            .parameter(name)
                            .unwrap_or_default()
                            .to_string(),
                    };
                    fields.push((label, value));
                }
                let Some(values) =
                    crate::dock_settings_ui::edit_fields(owner, "调整玻璃材质", &fields)?
                else {
                    return Ok(None);
                };
                for ((label, name, min, max), raw) in controls.iter().zip(&values[1..]) {
                    let value: f64 = raw.trim().parse().map_err(|_| format!("{label}需要数字"))?;
                    if !value.is_finite() || value < *min || value > *max {
                        return Err(format!("{label}范围为 {min} 至 {max}").into());
                    }
                    if name.starts_with("glass") {
                        data[*name] = json!(value.round() as u64);
                    } else {
                        parameters[*name] = json!(value);
                    }
                }
                let name = values[0].trim();
                if name.chars().count() > 48 {
                    return Err("预设名称最多 48 个字".into());
                }
                if !name.is_empty() {
                    if data["glassPresets"].is_null() {
                        data["glassPresets"] = json!([]);
                    }
                    let rows = data["glassPresets"].as_array_mut().ok_or("预设列表无效")?;
                    if rows.len() >= 64 {
                        return Err("最多保存 64 个预设".into());
                    }
                    let id = format!("user-{:032x}", unsafe { CoCreateGuid()? }.to_u128());
                    rows.push(
                        json!({"id":id,"name":name,"baseStyle":base,"parameters":parameters}),
                    );
                    data["glassStyle"] = json!(id);
                } else if key.starts_with("user-") {
                    if let Some(row) = data["glassPresets"]
                        .as_array_mut()
                        .and_then(|rows| rows.iter_mut().find(|r| r["id"].as_str() == Some(key)))
                    {
                        row["parameters"] = parameters;
                    }
                } else {
                    data["glassOverrides"][&base] = parameters;
                }
            }
            CURSOR => {
                let Some(index) = menu(
                    owner,
                    &TRAILS
                        .iter()
                        .map(|(name, mode)| (*name, *mode == self.cursor))
                        .collect::<Vec<_>>(),
                )?
                else {
                    return Ok(None);
                };
                data["cursorTrail"] = json!(index);
            }
            POINTER => {
                let mut items = POINTERS
                    .iter()
                    .map(|(name, theme)| (*name, *theme == self.pointer))
                    .collect::<Vec<_>>();
                items.push(("调整指针大小…", false));
                let Some(index) = menu(owner, &items)? else {
                    return Ok(None);
                };
                if index < POINTERS.len() {
                    data["pointerTheme"] = json!(index);
                } else {
                    let Some(values) = crate::dock_settings_ui::edit_fields(
                        owner,
                        "指针大小",
                        &[("比例（50–200%）", self.pointer_size.to_string())],
                    )?
                    else {
                        return Ok(None);
                    };
                    let size = values[0].trim().parse::<u16>()?;
                    if !(50..=200).contains(&size) {
                        return Err("指针大小范围为 50–200%".into());
                    }
                    data["pointerSize"] = json!(size);
                }
            }
            SIDES => {
                let states = self.sides(display);
                let keys = ["left", "right", "leftAutoHide", "rightAutoHide"];
                let names = [
                    "显示左侧栏",
                    "显示右侧栏",
                    "窗口遮挡时隐藏左侧栏",
                    "窗口遮挡时隐藏右侧栏",
                ];
                let Some(index) = menu(owner, &names.into_iter().zip(states).collect::<Vec<_>>())?
                else {
                    return Ok(None);
                };
                data["sidebars"][display][keys[index]] = json!(!states[index]);
            }
            LIVE => {
                let Some(index) = menu(
                    owner,
                    &[
                        ("仅采样本屏壁纸", !self.live),
                        ("允许从本屏可见窗口采样玻璃背景", self.live),
                    ],
                )?
                else {
                    return Ok(None);
                };
                data["liveGlassBackground"] = json!(index == 1);
            }
            MOTION => {
                let Some(index) = menu(
                    owner,
                    &[
                        ("跟随 Windows 动画设置", !self.reduced),
                        ("始终减少桌面动画", self.reduced),
                    ],
                )?
                else {
                    return Ok(None);
                };
                data["reducedMotion"] = json!(index == 1);
            }
            _ => return Ok(None),
        }
        Ok(Some(Self::parse(data)?))
    }
}

pub fn menu(owner: HWND, items: &[(&str, bool)]) -> Result<Option<usize>> {
    unsafe {
        let popup = CreatePopupMenu()?;
        let result = (|| -> Result<Option<usize>> {
            for (index, (label, checked)) in items.iter().enumerate() {
                let text: Vec<_> = label.replace('&', "&&").encode_utf16().chain([0]).collect();
                AppendMenuW(
                    popup,
                    MF_STRING | if *checked { MF_CHECKED } else { MF_UNCHECKED },
                    index + 1,
                    PCWSTR(text.as_ptr()),
                )?;
            }
            let mut pt = windows::Win32::Foundation::POINT::default();
            GetCursorPos(&mut pt)?;
            let mut bounds = windows::Win32::Foundation::RECT::default();
            if GetWindowRect(owner, &mut bounds).is_ok()
                && (pt.x < bounds.left
                    || pt.x >= bounds.right
                    || pt.y < bounds.top
                    || pt.y >= bounds.bottom)
            {
                pt.x = bounds.left + (bounds.right - bounds.left) / 2;
                pt.y = bounds.top + (bounds.bottom - bounds.top) / 2;
            }
            let choice = TrackPopupMenu(
                popup,
                TPM_RETURNCMD | TPM_RIGHTBUTTON,
                pt.x,
                pt.y,
                None,
                owner,
                None,
            )
            .0 as usize;
            Ok(choice.checked_sub(1).filter(|i| *i < items.len()))
        })();
        let _ = DestroyMenu(popup);
        result
    }
}
