use super::*;
use crate::host::workspace::browser::Browser;
use serde_json::{Value, json};

#[derive(Default)]
pub(super) struct Values {
    pub(super) levels: levels::Levels,
    pub(super) tasks: Vec<(String, bool)>,
    pub(super) task_revision: u32,
    pub(super) links: Vec<(String, String)>,
    pub(super) removed: Option<(String, String)>,
    pub(super) note: Option<String>,
    pub(super) note_dirty: bool,
    local: Option<Value>,
    settings: Option<Value>,
    status: Option<Value>,
    last_weather: Option<Value>,
    last_quota: Option<Value>,
    battery: Vec<(u64, u8, bool)>,
}

pub(super) fn cursor(data: &Value) -> Value {
    let index = data["pointerTheme"].as_u64().unwrap_or(0) as usize;
    let theme = ["windows", "rounded-dark", "rounded-light", "macos"]
        .get(index)
        .copied()
        .unwrap_or("windows");
    let trail = data["cursorTrail"].as_u64().unwrap_or(0) as usize;
    let last = data["lastCursorTrail"].as_u64().unwrap_or(1) as usize;
    let mode = if trail == 0 { last } else { trail };
    let style = ["particles", "particles", "stars", "ribbon"]
        .get(mode)
        .copied()
        .unwrap_or("particles");
    json!({"style":theme,"trailEnabled":trail!=0,"trailStyle":style,"trailColor":data["cursorTrailColor"].as_str().unwrap_or("#79C3E3")})
}

pub(super) fn style(settings: &crate::lyrics::Settings) -> Value {
    json!({"enabled":settings.enabled,"online":settings.online,"holdGaps":settings.hold_gaps,
        "offsetMs":settings.offset_ms,"appearance":settings.style(),
        "status":if settings.enabled {if settings.online {"自动匹配歌曲"} else {"使用本地歌词"}}else{"Dock 歌词已关闭"}})
}

fn now_seconds() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

fn quota(root: &Path, data: &SidebarData) -> Value {
    let file = root.join("quota-cache.json");
    let input = std::fs::metadata(&file)
        .ok()
        .filter(|m| m.len() <= 4096)
        .and_then(|_| std::fs::read(file).ok())
        .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
        .unwrap_or_default();
    let at = input["at"].as_u64().unwrap_or(0);
    let window = |key: &str, minutes: Option<u64>| {
        input[key].as_u64().filter(|n|*n<=100).map(|n|json!({
            "remainingPercent":n,"windowDurationMins":minutes,"resetsAt":input[format!("{key}Reset")].as_u64()
        }))
    };
    let busy = data.quota_info == "正在读取本机账户额度…";
    let state = if at == 0 {
        "empty"
    } else if now_seconds().saturating_sub(at) > 600 {
        "stale"
    } else {
        "fresh"
    };
    json!({"type":"quota","busy":busy,"snapshot":{"state":state,"fetchedAt":at,"weekly":window("week",Some(10080)),
        "shortTerm":window("short",input["shortMinutes"].as_u64()),"message":data.quota_info}})
}

impl Values {
    fn shelf(&mut self, view: &Browser, data: &SidebarData, force: bool) -> Result<()> {
        let config = &data.config;
        let personal = data.personal.as_ref();
        let tasks = personal.map_or(&[][..], |p| p.task_items.as_slice());
        let links = personal.map_or(&[][..], |p| p.link_items.as_slice());
        let removed = personal.and_then(|p| p.removed_link.as_ref());
        let (title, date) = personal
            .and_then(|p| p.date.as_deref())
            .and_then(|t| t.rsplit_once("  "))
            .unwrap_or_default();
        let task_revision = if self.tasks != tasks {
            self.task_revision.wrapping_add(1)
        } else {
            self.task_revision
        };
        let local = json!({"type":"local-state","state":{
            "taskRevision":task_revision,
            "tasks":tasks.iter().enumerate().map(|(index,(t,done))|json!({"id":index.to_string(),"text":t,"done":done})).collect::<Vec<_>>(),
            "linkEdit":true,"links":links.iter().enumerate().map(|(index,(name,url))|json!({"id":index.to_string(),"name":name,"url":url})).collect::<Vec<_>>(),
            "removedLink":removed.map(|(name,url)|json!({"name":name,"url":url})),
            "countdownTitle":title,"countdownDate":date,
            "hiddenCards":config.get("hiddenCards").cloned().unwrap_or(json!([])),
            "hiddenLeftCards":config.get("hiddenLeftCards").cloned().unwrap_or(json!([])),
            "cardOrder":config.get("cardOrder").cloned().unwrap_or(json!([])),
            "leftCardOrder":config.get("leftCardOrder").cloned().unwrap_or(json!([])),
            "cursor":cursor(config),"cursorScale":config["pointerSize"].as_u64().unwrap_or(100)
        }});
        if self.local.as_ref() != Some(&local) {
            view.send(local.clone())?;
            self.local = Some(local);
            self.tasks = tasks.to_owned();
            self.task_revision = task_revision;
            self.links = links.to_owned();
            self.removed = removed.cloned();
        }
        let note = personal.map_or("", |p| p.note_text.as_str());
        if !self.note_dirty && self.note.as_deref() != Some(note) {
            view.send(json!({"type":"notes","text":note}))?;
            self.note = Some(note.into());
        }
        if force {
            view.send(json!({"type":"cursor-settings","busy":false,"settings":cursor(config),"scale":config["pointerSize"].as_u64().unwrap_or(100)}))?;
        }
        Ok(())
    }

