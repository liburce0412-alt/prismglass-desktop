// Device requests originate only from the app's bundled side panel. Do not
// infer permission to write a level from a refresh, a slider repaint, or a
// monitor reordering. Recheck the selected display before touching hardware.
use super::*;
use prismglass_display::{
    DisplayTarget, active_targets, backlight_target, read_backlight, set_backlight,
};
use serde_json::{Value, json};
use std::sync::{Arc, atomic::AtomicU64};
use windows::Win32::{
    Media::Audio::{
        Endpoints::IAudioEndpointVolume, IMMDeviceEnumerator, MMDeviceEnumerator, eMultimedia,
        eRender,
    },
    NetworkManagement::{
        IpHelper::{FreeMibTable, GetIfTable2},
        Ndis::IfOperStatusUp,
    },
    System::Com::{CLSCTX_ALL, CoCreateInstance},
};

#[derive(Default)]
pub(super) struct Levels {
    audio_due: Option<Instant>,
    light_due: Option<Instant>,
    available: Vec<DisplayTarget>,
    selected: Option<String>,
    busy: Option<Receiver<Reading>>,
    generation: Arc<AtomicU64>,
    queued: Option<(String, u8)>,
    pub(super) volume: Value,
    pub(super) output: Value,
    pub(super) brightness: Value,
}

struct Reading {
    targets: Vec<DisplayTarget>,
    selected: Option<String>,
    result: std::result::Result<u8, String>,
}

fn percentage(input: &str) -> Result<u8> {
    let value = input.parse::<u8>()?;
    if value > 100 {
        return Err("数值需要在 0 到 100 之间".into());
    }
    Ok(value)
}

fn audio(command: Option<&str>) -> Result<(Value, Value)> {
    unsafe {
        let devices: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        let endpoint = devices.GetDefaultAudioEndpoint(eRender, eMultimedia)?;
        let gain: IAudioEndpointVolume = endpoint.Activate(CLSCTX_ALL, None)?;
        let before = gain.GetMasterVolumeLevelScalar()?;
        if let Some(command) = command {
            let context = std::ptr::null();
            if command == "mute" {
                gain.SetMute(!gain.GetMute()?.as_bool(), context)?;
            } else {
                let value = match command {
                    "volume-up" => (before + 0.05).min(1.),
                    "volume-down" => (before - 0.05).max(0.),
                    v if v.starts_with("volume-set:") => {
                        percentage(&v["volume-set:".len()..])? as f32 / 100.
                    }
                    _ => return Err("未知的音量控制".into()),
                };
                gain.SetMasterVolumeLevelScalar(value, context)?;
                if value > 0. && gain.GetMute()?.as_bool() {
                    gain.SetMute(false, context)?;
                }
            }
        }
        let level = (gain.GetMasterVolumeLevelScalar()? * 100.)
            .round()
            .clamp(0., 100.) as u32;
        let muted = gain.GetMute()?.as_bool();
        Ok((
            json!({"value":level}),
            json!({"available":true,"name":"默认音频输出","muted":muted}),
        ))
    }
}

fn token(target: &DisplayTarget) -> String {
    format!("display-{:016x}", stable_key(&target.path.to_lowercase()))
}

fn read(
    target: &DisplayTarget,
    apply: Option<u8>,
    generation: &AtomicU64,
    ticket: u64,
) -> Result<u8> {
    let current = backlight_target(&target.source)?;
    if !target.path.eq_ignore_ascii_case(&current.path) {
        return Err("已切换显示器，请重新选择屏幕".into());
    }
    let reading = if let Some(value) = apply {
        set_backlight(&current, value, || {
            if generation.load(Ordering::Acquire) != ticket {
                return Err(std::io::Error::other("屏幕或工具面板已变化").into());
            }
            Ok(())
        })?
    } else {
        read_backlight(&current)?
    };
    Ok(reading.value)
}

impl Levels {
    pub(super) fn suspend(&mut self) {
        self.generation.fetch_add(1, Ordering::AcqRel);
        self.busy = None;
        self.queued = None;
        self.light_due = None;
        self.audio_due = None;
    }

    fn start(&mut self, default: &str, id: Option<String>, apply: Option<u8>) -> Result<()> {
        let tx_generation = self.generation.clone();
        let ticket = tx_generation.fetch_add(1, Ordering::AcqRel).wrapping_add(1);
        let default = default.to_owned();
        let (tx, rx) = mpsc::channel();
        thread::Builder::new()
            .name("PrismGlass sidebar brightness".into())
            .spawn(move || {
                let targets = active_targets()
                    .unwrap_or_default()
                    .into_iter()
                    .filter(|t| t.physical)
                    .collect::<Vec<_>>();
                let target = targets.iter().find(|t| Some(token(t)) == id).or_else(|| {
                    (apply.is_none())
                        .then(|| {
                            targets
                                .iter()
                                .find(|t| {
                                    default.eq_ignore_ascii_case(&t.path)
                                        || default.eq_ignore_ascii_case(&t.source)
                                })
                                .or_else(|| targets.iter().find(|t| t.integrated))
                                .or_else(|| targets.first())
                        })
                        .flatten()
                });
                let selected = target.map(token);
                let result = target
                    .ok_or_else(|| "所选屏幕不可用".to_owned())
                    .and_then(|t| {
                        read(t, apply, &tx_generation, ticket).map_err(|e| e.to_string())
                    });
                if tx_generation.load(Ordering::Acquire) == ticket {
                    let _ = tx.send(Reading {
                        targets,
                        selected,
                        result,
                    });
                }
            })?;
        self.busy = Some(rx);
        self.brightness["busy"] = true.into();
        self.brightness["reason"] = "".into();
        Ok(())
    }

