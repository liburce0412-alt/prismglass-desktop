use super::*;
use crate::{
    appearance::Appearance,
    desktop::{DockSettings, choose_file},
    dock::Edge,
    weather,
};
use prismglass_weather::{Place, WeatherClient};
use prismglass_widgets::{WidgetKind, widget_settings};
use std::{fs, sync::mpsc, thread};

fn monitor_snapshot(host: &Host<'_>) -> Value {
    let rows = host.screens.iter().enumerate().map(|(index, screen)| {
        let d = &screen.display;
        let saved = &host.appearance.data["sidebars"][&d.id];
        let [left, right, ..] = host.appearance.sides(&d.id);
        let dock = &screen.settings;
        let enabled = saved["enabled"].as_bool().unwrap_or(true);
        let option = |key: &str, fallback: bool| if enabled { fallback } else { saved[key].as_bool().unwrap_or(true) };
        json!({"id":d.id,"name":format!("显示器 {} · {} × {}",index+1,d.bounds.right-d.bounds.left,d.bounds.bottom-d.bounds.top),
            "primary":d.primary, "connected":true,"enabled":enabled,
            "top":option("top", dock.top_bar),"left":option("left",left),"right":option("right",right),
            "dock":option("dock",dock.enabled),"dockOffset":dock.edge_offset,
            "edge":match dock.edge { Edge::Bottom=>"bottom", Edge::Left=>"left", Edge::Right=>"right" }})
    }).collect::<Vec<_>>();
    Value::Array(rows)
}

fn value_names(values: &Value) -> Result<Vec<WidgetKind>> {
    let names: Vec<WidgetKind> = serde_json::from_value(values.clone())?;
    if names.len() > WidgetKind::ALL.len() {
        return Err("组件列表过长".into());
    }
    Ok(names)
}

impl Host<'_> {
    pub(in crate::host) fn workspace_section(&mut self, index: usize, section: &str) -> Result<()> {
        self.open_workspace(index, false)?;
        if let Some(work) = self.workspace.as_mut() {
            work.section = section.to_owned();
            if work.browser.ready.get() {
                work.browser
                    .send(json!({"type":"page","page":"settings","section":section}))?;
            }
        }
        Ok(())
    }
}

impl Workspace {
    pub(super) fn snapshot(&mut self, host: &Host<'_>, index: usize, force: bool) -> Result<()> {
        let mut data = json!({
            "gridColumns":6,"showLabels":true,"textScale":100,"glassOpacity":100,
            "liveGlassBackground":false,"reducedMotion":false,"trafficLights":"left",
            "windowAnimations":true,"stageManager":false,"stageHideCovered":true,
            "stageGroupLayout":"auto","stageSingleSize":"fit","stageMaxWidth":85,
            "stageMaxHeight":85,"hotkey":"Ctrl+Alt+Space","pauseOnPowerSaver":true,"pauseOnRemote":true
        });
        data.as_object_mut()
            .unwrap()
            .extend(host.appearance.data.as_object().unwrap().clone());
        let screen = &host.screens[index];
        let [_, _, left_hide, right_hide] = host.appearance.sides(&screen.display.id);
        data["theme"] = json!(theme_name(host.theme));
        data["monitors"] = monitor_snapshot(host);
        data["topAutoHide"] = json!(screen.settings.top_auto_hide);
        data["dockAutoHide"] = json!(screen.settings.auto_hide);
        data["leftAutoHide"] = json!(left_hide);
        data["rightAutoHide"] = json!(right_hide);
        data["dockIconSize"] = json!(screen.settings.icon_size);
        data["commands"] = json!({"shelf":crate::addons::SHELF_SETTINGS,"lrc":crate::island::DOCK_LRC,
            "brightness":crate::backlight::OPEN,"display":crate::display_settings::GENERAL,"hdr":crate::display_settings::OPEN});
        data["companionAvailable"] = json!(system::companion().is_some());
        match widget_settings(&host.data_root.join("widgets")) {
            Ok(widgets) => {
                data["desktopWidgets"] = json!(widgets.visible);
                data["autoHideWidgets"] = json!(widgets.auto_hide);
                data["layoutLocked"] = json!(widgets.layout_locked);
                let mut photos = Vec::new();
                let mut resources = self.browser.resources.borrow_mut();
                for (kind, path) in widgets.photos {
                    let modified = fs::metadata(&path)?
                        .modified()?
                        .duration_since(std::time::UNIX_EPOCH)?
                        .as_nanos();
                    let file = format!(
                        "photo-cards/{:016x}{:016x}.png",
                        kind as u64, modified as u64
                    );
                    if !resources.contains_key(&file) {
                        if let Ok(thumb) = catalog::thumbnail(&path) {
                            resources.insert(file.clone(), thumb);
                        }
                    }
                    photos.push(json!({"id":kind,"title":kind.title(),"image":file}));
                }
                resources.retain(|name, _| {
                    !name.starts_with("photo-cards/")
                        || photos.iter().any(|p| p["image"] == name.as_str())
                });
                data["photoCards"] = json!(photos);
            }
            Err(error) => data["photoError"] = json!(error.to_string()),
        }
        data["photoBusy"] = json!(false);
        if force || data != self.last_snapshot {
            self.browser
                .send(json!({"type":"settings","snapshot":data}))?;
            self.last_snapshot = data;
            self.publish_runtime(host)?;
        }
        Ok(())
    }