    pub(super) fn publish(
        &mut self,
        view: &Browser,
        right: bool,
        name: &str,
        root: &Path,
        data: &SidebarData,
        force: bool,
        _now: Instant,
    ) -> Result<()> {
        if right {
            if name == "quota" {
                let state = quota(root, data);
                if self.last_quota.as_ref() != Some(&state) || force {
                    view.send(state.clone())?;
                    self.last_quota = Some(state);
                }
            }
            return self.shelf(view, data, force);
        }
        let now = now_seconds();
        if force || matches!(name, "network" | "battery" | "both") {
            let power = data
                .charge
                .strip_prefix("电量 ")
                .and_then(|v| v.trim_end_matches('%').parse::<u8>().ok());
            let plugged = data.battery.contains("已接通电源");
            if let Some(value) = power {
                self.battery
                    .retain(|(t, _, _)| t.saturating_add(86_400) > now);
                if self
                    .battery
                    .last()
                    .is_none_or(|(t, _, _)| *t / 1800 != now / 1800)
                {
                    self.battery.push((now, value, plugged));
                }
            }
            let history=self.battery.iter().map(|(time,percent,charging)|json!({"time":time,"percent":percent,"charging":charging})).collect::<Vec<_>>();
            let value = json!({"type":"data","battery":{"present":power.is_some(),"percent":power,"plugged":plugged,
                "charging":data.charging,"seconds":data.remaining_charge,"history":history},"network":data.network_payload});
            if self.status.as_ref() != Some(&value) || force {
                view.send(value.clone())?;
                self.status = Some(value);
            }
        }
        let focus = data
            .focus_state()
            .map(|f| {
                json!({"available":true,"remaining":f.seconds,"total":f.duration,
            "deadline":if f.running {now+f.seconds}else{0},"completed":f.completed})
            })
            .unwrap_or_else(|| json!({"available":false,"remaining":0,"total":1500,"deadline":0}));
        if force || matches!(name, "weather" | "life") {
            self.last_weather = crate::weather::sidebar_weather(root).ok().flatten();
        }
        let weather = self
            .last_weather
            .clone()
            .unwrap_or_else(|| json!({"ready":false}));
        let music = if data.music_status.is_empty() {
            json!({"title":"等待播放","artist":"","cover":""})
        } else {
            json!({"title":data.song,"artist":data.artist,"cover":"","playing":data.music_status=="播放中"})
        };
        let lyrics = if matches!(name, "music" | "life") {
            let settings = crate::lyrics::Settings::load(root);
            Some(style(&settings))
        } else {
            None
        };
        let value = json!({"type":"widgets","focus":focus,"weather":weather,"music":music,"lyrics":lyrics,
            "sourceStatus":{"weather":{"available":weather["ready"]==true}},
            "system":{"cpu":data.cpu,"ram":data.ram,"down":data.received,"up":data.sent},
            "volume":self.levels.volume,"audioOutput":self.levels.output,"brightness":self.levels.brightness});
        if self.settings.as_ref() != Some(&value) || force || name == "system" {
            view.send(value.clone())?;
            self.settings = Some(value);
        }
        Ok(())
    }
}