    fn send_level(&mut self, id: &str, apply: Option<u8>) -> Result<()> {
        if !self.available.iter().any(|t| token(t) == id) {
            return Err("所选屏幕已离线".into());
        }
        if let Some(value) = apply {
            if self.selected.as_deref() != Some(id) || self.brightness["available"] != true {
                return Err("请先读取所选屏幕亮度".into());
            }
            if self.busy.is_some() {
                self.queued = Some((id.into(), value));
                return Ok(());
            }
        } else {
            self.queued = None;
            self.brightness["available"] = false.into();
        }
        self.start("", Some(id.to_string()), apply)
    }

    pub(super) fn command(&mut self, command: &str) -> Result<()> {
        if let Some(id) = command.strip_prefix("brightness-target:") {
            return self.send_level(id, None);
        }
        if let Some(input) = command.strip_prefix("brightness-set:") {
            let (value, id) = input.split_once(':').ok_or("缺少目标显示器")?;
            return self.send_level(id, Some(percentage(value)?));
        }
        (self.volume, self.output) = audio(Some(command))?;
        Ok(())
    }

    pub(super) fn refresh(&mut self, name: &str, display: &str, now: Instant) {
        if matches!(name, "tools" | "music") && self.audio_due.is_none_or(|due| now >= due) {
            self.audio_due = Some(now + Duration::from_millis(750));
            (self.volume, self.output) = audio(None).unwrap_or_else(|_| {
                (
                    Value::Null,
                    json!({"available":false,"reason":"当前没有音频输出设备"}),
                )
            });
        }
        if let Some(result) = self.busy.as_ref().map(|rx| rx.try_recv()) {
            let next = match result {
                Ok(next) => next,
                Err(mpsc::TryRecvError::Empty) => return,
                Err(_) => Reading {
                    targets: Vec::new(),
                    selected: None,
                    result: Err("屏幕读取已中断".into()),
                },
            };
            self.busy = None;
            self.available = next.targets;
            self.selected = next.selected;
            self.light_due = Some(now + Duration::from_secs(6));
            let displays = self
                .available
                .iter()
                .map(|t| json!({"id":token(t),"name":t.name}))
                .collect::<Vec<_>>();
            self.brightness = json!({"displays":displays,"targetId":self.selected,"busy":false,"available":next.result.is_ok(),
                "value":next.result.as_ref().ok(),"reason":next.result.as_ref().err()});
            if let Some((id, next)) = self.queued.take()
                && self.selected.as_ref() == Some(&id)
            {
                let _ = self.send_level(&id, Some(next));
            }
        }
        if name == "tools" && self.busy.is_none() && self.light_due.is_none_or(|due| now >= due) {
            self.light_due = Some(now + Duration::from_secs(6));
            if let Err(e) = self.start(display, self.selected.clone(), None) {
                self.brightness = json!({"available":false,"reason":e.to_string()});
            }
        }
    }
}

impl Drop for Levels {
    fn drop(&mut self) {
        self.suspend();
    }
}

pub(super) fn network_bytes() -> Option<[u64; 2]> {
    unsafe {
        let mut table = std::ptr::null_mut();
        GetIfTable2(&mut table).ok().ok()?;
        if table.is_null() {
            return None;
        }
        let rows =
            std::slice::from_raw_parts((*table).Table.as_ptr(), (*table).NumEntries as usize);
        let mut traffic = [0u64; 2];
        for row in rows {
            if row.OperStatus == IfOperStatusUp && matches!(row.Type, 6 | 71 | 243 | 244) {
                traffic[0] = traffic[0].saturating_add(row.InOctets);
                traffic[1] = traffic[1].saturating_add(row.OutOctets);
            }
        }
        FreeMibTable(table.cast());
        Some(traffic)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn values_outside_slider_range_and_unknown_displays_are_rejected_without_writing() {
        assert_eq!(percentage("0").unwrap(), 0);
        assert_eq!(percentage("100").unwrap(), 100);
        assert!(percentage("101").is_err());
        assert!(percentage("-1").is_err());
        assert!(percentage("NaN").is_err());
        let mut levels = Levels::default();
        assert!(levels.command("brightness-target:display-forged").is_err());
        assert!(levels.command("brightness-set:50:display-forged").is_err());
        assert!(levels.busy.is_none());
    }
}