    pub(super) fn publish_runtime(&self, host: &Host<'_>) -> Result<()> {
        let screens = host.screens.iter().enumerate().map(|(i,s)| {
            let mut reasons = Vec::new();
            if !host.display_awake { reasons.push("屏幕关闭"); }
            if host.reduced { reasons.push("动效已暂停或减少"); }
            json!({"name":format!("显示器 {}{}", i+1, if s.display.primary {" · 主屏幕"} else {""}),"reasons":reasons})
        }).collect::<Vec<_>>();
        self.browser.send(json!({"type":"runtime","value":{"monitors":screens,"hotkeyError":host.launcher_hotkey.error,"glassError":self.live.error}}))
    }

    pub(super) fn apply(
        &mut self,
        host: &mut Host<'_>,
        index: usize,
        changes: &Value,
    ) -> Result<()> {
        let changes = changes.as_object().ok_or("设置内容无效")?;
        let mut data = host.appearance.data.clone();
        let mut docks = host
            .screens
            .iter()
            .map(|screen| screen.settings.clone())
            .collect::<Vec<_>>();
        let display = &host.screens[index].display.id;
        let mut visible = None;
        let mut auto_hide = None;
        let mut lock = None;
        for (key, value) in changes {
            let boolean = || value.as_bool().ok_or("开关值无效");
            let number = |lo, hi| {
                value
                    .as_u64()
                    .filter(|n| (lo..=hi).contains(n))
                    .ok_or("数值超出范围")
            };
            match key.as_str() {
                "monitors" => update_monitors(host, value, &mut data, &mut docks)?,
                "desktopWidgets" => visible = Some(value_names(value)?),
                "autoHideWidgets" => auto_hide = Some(value_names(value)?),
                "layoutLocked" => {
                    lock = Some(boolean()?);
                    data[key] = value.clone();
                }
                "dockAutoHide" => docks[index].auto_hide = boolean()?,
                "topAutoHide" => docks[index].top_auto_hide = boolean()?,
                "dockIconSize" => docks[index].icon_size = number(32, 72)? as u32,
                "leftAutoHide" | "rightAutoHide" => {
                    data["sidebars"][display][key] = json!(boolean()?)
                }
                "theme" if matches!(value.as_str(), Some("Sky" | "Astro")) => {
                    data[key] = value.clone()
                }
                "trafficLights" if matches!(value.as_str(), Some("left" | "right")) => {
                    data[key] = value.clone()
                }
                "reducedMotion"
                | "liveGlassBackground"
                | "windowAnimations"
                | "stageManager"
                | "stageHideCovered"
                | "showLabels"
                | "manualPaused"
                | "pauseOnBattery"
                | "pauseOnPowerSaver"
                | "pauseOnRemote" => data[key] = json!(boolean()?),
                "textScale" => data[key] = json!(number(90, 130)?),
                "glassOpacity" => data[key] = json!(number(60, 100)?),
                "stageMaxWidth" | "stageMaxHeight" => data[key] = json!(number(50, 100)?),
                "gridColumns" => data[key] = json!(number(5, 8)?),
                "stageGroupLayout"
                    if matches!(
                        value.as_str(),
                        Some("auto" | "columns" | "grid" | "preserve")
                    ) =>
                {
                    data[key] = value.clone()
                }
                "stageSingleSize" if matches!(value.as_str(), Some("fit" | "remember")) => {
                    data[key] = value.clone()
                }
                "hotkey" | "glassStyle" if value.as_str().is_some_and(|s| s.len() <= 64) => {
                    data[key] = value.clone()
                }
                "glassOverrides" if value.is_object() => data[key] = value.clone(),
                "glassPresets" if value.as_array().is_some_and(|a| a.len() <= 64) => {
                    data[key] = value.clone()
                }
                "hiddenLeftCards" | "hiddenCards" | "leftCardOrder" | "cardOrder" => {
                    let cards: Vec<String> = serde_json::from_value(value.clone())?;
                    if cards.len() > 8 || cards.iter().any(|c| c.len() > 32) {
                        return Err("侧栏卡片设置无效".into());
                    }
                    if key == "hiddenCards" && cards.len() >= 6 {
                        return Err("右侧栏请至少保留一个入口".into());
                    }
                    data[key] = value.clone();
                }
                _ => return Err(format!("无法保存设置项 {key}").into()),
            }
        }
        let next = Appearance::parse(data)?;
        let change_theme = changes.contains_key("theme") && next.theme() != host.theme;
        let old_docks = host
            .screens
            .iter()
            .map(|s| s.settings.clone())
            .collect::<Vec<_>>();
        let old_key = host.launcher_hotkey.current.clone();
        if let Some(key) = changes.get("hotkey") {
            host.launcher_hotkey
                .bind(host.owner.0, key.as_str().unwrap())?;
        }
        let save = (|| -> Result<()> {
            for (i, dock) in docks.into_iter().enumerate() {
                if dock != old_docks[i] {
                    host.update_dock(i, dock)?;
                }
            }
            next.save(&host.data_root)?;
            if visible.is_some() || auto_hide.is_some() || lock.is_some() {
                host.tools
                    .widgets_handle(host.owner.0, &host.data_root)?
                    .apply_settings(visible, auto_hide, lock)?;
                host.tools
                    .sync_widgets(&host.data_root, host.theme, host.reduced)?;
            }
            Ok(())
        })();
        if let Err(error) = save {
            for (i, dock) in old_docks.into_iter().enumerate() {
                if host.screens[i].settings != dock {
                    let _ = host.update_dock(i, dock);
                }
            }
            let _ = host.launcher_hotkey.bind(host.owner.0, &old_key);
            let _ = host.appearance.save(&host.data_root);
            return Err(error);
        }
        host.appearance = next;
        for screen in &mut host.screens {
            screen.set_glass_appearance(
                &host.appearance.material,
                host.appearance.strength,
                host.appearance.opacity,
            );
            if !screen.settings.top_bar {
                screen.panel_forced = false;
            }
        }
        host.next_side_read = Instant::now();
        host.sync_motion()?;
        if change_theme {
            host.action(index, Action::Theme)?;
        }
        host.tools.configure_stage(&host.appearance.data)?;
        if changes.contains_key("stageManager") && host.appearance.data["stageManager"] == true {
            host.command(index, 8)?;
        }
        host.timer.schedule(host.owner.0, 1)
    }

