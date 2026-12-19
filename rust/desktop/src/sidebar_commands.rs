use super::*;
use prismglass_widgets::SidebarAction;
use serde_json::{Value, json};

pub(in crate::host) fn trail_color(settings: &Value, default: [u8; 3]) -> [u8; 3] {
    let Some(hex) = settings["cursorTrailColor"]
        .as_str()
        .and_then(|s| s.strip_prefix('#'))
        .filter(|s| s.len() == 6 && s.bytes().all(|b| b.is_ascii_hexdigit()))
    else {
        return default;
    };
    [0, 2, 4].map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap())
}

fn cursor_change(data: &mut Value, action: &str, value: &str) -> Result<()> {
    let index = |list: &[&str]| {
        list.iter()
            .position(|k| *k == value)
            .ok_or("未知的鼠标样式")
    };
    match action {
        "cursor-style" => {
            data["pointerTheme"] =
                index(&["windows", "rounded-dark", "rounded-light", "macos"])?.into()
        }
        "cursor-size" => {
            let size = value.parse::<u64>()?;
            if !matches!(size, 75 | 100 | 125 | 150 | 200) {
                return Err("无效的鼠标大小".into());
            }
            data["pointerSize"] = size.into();
        }
        "cursor-trail" => {
            let enabled = value.parse::<bool>()?;
            if !enabled
                && data["cursorTrail"]
                    .as_u64()
                    .is_some_and(|v| (1..=3).contains(&v))
            {
                data["lastCursorTrail"] = data["cursorTrail"].clone();
            }
            data["cursorTrail"] = if enabled {
                data["lastCursorTrail"].as_u64().unwrap_or(1).clamp(1, 3)
            } else {
                0
            }
            .into();
        }
        "cursor-trail-style" => {
            let mode = index(&["particles", "stars", "ribbon"])? + 1;
            data["cursorTrail"] = mode.into();
            data["lastCursorTrail"] = mode.into();
        }
        "cursor-trail-color"
            if value.len() == 7
                && value.starts_with('#')
                && value.as_bytes()[1..].iter().all(u8::is_ascii_hexdigit) =>
        {
            data["cursorTrailColor"] = value.to_ascii_uppercase().into();
        }
        _ => return Err("不支持的鼠标设置".into()),
    }
    Ok(())
}

fn toggle_card(data: &mut Value, left: bool, name: &str) -> Result<()> {
    let (key, cards) = if left {
        ("hiddenLeftCards", LEFT_IDS)
    } else {
        ("hiddenCards", RIGHT_IDS)
    };
    if !cards.iter().any(|(id, _)| *id == name) {
        return Err("侧栏卡片不存在".into());
    }
    let mut hidden = data[key].as_array().cloned().unwrap_or_default();
    if hidden
        .iter()
        .any(|v| v.as_str().is_some_and(|id| id.eq_ignore_ascii_case(name)))
    {
        hidden.retain(|v| !v.as_str().is_some_and(|id| id.eq_ignore_ascii_case(name)));
    } else {
        hidden.push(name.into());
    }
    if !left
        && cards.iter().all(|(id, _)| {
            hidden
                .iter()
                .any(|v| v.as_str().is_some_and(|s| s.eq_ignore_ascii_case(id)))
        })
    {
        return Err("右侧至少保留一个入口".into());
    }
    data[key] = Value::Array(hidden);
    Ok(())
}

