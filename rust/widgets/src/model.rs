use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::{self, Read},
    path::{Path, PathBuf},
};

use chrono::{Datelike, NaiveDate};
use serde::{Deserialize, Serialize};

use crate::personal::{Garden, Link};

#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
pub enum WidgetKind {
    Clock,
    DigitalClock,
    Calendar,
    Focus,
    Battery,
    System,
    Folders,
    Tools,
    Music,
    Photo,
    Photo2,
    Photo3,
    Photo4,
    Photo5,
    Photo6,
    Moon,
    BreathingOrb,
    Bonsai,
    Tide,
    SunPath,
    Orrery,
    Hourglass,
    YearDots,
    Weather,
}

impl WidgetKind {
    pub const PHOTOS: [Self; 6] = [
        Self::Photo,
        Self::Photo2,
        Self::Photo3,
        Self::Photo4,
        Self::Photo5,
        Self::Photo6,
    ];

    pub const ALL: [Self; 24] = [
        Self::Clock,
        Self::DigitalClock,
        Self::Calendar,
        Self::Focus,
        Self::Battery,
        Self::System,
        Self::Folders,
        Self::Tools,
        Self::Music,
        Self::Photo,
        Self::Photo2,
        Self::Photo3,
        Self::Photo4,
        Self::Photo5,
        Self::Photo6,
        Self::Moon,
        Self::BreathingOrb,
        Self::Bonsai,
        Self::Tide,
        Self::SunPath,
        Self::Orrery,
        Self::Hourglass,
        Self::YearDots,
        Self::Weather,
    ];

