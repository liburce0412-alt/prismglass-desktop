use super::*;
use crate::{
    appearance::Appearance,
    desktop::DockSettings,
    host::DockSave,
    monitor_preferences::{self, Choices},
    settings_file::FileEdit,
    weather,
};
use prismglass_weather::{Place, WeatherClient};
use prismglass_widgets::{PhotoChange, PhotoResult, WidgetKind, WidgetSettings, choose_widget_photos, widget_settings};
use std::{fs, sync::mpsc, thread};

fn monitor_name(index: usize, screen: &Screen) -> String {
    let b = screen.display.bounds;
    format!("显示器 {} · {} × {}", index + 1, b.right - b.left, b.bottom - b.top)
}

fn choices(saved: &Value, dock: &DockSettings) -> Choices {
    Choices::from_saved(saved, dock.enabled, dock.top_bar, dock.edge, dock.edge_offset)
}

fn monitor_snapshot(host: &Host<'_>) -> Value {
    let sidebars = &host.appearance.data["sidebars"];
    let mut rows = Vec::new();
    for (index, screen) in host.screens.iter().enumerate() {
        let d = &screen.display;
        let mut row = choices(&sidebars[&d.id], &screen.settings).row(&d.id, &monitor_name(index, screen));
        row["connected"] = json!(true);
        row["primary"] = json!(d.primary);
        row["bounds"] = json!({"x":d.bounds.left,"y":d.bounds.top,"width":d.bounds.right-d.bounds.left,
            "height":d.bounds.bottom-d.bounds.top});
        rows.push(row);
    }
    // An explicit internal-only session does not claim that deliberately
    // excluded hardware has been disconnected.
    if !host.internal_only {
        for id in monitor_preferences::saved_ids(&host.data_root, sidebars) {
            if host.screens.iter().any(|screen| screen.display.id == id) {
                continue;
            }
            let saved = &sidebars[&id];
            let name = saved["lastKnownName"].as_str().filter(|s| !s.is_empty())
                .unwrap_or("未连接的显示器");
            let result = load_offline_dock(&host.data_root, &id);
            let mut row = choices(saved, &result.as_ref().cloned().unwrap_or_default()).row(&id, name);
            if result.is_err() {
                row["editable"] = json!(false);
            }
            rows.push(row);
        }
    }
    Value::Array(rows)
}