    pub(super) fn photos(&mut self, host: &mut Host<'_>, index: usize, msg: &Value) -> Result<()> {
        let current = widget_settings(&host.data_root.join("widgets"))?;
        let slot = if msg["command"] == "add" {
            WidgetKind::PHOTOS
                .into_iter()
                .find(|kind| !current.photos.iter().any(|(k, _)| k == kind))
                .ok_or("照片已满")?
        } else {
            let kind: WidgetKind = serde_json::from_value(msg["id"].clone())?;
            if !current.photos.iter().any(|(k, _)| *k == kind) {
                return Err("照片已移除".into());
            }
            kind
        };
        let widgets = host.tools.widgets_handle(host.owner.0, &host.data_root)?;
        match msg["command"].as_str() {
            Some("add" | "replace") => {
                if let Some(path) = choose_file(
                    self.browser.hwnd,
                    w!("图片\0*.png;*.jpg;*.jpeg;*.bmp;*.webp\0"),
                    w!("选择照片"),
                )? {
                    widgets.import_photo(slot, path)?;
                    if msg["command"] == "add" {
                        widgets.show_widget(slot)?;
                    }
                }
            }
            Some("remove") => widgets.remove_photo(slot)?,
            _ => return Err("照片操作不可用".into()),
        }
        self.snapshot(host, index, true)
    }

