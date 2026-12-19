use std::{
    collections::VecDeque,
    fs::File,
    io::Read,
    path::Path,
    process::Child,
    time::{Duration, Instant},
};

use windows::Win32::{
    Foundation::HWND,
    System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS},
    UI::WindowsAndMessaging::*,
};

use crate::{
    Result, apps,
    desktop::Action,
    dock::Rect,
    island_media::{self as media, Reading},
    lyrics::{self, Lines},
    stage::Identity,
};

pub const OPEN: usize = 20;
pub const TOGGLE: usize = 21;
pub const DOCK_MEDIA: usize = 22;
pub const DOCK_LRC: usize = 23;
pub const FOCUS_TOGGLE: usize = 561;
pub const FOCUS_RESET: usize = 562;
pub const FOCUS_AGAIN: usize = 563;
pub const FOCUS_BREAK: usize = 564;
pub const FULL_BAR: usize = 565;
pub const COMPANION: usize = 566;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FocusState {
    pub seconds: u64,
    pub duration: u64,
    pub running: bool,
    pub completed: u32,
}

impl FocusState {
    pub fn new(value: &prismglass_widgets::Countdown, seconds: u64) -> Self {
        Self {
            seconds,
            duration: value.duration().into(),
            running: value.running() && seconds > 0,
            completed: value.completed(),
        }
    }

    pub fn name(self) -> &'static str {
        if self.duration == 300 {
            "休息"
        } else {
            "专注"
        }
    }

    pub fn active(self) -> bool {
        self.running || self.seconds < self.duration
    }

    pub fn clock(self) -> String {
        format!("{:02}:{:02}", self.seconds / 60, self.seconds % 60)
    }

    pub fn state(self) -> String {
        if self.seconds == 0 {
            format!("{}已结束", self.name())
        } else if self.running {
            format!("{}进行中", self.name())
        } else if self.active() {
            "已暂停".into()
        } else {
            "准备开始".into()
        }
    }

    pub fn toggle(self) -> &'static str {
        if self.running {
            "暂停"
        } else if self.seconds == 0 {
            "重新开始"
        } else if self.active() {
            "继续"
        } else {
            "开始"
        }
    }

    pub fn reset(self) -> &'static str {
        if self.active() && self.seconds > 0 {
            "结束本轮"
        } else {
            "重置"
        }
    }

    pub fn progress(self) -> f32 {
        (1. - self.seconds as f32 / self.duration.max(1) as f32).clamp(0., 1.)
    }
}

const CAPACITY: usize = 7;
pub const PANEL_WIDTH: f64 = 540.;
pub const PANEL_HEIGHT: f64 = 312.;
pub const BAR_HEIGHT: f64 = 42.;
pub const PILL_HEIGHT: f64 = 48.;

pub fn panel_scale(dpi: u32) -> f64 {
    f64::from(panel_zoom(dpi as f32 / 96.))
}

pub fn panel_zoom(scale: f32) -> f32 {
    scale.clamp(0.8, 1.25)
}