fn load_offline_dock(root: &std::path::Path, id: &str) -> Result<DockSettings> {
    // Keep malformed/nonregular files intact even when appearance knows the ID.
    let path = monitor_preferences::dock_file(root, id);
    match fs::symlink_metadata(&path) {
        Ok(meta) if !meta.is_file() || meta.len() > monitor_preferences::DOCK_LIMIT => {
            return Err("离线显示器的 Dock 设置异常，未覆盖原文件".into());
        }
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => return Err(error.into()),
        _ => {}
    }
    DockSettings::load(root, id)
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
        data["photoBusy"] = json!(self.photo_change.is_some());
        let changed = self.settings_revision.record(data);
        if force || changed {
            let mut snapshot = self.settings_revision.published().clone();
            snapshot["settingsProtocol"] = json!(1);
            snapshot["revision"] = json!(self.settings_revision.value());
            self.browser.send(json!({"type":"settings","snapshot":snapshot}))?;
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

    pub(super) fn apply_from_workbench(
        &mut self,
        host: &mut Host<'_>,
        index: usize,
        msg: &Value,
    ) -> Result<()> {
        let request = msg["settingsRequest"].as_u64()
            .filter(|request| (1..=(1_u64 << 53) - 1).contains(request))
            .ok_or("缺少设置保存请求标识")?;
        let mut conflict = false;
        let result = (|| -> Result<Option<String>> {
            // Refresh actual owners before comparing; periodic UI messages do not
            // guarantee that the most recently displayed revision is still current.
            self.snapshot(host, index, false)?;
            if !self.settings_revision.matches(&msg["revision"]) {
                conflict = true;
                return Err("设置已在其他入口更新，请检查后再保存；未保存的编辑仍保留。".into());
            }
            let Some(changes) = msg["changes"].as_object().filter(|c| !c.is_empty()) else {
                return Err("设置内容无效".into());
            };
            let expected_widgets = if changes.keys().any(|key| matches!(key.as_str(),
                "desktopWidgets" | "autoHideWidgets" | "layoutLocked"))
            {
                let published = self.settings_revision.published();
                Some(WidgetSettings {
                    visible: value_names(&published["desktopWidgets"])?,
                    auto_hide: value_names(&published["autoHideWidgets"])?,
                    layout_locked: published["layoutLocked"].as_bool().ok_or("组件设置尚未读取")?,
                    photos: Vec::new(),
                })
            } else {
                None
            };
            self.apply(host, index, &msg["changes"], expected_widgets)
        })();
        // Snapshot precedes the matched acknowledgement, including on failure.
        // Do not send a success if the newest authoritative state couldn't be read.
        let refresh = self.snapshot(host, index, true);
        let result = result.and_then(|warning| refresh.map(|()| warning));
        let revision = self.settings_revision.value();
        let response = match result {
            Ok(warning) => json!({"type":"saved","scope":"settings","settingsRequest":request,
                "revision":revision,"message":warning.unwrap_or_else(|| "已保存".into())}),
            Err(error) => {
                conflict |= error.downcast_ref::<std::io::Error>()
                    .is_some_and(|error| error.kind() == std::io::ErrorKind::WouldBlock);
                json!({"type":"error","scope":"settings","settingsRequest":request,"revision":revision,"conflict":conflict,"message":error.to_string()})
            }
        };
        self.browser.send(response)
    }

    fn apply(
        &mut self,
        host: &mut Host<'_>,
        index: usize,
        changes: &Value,
        expected_widgets: Option<WidgetSettings>,
    ) -> Result<Option<String>> {
        let changes = changes.as_object().ok_or("设置内容无效")?;
        let mut data = host.appearance.data.clone();
        let mut docks = host
            .screens
            .iter()
            .map(|screen| screen.settings.clone())
            .collect::<Vec<_>>();
        let display = &host.screens[index].display.id;
        let mut offline_docks = Vec::new();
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
                "monitors" => offline_docks = update_monitors(host, value, &mut data, &mut docks)?,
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
        let mut appearance = edit_appearance_file(&host.data_root, &host.appearance, &next)?;
        let mut live_edits = Vec::new();
        for (i, dock) in docks.into_iter().enumerate() {
            if dock != old_docks[i] {
                let id = &host.screens[i].display.id;
                let file = dock.guarded_edit(&host.data_root, id, &old_docks[i])?;
                live_edits.push((i, dock, file));
            }
        }
        let old_key = host.launcher_hotkey.current.clone();
        if let Some(key) = changes.get("hotkey") {
            host.launcher_hotkey
                .bind(host.owner.0, key.as_str().unwrap())?;
        }
        let save = (|| -> Result<()> {
            for (index, dock, file) in &mut live_edits {
                host.update_dock_with(*index, dock.clone(), DockSave::Guarded(file))?;
                if !file.was_written() {
                    return Err("当前显示状态无法保存 Dock 设置；请退出全屏后重试。".into());
                }
            }
            for file in &mut offline_docks {
                file.save()?;
            }
            appearance.save()?;
            if visible.is_some() || auto_hide.is_some() || lock.is_some() {
                host.tools
                    .widgets_handle(host.owner.0, &host.data_root)?
                    .apply_settings_if_current(
                        expected_widgets.ok_or("缺少已检查的组件设置")?, visible, auto_hide, lock
                    )?;
            }
            Ok(())
        })();
        if let Err(error) = save {
            let mut rollback_failed = appearance.rollback().is_err();
            for file in offline_docks.iter_mut().rev() {
                if let Err(rollback) = file.rollback() {
                    eprintln!("Could not roll back offline display preferences: {rollback}");
                    rollback_failed = true;
                }
            }
            for (index, _, file) in live_edits.iter_mut().rev() {
                let i = *index;
                if let Err(rollback) = file.rollback() {
                    eprintln!("Could not roll back connected display preferences: {rollback}");
                    rollback_failed = true;
                } else if host.screens[i].settings != old_docks[i] {
                    // The exact original bytes are already restored. Do not re-save.
                    rollback_failed |= host.update_dock_with(i, old_docks[i].clone(), DockSave::Keep).is_err()
                        || host.screens[i].settings != old_docks[i];
                }
            }
            if changes.contains_key("hotkey") {
                rollback_failed |= host.launcher_hotkey.bind(host.owner.0, &old_key).is_err();
            }
            return if rollback_failed {
                Err(format!("{error}；部分已写入的设置无法自动回退，请重开核对").into())
            } else {
                Err(error)
            };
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
        // Do not invite a duplicate save if a post-commit display refresh fails.
        let visual = (|| -> Result<()> {
            if changes.keys().any(|key| matches!(key.as_str(),
                "desktopWidgets" | "autoHideWidgets" | "layoutLocked"))
            {
                host.tools.sync_widgets(&host.data_root, host.theme, host.reduced)?;
            }
            host.sync_motion()?;
            if change_theme {
                host.apply_theme(host.appearance.theme(), false)?;
            }
            host.tools.configure_stage(&host.appearance.data)?;
            if changes.contains_key("stageManager") && host.appearance.data["stageManager"] == true {
                host.command(index, 8)?;
            }
            host.timer.schedule(host.owner.0, 1)
        })();
        Ok(visual.err().map(|error| format!("已保存；部分界面未能刷新：{error}")))
    }

    pub(super) fn photos(&mut self, host: &mut Host<'_>, index: usize, msg: &Value) -> Result<()> {
        if self.photo_change.is_some() {
            return Ok(());
        }
        let begin = (|| -> Result<Option<(mpsc::Receiver<PhotoResult>, &'static str)>> {
            let current = widget_settings(&host.data_root.join("widgets"))?;
            let existing = || -> Result<WidgetKind> {
                let kind: WidgetKind = serde_json::from_value(msg["id"].clone())?;
                if !current.photos.iter().any(|(slot, _)| *slot == kind) {
                    return Err("照片已移除".into());
                }
                Ok(kind)
            };
            let (change, success) = match msg["command"].as_str() {
                Some("add") => {
                    let available = WidgetKind::PHOTOS.len() - current.photos.len();
                    if available == 0 {
                        return Err("最多可添加 6 张独立照片，请先移除一张。".into());
                    }
                    let paths = choose_widget_photos(self.browser.hwnd, true)?;
                    if paths.is_empty() {
                        return Ok(None);
                    }
                    if paths.len() > available {
                        return Err(format!("还可添加 {available} 张照片，请减少选择数量。未添加任何照片。").into());
                    }
                    (PhotoChange::Add(paths), "照片已添加，可在桌面分别拖动摆放")
                }
                Some("replace") => {
                    let kind = existing()?;
                    let Some(path) = choose_widget_photos(self.browser.hwnd, false)?.into_iter().next() else {
                        return Ok(None);
                    };
                    (PhotoChange::Replace(kind, path), "照片已更换")
                }
                Some("remove") => (PhotoChange::Remove(existing()?), "照片卡已移除，原图未改动"),
                _ => return Err("照片操作不可用".into()),
            };
            let widgets = host.tools.widgets_handle(host.owner.0, &host.data_root)?;
            Ok(Some((widgets.change_photos(change)?, success)))
        })();
        // On cancel or a synchronous validation error, publish busy=false
        // so the WebView clears its pending local command.
        let error = match begin {
            Ok(pending) => {
                self.photo_change = pending;
                None
            }
            Err(error) => Some(error),
        };
        self.snapshot(host, index, true)?;
        error.map_or(Ok(()), Err)
    }

    pub(super) fn poll_photos(&mut self, host: &Host<'_>, index: usize) -> Result<()> {
        let Some((pending, message)) = &self.photo_change else {
            return Ok(());
        };
        let photo = match pending.try_recv() {
            Ok(result) => result,
            Err(mpsc::TryRecvError::Empty) => return Ok(()),
            Err(mpsc::TryRecvError::Disconnected) => Err(std::io::Error::other("照片操作未确认，请刷新照片列表核对")),
        };
        let success = *message;
        self.photo_change = None;
        self.snapshot(host, index, true)?;
        self.browser.send(match photo {
            Ok(warning) => json!({"type":"saved","scope":"photos","message":warning.as_deref().unwrap_or(success)}),
            Err(e) => json!({"type":"error","scope":"photos","message":e.to_string()}),
        })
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

fn edit_appearance_file(
    root: &std::path::Path, in_memory: &Appearance, next: &Appearance,
) -> Result<FileEdit> {
    let edit = FileEdit::capture(root.join("appearance.json"), crate::appearance_file::LIMIT as u64,
        crate::appearance_file::encode(&next.data)?)?;
    let current = match edit.previous() {
        Some(bytes) => crate::appearance_file::decode(bytes)?,
        None => json!({}),
    };
    if current != in_memory.data {
        return Err(std::io::Error::new(std::io::ErrorKind::WouldBlock,
            "磁盘上的外观设置已更新，原文件保留；请重启应用后检查再保存。").into());
    }
    Ok(edit)
}

fn update_monitors(
    host: &Host<'_>,
    value: &Value,
    data: &mut Value,
    docks: &mut [DockSettings],
) -> Result<Vec<FileEdit>> {
    let mut offline = Vec::new();
    let mut seen = std::collections::BTreeSet::new();
    let known = monitor_preferences::saved_ids(&host.data_root, &data["sidebars"]);
    let rows = value.as_array().filter(|rows| rows.len() <= 64).ok_or("无效的屏幕列表")?;
    for row in rows.iter().filter(|row| row.get("edits").is_some()) {
        let id = row["id"].as_str().ok_or("缺少屏幕标识")?;
        if !seen.insert(id) { return Err("重复的显示器更改".into()); }
        let live = host.screens.iter().position(|screen| screen.display.id == id);
        let old = if let Some(index) = live {
            docks[index].clone()
        } else if !host.internal_only && known.contains(id) {
            load_offline_dock(&host.data_root, id)?
        } else {
            return Err("无法核对离线显示器，请重新连接后重试".into());
        };
        let before = choices(&data["sidebars"][id], &old);
        let after = before.apply(row)?;
        if before == after { continue; }
        let saved = &mut data["sidebars"][id];
        after.record(saved);
        let mut next = old.clone();
        next.enabled = after.enabled && after.dock;
        next.top_bar = after.enabled && after.top;
        next.edge = after.edge;
        next.edge_offset = after.offset;
        if let Some(index) = live {
            saved["lastKnownName"] = json!(monitor_name(index, &host.screens[index]));
            docks[index] = next;
        } else if next != old {
            offline.push(next.guarded_edit(&host.data_root, id, &old)?);
        }
    }
    Ok(offline)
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

#[cfg(test)]
mod monitor_tests {
    use super::*;
    use crate::dock::Edge;

    #[test]
    fn workbench_rejects_disk_settings_changed_by_a_second_writer() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let root = directory.path();
        let owner = Appearance::load(root)?;
        let desired = Appearance::parse(json!({"textScale":105}))?;
        let mut pending = edit_appearance_file(root, &owner, &desired)?;
        let newer = Appearance::parse(json!({"textScale":120}))?;
        newer.save(root)?;
        let bytes = fs::read(root.join("appearance.json"))?;
        assert!(pending.save().is_err());
        assert!(edit_appearance_file(root, &owner, &desired).is_err());
        assert_eq!(fs::read(root.join("appearance.json"))?, bytes);
        assert!(edit_appearance_file(root, &Appearance::load(root)?, &desired).is_ok());
        Ok(())
    }

    #[test]
    fn workbench_dock_edit_cannot_replace_newer_file_when_saving_or_rolling_back() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let root = directory.path();
        let live = "connected-fixture";
        let prior = DockSettings::default();
        prior.save(root, live)?;
        let desired = DockSettings { edge_offset: 40, ..prior.clone() };
        let third = DockSettings { edge_offset: 60, ..prior.clone() };
        let mut first = desired.guarded_edit(root, live, &prior)?;
        third.save(root, live)?;
        assert!(first.save().is_err());
        assert_eq!(DockSettings::load(root, live)?.edge_offset, 60);

        let mut first = desired.guarded_edit(root, live, &third)?;
        first.save()?;
        assert_eq!(DockSettings::load(root, live)?.edge_offset, 40);
        prior.save(root, live)?;
        let path = monitor_preferences::dock_file(root, live);
        let independent = fs::read(&path)?;
        assert!(first.rollback().is_err());
        assert_eq!(fs::read(&path)?, independent);
        assert_eq!(DockSettings::load(root, live)?.edge_offset, prior.edge_offset);
        Ok(())
    }

    #[test]
    fn offline_dock_roundtrip_only_touches_the_target_and_preserves_prior_bytes() -> Result<()> {
        let root = tempfile::tempdir()?;
        let root = root.path();
        let first = DockSettings { edge: Edge::Left, edge_offset: 20, ..DockSettings::default() };
        first.save(root, "primary-negative")?;
        let first_file = monitor_preferences::dock_file(root, "primary-negative");
        let orig_first = fs::read(first_file.clone())?;
        let other = DockSettings { edge: Edge::Right, edge_offset: 38, ..DockSettings::default() };
        other.save(root, "saved-unplugged")?;
        let file = monitor_preferences::dock_file(root, "saved-unplugged");
        let prior = fs::read(&file)?;
        let next = DockSettings { edge: Edge::Bottom, edge_offset: 102, ..load_offline_dock(root,"saved-unplugged")? };
        let mut change = next.guarded_edit(root, "saved-unplugged", &other)?;
        change.save()?;
        let restored = DockSettings::load(root, "saved-unplugged")?;
        assert_eq!(restored.edge, Edge::Bottom);
        assert_eq!(restored.edge_offset, 102);
        assert_eq!(fs::read(&first_file)?, orig_first);
        change.rollback()?;
        assert_eq!(fs::read(&file)?, prior);
        fs::write(&file, b"invalid; don't rewrite")?;
        assert!(load_offline_dock(root,"saved-unplugged").is_err());
        assert_eq!(fs::read(&file)?, b"invalid; don't rewrite");
        Ok(())
    }
}
