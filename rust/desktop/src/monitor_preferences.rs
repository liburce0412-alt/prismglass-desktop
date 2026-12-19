//! Monitor inventory from saved PrismGlass preferences, not Win32 handles.
use crate::{Result, dock::Edge};
use serde_json::{Value, json};
use std::{
    collections::BTreeSet,
    fs::{self, File},
    io::Read,
    path::{Path, PathBuf},
};

pub const DOCK_LIMIT: u64 = 128 * 1024;
const MAX_SAVED: usize = 32;

pub fn stable_key(value: &str) -> u64 {
    value.bytes().fold(0xcbf29ce484222325u64, |hash, byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x100000001b3)
    })
}

pub fn dock_file(root: &Path, id: &str) -> PathBuf {
    root.join(format!("dock-{:016x}.json", stable_key(id)))
}

fn valid_id(id: &str) -> bool {
    !id.is_empty() && id.encode_utf16().count() <= 512 && !id.chars().any(char::is_control)
}

/// An output is known if it has an appearance record, or an existing Dock
/// record at that exact display's normal filename. No ID is synthesized from
/// monitor order, dimensions, a detached HMONITOR or a corrupt Dock file.
pub fn saved_ids(root: &Path, sidebars: &Value) -> BTreeSet<String> {
    let mut ids: BTreeSet<String> = sidebars
        .as_object()
        .into_iter()
        .flat_map(|values| values.keys())
        .filter(|id| valid_id(id))
        .take(MAX_SAVED)
        .cloned()
        .collect();
    if let Ok(entries) = fs::read_dir(root) {
        for entry in entries
            .flatten()
            .filter(|entry| {
                entry.file_name().to_str().is_some_and(|name| {
                    name.len() == 26 && name.starts_with("dock-") && name.ends_with(".json")
                }) && entry.file_type().is_ok_and(|kind| kind.is_file())
            })
            .take(MAX_SAVED * 2)
        {
            if ids.len() >= MAX_SAVED {
                break;
            }
            let path = entry.path();
            if let Some(id) = dock_identity(&path) {
                if path == dock_file(root, &id) {
                    ids.insert(id);
                }
            }
        }
    }
    ids
}

fn dock_identity(path: &Path) -> Option<String> {
    let mut bytes = Vec::new();
    File::open(path)
        .ok()?
        .take(DOCK_LIMIT + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    if bytes.len() as u64 > DOCK_LIMIT {
        return None;
    }
    let data: Value = serde_json::from_slice(&bytes).ok()?;
    let id = data["display"].as_str().filter(|id| valid_id(id))?;
    Some(id.to_owned())
}

/// The model contains only saved preference choices, never coordinates or a
/// live handle. Disabled displays retain individual top/Dock/etc toggles.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Choices {
    pub enabled: bool,
    pub top: bool,
    pub left: bool,
    pub right: bool,
    pub dock: bool,
    pub edge: Edge,
    pub offset: u32,
}

pub fn edge_name(edge: Edge) -> &'static str {
    match edge {
        Edge::Bottom => "bottom",
        Edge::Left => "left",
        Edge::Right => "right",
    }
}

impl Choices {
    pub fn from_saved(saved: &Value, dock: bool, top: bool, edge: Edge, offset: u32) -> Self {
        let flag = |key: &str, default| saved[key].as_bool().unwrap_or(default);
        let enabled = flag("enabled", true);
        Self {
            enabled,
            top: if enabled { top } else { flag("top", true) },
            left: flag("left", true),
            right: flag("right", true),
            dock: if enabled { dock } else { flag("dock", true) },
            edge,
            offset,
        }
    }

    pub fn row(self, id: &str, name: &str) -> Value {
        json!({"id":id,"name":name,"connected":false,"primary":false,
            "enabled":self.enabled,"top":self.top,"left":self.left,"right":self.right,
            "dock":self.dock,"edge":edge_name(self.edge),"dockOffset":self.offset})
    }

    pub fn record(self, target: &mut Value) {
        for (key, value) in [
            ("enabled", self.enabled),
            ("top", self.top),
            ("left", self.left),
            ("right", self.right),
            ("dock", self.dock),
        ] {
            target[key] = json!(value);
        }
    }