pub fn panel_radius(height: f64, scale: f64) -> f64 {
    (height * 0.5).min(30. * scale)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Accent {
    Quiet,
    Music,
    Notice,
    Attention,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Visual {
    pub text: String,
    pub accent: Accent,
    pub notice: Option<u64>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PanelMode {
    #[default]
    Bar,
    Pill,
    Expanded,
}

impl PanelMode {
    fn size(self, bar_width: f64, transient: bool) -> [f64; 2] {
        match self {
            Self::Bar => [bar_width, BAR_HEIGHT],
            Self::Pill => [
                bar_width.min(if transient { 316. } else { 272. }),
                PILL_HEIGHT,
            ],
            Self::Expanded => [bar_width.min(PANEL_WIDTH), PANEL_HEIGHT],
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PanelRowRole {
    Track,
    Clock,
    Caption,
    Status,
    Control,
    Secondary,
    Chevron,
    Transport(&'static str),
    Weather,
    Detail,
    Notice,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PanelRow {
    pub bounds: Rect,
    pub label: String,
    pub enabled: bool,
    pub role: PanelRowRole,
    action: Option<Selection>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Panel {
    pub region: Rect,
    pub mode: PanelMode,
    pub moving: bool,
    pub paused: bool,
    pub center_clock: bool,
    pub progress: Option<f32>,
    pub hovered: Option<usize>,
    pub pressed: Option<usize>,
    pub rows: Vec<PanelRow>,
}

pub struct PanelMotion {
    mode: PanelMode,
    bar_width: f64,
    transient: bool,
    size: [f64; 2],
    velocity: [f64; 2],
    last_tick: Instant,
    drag: Option<PanelDrag>,
}

struct PanelDrag {
    y: f64,
    size: [f64; 2],
    moved: bool,
}

impl PanelMotion {
    pub fn new(now: Instant, bar_width: f64) -> Self {
        Self {
            mode: PanelMode::Bar,
            bar_width,
            transient: false,
            size: PanelMode::Bar.size(bar_width, false),
            velocity: [0.; 2],
            last_tick: now,
            drag: None,
        }
    }

    pub fn set(&mut self, mode: PanelMode) {
        self.drag = None;
        self.mode = mode;
    }

    pub fn set_transient(&mut self, transient: bool) {
        self.transient = transient;
    }

    pub fn press(&mut self, y: f64) {
        self.drag = Some(PanelDrag {
            y,
            size: self.size,
            moved: false,
        });
    }

    pub fn drag(&mut self, y: f64, now: Instant, reduced: bool) {
        let Some(drag) = &mut self.drag else {
            return;
        };
        let delta = y - drag.y;
        drag.moved |= delta.abs() > 5.;
        if !drag.moved || reduced || self.mode == PanelMode::Bar {
            return;
        }
        let height = (drag.size[1] + delta).clamp(PILL_HEIGHT, PANEL_HEIGHT + 10.);
        let progress = ((height - PILL_HEIGHT) / (PANEL_HEIGHT - PILL_HEIGHT)).clamp(0., 1.);
        let compact = PanelMode::Pill.size(self.bar_width, self.transient)[0];
        let wide = self.bar_width.min(PANEL_WIDTH);
        let next = [compact + (wide - compact) * progress, height];
        let seconds = now
            .saturating_duration_since(self.last_tick)
            .as_secs_f64()
            .max(0.008);
        let vy =
            self.velocity[1] * 0.5 + ((height - self.size[1]) / seconds).clamp(-1800., 1800.) * 0.5;
        self.velocity = [vy * (wide - compact) / (PANEL_HEIGHT - PILL_HEIGHT), vy];
        self.size = next;
        self.last_tick = now;
    }

    pub fn release(&mut self, y: f64, now: Instant) {
        let Some(drag) = self.drag.take() else {
            return;
        };
        if now.saturating_duration_since(self.last_tick) > Duration::from_millis(64) {
            self.velocity = [0.; 2];
        }
        let delta = y - drag.y;
        self.mode = if drag.moved || delta.abs() > 5. {
            let height = (drag.size[1] + delta).clamp(PILL_HEIGHT, PANEL_HEIGHT + 10.);
            let projected = height + self.velocity[1] * 0.12;
            if self.mode != PanelMode::Bar
                && projected > PILL_HEIGHT + (PANEL_HEIGHT - PILL_HEIGHT) * 0.35
            {
                PanelMode::Expanded
            } else {
                PanelMode::Pill
            }
        } else if self.mode == PanelMode::Bar {
            PanelMode::Pill
        } else {
            PanelMode::Bar
        };
    }

    pub fn cancel(&mut self) {
        self.drag = None;
    }

    pub fn mode(&self) -> PanelMode {
        self.mode
    }

    pub fn tick(&mut self, now: Instant, reduced: bool) -> bool {
        if self.drag.is_some() {
            return true;
        }
        let goal = self.mode.size(self.bar_width, self.transient);
        let seconds = now.saturating_duration_since(self.last_tick).as_secs_f64();
        self.last_tick = now;
        for (i, target) in goal.into_iter().enumerate() {
            let error = self.size[i] - target;
            let velocity = self.velocity[i];
            if reduced || (error.abs() < 0.15 && velocity.abs() < 0.4) {
                self.size[i] = target;
                self.velocity[i] = 0.;
                continue;
            }
            let omega = 18.;
            let momentum = velocity + omega * error;
            let decay = (-omega * seconds).exp();
            self.size[i] = target + (error + momentum * seconds) * decay;
            self.velocity[i] = (velocity - omega * momentum * seconds) * decay;
        }
        self.size != goal || self.velocity != [0.; 2]
    }

    pub fn geometry(&self, width: f64, height: f64, scale: f64) -> (PanelMode, Rect) {
        let w = (self.size[0] * scale).clamp(1., width.max(1.));
        let h = (self.size[1] * scale).clamp(1., height.max(1.));
        let left = (width - w) / 2.;
        let mode = if self.drag.is_some() && self.size[1] >= 68. {
            PanelMode::Expanded
        } else {
            self.mode
        };
        (
            mode,
            Rect {
                left,
                top: 0.,
                right: left + w,
                bottom: h,
            },
        )
    }
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Priority {
    Ambient,
    Result,
    Important,
}

#[derive(Clone, PartialEq, Eq)]
enum Source {
    App(String),
    Window(isize),
    Media,
    Power,
}

#[derive(Clone, Copy)]
struct Attention {
    hwnd: HWND,
    identity: Identity,
}

impl Attention {
    fn activate(self) -> Result<()> {
        if Identity::of(self.hwnd) != Some(self.identity) {
            return Err("需要注意的窗口已关闭".into());
        }
        unsafe {
            if IsIconic(self.hwnd).as_bool() {
                ShowWindowAsync(self.hwnd, SW_RESTORE).ok()?;
            }
            if !SetForegroundWindow(self.hwnd).as_bool() {
                return Err("Windows 未允许切回该窗口，请从任务栏打开".into());
            }
        }
        Ok(())
    }
}

struct Notice {
    id: u64,
    source: Source,
    priority: Priority,
    text: String,
    expires: Instant,
    attention: Option<Attention>,
}

struct Launch {
    action: Action,
    process: Child,
    deadline: Instant,
}

struct Lyrics {
    track: media::Track,
    lines: Lines,
}

pub struct LyricLine<'a> {
    pub text: &'a str,
    pub next: Option<std::borrow::Cow<'a, str>>,
    pub age_ms: u64,
    pub gap: bool,
}

fn parse_stamp(token: &str) -> Option<u64> {
    let (minutes, rest) = token.split_once(':')?;
    let (seconds, part) = rest.split_once(['.', ':']).unwrap_or((rest, ""));
    if !(1..=3).contains(&minutes.len())
        || seconds.len() != 2
        || part.len() > 3
        || !minutes
            .bytes()
            .chain(seconds.bytes())
            .chain(part.bytes())
            .all(|b| b.is_ascii_digit())
    {
        return None;
    }
    let seconds = seconds
        .parse::<u64>()
        .ok()
        .filter(|seconds| *seconds < 60)?;
    let fraction = part.parse::<u64>().unwrap_or(0) * 10_u64.pow(3 - part.len() as u32);
    Some(minutes.parse::<u64>().ok()? * 60_000 + seconds * 1000 + fraction)
}

// Keep empty timing cues. These delimit the interludes that the Dock may
// replace with the title and artist, even when online lyrics are disabled.
pub fn lyric_lines(text: &str) -> Lines {
    let mut lines = std::collections::BTreeMap::<u64, String>::new();
    let offset = text
        .split('[')
        .skip(1)
        .find_map(|chunk| {
            let (key, value) = chunk.split_once(']')?.0.split_once(':')?;
            if key.eq_ignore_ascii_case("offset") {
                value.parse::<i64>().ok()
            } else {
                None
            }
        })
        .unwrap_or(0)
        .clamp(-60_000, 60_000);
    let mut budget = 8192;
    for source in text.trim_start_matches('\u{feff}').lines() {
        let mut rest = source;
        let mut stamps = Vec::new();
        let mut label = String::new();
        while let Some(start) = rest.find(['[', '<']) {
            label.push_str(&rest[..start]);
            rest = &rest[start..];
            let square = rest.starts_with('[');
            let Some((tag, tail)) = rest[1..].split_once(if square { ']' } else { '>' }) else {
                break;
            };
            if let Some(value) = parse_stamp(tag) {
                if square && budget > 0 {
                    stamps.push(value.saturating_add_signed(-offset));
                    budget -= 1;
                }
            } else if !square {
                label.push('<');
                label.push_str(tag);
                label.push('>');
            }
            rest = tail;
        }
        if stamps.is_empty() {
            continue;
        }
        label.push_str(rest);
        let label: String = label
            .trim()
            .chars()
            .filter(|c| !c.is_control())
            .take(600)
            .collect();
        for stamp in stamps {
            let value = lines.entry(stamp).or_default();
            if value.is_empty() {
                value.clone_from(&label);
            } else if !label.is_empty() && *value != label && value.len() < 3600 {
                value.push_str(" · ");
                value.push_str(&label);
            }
        }
        if budget == 0 {
            break;
        }
    }
    if lines.values().all(String::is_empty) {
        return Vec::new();
    }
    lines.into_iter().collect()
}

fn cue_at<'a>(
    lines: &'a Lines,
    track: &'a media::Track,
    position: u64,
    duration: Option<u64>,
    offset_ms: i64,
    hold_gaps: bool,
) -> Option<LyricLine<'a>> {
    use std::borrow::Cow;
    let elapsed = i128::from(position) + i128::from(offset_ms.clamp(-5000, 5000));
    let after = lines.partition_point(|(stamp, _)| i128::from(*stamp) <= elapsed);
    let cue = after.checked_sub(1).and_then(|i| lines.get(i));
    let age_ms = if track.status == "播放中" {
        (elapsed - i128::from(cue.map_or(0, |cue| cue.0))).clamp(0, i128::from(u64::MAX)) as u64
    } else {
        u64::MAX
    };
    if let Some((_, text)) = cue.filter(|(_, text)| !text.is_empty()) {
        return Some(LyricLine {
            text,
            next: lines
                .get(after)
                .filter(|(_, next)| !next.is_empty())
                .map(|(_, next)| Cow::Borrowed(next.as_str())),
            age_ms,
            gap: false,
        });
    }
    if !hold_gaps || track.title.trim().is_empty() || duration.is_some_and(|end| position >= end) {
        return None;
    }
    let label = if position < lines.first()?.0 {
        "前奏"
    } else {
        "间奏"
    };
    let next = if track.artist.trim().is_empty() {
        Cow::Borrowed(label)
    } else {
        Cow::Owned(format!("{label} · {}", track.artist))
    };
    Some(LyricLine {
        text: &track.title,
        next: Some(next),
        age_ms,
        gap: true,
    })
}

#[derive(Default)]
pub struct Island {
    notices: VecDeque<Notice>,
    next_id: u64,
    launches: Vec<Launch>,
    next_launch_poll: Option<Instant>,
    power: Option<bool>,
    next_power_poll: Option<Instant>,
    pub media: media::Controller,
    pub focus: Option<FocusState>,
    pub weather: String,
    pub weather_meta: String,
    pub manual_paused: bool,
    lyrics: Option<Lyrics>,
    pub lyric_settings: lyrics::Settings,
    online_lyrics: lyrics::Online,
}

impl Island {
    pub fn with_lyric_settings(root: &Path) -> Self {
        Self {
            lyric_settings: lyrics::Settings::load(root),
            ..Self::default()
        }
    }

    pub fn lyrics_settings(&mut self, root: &Path, settings: lyrics::Settings) -> Result<()> {
        settings.save(root)?;
        self.lyric_settings = settings;
        if !self.lyric_settings.online {
            self.online_lyrics.stop();
        }
        Ok(())
    }

    pub fn load_lyrics(&mut self, file: &Path) -> Result<()> {
        let Reading::Active(track) = &self.media.reading else {
            return Err("请先播放要导入歌词的曲目".into());
        };
        let mut text = String::new();
        File::open(file)?
            .take(512 * 1024 + 1)
            .read_to_string(&mut text)?;
        if text.len() > 512 * 1024 {
            return Err("歌词文件超出 512 KiB".into());
        }
        let lines = lyric_lines(&text);
        if lines.is_empty() {
            return Err("歌词没有可读的 LRC 时间标签".into());
        }
        self.lyrics = Some(Lyrics {
            track: track.clone(),
            lines,
        });
        Ok(())
    }

    pub fn dock_media_line(&self, now: Instant) -> String {
        if let Some(line) = self.current_lyric(now) {
            return line.text.to_owned();
        }
        self.dock_track_label()
    }

    pub fn dock_track_label(&self) -> String {
        let Reading::Active(track) = &self.media.reading else {
            return "当前无可控媒体 · 点按返回图标".into();
        };
        if track.artist.is_empty() {
            compact(&track.title, 72)
        } else {
            format!(
                "{} · {}",
                compact(&track.title, 50),
                compact(&track.artist, 22)
            )
        }
    }

    fn imported_lyrics(&self, current: &media::Track) -> Option<&Lines> {
        let imported = self.lyrics.as_ref()?;
        let track = &imported.track;
        (track.revision == current.revision
            && track.source == current.source
            && track.title == current.title
            && track.artist == current.artist
            && track.album == current.album)
            .then_some(&imported.lines)
    }

    pub fn current_lyric(&self, now: Instant) -> Option<LyricLine<'_>> {
        let Reading::Active(track) = &self.media.reading else {
            return None;
        };
        let position = self.media.position_ms(now)?;
        let lines = self.imported_lyrics(track).or_else(|| {
            self.online_lyrics
                .lines(track, self.media.duration_ms(now)?)
        })?;
        cue_at(
            lines,
            track,
            position,
            self.media.duration_ms(now),
            self.lyric_settings.offset_ms,
            self.lyric_settings.hold_gaps,
        )
    }

    pub fn tick_lyrics(&mut self, now: Instant, dock_media: bool) {
        let reading = match &self.media.reading {
            Reading::Active(track)
                if dock_media
                    && self.lyric_settings.online
                    && self.imported_lyrics(track).is_none() =>
            {
                Some(track)
            }
            _ => None,
        };
        let key = reading.and_then(|track| lyrics::Key::new(track, self.media.duration_ms(now)?));
        self.online_lyrics
            .tick(key, reading.is_some_and(|track| track.status == "播放中"));
    }

    pub fn panel(&self, mode: PanelMode, region: Rect, dpi_scale: f64, now: Instant) -> Panel {
        let mut panel = Panel {
            region,
            mode,
            moving: false,
            paused: self.manual_paused,
            center_clock: mode == PanelMode::Bar
                && self.weather.is_empty()
                && !matches!(&self.media.reading, Reading::Active(_))
                && !self.focus.is_some_and(|focus| focus.active())
                && !self.is_transient(now),
            hovered: None,
            pressed: None,
            progress: self
                .focus
                .filter(|state| state.active())
                .map(FocusState::progress),
            rows: Vec::new(),
        };
        if mode != PanelMode::Expanded {
            return panel;
        }
        use PanelRowRole::*;
        let factor = (region.width() / PANEL_WIDTH).min(dpi_scale);
        let edge = region.left + (region.width() - PANEL_WIDTH * factor) * 0.5;
        let mut row = |x: f64,
                       y: f64,
                       width: f64,
                       height: f64,
                       role,
                       label: String,
                       action: Option<Selection>| {
            let top = region.top + y * dpi_scale;
            let bottom = top + height * dpi_scale;
            if bottom <= region.bottom - 3. * dpi_scale {
                let left = edge + x * factor;
                panel.rows.push(PanelRow {
                    bounds: Rect {
                        left,
                        top,
                        right: left + width * factor,
                        bottom,
                    },
                    label,
                    enabled: action.is_some(),
                    role,
                    action,
                });
            }
        };
        let command = |id| Some(Selection::Command(id));
        let ordered = self.ordered(now);
        if let Some(notice) = ordered.first() {
            row(
                38.,
                57.,
                296.,
                28.,
                Notice,
                compact(&notice.text, 22),
                Some(Selection::Notice(notice.id)),
            );
        } else {
            row(38., 57., 296., 28., Caption, "伴随屏未开启".into(), None);
        }
        row(
            350.,
            57.,
            66.,
            28.,
            Secondary,
            "管理连接".into(),
            command(COMPANION),
        );
        row(
            420.,
            57.,
            48.,
            28.,
            Secondary,
            "整栏".into(),
            command(FULL_BAR),
        );
        row(
            472.,
            57.,
            30.,
            28.,
            Chevron,
            "⌃".into(),
            command(crate::status_bar::Action::Collapse as usize),
        );

        let track = match &self.media.reading {
            Reading::Active(track) => Some(track),
            _ => None,
        };
        let playing = track.is_some_and(|track| track.status == "播放中");
        let music_state = match track {
            Some(_) if playing => "正在播放",
            Some(track) => track.status,
            None => "等待播放器",
        };
        row(38., 93., 240., 16., Caption, music_state.into(), None);
        row(
            38.,
            115.,
            240.,
            25.,
            Track,
            track.map_or_else(|| "等待播放".into(), |track| compact(&track.title, 23)),
            None,
        );
        row(
            38.,
            142.,
            240.,
            18.,
            Status,
            track.map_or_else(String::new, |track| compact(&track.artist, 24)),
            None,
        );
        for (i, (symbol, fallback)) in [
            ("previous", media::Command::Previous),
            (
                if playing { "pause" } else { "play" },
                media::Command::Toggle,
            ),
            ("next", media::Command::Next),
        ]
        .into_iter()
        .enumerate()
        {
            let control = track.and_then(|track| track.controls[i].map(|cmd| (track, cmd)));
            row(
                38. + i as f64 * 49.,
                171.,
                40.,
                30.,
                Transport(symbol),
                control.map_or(fallback, |(_, cmd)| cmd).label().into(),
                control
                    .filter(|_| !self.media.active_request())
                    .map(|(track, cmd)| Selection::Media(track.clone(), cmd)),
            );
        }

        let focus = self.focus;
        let focus_cmd = |id| focus.map(|_| Selection::Command(id));
        row(
            325.,
            93.,
            177.,
            16.,
            Caption,
            format!("{}时间", focus.map_or("专注", FocusState::name)),
            None,
        );
        row(
            325.,
            108.,
            177.,
            36.,
            Clock,
            focus.map_or_else(|| "--:--".into(), FocusState::clock),
            None,
        );
        row(
            325.,
            145.,
            177.,
            18.,
            Status,
            focus.map_or_else(|| "专注组件尚未就绪".into(), FocusState::state),
            None,
        );
        row(
            325.,
            171.,
            71.,
            30.,
            Control,
            focus.map_or("开始", FocusState::toggle).into(),
            focus_cmd(FOCUS_TOGGLE),
        );
        row(
            405.,
            171.,
            71.,
            30.,
            Control,
            focus.map_or("重置", FocusState::reset).into(),
            focus_cmd(FOCUS_RESET),
        );
        row(
            38.,
            219.,
            88.,
            30.,
            Secondary,
            "开始 25 分钟".into(),
            focus_cmd(FOCUS_AGAIN),
        );
        row(
            133.,
            219.,
            82.,
            30.,
            Secondary,
            "休息 5 分钟".into(),
            focus_cmd(FOCUS_BREAK),
        );
        if let Some(state) = focus.filter(|f| f.completed > 0) {
            row(
                330.,
                219.,
                172.,
                30.,
                Detail,
                format!("累计 {} 轮专注", state.completed),
                None,
            );
        }
        let (summary, source) = if self.weather.is_empty() {
            ("天气尚未更新".into(), "点击查看天气设置".into())
        } else {
            (self.weather.clone(), self.weather_meta.clone())
        };
        row(
            38.,
            258.,
            210.,
            28.,
            Weather,
            compact(&summary, 17),
            command(6),
        );
        row(
            248.,
            258.,
            254.,
            28.,
            Detail,
            compact(&source, 30),
            command(6),
        );
        if let Some(notice) = ordered.get(1) {
            row(
                38.,
                286.,
                464.,
                21.,
                Notice,
                compact(&notice.text, 36),
                Some(Selection::Notice(notice.id)),
            );
        }
        panel
    }

    pub fn panel_choice(
        &mut self,
        pressed: &PanelRow,
        released: &PanelRow,
    ) -> Result<Option<usize>> {
        if pressed.action != released.action {
            return Ok(None);
        }
        let Some(selection) = &released.action else {
            return Ok(None);
        };
        self.choose(selection)
    }
    fn notify(
        &mut self,
        now: Instant,
        source: Source,
        priority: Priority,
        text: String,
        attention: Option<Attention>,
    ) {
        self.notices.retain(|notice| notice.expires > now);
        if let Some(index) = self
            .notices
            .iter()
            .position(|notice| notice.source == source)
        {
            let existing = &self.notices[index];
            if existing.priority > priority || existing.text == text {
                return;
            }
            self.notices.remove(index);
        }
        if self.notices.len() == CAPACITY {
            let Some((index, oldest_lowest)) = self
                .notices
                .iter()
                .enumerate()
                .min_by_key(|(_, value)| (value.priority, value.id))
            else {
                return;
            };
            if oldest_lowest.priority >= priority {
                return;
            }
            self.notices.remove(index);
        }
        self.next_id += 1;
        let lifetime = match priority {
            Priority::Ambient => Duration::from_secs(3),
            Priority::Result => Duration::from_secs(6),
            Priority::Important => Duration::from_secs(18),
        };
        self.notices.push_back(Notice {
            id: self.next_id,
            source,
            priority,
            text,
            expires: now + lifetime,
            attention,
        });
    }

    fn ordered(&self, now: Instant) -> Vec<&Notice> {
        let mut values: Vec<_> = self
            .notices
            .iter()
            .filter(|notice| notice.expires > now)
            .collect();
        values.sort_by_key(|notice| (std::cmp::Reverse(notice.priority), notice.id));
        values
    }

    fn take(&mut self, id: u64, now: Instant) -> Option<Notice> {
        let position = self
            .notices
            .iter()
            .position(|notice| notice.id == id && notice.expires > now)?;
        self.notices.remove(position)
    }

    pub fn receipt(&mut self, key: &str, label: &str, succeeded: bool) {
        let state = if succeeded {
            "已提交启动"
        } else {
            "启动失败"
        };
        let source = Source::App(key.to_owned());
        self.notices.retain(|notice| notice.source != source);
        self.notify(
            Instant::now(),
            source,
            if succeeded {
                Priority::Result
            } else {
                Priority::Important
            },
            format!("{label} · {state}"),
            None,
        );
    }

    pub fn begin_launch(&mut self, action: Action, process: Child) {
        let now = Instant::now();
        let key = Source::App(action.key().to_owned());
        self.notices.retain(|notice| notice.source != key);
        if let Some(old) = self
            .launches
            .iter_mut()
            .find(|pending| pending.action == action)
        {
            old.process = process;
            old.deadline = now + Duration::from_secs(6);
        } else {
            self.launches.push(Launch {
                action,
                process,
                deadline: now + Duration::from_secs(6),
            });
        }
        self.notify(
            now,
            key,
            Priority::Result,
            format!("正在打开 {}", action.label()),
            None,
        );
    }

    pub fn attention(&mut self, hwnd: HWND) {
        let mut pid = 0;
        if unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) } == 0
            || pid == std::process::id()
            || unsafe { !IsWindowVisible(hwnd).as_bool() || GetForegroundWindow() == hwnd }
        {
            return;
        }
        let Some(identity) = Identity::of(hwnd) else {
            return;
        };
        let app = apps::process_name(hwnd).unwrap_or_else(|| "应用窗口".into());
        self.notify(
            Instant::now(),
            Source::Window(hwnd.0 as isize),
            Priority::Important,
            format!("{app} 需要你查看"),
            Some(Attention { hwnd, identity }),
        );
    }

    pub fn clear_attention(&mut self, hwnd: HWND) {
        self.notices
            .retain(|notice| notice.source != Source::Window(hwnd.0 as isize));
    }

    fn launches(&mut self, now: Instant) {
        if self.launches.is_empty() || self.next_launch_poll.is_some_and(|next| now < next) {
            return;
        }
        self.next_launch_poll = Some(now + Duration::from_millis(240));
        let mut resolved = Vec::new();
        self.launches.retain(|pending| {
            let found = apps::windows(pending.action).into_iter().any(|target| {
                let mut pid = 0;
                unsafe { GetWindowThreadProcessId(target.hwnd, Some(&mut pid)) };
                pid == pending.process.id()
            });
            if found || now >= pending.deadline {
                resolved.push((pending.action, found));
                false
            } else {
                true
            }
        });
        for (action, found) in resolved {
            let suffix = if found {
                "窗口已出现"
            } else {
                "暂未确认窗口"
            };
            self.notify(
                now,
                Source::App(action.key().into()),
                Priority::Result,
                format!("{} · {suffix}", action.label()),
                None,
            );
        }
    }

    pub fn tick(&mut self, now: Instant, observe_devices: bool) {
        self.notices.retain(|notice| notice.expires > now);
        self.launches(now);
        match self.media.tick(now, observe_devices) {
            Some(media::Change::Failure(error)) => {
                self.notify(now, Source::Media, Priority::Result, error.into(), None);
            }
            Some(media::Change::Track(title)) => {
                self.notify(
                    now,
                    Source::Media,
                    Priority::Ambient,
                    format!("正在播放 {title}"),
                    None,
                );
            }
            None => {}
        }
        if observe_devices && self.next_power_poll.is_none_or(|next| now >= next) {
            self.next_power_poll = Some(now + Duration::from_secs(2));
            let mut power = SYSTEM_POWER_STATUS::default();
            if unsafe { GetSystemPowerStatus(&mut power) }.is_ok()
                && power.BatteryFlag & 128 == 0
                && power.ACLineStatus < 2
            {
                let plugged = power.ACLineStatus == 1;
                if self
                    .power
                    .replace(plugged)
                    .is_some_and(|last| last != plugged)
                {
                    let text = if plugged {
                        "已接通电源"
                    } else {
                        "已切换为电池供电"
                    };
                    self.notify(now, Source::Power, Priority::Ambient, text.into(), None);
                }
            }
        }
    }

    pub fn is_transient(&self, now: Instant) -> bool {
        self.notices.iter().any(|notice| notice.expires > now)
    }

    pub fn visual(&self, now: Instant) -> Visual {
        let notice = self
            .notices
            .iter()
            .filter(|notice| notice.expires > now)
            .min_by_key(|notice| (std::cmp::Reverse(notice.priority), notice.id));
        if let Some(notice) = notice {
            let accent = match (&notice.source, notice.priority) {
                (_, Priority::Important) => Accent::Attention,
                (Source::Media, _) => Accent::Music,
                _ => Accent::Notice,
            };
            return Visual {
                text: compact(&notice.text, 26),
                accent,
                notice: Some(notice.id),
            };
        }
        if let Some(focus) = self.focus.filter(|focus| focus.active()) {
            let suffix = if focus.seconds == 0 {
                "结束"
            } else if focus.running {
                "中"
            } else {
                "已暂停"
            };
            return Visual {
                text: format!("{}{}  {}", focus.name(), suffix, focus.clock()),
                accent: Accent::Notice,
                notice: None,
            };
        }
        match &self.media.reading {
            Reading::Active(track) => Visual {
                text: format!("{}  {}", compact(&track.title, 26), track.status),
                accent: Accent::Music,
                notice: None,
            },
            _ => Visual {
                text: if self.weather.is_empty() {
                    "桌面".into()
                } else {
                    self.weather.clone()
                },
                accent: Accent::Quiet,
                notice: None,
            },
        }
    }

    fn choose(&mut self, selection: &Selection) -> Result<Option<usize>> {
        match selection {
            Selection::Media(expected, action) => {
                if !self.media.control(expected.clone(), *action) {
                    self.notify(
                        Instant::now(),
                        Source::Media,
                        Priority::Result,
                        "媒体会话忙，请稍后再试".into(),
                        None,
                    );
                }
            }
            Selection::Notice(id) => {
                if let Some(attention) = self
                    .take(*id, Instant::now())
                    .and_then(|notice| notice.attention)
                {
                    attention.activate()?;
                }
            }
            Selection::Command(command) => return Ok(Some(*command)),
        }
        Ok(None)
    }

    pub fn verify_panel() -> Result<()> {
        let mut fixture = Self::default();
        fixture.focus = Some(FocusState::new(
            &prismglass_widgets::Countdown::new(1500),
            1500,
        ));
        fixture.media.reading = Reading::Active(media::Track {
            revision: 1,
            title: "PrismGlass media fixture".into(),
            artist: "Test".into(),
            album: "Fixture".into(),
            source: "PrismGlass.Validation".into(),
            status: "播放中",
            controls: [
                Some(media::Command::Previous),
                Some(media::Command::Pause),
                None,
            ],
        });
        let now = Instant::now();
        fixture.notify(
            now,
            Source::App("fixture".into()),
            Priority::Important,
            "启动失败".into(),
            None,
        );
        let mut motion = PanelMotion::new(now, 2548.);
        motion.set(PanelMode::Pill);
        motion.tick(now, true);
        motion.press(20.);
        motion.drag(178., now + Duration::from_millis(32), false);
        motion.release(178., now + Duration::from_millis(40));
        let before = motion.geometry(PANEL_WIDTH, PANEL_HEIGHT, 1.);
        if before.0 != PanelMode::Expanded {
            return Err("Island handle did not expand".into());
        }
        motion.set(PanelMode::Pill);
        if motion.geometry(PANEL_WIDTH, PANEL_HEIGHT, 1.).1 != before.1 {
            return Err("Reversing Island motion changed its position immediately".into());
        }
        motion.set(PanelMode::Expanded);
        motion.tick(now + Duration::from_millis(45), true);
        let (mode, region) = motion.geometry(PANEL_WIDTH, PANEL_HEIGHT, 1.);
        let panel = fixture.panel(mode, region, 1., now);
        let actions: Vec<_> = panel
            .rows
            .iter()
            .filter_map(|row| row.action.as_ref())
            .collect();
        if !matches!(
            actions.as_slice(),
            [
                Selection::Notice(_),
                Selection::Command(COMPANION),
                Selection::Command(FULL_BAR),
                Selection::Command(_),
                Selection::Media(_, media::Command::Previous),
                Selection::Media(_, media::Command::Pause),
                Selection::Command(FOCUS_TOGGLE),
                Selection::Command(FOCUS_RESET),
                Selection::Command(FOCUS_AGAIN),
                Selection::Command(FOCUS_BREAK),
                Selection::Command(6),
                Selection::Command(6),
            ]
        ) {
            return Err(
                "Expanded Island has wrong media, focus, reminder or weather hit targets".into(),
            );
        }
        Ok(())
    }
}

pub(crate) fn compact(text: &str, characters: usize) -> String {
    let mut input = text.chars();
    let mut trimmed: String = input.by_ref().take(characters).collect();
    if input.next().is_some() {
        trimmed.push('…');
    }
    trimmed
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Selection {
    Media(media::Track, media::Command),
    Notice(u64),
    Command(usize),
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn island_follows_the_source_sizes_and_reverses_without_a_jump() {
        let now = Instant::now();
        let mut motion = PanelMotion::new(now, 1000.);
        assert_eq!(motion.size, [1000., 42.]);
        motion.set(PanelMode::Pill);
        motion.tick(now, true);
        assert_eq!(motion.size, [272., 48.]);
        motion.set_transient(true);
        motion.tick(now, true);
        assert_eq!(motion.size, [316., 48.]);
        motion.press(10.);
        motion.drag(180., now + Duration::from_millis(16), false);
        let halfway = motion.size;
        assert_eq!(halfway[1], 218.);
        motion.drag(30., now + Duration::from_millis(32), false);
        assert!(motion.size[0] < halfway[0]);
        motion.release(30., now + Duration::from_millis(33));
        assert_eq!(motion.mode(), PanelMode::Pill);
        motion.set(PanelMode::Expanded);
        motion.tick(now + Duration::from_millis(40), true);
        assert_eq!(motion.size, [540., 312.]);
        motion.press(10.);
        motion.release(10., now + Duration::from_millis(45));
        assert_eq!(motion.mode(), PanelMode::Bar);
        assert_eq!(panel_scale(144), 1.25);
        assert_eq!(panel_radius(312., 1.25), 37.5);
    }

    #[test]
    fn imported_lrc_keeps_ordered_timestamps_and_ignores_metadata() {
        let lines = lyric_lines(
            "\u{feff}[ti:测试]\n[01:02.345]收尾\n[00:00.00][00:03.50]开场\n[00:99.00]不合法\n[00:03.00]过渡",
        );
        assert_eq!(
            lines,
            vec![
                (0, "开场".into()),
                (3000, "过渡".into()),
                (3500, "开场".into()),
                (62345, "收尾".into())
            ]
        );
        assert_eq!(lines.partition_point(|(stamp, _)| *stamp <= 3200), 2);
    }

    #[test]
    fn timing_offsets_and_blank_lrc_cues_match_the_desktop_dock() {
        let lines = lyric_lines(
            "[offset:+250]\n[00:02.250]歌<00:02.750>词\n[00:02:250]翻译\n[00:04.25]\n[00:07.250]下一句",
        );
        assert_eq!(
            lines,
            vec![
                (2000, "歌词 · 翻译".into()),
                (4000, "".into()),
                (7000, "下一句".into())
            ]
        );
        assert!(lyric_lines("[00:01]\n[00:02]").is_empty());
        let track = media::Track {
            revision: 3,
            title: "曲名".into(),
            artist: "歌手".into(),
            album: "专辑".into(),
            source: "fixture".into(),
            status: "播放中",
            controls: [None; 3],
        };
        let at =
            |position, offset, hold| cue_at(&lines, &track, position, Some(9000), offset, hold);
        assert_eq!(
            at(1700, 0, true).unwrap().next.as_deref(),
            Some("前奏 · 歌手")
        );
        let first = at(1990, 200, true).unwrap();
        assert!(!first.gap && first.age_ms == 190 && first.next.is_none());
        let gap = at(4500, 0, true).unwrap();
        assert!(gap.gap && gap.text == "曲名" && gap.next.as_deref() == Some("间奏 · 歌手"));
        assert!(at(4200, 0, false).is_none());
        assert!(at(7100, -200, false).is_none());
        assert_eq!(at(7100, 0, false).unwrap().text, "下一句");
    }

    #[test]
    fn island_panel_model_uses_the_supported_rows_after_reversal() {
        Island::verify_panel().unwrap();
    }

    #[test]
    fn important_reminders_survive_media_and_power_updates_and_can_be_confirmed_once() {
        let now = Instant::now();
        let mut island = Island::default();
        island.notify(
            now,
            Source::Window(12),
            Priority::Important,
            "注意".into(),
            None,
        );
        let attention = island.visual(now).notice.unwrap();
        island.notify(now, Source::Media, Priority::Ambient, "切歌".into(), None);
        island.notify(now, Source::Power, Priority::Ambient, "插电".into(), None);
        island.notify(
            now,
            Source::App("one".into()),
            Priority::Important,
            "启动失败".into(),
            None,
        );
        assert_eq!(island.visual(now).notice, Some(attention));
        assert!(island.take(attention, now).is_some());
        assert!(island.take(attention, now).is_none());
        assert_eq!(island.visual(now).text, "启动失败");
        assert_eq!(
            island.visual(now + Duration::from_secs(19)).accent,
            Accent::Quiet
        );
    }

    #[test]
    fn reminder_queue_is_bounded_and_lower_priority_sources_cannot_evict_important_notices() {
        let now = Instant::now();
        let mut island = Island::default();
        for handle in 0..CAPACITY {
            island.notify(
                now,
                Source::Window(handle as isize),
                Priority::Important,
                handle.to_string(),
                None,
            );
        }
        island.notify(now, Source::Media, Priority::Ambient, "切歌".into(), None);
        island.notify(
            now,
            Source::Window(0),
            Priority::Important,
            "0".into(),
            None,
        );
        assert_eq!(island.notices.len(), CAPACITY);
        assert!(
            island
                .notices
                .iter()
                .all(|notice| notice.priority == Priority::Important)
        );
        assert_eq!(island.ordered(now).first().unwrap().text, "0");
    }

    #[test]
    fn top_bar_paints_sky_astro_and_attention_rim_with_native_graphics() {
        use crate::{graphics::Graphics, startup::Theme};
        let gfx = Graphics::new().unwrap();
        let target = gfx.target(364, 40).unwrap();
        let staging = gfx.capture_buffer(&target).unwrap();
        let visual = Visual {
            text: "应用需要你查看".to_owned(),
            accent: Accent::Attention,
            notice: Some(1),
        };
        let render = |theme, pulse| {
            let mut pixels = Vec::new();
            gfx.draw_top_bar(&target, theme, "18:30", &visual, 1., pulse)
                .unwrap();
            gfx.read_pixels(&target, &staging, &mut pixels).unwrap();
            pixels
        };
        let sky = render(Theme::Sky, 0);
        let astro = render(Theme::Astro, 0);
        let pulse = render(Theme::Astro, 8);
        assert_ne!(sky, astro);
        assert_ne!(astro, pulse);
        assert_eq!(sky[3], 0);
        assert!(sky[(20 * 364 + 250) * 4 + 3] > 100);
        if let Some(folder) = std::env::var_os("PRISMGLASS_ISLAND_PROOF_DIR") {
            let folder = std::path::PathBuf::from(folder);
            std::fs::create_dir_all(&folder).unwrap();
            for (name, pixels) in [("topbar-sky.png", sky), ("topbar-astro.png", astro)] {
                let rgba: Vec<_> = pixels
                    .chunks_exact(4)
                    .flat_map(|pixel| {
                        let alpha = u16::from(pixel[3]);
                        let straight = |channel: u8| {
                            if alpha == 0 {
                                0
                            } else {
                                (u16::from(channel) * 255 / alpha).min(255) as u8
                            }
                        };
                        [
                            straight(pixel[2]),
                            straight(pixel[1]),
                            straight(pixel[0]),
                            pixel[3],
                        ]
                    })
                    .collect();
                let file = std::fs::File::create(folder.join(name)).unwrap();
                let mut encoder = png::Encoder::new(file, 364, 40);
                encoder.set_color(png::ColorType::Rgba);
                encoder.set_depth(png::BitDepth::Eight);
                encoder
                    .write_header()
                    .unwrap()
                    .write_image_data(&rgba)
                    .unwrap();
            }
        }
    }
}