fn widget_action(state: &payload::Values, action: &str, data: &Value) -> Result<SidebarAction> {
    let text = data["value"].as_str().unwrap_or_default();
    let index = || text.parse::<usize>().map_err(|_| "无效的侧栏条目");
    Ok(match action {
        "note-save" => SidebarAction::SaveNote {
            previous: state.note.clone().ok_or("随手记尚未载入")?,
            text: data["value"].as_str().ok_or("无效的随手记")?.into(),
        },
        "task-add" => SidebarAction::AddTask(text.into()),
        "task-toggle" | "task-remove" => {
            let i = index()?;
            let conflict = "待办已更新，请刷新后重试";
            let (title, done) = state.tasks.get(i).ok_or(conflict)?;
            if data["revision"].as_u64() != Some(u64::from(state.task_revision))
                || data["previousText"].as_str() != Some(title.as_str())
                || data["previousDone"].as_bool() != Some(*done)
            {
                return Err(conflict.into());
            }
            let expected = state.tasks.clone();
            if action == "task-remove" {
                SidebarAction::RemoveTask { index: i, expected }
            } else {
                SidebarAction::ToggleTask { index: i, expected }
            }
        }
        "countdown-save" => SidebarAction::SaveDate {
            title: text.into(),
            date: data["date"].as_str().ok_or("缺少日期")?.into(),
        },
        "link-add" => SidebarAction::AddLink {
            title: text.into(),
            url: data["url"].as_str().ok_or("缺少网址")?.into(),
        },
        "link-edit" => {
            let i = index()?;
            let previous_title = data["previousName"].as_str().ok_or("缺少原名称")?;
            let previous_url = data["previousUrl"].as_str().ok_or("缺少原网址")?;
            let (current_title, current_url) = state.links.get(i).ok_or("收藏链接已更新，当前草稿已保留")?;
            if previous_title != current_title || previous_url != current_url {
                return Err("收藏链接已更新，当前草稿已保留".into());
            }
            SidebarAction::EditLink {
                index: i,
                previous_title: previous_title.into(),
                previous_url: previous_url.into(),
                title: data["title"].as_str().ok_or("缺少新名称")?.into(),
                url: data["url"].as_str().ok_or("缺少新网址")?.into(),
            }
        }
        "link-open" | "link-remove" => {
            let i = index()?;
            let (title, url) = state.links.get(i).ok_or("收藏已更新")?.clone();
            if action == "link-open" {
                SidebarAction::OpenLinkAt {
                    index: i,
                    title,
                    url,
                }
            } else {
                SidebarAction::RemoveLink {
                    index: i,
                    title,
                    url,
                }
            }
        }
        "link-restore" => {
            let (title, url) = state.removed.clone().ok_or("无可恢复收藏")?;
            SidebarAction::RestoreLink { title, url }
        }
        _ => return Err("不支持的个人工具操作".into()),
    })
}