    /// Apply only an explicitly edited field from this display; complete UI
    /// rows carry no authority to change fields edited by another surface.
    pub fn apply(mut self, row: &Value) -> Result<Self> {
        let Some(edits) = row.get("edits") else {
            return Ok(self);
        };
        let edits = edits.as_object().ok_or("无效的显示器更改")?;
        let conflict = "此显示器设置已更新，请重新核对";
        for (key, edit) in edits {
            match key.as_str() {
                "enabled" | "top" | "left" | "right" | "dock" => {
                    let flag = match key.as_str() {
                        "enabled" => &mut self.enabled,
                        "top" => &mut self.top,
                        "left" => &mut self.left,
                        "right" => &mut self.right,
                        _ => &mut self.dock,
                    };
                    let prior = edit["from"].as_bool().ok_or("显示器原开关值无效")?;
                    let value = edit["to"].as_bool().ok_or("显示器开关无效")?;
                    if *flag != prior && *flag != value {
                        return Err(conflict.into());
                    }
                    *flag = value;
                }
                "edge" => {
                    let edge = |value: &Value| match value.as_str() {
                        Some("bottom") => Ok(Edge::Bottom),
                        Some("left") => Ok(Edge::Left),
                        Some("right") => Ok(Edge::Right),
                        _ => Err("Dock 停靠位置无效"),
                    };
                    let prior = edge(&edit["from"])?;
                    let value = edge(&edit["to"])?;
                    if self.edge != prior && self.edge != value {
                        return Err(conflict.into());
                    }
                    self.edge = value;
                }
                "dockOffset" => {
                    let offset = |value: &Value| {
                        value
                            .as_u64()
                            .filter(|n| *n <= 200)
                            .ok_or("Dock 边距超出范围")
                    };
                    let prior = offset(&edit["from"])? as u32;
                    let value = offset(&edit["to"])? as u32;
                    if self.offset != prior && self.offset != value {
                        return Err(conflict.into());
                    }
                    self.offset = value;
                }
                _ => return Err("未知的显示器更改".into()),
            }
        }
        Ok(self)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn discover_saved_outputs_without_fabricating_geometry_or_accepting_foreign_files() -> Result<()>
    {
        let root = tempfile::tempdir()?;
        let path = root.path();
        crate::settings_file::save_json(
            &dock_file(path, "副屏-Dock"),
            &json!({"display":"副屏-Dock"}),
        )?;
        crate::settings_file::save_json(
            &dock_file(path, "错误路径"),
            &json!({"display":"伪路径"}),
        )?;
        fs::write(dock_file(path, "无效文件"), b"not-json")?;
        assert_eq!(
            saved_ids(path, &json!({"已保存但未连接":{},"":{}})),
            BTreeSet::from(["已保存但未连接".into(), "副屏-Dock".into()])
        );
        let mut saved = json!({"enabled": false, "top": true, "right": false,"keep":7});
        let before = Choices::from_saved(&saved, false, false, Edge::Left, 36);
        let row = before.row("副屏-Dock", "上次的显示器");
        assert_eq!(row["name"], "上次的显示器");
        assert_eq!(row["connected"], false);
        assert_eq!(row["dockOffset"], 36);
        assert_eq!(row["edge"], "left");
        assert_eq!(row["top"], true);
        assert_eq!(row["right"], false);
        assert!(row.get("bounds").is_none());
        let after = before.apply(
            &json!({"left":false,"right":true,"edits":{"enabled":{"from":false,"to":true},
            "dockOffset":{"from":36,"to":52},"edge":{"from":"left","to":"right"}}}),
        )?;
        assert!(after.enabled && after.left && !after.right);
        assert_eq!(after.edge, Edge::Right);
        assert_eq!(after.offset, 52);
        assert!(
            after
                .apply(&json!({"edits":{"dockOffset":{"from":36,"to":68}}}))
                .is_err()
        );
        assert!(
            after
                .apply(&json!({"edits":{"dockOffset":{"from":52,"to":202}}}))
                .is_err()
        );
        assert!(
            after
                .apply(&json!({"edits":{"bounds":{"from":[],"to":[]}}}))
                .is_err()
        );
        assert_eq!(
            after.apply(&json!({"edits":{"dockOffset":{"from":36,"to":52}}}))?,
            after
        );
        after.record(&mut saved);
        assert_eq!(saved["keep"], 7);
        Ok(())
    }
}