    pub const fn title(self) -> &'static str {
        match self {
            Self::Clock => "时钟",
            Self::DigitalClock => "数码钟",
            Self::Calendar => "日历",
            Self::Focus => "专注时刻",
            Self::Battery => "电池",
            Self::System => "系统性能",
            Self::Folders => "常用位置",
            Self::Tools => "随手工具",
            Self::Music => "当前曲目",
            Self::Photo => "照片 1",
            Self::Photo2 => "照片 2",
            Self::Photo3 => "照片 3",
            Self::Photo4 => "照片 4",
            Self::Photo5 => "照片 5",
            Self::Photo6 => "照片 6",
            Self::Moon => "月相",
            Self::BreathingOrb => "呼吸光球",
            Self::Bonsai => "待办盆景",
            Self::Tide => "潮汐休息",
            Self::SunPath => "日光窗",
            Self::Orrery => "专注星仪",
            Self::Hourglass => "专注沙漏",
            Self::YearDots => "期待日历",
            Self::Weather => "天气",
        }
    }

    pub(crate) const fn photo(self) -> Option<u8> {
        match self {
            Self::Photo => Some(1),
            Self::Photo2 => Some(2),
            Self::Photo3 => Some(3),
            Self::Photo4 => Some(4),
            Self::Photo5 => Some(5),
            Self::Photo6 => Some(6),
            _ => None,
        }
    }

    pub(crate) const fn size(self) -> (i32, i32) {
        match self {
            Self::System => (504, 168),
            Self::Folders | Self::Music => (244, 160),
            _ => (244, 196),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
pub enum Theme {
    #[default]
    Sky,
    Astro,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WeatherSky {
    Unknown,
    Clear,
    Cloud,
    Rain,
    Snow,
    Fog,
}

#[derive(Clone, Debug, PartialEq)]
pub struct WeatherTile {
    pub city: String,
    pub sky: WeatherSky,
    pub condition: String,
    pub status: &'static str,
    pub source: String,
    pub sample_local: Option<String>,
    pub temperature: Option<f64>,
    pub high: Option<f64>,
    pub low: Option<f64>,
    pub humidity: Option<f64>,
    pub night: Option<bool>,
    pub expires_ms: Option<u64>,
    pub ready: bool,
    pub expired: bool,
}

impl WeatherTile {
    /// The same provider timestamp used by the forecast window, never the
    /// current clock. A cache-only read retains the original time.
    pub fn timed_status(&self) -> String {
        self.sample_local.as_ref().map_or_else(
            || self.status.to_owned(),
            |value| format!("{} · 当地 {value}", self.status),
        )
    }

    pub(crate) fn freeze_if_expired(&mut self, now: u64) -> bool {
        if self.ready && self.expires_ms.is_some_and(|expiry| now >= expiry) {
            self.ready = false;
            self.expired = true;
            self.status = "缓存已过期";
            true
        } else {
            false
        }
    }

    pub(crate) fn cadence(&self, reduced: bool, now: u64) -> Option<u64> {
        if !self.ready {
            return None;
        }
        if !reduced && self.sky != WeatherSky::Unknown {
            return Some(33);
        }
        self.expires_ms.map(|expiry| {
            expiry
                .saturating_sub(now)
                .saturating_add(15)
                .clamp(70, 3_600_000)
        })
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
pub(crate) struct Layout {
    pub(crate) x: i32,
    pub(crate) y: i32,
    pub(crate) scale: u16,
    pub(crate) visible: bool,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Countdown {
    duration: u32,
    left_ms: u64,
    deadline_ms: Option<u64>,
    completed: u32,
}

impl Countdown {
    pub fn new(seconds: u32) -> Self {
        let duration = seconds.clamp(1, 86_400);
        Self {
            duration,
            left_ms: u64::from(duration) * 1000,
            deadline_ms: None,
            completed: 0,
        }
    }
    pub fn duration(&self) -> u32 {
        self.duration
    }
    pub fn running(&self) -> bool {
        self.deadline_ms.is_some()
    }
    pub fn completed(&self) -> u32 {
        self.completed
    }
    pub fn remaining_ms(&self, now: u64) -> u64 {
        self.deadline_ms
            .map_or(self.left_ms, |end| end.saturating_sub(now))
            .min(u64::from(self.duration) * 1000)
    }
    pub fn tick(&mut self, now: u64) -> bool {
        if self.deadline_ms.is_some_and(|end| now >= end) {
            self.left_ms = 0;
            self.deadline_ms = None;
            if self.duration > 300 {
                self.completed = self.completed.saturating_add(1);
            }
            return true;
        }
        false
    }
    pub fn toggle(&mut self, now: u64) {
        self.tick(now);
        if self.deadline_ms.is_some() {
            self.left_ms = self.remaining_ms(now);
            self.deadline_ms = None;
        } else {
            if self.left_ms == 0 {
                self.left_ms = u64::from(self.duration) * 1000;
            }
            self.deadline_ms = Some(now.saturating_add(self.left_ms));
        }
    }
    pub fn reset(&mut self) {
        self.left_ms = u64::from(self.duration) * 1000;
        self.deadline_ms = None;
    }
    pub fn set_minutes(&mut self, minutes: u32) {
        self.duration = minutes.clamp(1, 1440) * 60;
        self.reset();
    }
    pub(crate) fn text(&self, now: u64) -> String {
        let seconds = self.remaining_ms(now).div_ceil(1000);
        format!("{:02}:{:02}", seconds / 60, seconds % 60)
    }
    fn valid(&self) -> bool {
        (1..=86_400).contains(&self.duration) && self.left_ms <= u64::from(self.duration) * 1000
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Daylight {
    pub city: String,
    pub sunrise_ms: i64,
    pub sunset_ms: i64,
    pub expires_ms: i64,
    pub utc_offset_seconds: i32,
}

impl Daylight {
    pub fn progress(&self, now: i64) -> Option<f64> {
        let duration = self.sunset_ms.checked_sub(self.sunrise_ms)?;
        if !(1..=86_400_000).contains(&duration)
            || now >= self.expires_ms
            || !(-50_400..=50_400).contains(&self.utc_offset_seconds)
        {
            return None;
        }
        let offset = i64::from(self.utc_offset_seconds) * 1000;
        if self.sunrise_ms.checked_add(offset)?.div_euclid(86_400_000)
            != now.checked_add(offset)?.div_euclid(86_400_000)
        {
            return None;
        }
        Some((now.saturating_sub(self.sunrise_ms) as f64 / duration as f64).clamp(0.0, 1.0))
    }
    pub(crate) fn label(&self, value: i64) -> String {
        let mins =
            (value.div_euclid(1000) + i64::from(self.utc_offset_seconds)).rem_euclid(86_400) / 60;
        format!("{:02}:{:02}", mins / 60, mins % 60)
    }
}

#[derive(Clone, Deserialize, Serialize)]
pub(crate) struct Task {
    pub(crate) title: String,
    pub(crate) done: bool,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(default)]
pub(crate) struct Data {
    pub(crate) layouts: BTreeMap<WidgetKind, Layout>,
    // A batch's completed copies become readable together through one settings rename.
    // Older profiles with fixed photo-N.source files need no conversion.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    photo_sources: BTreeMap<WidgetKind, String>,
    pub(crate) auto_hide: BTreeSet<WidgetKind>,
    pub(crate) layout_locked: bool,
    pub(crate) theme: Theme,
    pub(crate) reduced_motion: bool,
    pub(crate) focus: Countdown,
    pub(crate) hourglass: Countdown,
    pub(crate) tide: Countdown,
    pub(crate) orb_choice: usize,
    pub(crate) tasks: Vec<Task>,
    pub(crate) target: Option<String>,
    pub(crate) target_title: String,
    pub(crate) links: Vec<Link>,
    pub(crate) removed_link: Option<Link>,
    pub(crate) garden: Garden,
}

impl Default for Data {
    fn default() -> Self {
        Self {
            layouts: BTreeMap::new(),
            photo_sources: BTreeMap::new(),
            auto_hide: BTreeSet::new(),
            layout_locked: false,
            theme: Theme::Sky,
            reduced_motion: false,
            focus: Countdown::new(1500),
            hourglass: Countdown::new(300),
            tide: Countdown::new(60),
            orb_choice: 0,
            tasks: vec![],
            target: None,
            target_title: String::new(),
            links: Vec::new(),
            removed_link: None,
            garden: Garden::default(),
        }
    }
}

const DATA_LIMIT: u64 = 512 * 1024;

#[derive(Default)]
pub struct WidgetSettings {
    pub visible: Vec<WidgetKind>,
    pub auto_hide: Vec<WidgetKind>,
    pub layout_locked: bool,
    pub photos: Vec<(WidgetKind, PathBuf)>,
}

pub fn widget_settings(root: &Path) -> io::Result<WidgetSettings> {
    let data = State::read(root)?;
    let mut photos = Vec::new();
    for kind in WidgetKind::PHOTOS {
        let path = photo_path(root, &data, kind);
        if path.try_exists()? {
            photos.push((kind, path));
        }
    }
    Ok(WidgetSettings {
        visible: data
            .layouts
            .into_iter()
            .filter_map(|(kind, layout)| layout.visible.then_some(kind))
            .collect(),
        auto_hide: data.auto_hide.into_iter().collect(),
        layout_locked: data.layout_locked,
        photos,
    })
}

const PHOTO_PREFIX: &str = "photo-owned-";
const PHOTO_SUFFIX: &str = ".source";
const PHOTO_TOKEN: usize = 16;

fn safe_photo_source(name: &str) -> bool {
    name.strip_prefix(PHOTO_PREFIX)
        .and_then(|suffix| suffix.strip_suffix(PHOTO_SUFFIX))
        .is_some_and(|token| {
            token.len() == PHOTO_TOKEN && token.bytes().all(|b| b.is_ascii_alphanumeric())
        })
}

fn photo_path(root: &Path, data: &Data, kind: WidgetKind) -> PathBuf {
    if let Some(name) = data.photo_sources.get(&kind) {
        return root.join(name);
    }
    root.join(format!(
        "photo-{}.source",
        kind.photo().expect("photo widget")
    ))
}

pub struct SidebarSummary {
    pub focus: Countdown,
    pub note: String,
    pub note_text: String,
    pub tasks: Vec<String>,
    pub task_items: Vec<(String, bool)>,
    pub open_tasks: usize,
    pub links: Vec<String>,
    pub link_items: Vec<(String, String)>,
    pub removed_link: Option<(String, String)>,
    pub date: Option<String>,
    pub garden: String,
    pub growth: usize,
    pub plant: usize,
    pub decor: usize,
}

pub fn sidebar_summary(root: &Path) -> io::Result<SidebarSummary> {
    let data = State::read(root)?;
    let note_text = crate::personal::Note::read(&root.join("随手记.txt"))?.text;
    let note = note_text
        .lines()
        .find(|s| !s.trim().is_empty())
        .unwrap_or("")
        .chars()
        .take(68)
        .collect();
    let plant = &data.garden.plants[data.garden.active];
    let growth = plant.stage();
    let plant_name = if plant.label.is_empty() {
        crate::personal::PLANTS[data.garden.active]
    } else {
        &plant.label
    };
    Ok(SidebarSummary {
        note,
        note_text,
        open_tasks: data.tasks.iter().filter(|t| !t.done).count(),
        tasks: data
            .tasks
            .iter()
            .filter(|t| !t.done)
            .take(3)
            .map(|t| t.title.clone())
            .collect(),
        links: data.links.iter().take(3).map(|l| l.title.clone()).collect(),
        task_items: data.tasks.into_iter().map(|t| (t.title, t.done)).collect(),
        link_items: data.links.into_iter().map(|l| (l.title, l.url)).collect(),
        removed_link: data.removed_link.map(|l| (l.title, l.url)),
        date: data.target.map(|d| format!("{}  {d}", data.target_title)),
        focus: data.focus,
        garden: format!(
            "{} · {}    {} 滴水  /  {} 颗种子",
            plant_name,
            crate::personal::STAGES[growth],
            data.garden.drops,
            data.garden.seeds
        ),
        growth,
        plant: data.garden.active,
        decor: plant.decor,
    })
}

pub(crate) struct State {
    pub(crate) data: Data,
    root: PathBuf,
    _owner: fs::File,
}

impl State {
    #[cfg(windows)]
    pub(crate) fn current_widget_settings(&self) -> io::Result<WidgetSettings> {
        widget_settings(&self.root)
    }

    pub(crate) fn open(root: &Path) -> io::Result<Self> {
        fs::create_dir_all(root)?;
        let root = root.canonicalize()?;
        let owner = fs::File::options()
            .write(true)
            .read(true)
            .create(true)
            .truncate(false)
            .open(root.join("widgets.lock"))?;
        owner.try_lock().map_err(io::Error::other)?;
        let data = Self::read(&root)?;
        Ok(Self {
            data,
            root,
            _owner: owner,
        })
    }

    fn read(root: &Path) -> io::Result<Data> {
        Ok(match fs::File::open(root.join("widgets.json")) {
            Ok(file) => {
                let mut raw = vec![];
                file.take(DATA_LIMIT + 1).read_to_end(&mut raw)?;
                if raw.len() as u64 > DATA_LIMIT {
                    return Err(io::Error::other("桌面组件设置过大，原文件已保留"));
                }
                let data: Data = serde_json::from_slice(&raw).map_err(io::Error::other)?;
                if !data.focus.valid()
                    || !data.hourglass.valid()
                    || !data.tide.valid()
                    || data.orb_choice > 2
                    || data.photo_sources.iter().any(|(kind, name)| {
                        kind.photo().is_none() || !safe_photo_source(name)
                    })
                    || data.photo_sources.len()
                        != data.photo_sources.values().map(|name| name.to_ascii_lowercase())
                            .collect::<BTreeSet<_>>().len()
                    // Preserve already-saved preview data. New entries obey
                    // the production FileShelf limit of 50 tasks.
                    || data.tasks.len() > 80
                    || data.tasks.iter().any(|t| !valid_title(&t.title))
                    || (!data.target_title.is_empty() && !valid_title(&data.target_title))
                    || data.links.len() > 60
                    || data.links.iter().any(|link| !link.valid())
                    || data.removed_link.as_ref().is_some_and(|link| !link.valid())
                    || !data.garden.valid()
                    || data
                        .layouts
                        .values()
                        .any(|layout| !(50..=200).contains(&layout.scale))
                    || data
                        .target
                        .as_ref()
                        .is_some_and(|date| parse_date(date).is_none())
                {
                    return Err(io::Error::other("桌面组件设置无效，原文件已保留"));
                }
                data
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => Data::default(),
            Err(error) => return Err(error),
        })
    }
    pub(crate) fn save(&self) -> io::Result<()> {
        let mut next = tempfile::NamedTempFile::new_in(&self.root)?;
        serde_json::to_writer(&mut next, &self.data).map_err(io::Error::other)?;
        next.as_file().sync_all()?;
        replace_widgets_file(next, &self.root.join("widgets.json"), std::thread::sleep)
    }

    pub(crate) fn edit(
        &mut self,
        change: impl FnOnce(&mut Data) -> io::Result<()>,
    ) -> io::Result<()> {
        let previous = self.data.clone();
        if let Err(error) = change(&mut self.data).and_then(|()| self.save()) {
            self.data = previous;
            return Err(error);
        }
        Ok(())
    }
    pub(crate) fn add_task(&mut self, value: &str) -> io::Result<()> {
        let title = value.trim().to_owned();
        if !valid_title(&title) || self.data.tasks.len() >= 50 {
            return Err(io::Error::other("事项最多 50 条，每条不超过 120 字。"));
        }
        self.edit(|data| {
            data.tasks.push(Task { title, done: false });
            Ok(())
        })
    }

    /// Recheck the workbench snapshot on the widget owner thread before
    /// changing an index. Checking the whole list catches positional shifts
    /// even when two rows share the same text and completion flag.
    pub(crate) fn change_task(
        &mut self,
        index: usize,
        expected: &[(String, bool)],
        remove: bool,
    ) -> io::Result<()> {
        self.edit(|data| {
            if data.tasks.len() != expected.len()
                || index >= expected.len()
                || data.tasks.iter().zip(expected).any(|(task, (title, done))| {
                    &task.title != title || task.done != *done
                })
            {
                return Err(io::Error::other("待办已更新，请刷新后重试"));
            }
            if remove {
                data.tasks.remove(index);
            } else {
                data.tasks[index].done = !data.tasks[index].done;
            }
            Ok(())
        })
    }

    pub(crate) fn add_link(&mut self, title: &str, url: &str) -> io::Result<()> {
        let link = Link::from_fields(title, url)?;
        self.edit(|data| {
            if data.links.len() >= 60 {
                return Err(io::Error::other("最多收藏 60 项"));
            }
            data.links.push(link);
            Ok(())
        })
    }

    pub(crate) fn edit_link(
        &mut self, index: usize, expected: &Link, title: &str, url: &str,
    ) -> io::Result<()> {
        let saved = Link::from_fields(title, url)?;
        self.edit(|data| {
            let selected = data.links.get_mut(index).filter(|current| *current == expected)
                .ok_or_else(|| io::Error::other("收藏链接已更新，当前草稿已保留，请重新选择"))?;
            *selected = saved;
            Ok(())
        })
    }

    pub(crate) fn photo(&self, kind: WidgetKind) -> PathBuf {
        photo_path(&self.root, &self.data, kind)
    }

    #[cfg(any(test, windows))]
    pub(crate) fn photo_slots_available(&self) -> io::Result<Vec<WidgetKind>> {
        let mut slots = Vec::new();
        for kind in WidgetKind::PHOTOS {
            // An occupied path is never overwritten by Add, even if the
            // corresponding picture is hidden, broken or not loaded yet.
            match fs::symlink_metadata(self.photo(kind)) {
                Err(e) if e.kind() == io::ErrorKind::NotFound => slots.push(kind),
                Err(e) => return Err(e),
                Ok(_) => {}
            }
        }
        Ok(slots)
    }

    #[cfg(any(test, windows))]
    pub(crate) fn add_photos<T>(
        &mut self,
        paths: Vec<PathBuf>,
        mut decode: impl FnMut(&Path) -> io::Result<(Vec<u8>, T)>,
        layout: impl Fn(WidgetKind) -> Layout,
    ) -> io::Result<Vec<(WidgetKind, T)>> {
        use std::io::Write;
        if paths.is_empty() {
            return Ok(Vec::new());
        }
        let open = self.photo_slots_available()?;
        if paths.len() > open.len() {
            return Err(io::Error::other(format!(
                "还可添加 {} 张照片，请减少选择数量。未添加任何照片。",
                open.len()
            )));
        }

        let mut staged = Vec::new();
        for (n, (kind, path)) in open.into_iter().zip(paths).enumerate() {
            let (bytes, raster) = decode(&path).map_err(|e| {
                io::Error::new(
                    e.kind(),
                    format!("第 {} 张照片未能导入：{e}。未添加任何照片。", n + 1),
                )
            })?;
            let mut file = tempfile::Builder::new()
                .prefix(PHOTO_PREFIX)
                .suffix(PHOTO_SUFFIX)
                .rand_bytes(PHOTO_TOKEN)
                .tempfile_in(&self.root)?;
            file.write_all(&bytes)?;
            file.as_file().sync_all()?;
            let name = file.path()
                .file_name()
                .and_then(|v| v.to_str())
                .filter(|name| safe_photo_source(name))
                .ok_or_else(|| io::Error::other("照片缓存名无效"))?
                .to_owned();
            staged.push((kind, name, file, raster));
        }
        // Only this commit publishes sources and visibility together. Staged
        // copies are cleaned up on decode, write, or settings save failure.
        self.edit(|data| {
            for (kind, name, _, _) in &staged {
                data.photo_sources.insert(*kind, name.clone());
                data.layouts.entry(*kind).or_insert_with(|| layout(*kind)).visible = true;
            }
            Ok(())
        })?;
        Ok(staged.into_iter().map(|(kind, _, mut file, raster)| {
            file.disable_cleanup(true);
            (kind, raster)
        }).collect())
    }
    pub(crate) fn notes(&self) -> PathBuf {
        self.root.join("随手记.txt")
    }
}

pub(crate) fn parse_date(value: &str) -> Option<NaiveDate> {
    let date = NaiveDate::parse_from_str(value, "%Y-%m-%d").ok()?;
    (value.len() == 10 && (1900..=2100).contains(&date.year())).then_some(date)
}

fn replace_widgets_file(
    mut file: tempfile::NamedTempFile,
    target: &Path,
    mut wait: impl FnMut(std::time::Duration),
) -> io::Result<()> {
    // Keep the flushed temp file and never unlink the old snapshot.
    let mut delays = [10, 20, 40, 80, 150].into_iter();
    loop {
        match file.persist(target) {
            Ok(_) => return Ok(()),
            Err(failure) => {
                let Some(delay) = delays.next().filter(|_| may_retry_replacement(target, &failure.error)) else {
                    return Err(failure.error);
                };
                file = failure.file;
                wait(std::time::Duration::from_millis(delay));
            }
        }
    }
}

#[cfg(not(windows))]
fn may_retry_replacement(_: &Path, _: &io::Error) -> bool {
    false
}

#[cfg(windows)]
fn may_retry_replacement(target: &Path, error: &io::Error) -> bool {
    use std::os::windows::fs::OpenOptionsExt;
    use windows::Win32::Foundation::{ERROR_ACCESS_DENIED, ERROR_LOCK_VIOLATION, ERROR_SHARING_VIOLATION};
    let is_sharing = |error: &io::Error| {
        error.raw_os_error().is_some_and(|code| {
            code as u32 == ERROR_SHARING_VIOLATION.0 || code as u32 == ERROR_LOCK_VIOLATION.0
        })
    };
    if is_sharing(error) {
        return true;
    }
    if error.raw_os_error() != Some(ERROR_ACCESS_DENIED.0 as i32) {
        return false;
    }
    // MoveFileEx can report ACCESS_DENIED instead of SHARING_VIOLATION.
    // Request DELETE access without deleting anything. Retry only if this
    // probe confirms a conflicting handle, not for ACL/readonly failures.
    const DELETE_ACCESS: u32 = 0x0001_0000;
    const SHARE_ALL: u32 = 1 | 2 | 4; // FILE_SHARE_READ | WRITE | DELETE
    fs::OpenOptions::new()
        .access_mode(DELETE_ACCESS)
        .share_mode(SHARE_ALL)
        .open(target)
        .is_err_and(|open_error| is_sharing(&open_error))
}

pub(crate) fn valid_title(title: &str) -> bool {
    !title.trim().is_empty()
        && title.encode_utf16().count() <= 120
        && !title.chars().any(char::is_control)
}

pub(crate) fn month(date: NaiveDate, delta: i32) -> (NaiveDate, u32, u32) {
    let index = (date.year() * 12 + date.month0() as i32 + delta).clamp(12 * 1900, 12 * 2100 + 11);
    let first =
        NaiveDate::from_ymd_opt(index.div_euclid(12), index.rem_euclid(12) as u32 + 1, 1).unwrap();
    let next = NaiveDate::from_ymd_opt(
        (index + 1).div_euclid(12),
        (index + 1).rem_euclid(12) as u32 + 1,
        1,
    )
    .unwrap();
    (
        first,
        first.weekday().num_days_from_monday(),
        (next - first).num_days() as u32,
    )
}

pub(crate) fn cadence(kind: WidgetKind, visible: bool, data: &Data) -> Option<u64> {
    if !visible {
        return None;
    }
    let live = match kind {
        WidgetKind::Clock | WidgetKind::BreathingOrb => true,
        WidgetKind::Tide => data.tide.running(),
        WidgetKind::Hourglass => data.hourglass.running(),
        WidgetKind::Orrery => data.focus.running(),
        _ => false,
    };
    if live && !data.reduced_motion {
        return Some(33);
    }
    match kind {
        WidgetKind::Clock
        | WidgetKind::DigitalClock
        | WidgetKind::System
        | WidgetKind::Battery
        | WidgetKind::Music => Some(1000),
        WidgetKind::Focus | WidgetKind::Orrery if data.focus.running() => Some(1000),
        WidgetKind::Tide if data.tide.running() => Some(1000),
        WidgetKind::Hourglass if data.hourglass.running() => Some(1000),
        WidgetKind::Calendar | WidgetKind::Moon | WidgetKind::YearDots | WidgetKind::SunPath => {
            Some(60_000)
        }
        _ => None,
    }
}

// Solar/lunar coordinates follow the existing SunCalc-derived convention. See licenses/SunCalc-BSD-2-Clause.txt.
pub(crate) fn illumination(timestamp: f64) -> (f64, bool) {
    use std::f64::consts::PI;
    let d = timestamp / 86_400.0 + 2440587.5 - 2451545.0;
    let m = (357.5291 + 0.98560028 * d).to_radians();
    let solar = m
        + (1.9148 * m.sin() + 0.02 * (2.0 * m).sin() + 0.0003 * (3.0 * m).sin() + 102.9372)
            .to_radians()
        + PI;
    let anomaly = (134.963 + 13.064993 * d).to_radians();
    let moon = (218.316 + 13.176396 * d + 6.289 * anomaly.sin()).to_radians();
    let beta = (5.128 * (93.272 + 13.22935 * d).to_radians().sin()).to_radians();
    let coord = |long: f64, lat: f64| {
        let (s, c) = 23.4397f64.to_radians().sin_cos();
        (
            (long.sin() * c - lat.tan() * s).atan2(long.cos()),
            (lat.sin() * c + lat.cos() * s * long.sin()).asin(),
        )
    };
    let (sr, sd) = coord(solar, 0.0);
    let (mr, md) = coord(moon, beta);
    let angle = (sd.sin() * md.sin() + sd.cos() * md.cos() * (sr - mr).cos())
        .clamp(-1.0, 1.0)
        .acos();
    let distance = 385001.0 - 20905.0 * anomaly.cos();
    let incidence = (149598000.0 * angle.sin()).atan2(distance - 149598000.0 * angle.cos());
    ((1.0 + incidence.cos()) / 2.0, (moon - solar).sin() > 0.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(windows)]
    #[test]
    fn widget_config_replacement_retries_real_share_conflicts_without_losing_flushed_data() -> io::Result<()> {
        use std::{io::Write, os::windows::fs::OpenOptionsExt};
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("widgets.json");
        let previous = br#"{"value":"previous"}"#;
        let update = br#"{"value":"updated"}"#;
        fs::write(&path, previous)?;
        let reader = || fs::OpenOptions::new().read(true).share_mode(1 | 2).open(&path);
        let make = || -> io::Result<tempfile::NamedTempFile> {
            let mut pending = tempfile::NamedTempFile::new_in(dir.path())?;
            pending.write_all(update)?;
            pending.as_file().sync_all()?;
            Ok(pending)
        };

        let hold = reader()?;
        let mut attempts = 0;
        let denied = replace_widgets_file(make()?, &path, |_| {
            attempts += 1;
            assert_eq!(fs::read(&path).unwrap(), previous);
        });
        assert!(denied.is_err());
        assert_eq!(attempts, 5, "persistent sharing must be retried, then bounded");
        assert_eq!(fs::read(&path)?, previous);
        assert_eq!(fs::read_dir(dir.path())?.count(), 1, "failed temp file leaked");
        drop(hold);

        let mut hold = Some(reader()?);
        let mut attempts = 0;
        replace_widgets_file(make()?, &path, |_| {
            attempts += 1;
            assert_eq!(fs::read(&path).unwrap(), previous);
            drop(hold.take().expect("one actual rename conflict before release"));
        })?;
        assert_eq!(attempts, 1);
        assert_eq!(fs::read(&path)?, update);
        assert_eq!(fs::read_dir(dir.path())?.count(), 1, "retry temp file leaked");
        Ok(())
    }

    #[test]
    fn sidebar_tasks_toggle_remove_and_reopen_with_duplicate_titles() -> io::Result<()> {
        let root = tempfile::tempdir()?;
        let file = root.path().join("widgets.json");
        let mut state = State::open(root.path())?;
        state.add_task("首项")?;
        state.add_task("同名")?;
        state.add_task("同名")?;
        let before = vec![("首项".into(), false), ("同名".into(), false), ("同名".into(), false)];
        state.change_task(1, &before, false)?;
        let done = vec![("首项".into(), false), ("同名".into(), true), ("同名".into(), false)];
        let after_toggle = fs::read(&file)?;
        assert!(state.change_task(1, &before, true).is_err());
        assert_eq!(fs::read(&file)?, after_toggle);
        state.change_task(2, &done, true)?;
        let after_remove = fs::read(&file)?;
        assert!(state.change_task(1, &done, true).is_err());
        assert_eq!(fs::read(&file)?, after_remove);
        drop(state);
        let snapshot = sidebar_summary(root.path())?;
        assert_eq!(snapshot.task_items, [("首项".into(), false), ("同名".into(), true)]);
        assert_eq!(snapshot.open_tasks, 1);
        Ok(())
    }

    #[test]
    fn sidebar_task_write_failure_preserves_current_rows_for_retry() -> io::Result<()> {
        let root = tempfile::tempdir()?;
        let file = root.path().join("widgets.json");
        let mut state = State::open(root.path())?;
        // Force actual replace failure without modifying any external file or permissions.
        fs::create_dir(&file)?;
        assert!(state.add_task("待重试").is_err());
        assert!(state.data.tasks.is_empty());
        fs::remove_dir(&file)?;
        state.add_task("待重试")?;
        drop(state);
        assert_eq!(sidebar_summary(root.path())?.task_items, [("待重试".into(), false)]);
        Ok(())
    }

    #[test]
    fn edit_bookmark_in_place_at_limit_and_persist_it_after_reopen() -> io::Result<()> {
        let root = tempfile::tempdir()?;
        let mut state = State::open(root.path())?;
        state.data.links = vec![Link::from_fields("同名", "https://example.invalid/first")?; 59];
        state.add_link("同名", "https://example.invalid/last")?;
        let old = state.data.links[59].clone();
        state.edit_link(59, &old, "  新标题  ", " https://example.invalid/new ")?;
        assert_eq!(state.data.links.len(), 60);
        assert_eq!(state.data.links[0].url, "https://example.invalid/first");
        assert!(state.data.removed_link.is_none());
        drop(state);
        let reopened = State::open(root.path())?;
        assert_eq!(reopened.data.links[59], Link::from_fields("新标题", "https://example.invalid/new")?);
        Ok(())
    }

    #[test]
    fn stale_or_invalid_bookmark_edit_is_atomic_and_preserves_existing_items() -> io::Result<()> {
        let root = tempfile::tempdir()?;
        let mut state = State::open(root.path())?;
        state.add_link("同名", "https://example.invalid/first")?;
        state.add_link("同名", "https://example.invalid/second")?;
        let old = state.data.links[1].clone();
        let before = fs::read(root.path().join("widgets.json"))?;
        assert!(state.edit_link(0, &old, "错条目", "https://example.invalid/a").is_err());
        assert!(state.edit_link(1, &old, "禁止", "file:///example").is_err());
        assert!(state.edit_link(1, &old, &"题".repeat(61), "https://example.invalid/a").is_err());
        assert_eq!(fs::read(root.path().join("widgets.json"))?, before);
        assert_eq!(state.data.links[1], old);
        state.edit_link(1, &old, "更新", "https://example.invalid/a")?;
        assert!(state.edit_link(1, &old, "冲突", "https://example.invalid/b").is_err());
        assert_eq!(state.data.links[1].title, "更新");
        Ok(())
    }

    #[test]
    fn photo_batch_publishes_all_new_slots_once_and_reopens_with_legacy_photos() -> io::Result<()> {
        use WidgetKind::{Photo, Photo2, Photo3, Photo4};
        let root = tempfile::tempdir()?;
        let mut state = State::open(root.path())?;
        let legacy = state.photo(Photo);
        let later_legacy = state.photo(Photo3);
        fs::write(&legacy, b"existing hidden")?;
        fs::write(&later_legacy, b"existing not loaded")?;
        let previous = Layout { x: -420, y: 300, scale: 115, visible: false };
        state.data.layouts.insert(Photo2, previous);
        let selected = ["first", "second"].into_iter().map(PathBuf::from).collect();
        let published = state.add_photos(selected, |path| {
            let value = path.to_str().unwrap().as_bytes().to_vec();
            Ok((value.clone(), value))
        }, |_| Layout { x: 20, y: 30, scale: 100, visible: false })?;
        assert_eq!(published, [(Photo2, b"first".to_vec()), (Photo4, b"second".to_vec())]);
        assert_eq!(fs::read(legacy)?, b"existing hidden");
        assert_eq!(fs::read(later_legacy)?, b"existing not loaded");
        let shown = state.data.layouts[&Photo2];
        assert_eq!((shown.x, shown.y, shown.scale, shown.visible), (previous.x, previous.y, previous.scale, true));
        let settings = widget_settings(root.path())?;
        assert_eq!(settings.visible, [Photo2, Photo4]);
        assert_eq!(settings.photos.iter().map(|(slot, _)| *slot).collect::<Vec<_>>(), [Photo, Photo2, Photo3, Photo4]);
        let source = state.photo(Photo2);
        assert!(safe_photo_source(source.file_name().unwrap().to_str().unwrap()));
        drop(state);
        let reopened = State::open(root.path())?;
        assert_eq!(reopened.photo(Photo2), source);
        assert_eq!(fs::read(reopened.photo(Photo2))?, b"first");
        assert_eq!(fs::read(reopened.photo(Photo4))?, b"second");
        Ok(())
    }

    #[test]
    fn photo_batch_cancel_capacity_decode_and_save_failure_never_publish_a_partial_batch() -> io::Result<()> {
        let root = tempfile::tempdir()?;
        let mut state = State::open(root.path())?;
        for kind in WidgetKind::PHOTOS.into_iter().take(4) {
            fs::write(state.photo(kind), b"preserve")?;
        }
        state.save()?;
        let settings_path = root.path().join("widgets.json");
        let before = fs::read(&settings_path)?;
        let layout = |_| Layout { x: 0, y: 0, scale: 100, visible: false };
        let unexpected_decode = |_: &Path| -> io::Result<(Vec<u8>, ())> {
            panic!("must not decode after cancellation/capacity check")
        };
        assert!(state.add_photos(vec![], |path| unexpected_decode(path), layout)?.is_empty());
        assert!(state.add_photos(vec![PathBuf::from("fixture"); 3], |path| unexpected_decode(path), layout).is_err());

        let mut selected = 0;
        let failed = state.add_photos(vec![PathBuf::from("fixture"); 2], |_| {
            selected += 1;
            if selected < 2 { Ok((vec![1], ())) } else { Err(io::Error::other("invalid fixture")) }
        }, layout);
        assert!(failed.is_err());
        assert_eq!(selected, 2);
        assert_eq!(fs::read(&settings_path)?, before);
        assert_eq!(widget_settings(root.path())?.photos.len(), 4);
        let owned = || fs::read_dir(root.path()).unwrap().filter_map(Result::ok)
            .filter(|e| e.file_name().to_string_lossy().starts_with(PHOTO_PREFIX)).count();
        assert_eq!(owned(), 0);

        // Deliberately prevent the final settings replace without changing
        // permissions of any existing user files or a real program profile.
        fs::rename(&settings_path, root.path().join("old-fixture.json"))?;
        fs::create_dir(&settings_path)?;
        let failed = state.add_photos(vec![PathBuf::from("fixture"); 2], |_| Ok((vec![1], ())), layout);
        assert!(failed.is_err());
        assert!(state.data.layouts.is_empty());
        assert_eq!(state.photo_slots_available()?.len(), 2);
        assert_eq!(owned(), 0);
        fs::remove_dir(&settings_path)?;
        fs::rename(root.path().join("old-fixture.json"), &settings_path)?;
        assert_eq!(fs::read(&settings_path)?, before);
        for kind in WidgetKind::PHOTOS.into_iter().take(4) {
            assert_eq!(fs::read(state.photo(kind))?, b"preserve");
        }
        Ok(())
    }

    #[test]
    fn photo_batch_manifest_rejects_path_escape_and_shared_windows_file_names() -> io::Result<()> {
        let root = tempfile::tempdir()?;
        let selected = root.path().join("widgets.json");
        for raw in [
            br#"{"photo_sources":{"Photo":"../personal.jpg"}}"#.as_slice(),
            br#"{"photo_sources":{"Photo":"photo-owned-Abc01234AbCdI123.source","Photo2":"photo-owned-abc01234abcdi123.source"}}"#,
            br#"{"photo_sources":{"Clock":"photo-owned-Abc01234AbCdI123.source"}}"#,
        ] {
            fs::write(&selected, raw)?;
            assert!(widget_settings(root.path()).is_err());
            assert_eq!(fs::read(&selected)?, raw);
        }
        Ok(())
    }

    #[test]
    fn bundled_skin_roster_matches_widget_and_desktop_entries() {
        let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../rainmeter/PrismGlass");
        let mut expected: Vec<_> = fs::read_dir(source)
            .unwrap()
            .filter_map(|entry| {
                let path = entry.unwrap().path();
                path.join("Main.ini")
                    .is_file()
                    .then(|| path.file_name().unwrap().to_string_lossy().into_owned())
            })
            .collect();
        let mut native: Vec<_> = WidgetKind::ALL
            .into_iter()
            .map(|kind| format!("{kind:?}"))
            .collect();
        native.push("Dock".into());
        expected.sort_unstable();
        native.sort_unstable();
        assert_eq!(native, expected);
    }

    #[test]
    fn absolute_timer_survives_pause_restart_and_hidden_completion_once() {
        let mut focus = Countdown::new(1500);
        focus.toggle(10_000);
        assert_eq!(focus.remaining_ms(70_000), 1_440_000);
        focus.toggle(70_000);
        assert_eq!(focus.remaining_ms(80_000), 1_440_000);
        focus.toggle(80_000);
        let mut after: Countdown =
            serde_json::from_slice(&serde_json::to_vec(&focus).unwrap()).unwrap();
        assert!(after.tick(1_600_000));
        assert!(!after.tick(1_610_000));
        assert_eq!(after.completed(), 1);
        assert_eq!(after.text(1_610_000), "00:00");
    }

    #[test]
    fn cadence_has_no_hidden_or_static_repaint_and_respects_reduced_motion() {
        let mut data = Data::default();
        assert_eq!(cadence(WidgetKind::BreathingOrb, false, &data), None);
        assert_eq!(cadence(WidgetKind::Folders, true, &data), None);
        assert_eq!(cadence(WidgetKind::Photo6, true, &data), None);
        assert_eq!(cadence(WidgetKind::BreathingOrb, true, &data), Some(33));
        data.reduced_motion = true;
        assert_eq!(cadence(WidgetKind::BreathingOrb, true, &data), None);
        data.focus.toggle(5000);
        assert_eq!(cadence(WidgetKind::Orrery, true, &data), Some(1000));
        assert_eq!(cadence(WidgetKind::Orrery, false, &data), None);
    }

    #[test]
    fn calendar_leap_days_and_sunpath_require_real_local_date_and_expiry() {
        let date = parse_date("2028-02-21").unwrap();
        assert_eq!(month(date, 0), (parse_date("2028-02-01").unwrap(), 1, 29));
        assert_eq!(month(date, 1).2, 31);
        assert!(parse_date("2026-02-29").is_none());
        let sunlight = Daylight {
            city: "南昌".to_owned(),
            sunrise_ms: 1_795_214_620_000,
            sunset_ms: 1_795_252_839_000,
            expires_ms: 1_795_257_000_000,
            utc_offset_seconds: 28_800,
        };
        assert!(sunlight.progress(1_795_240_000_000).is_some());
        assert!(sunlight.progress(sunlight.expires_ms).is_none());
        assert_eq!(sunlight.label(sunlight.sunrise_ms), "06:43");
    }
}