impl Host<'_> {
    fn shelf_files(&mut self, index: usize, action: &str, value: &str) -> Result<()> {
        let rail = &mut self.screens[index].rails[1];
        let Some(page) = rail.page.as_mut().filter(|p| p.requested == Some("manage")) else {
            return Ok(());
        };
        let owner = page.popup.0;
        if page.files.dispatch(owner, &page.view, action, value)? {
            rail.close();
        }
        Ok(())
    }
    fn sidebar_level(&mut self, index: usize, key: &str) -> Result<()> {
        if self.side_data.sample {
            return Ok(());
        }
        let Some(page) = self.screens[index].rails[0].page.as_mut() else {
            return Ok(());
        };
        if !matches!(page.requested, Some("tools" | "music")) {
            return Ok(());
        }
        page.values.levels.command(key)?;
        page.invalidate();
        Ok(())
    }
    fn clipboard_history(&mut self) -> Result<()> {
        prismglass_widgets::open_clipboard_history()?;
        Ok(())
    }

    pub(super) fn page_events(&mut self, index: usize, side: usize) -> Result<()> {
        let Some(page) = self.screens[index].rails[side].page.as_ref() else {
            return Ok(());
        };
        let queue = page.view.messages.take();
        let view = page.view.clone();
        for line in queue {
            let rail = &mut self.screens[index].rails[side];
            if line == "ready" {
                view.ready.set(true);
                rail.dirty = true;
                continue;
            }
            if line.starts_with("error:") {
                eprintln!("Sidebar · {line} · using native controls");
                rail.calendar_unavailable();
                rail.web_root = None;
                rail.page_height = None;
                // Close the browser controller before dropping the owned popup.
                drop(view);
                rail.page = None;
                rail.dirty = true;
                break;
            }
            if let Some(json) = line
                .strip_prefix("content:")
                .or_else(|| line.strip_prefix("resize:"))
            {
                if let Ok(value) = serde_json::from_str::<Value>(json) {
                    rail.accept_geometry(&value);
                    if line.starts_with("content:")
                        && let Some(page) = rail.page.as_mut()
                        && value["mode"].as_str() == page.requested
                    {
                        page.content = page.requested;
                        rail.dirty = true;
                    }
                }
                continue;
            }
            if line == "pin-content" {
                rail.pinned = true;
                continue;
            }
            if line.starts_with("panel:") {
                let Some(page) = rail.page.as_mut() else {
                    continue;
                };
                if page.requested.is_none() {
                    continue;
                }
                if line == "panel:closed" && page.shown {
                    rail.close();
                    continue;
                }
                if let Some(mode) = line.strip_prefix("panel:")
                    && matches!(mode, "battery" | "network" | "both")
                {
                    if page.requested == Some(mode) {
                        continue;
                    }
                    rail.both = mode == "both";
                    rail.selected = Some(if mode == "battery" { BATTERY } else { 0 });
                    page.requested = web::name(false, rail.selected.unwrap(), rail.both);
                    page.invalidate();
                    rail.page_height = None;
                    rail.dirty = true;
                }
                continue;
            }
            if rail.page.as_ref().is_none_or(|p| p.requested.is_none()) {
                continue;
            }
            let outcome = if side == 1 {
                if let Ok(message) = serde_json::from_str::<Value>(&line) {
                    self.shelf_event(index, &message)
                } else {
                    Ok(())
                }
            } else if let Some(action) = line.strip_prefix("action:") {
                self.left_event(index, action)
            } else {
                match line.as_str() {
                    "wifi-connect" => self.command(index, WIFI),
                    "settings-network" => self.command(index, 501),
                    "settings-power" => self.command(index, POWER),
                    "life-open-focus" => {
                        let rail = &mut self.screens[index].rails[0];
                        rail.selected = Some(3);
                        rail.pinned = true;
                        rail.page_height = None;
                        rail.dirty = true;
                        Ok(())
                    }
                    _ => Ok(()),
                }
            };
            if let Err(error) = outcome {
                let kind = if side == 1 { "error" } else { "action-error" };
                let action = if side == 1 {
                    serde_json::from_str::<Value>(&line).ok()
                        .and_then(|value| value["action"].as_str().map(str::to_owned)).unwrap_or_default()
                } else {
                    line.strip_prefix("action:").unwrap_or("").into()
                };
                let _ = view.send(json!({"type":kind,"action":action,"message":error.to_string()}));
            }
        }
        Ok(())
    }

    fn shelf_event(&mut self, index: usize, msg: &Value) -> Result<()> {
        let action = msg["action"].as_str().ok_or("缺少侧栏动作")?;
        let value = msg["value"].as_str().unwrap_or("");
        let rail = &mut self.screens[index].rails[1];
        let Some(page) = rail.page.as_mut() else {
            return Ok(());
        };
        match action {
            "pin" => rail.pinned = true,
            "close" => rail.close(),
            "note-dirty" => page.values.note_dirty = true,
            "system" => {
                return self.command(
                    index,
                    match value {
                        "computer" => 507,
                        "recycle" => 509,
                        _ => return Ok(()),
                    },
                );
            }
            "quota-refresh" => return self.command(index, 514),
            "note-save" | "task-add" | "task-toggle" | "task-remove" | "countdown-save" | "link-add"
            | "link-edit" | "link-open" | "link-remove" | "link-restore" => {
                let operation = widget_action(&page.values, action, msg)?;
                self.tools
                    .widgets_handle(self.owner.0, &self.data_root)?
                    .sidebar_action(operation)?;
                if action == "note-save" {
                    page.values.note_dirty = false;
                    page.values.note = Some(value.into());
                }
                let scope = match action {
                    "note-save" => "notes",
                    "task-add" | "task-toggle" | "task-remove" => "tasks",
                    "countdown-save" => "countdown",
                    _ => "links",
                };
                page.view.send(json!({"type":"saved","scope":scope,"action":action,"text":if action=="note-save"{value}else{""},"message":"已保存"}))?;
                self.side_data.personal_due = None;
                self.side_data
                    .poll_personal(&self.data_root, Instant::now());
                page.invalidate();
            }
            "card-toggle" | "left-card-toggle" => {
                let mut settings = self.appearance.data.clone();
                toggle_card(&mut settings, action == "left-card-toggle", value)?;
                let appearance = crate::appearance::Appearance::parse(settings)?;
                appearance.save(&self.data_root)?;
                self.side_data.config = appearance.data.clone();
                self.side_data.cards = CardOrder::from_settings(&appearance.data);
                self.appearance = appearance;
                self.next_side_read = Instant::now();
                page.invalidate();
            }
            key if key.starts_with("cursor-") => {
                let handle = page.view.clone();
                let result = self.change_cursor(key, value);
                let config = &self.appearance.data;
                handle.send(json!({"type":"cursor-settings","busy":false,"settings":payload::cursor(config),"scale":config["pointerSize"].as_u64().unwrap_or(100)}))?;
                result?;
                handle.send(
                    json!({"type":"saved","scope":"cursor","message":"鼠标设置已应用并保存"}),
                )?;
            }
            "home" | "up" | "back" | "more" | "open" | "pick" | "explorer" | "copy" | "filter" => {
                return self.shelf_files(index, action, value);
            }
            _ => {}
        }
        Ok(())
    }

    fn change_cursor(&mut self, action: &str, value: &str) -> Result<()> {
        let mut settings = self.appearance.data.clone();
        cursor_change(&mut settings, action, value)?;
        let next = crate::appearance::Appearance::parse(settings)?;
        let pointer = self.appearance.pointer != next.pointer
            || self.appearance.pointer_size != next.pointer_size;
        if pointer {
            self.tools
                .set_pointer_theme(&self.data_root, next.pointer, next.pointer_size)?;
        }
        if let Err(error) = next.save(&self.data_root) {
            if pointer {
                let _ = self.tools.set_pointer_theme(
                    &self.data_root,
                    self.appearance.pointer,
                    self.appearance.pointer_size,
                );
            }
            return Err(error);
        }
        self.appearance = next;
        self.side_data.config = self.appearance.data.clone();
        self.next_side_read = Instant::now();
        if let Some(prefs) = self.tools.preferences_hero() {
            prefs.update_appearance(&self.appearance);
        }
        Ok(())
    }

    fn left_event(&mut self, index: usize, action: &str) -> Result<()> {
        let owner = self.screens[index].menu_owner();
        let command = match action {
            "focus-toggle" => island::FOCUS_TOGGLE,
            "focus-reset" => island::FOCUS_RESET,
            "focus-25" | "focus-5" => {
                let minutes = if action == "focus-25" { 25 } else { 5 };
                self.tools.focus_action(
                    self.owner.0,
                    &self.data_root,
                    prismglass_widgets::FocusAction::Preset(minutes),
                )?;
                self.side_data.personal_changed();
                return self.timer.schedule(self.owner.0, 80);
            }
            "focus-again" => island::FOCUS_AGAIN,
            "focus-break" => island::FOCUS_BREAK,
            "weather-settings" => WEATHER_SETTINGS,
            "desktop" => DESKTOP,
            "downloads" => DOWNLOADS,
            "documents" => DOCUMENTS,
            "apps" => 12,
            "task-manager" => TASK_MANAGER,
            "display" => display_settings::GENERAL,
            "capture" => 4,
            "recycle" => 509,
            "notes" => 515,
            "sound" => return crate::local_tools::shell(owner, "ms-settings:sound"),
            "clipboard" => return self.clipboard_history(),
            "music" => return crate::local_tools::shell(owner, "mswindowsmusic:"),
            "theme-sky" | "theme-astro" => {
                if (action == "theme-sky") != (self.theme == Theme::Sky) {
                    self.action(index, Action::Theme)?;
                }
                return Ok(());
            }
            "gallery-add" => return self.sidebar_photo(index),
            "lyrics-online" => lyrics::ONLINE,
            key if key.starts_with("lyrics-") => {
                let mut settings = self.island.lyric_settings.clone();
                match key {
                    "lyrics-toggle" => {
                        settings.enabled = !settings.enabled;
                        self.screens[index].dock_media = settings.enabled;
                    }
                    "lyrics-gaps" => settings.hold_gaps = !settings.hold_gaps,
                    "lyrics-earlier" => settings.offset_ms = (settings.offset_ms + 200).min(5000),
                    "lyrics-later" => settings.offset_ms = (settings.offset_ms - 200).max(-5000),
                    "lyrics-reset" => settings.offset_ms = 0,
                    _ if key.starts_with("lyrics-style:") => {
                        settings.set_style(&key["lyrics-style:".len()..])?
                    }
                    _ => return Err("无效歌词操作".into()),
                }
                self.island.lyrics_settings(&self.data_root, settings)?;
                if let Some(page) = self.screens[index].rails[0].page.as_mut() {
                    page.invalidate();
                }
                return self.refresh_dock_media(index, Instant::now()).map(|_| ());
            }
            "mute" | "volume-up" | "volume-down" => return self.sidebar_level(index, action),
            value if value.starts_with("volume-set:") || value.starts_with("brightness-") => {
                return self.sidebar_level(index, action);
            }
            _ => return Ok(()),
        };
        self.command(index, command)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn task_row_actions_require_generation_and_the_rendered_row() {
        let mut state = payload::Values::default();
        state.task_revision = 8;
        state.tasks = vec![("同名".into(), true), ("同名".into(), false)];
        assert!(widget_action(&state, "task-remove", &json!({"value":"1"})).is_err());
        let mut message = json!({"value":"1","revision":7,"previousText":"同名","previousDone":false});
        assert!(widget_action(&state, "task-remove", &message).is_err());
        message["revision"] = 8.into();
        message["value"] = "0".into();
        assert!(widget_action(&state, "task-toggle", &message).is_err());
        message["value"] = "1".into();
        assert!(matches!(
            widget_action(&state, "task-remove", &message).unwrap(),
            SidebarAction::RemoveTask { index: 1, expected } if expected == state.tasks
        ));
        assert!(matches!(
            widget_action(&state, "task-toggle", &message).unwrap(),
            SidebarAction::ToggleTask { index: 1, expected } if expected == state.tasks
        ));
    }

    #[test]
    fn bookmark_edit_checks_the_rendered_identity_before_creating_a_native_action() {
        let mut state = payload::Values::default();
        state.links = vec![("同名".into(), "https://example.invalid/new".into())];
        let mut message = json!({"value":"0","previousName":"同名","previousUrl":"https://example.invalid/old",
            "title":"已编辑","url":"https://example.invalid/edited"});
        assert!(widget_action(&state, "link-edit", &message).is_err());
        message["previousUrl"] = "https://example.invalid/new".into();
        assert!(matches!(
            widget_action(&state, "link-edit", &message).unwrap(),
            SidebarAction::EditLink { index: 0, previous_title, previous_url, title, url }
                if previous_title == "同名" && previous_url == "https://example.invalid/new"
                    && title == "已编辑" && url == "https://example.invalid/edited"
        ));
    }

    #[test]
    fn shelf_switches_validate_the_name_and_leave_one_entry_reachable() {
        let mut data = json!({"opaque":{"keep":true}});
        for &(id, _) in RIGHT_IDS.iter().take(5) {
            toggle_card(&mut data, false, id).unwrap();
        }
        let prior = data.clone();
        assert!(toggle_card(&mut data, false, "calculator").is_err());
        assert_eq!(data, prior);
        assert!(toggle_card(&mut data, true, "foreign").is_err());
        toggle_card(&mut data, true, "Weather").unwrap();
        assert!(!CardOrder::from_settings(&data).sides[0].contains(&1));
        assert_eq!(data["opaque"]["keep"], true);
    }
    #[test]
    fn changing_trail_color_and_disabling_keeps_the_previous_style() {
        let mut data = json!({"cursorTrail":3});
        cursor_change(&mut data, "cursor-trail", "false").unwrap();
        cursor_change(&mut data, "cursor-trail", "true").unwrap();
        assert_eq!(data["cursorTrail"], 3);
        cursor_change(&mut data, "cursor-trail-color", "#B4C5D6").unwrap();
        assert_eq!(trail_color(&data, [0; 3]), [180, 197, 214]);
        assert!(cursor_change(&mut data, "cursor-size", "5000").is_err());
    }
}