    pub(super) fn publish_weather(&self, host: &Host<'_>) -> Result<()> {
        let (place, error) = match weather::load_place(&host.data_root) {
            Ok(place) => (place, String::new()),
            Err(error) => (None, error.to_string()),
        };
        self.browser
            .send(json!({"type":"weather-location","place":place,"error":error}))
    }

    pub(super) fn select_weather(&mut self, host: &mut Host<'_>, msg: &Value) -> Result<()> {
        if msg["request"] != self.weather.request {
            return Err("搜索结果已过期".into());
        }
        let at = msg["index"].as_u64().ok_or("请选择城市")? as usize;
        let place = self
            .weather
            .results
            .get(at)
            .ok_or("请重新搜索城市")?
            .clone();
        host.tools
            .weather_interest(host.owner.0, &host.data_root, true)?;
        host.tools
            .weather_surface()
            .ok_or("天气服务暂未就绪")?
            .select_place(place)?;
        self.publish_weather(host)
    }
}

fn update_monitors(
    host: &Host<'_>,
    value: &Value,
    data: &mut Value,
    docks: &mut [DockSettings],
) -> Result<()> {
    for row in value.as_array().ok_or("缺少屏幕列表")? {
        let id = row["id"].as_str().ok_or("缺少屏幕标识")?;
        let index = host
            .screens
            .iter()
            .position(|s| s.display.id == id)
            .ok_or("显示器已断开，请重试")?;
        let saved = &mut data["sidebars"][id];
        for key in ["enabled", "top", "left", "right", "dock"] {
            saved[key] = json!(row[key].as_bool().ok_or("显示器开关无效")?);
        }
        let dock = &mut docks[index];
        dock.enabled = row["enabled"] == true && row["dock"] == true;
        dock.top_bar = row["enabled"] == true && row["top"] == true;
        dock.edge_offset = row["dockOffset"]
            .as_u64()
            .filter(|v| *v <= 200)
            .ok_or("Dock 边距超出范围")? as u32;
        dock.edge = match row["edge"].as_str() {
            Some("bottom") => Edge::Bottom,
            Some("left") => Edge::Left,
            Some("right") => Edge::Right,
            _ => return Err("Dock 停靠位置无效".into()),
        };
    }
    Ok(())
}

type SearchReply = std::result::Result<(Vec<Place>, bool), String>;
#[derive(Default)]
pub(super) struct Search {
    query: String,
    request: u64,
    results: Vec<Place>,
    pending: Option<mpsc::Receiver<SearchReply>>,
}

impl Search {
    pub(super) fn cancel(&mut self) {
        self.pending = None;
    }
    pub(super) fn start(&mut self, msg: &Value) -> Result<()> {
        self.request = msg["request"].as_u64().ok_or("缺少城市搜索请求")?;
        let others = msg["action"] == "weather-search-others";
        if !others {
            self.query = msg["query"].as_str().ok_or("请输入城市")?.to_owned();
            self.results.clear();
        }
        let query = self.query.clone();
        let (tx, rx) = mpsc::sync_channel(1);
        thread::Builder::new()
            .name("PrismGlass workspace cities".into())
            .spawn(move || {
                let reply = (|| {
                    let local = prismglass_weather::search_offline(&query)?;
                    if !others && !local.is_empty() {
                        return Ok((local, true));
                    }
                    WeatherClient
                        .search(&query, true)
                        .map(|cities| (cities, false))
                })();
                let _ = tx.send(reply.map_err(|error| error.to_string()));
            })?;
        self.pending = Some(rx);
        Ok(())
    }

    pub(super) fn poll(&mut self, browser: &Browser) -> Result<()> {
        let Some(rx) = self.pending.as_ref() else {
            return Ok(());
        };
        let result = match rx.try_recv() {
            Ok(reply) => reply,
            Err(mpsc::TryRecvError::Empty) => return Ok(()),
            Err(_) => Err("搜索未完成，请重试".into()),
        };
        self.pending = None;
        let (more, error) = match result {
            Ok((cities, more)) => {
                self.results = cities;
                (more, String::new())
            }
            Err(error) => (!self.results.is_empty(), error),
        };
        browser.send(json!({"type":"weather-results","request":self.request,"places":self.results,"more":more,"error":error}))
    }
}
