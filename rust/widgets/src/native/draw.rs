use chrono::{Datelike, NaiveDate};
use windows::Win32::Foundation::SYSTEMTIME;

use super::{
    art::{self, Ink},
    canvas::*,
    manager::Palette,
};
use crate::{
    Daylight, Theme, WidgetKind as Kind,
    model::{Data, month, parse_date},
};

#[derive(Default)]
pub(super) struct Metrics {
    pub(super) cpu: Option<u8>,
    pub(super) memory: Option<u8>,
    pub(super) battery: Option<u8>,
    pub(super) plugged: bool,
    pub(super) rates: Option<(u64, u64)>,
    pub(super) history: Vec<u8>,
}

#[derive(Clone, Default, Eq, PartialEq)]
pub(super) struct Media {
    pub(super) app: String,
    pub(super) album: String,
    pub(super) title: String,
    pub(super) artist: String,
    pub(super) state: Playback,
    pub(super) action: Option<PlaybackAction>,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(super) enum Playback {
    Playing,
    Paused,
    Stopped,
    Ready,
    Changing,
    #[default]
    Unknown,
}

impl Playback {
    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Playing => "正在播放",
            Self::Paused => "已暂停",
            Self::Stopped => "已停止",
            Self::Ready => "就绪",
            Self::Changing => "正在切换",
            Self::Unknown => "状态未提供",
        }
    }
}

#[derive(Clone, Copy, Eq, PartialEq)]
pub(super) enum PlaybackAction {
    Play,
    Pause,
    Toggle,
}

impl Media {
    pub(super) fn same_track(&self, other: &Self) -> bool {
        self.app == other.app
            && self.title == other.title
            && self.artist == other.artist
            && self.album == other.album
    }

    pub(super) fn control(&self) -> Option<&'static str> {
        self.action.map(|action| match (action, self.state) {
            (PlaybackAction::Pause, _) | (PlaybackAction::Toggle, Playback::Playing) => "暂停",
            _ => "播放",
        })
    }
}

pub(super) struct Frame<'a> {
    pub(super) data: &'a Data,
    pub(super) rail: bool,
    pub(super) backdrop: Option<&'a Raster>,
    pub(super) now: u64,
    pub(super) local: SYSTEMTIME,
    pub(super) date: NaiveDate,
    pub(super) offset: i32,
    pub(super) elapsed: f64,
    pub(super) metrics: &'a Metrics,
    pub(super) daylight: Option<&'a Daylight>,
    pub(super) weather: Option<&'a crate::WeatherTile>,
    pub(super) picture: Option<&'a Raster>,
    pub(super) photo_empty: bool,
    pub(super) size: (i32, i32),
    pub(super) moon: (f64, bool),
    pub(super) media: Option<&'a Media>,
    pub(super) volume: Option<u8>,
    pub(super) bonsai_settle: f32,
    pub(super) scene_x: f32,
}

// Use the same decision for the compositor's contrast policy and both
// foreground renderers. Illustrated cards keep their own light lettering.
pub(super) fn uses_theme_ink(kind: Kind) -> bool {
    matches!(
        kind,
        Kind::Folders
            | Kind::Tools
            | Kind::Calendar
            | Kind::YearDots
            | Kind::Battery
            | Kind::System
            | Kind::Clock
            | Kind::DigitalClock
            | Kind::Focus
            | Kind::Music
    )
}

impl Frame<'_> {
    pub(super) fn palette(&self, kind: Kind) -> Option<Palette> {
        (self.backdrop.is_some() && uses_theme_ink(kind)).then(|| Palette::new(self.data.theme))
    }
}

fn card_ink(palette: Option<Palette>) -> Ink {
    palette.map_or(
        Ink {
            title: TEXT,
            detail: MUTED,
            accent: BLUE,
        },
        Ink::from,
    )
}

fn control(c: &Canvas, p: Palette, rect: (f64, f64, f64, f64), radius: f64, selected: bool) {
    let tint = if selected {
        (p.accent(), 39)
    } else {
        p.control_tint()
    };
    c.wash(rect, radius, tint);
    c.round(
        rect,
        radius,
        None,
        Some(if selected {
            mix(p.bg, p.accent(), 0.5)
        } else {
            p.line
        }),
    );
}

// The countdown is still live with reduced motion. Only its decorative
// geometry stops, for both the Direct2D renderer and the GDI fallback.
pub(super) fn scene_seconds(duration: u32, remaining: u64, reduced: bool) -> f64 {
    if reduced {
        0.
    } else {
        f64::from(duration) - remaining as f64 / 1000.
    }
}

pub(super) fn paint(canvas: &Canvas, kind: Kind, frame: &Frame<'_>) {
    paint_card(canvas, kind, frame);
    rail_button(canvas, kind, frame);
}

fn rail_button(canvas: &Canvas, kind: Kind, frame: &Frame<'_>) {
    if frame.rail {
        let x = f64::from(frame.size.0) - 20.;
        canvas.line(
            &[(x - 4., 19.), (x, 23.), (x + 4., 19.)],
            1.5,
            card_ink(frame.palette(kind)).title,
        );
    }
}

fn paint_card(canvas: &Canvas, kind: Kind, frame: &Frame<'_>) {
    if let Some(ink) = art::paint(canvas, kind, frame) {
        match kind {
            Kind::Bonsai | Kind::Tide | Kind::Orrery => {
                return;
            }
            Kind::Clock | Kind::DigitalClock | Kind::Music | Kind::Weather => return,
            Kind::Focus => return focus_labels(canvas, frame, ink),
            Kind::SunPath => return daylight_labels(canvas, frame, ink),
            Kind::Hourglass => return hourglass_labels(canvas, frame, ink),
            _ if kind.photo().is_some() => return,
            _ => {}
        }
    } else {
        background(canvas, frame);
    }
    match kind {
        Kind::Clock => clock(canvas, frame),
        Kind::DigitalClock => digital(canvas, frame),
        Kind::Calendar => calendar(canvas, frame, false),
        Kind::Focus => focus(canvas, frame),
        Kind::Battery => battery(canvas, frame),
        Kind::System => system(canvas, frame),
        Kind::Folders | Kind::Tools => links(canvas, frame, kind),
        Kind::Music => music(canvas, frame),
        Kind::Moon => moon(canvas, frame),
        Kind::BreathingOrb => orb(canvas, frame),
        Kind::Bonsai => bonsai(canvas, frame),
        Kind::Tide => tide(canvas, frame),
        Kind::SunPath => sun(canvas, frame),
        Kind::Orrery => orrery(canvas, frame),
        Kind::Hourglass => hourglass(canvas, frame),
        Kind::YearDots => calendar(canvas, frame, true),
        Kind::Weather => {
            let weather = frame.weather;
            let city = weather.map_or("天气", |data| data.city.as_str());
            canvas.text(19., 18., 210., 15., city, TEXT, false);
            if let Some(data) = weather {
                if let Some(temperature) = data.temperature {
                    canvas.display(
                        (18., 48., 190., 49.),
                        &format!("{temperature:.0}°"),
                        TEXT,
                        false,
                    );
                }
                canvas.text(20., 120., 205., 13., &data.condition, TEXT, false);
            }
            if let Some(data) = weather {
                canvas.text(20., 146., 205., 11., &data.source, MUTED, false);
                canvas.text(20., 165., 205., 10., &data.timed_status(), MUTED, false);
            } else {
                canvas.text(20., 153., 205., 12., "选择城市后读取天气", MUTED, false);
            }
        }
        _ => photo(canvas, frame),
    }
}

fn background(canvas: &Canvas, frame: &Frame<'_>) {
    let (width, height) = frame.size;
    let (width, height) = (f64::from(width), f64::from(height));
    if let Some(image) = frame.backdrop {
        canvas.image(image, (0., 0., width, height), 255);
        return;
    }
    let (start, end) = match frame.data.theme {
        Theme::Sky => ((48, 66, 91), (39, 51, 70)),
        Theme::Astro => ((44, 50, 81), (43, 33, 65)),
    };
    for i in 0..32 {
        canvas.fill(
            0.0,
            height * f64::from(i) / 32.0,
            width,
            height / 32.0 + 1.0,
            mix(start, end, f64::from(i) / 31.0),
        );
    }
    canvas.round(
        (0.5, 0.5, width - 1.0, height - 1.0),
        23.5,
        None,
        Some(mix(start, TEXT, 0.45)),
    );
}

fn local_date(f: &Frame<'_>) -> String {
    format!("{:02}月{:02}日", f.date.month(), f.date.day())
}

pub(super) fn clock_labels(
    c: &art::Renderer,
    kind: Kind,
    f: &Frame<'_>,
    ink: Ink,
) -> windows::core::Result<()> {
    if kind == Kind::DigitalClock {
        c.clock_digits(f.local.wHour, 66., ink.title)?;
        c.clock_digits(f.local.wMinute, 178., ink.title)?;
        return c.text(18., 162., 208., 13., &local_date(f), ink.detail, true);
    }
    for hour in 1..=12 {
        let angle = f64::from(hour) * std::f64::consts::TAU / 12.;
        let (x, y) = position((122., 98.), 65., angle);
        c.text(
            x - 15.,
            y - 10.,
            30.,
            16.,
            &hour.to_string(),
            ink.title,
            true,
        )?;
    }
    Ok(())
}

fn focus_labels(c: &Canvas, f: &Frame<'_>, ink: Ink) {
    let timer = &f.data.focus;
    let left = timer.remaining_ms(f.now);
    let hint = if left == 0 {
        "时间到了，活动一下吧"
    } else if timer.running() && timer.duration() == 300 {
        "休息一下，放松眼睛"
    } else if timer.running() {
        "正在专注，慢慢完成一件事"
    } else if left < u64::from(timer.duration()) * 1000 {
        "已暂停，随时继续"
    } else {
        "给自己一段不被打扰的时间"
    };
    c.text(16., 15., 144., 16., "专注时刻", ink.title, false);
    c.text(
        159.,
        17.,
        48.,
        12.,
        &format!("{} 轮", timer.completed()),
        ink.detail,
        true,
    );
    c.display((15., 35., 214., 45.), &timer.text(f.now), ink.title, false);
    c.text(17., 94., 211., 12., hint, ink.detail, false);
    for (x, min) in [(16., 25), (68., 5)] {
        let ink = if timer.duration() == min * 60 {
            f.palette(Kind::Focus).map_or(WARM, Palette::accent)
        } else {
            ink.detail
        };
        c.text(x, 124., 44., 12., &format!("{min} 分"), ink, false);
    }
    let start = if left == 0 {
        "再来一轮"
    } else {
        timer_action(timer, f.now, "开始")
    };
    c.text(16., 153., 99., 13., start, ink.title, true);
    c.text(129., 153., 99., 13., "重置", ink.title, true);
}

fn daylight_labels(c: &Canvas, f: &Frame<'_>, ink: Ink) {
    let now = f.now as i64;
    let source = f.daylight.filter(|d| d.progress(now).is_some());
    let weather = f.weather.filter(|w| w.ready && !w.expired);
    let city = source
        .map(|d| d.city.as_str())
        .or_else(|| weather.map(|w| w.city.as_str()));
    c.text(
        18.,
        15.,
        160.,
        13.,
        city.unwrap_or("今天的天光"),
        ink.title,
        false,
    );
    if let Some(temp) = weather
        .filter(|w| source.is_none_or(|s| s.city == w.city))
        .and_then(|w| w.temperature)
        .filter(|value| value.is_finite())
    {
        c.display(
            (90., 108., 64., 22.),
            &format!("{temp:.0}°"),
            ink.title,
            true,
        );
    }
    let detail = if let Some(source) = source {
        let rise = source.label(source.sunrise_ms);
        let set = source.label(source.sunset_ms);
        c.text(25., 116., 59., 11., &rise, ink.detail, true);
        c.text(160., 116., 59., 11., &set, ink.detail, true);
        if now < source.sunrise_ms {
            format!("日出 {rise}")
        } else if now < source.sunset_ms {
            let minutes = (source.sunset_ms - now + 59_999) / 60_000;
            format!("日落还有 {}时{}分", minutes / 60, minutes % 60)
        } else {
            "日光已落 · 休息一下".to_owned()
        }
    } else {
        "天气待同步".to_owned()
    };
    c.text(18., 138., 210., 11., &detail, ink.detail, false);
    card_action(c, 17., 210., "天气详情  ›");
}

fn card_action(c: &Canvas, x: f64, width: f64, label: &str) {
    c.round((x, 163., width, 26.), 13., None, Some((113, 133, 158)));
    c.text(x, 168., width, 12., label, TEXT, true);
}

fn hourglass_labels(c: &Canvas, f: &Frame<'_>, ink: Ink) {
    let timer = &f.data.hourglass;
    c.text(18., 16., 108., 13., "留一点专注", ink.title, false);
    let remaining = timer.remaining_ms(f.now);
    if remaining == 0 {
        c.text(18., 58., 103., 26., "时间到", ink.title, false);
    } else {
        c.display((18., 55., 105., 33.), &timer.text(f.now), ink.title, false);
    }
    let detail = if timer.running() {
        "正在计时"
    } else if remaining == 0 {
        "本轮结束"
    } else if remaining < u64::from(timer.duration()) * 1000 {
        "已暂停"
    } else {
        "选择时长，慢慢开始"
    };
    c.text(18., 104., 114., 11., detail, ink.detail, false);
    for (number, minutes) in [5, 15, 25, 50].into_iter().enumerate() {
        let x = 10. + number as f64 * 56.;
        let chosen = timer.duration() == minutes * 60;
        c.text(
            x,
            131.,
            56.,
            12.,
            &format!("{minutes} 分"),
            if chosen { WARM } else { ink.detail },
            true,
        );
        if chosen {
            c.line(&[(x + 12., 150.), (x + 44., 150.)], 1.2, WARM);
        }
    }
    card_action(c, 17., 101., timer_action(timer, f.now, "开始"));
    card_action(c, 126., 101., "重置");
}

pub(super) fn ambient_labels(
    c: &art::Renderer,
    kind: Kind,
    f: &Frame<'_>,
    ink: Ink,
) -> windows::core::Result<()> {
    let (label, primary, secondary, arrow) = match kind {
        Kind::Bonsai => {
            let total = f.data.tasks.len();
            let done = f.data.tasks.iter().filter(|task| task.done).count();
            c.display(
                (18.0, 38.0, 75.0, 50.0),
                &(total - done).to_string(),
                ink.title,
                false,
            )?;
            c.text(19.0, 95.0, 112.0, 12.0, "项待办", ink.detail, false)?;
            if total > 0 {
                c.text(
                    19.0,
                    113.0,
                    112.0,
                    11.0,
                    &format!("已完成 {done} / {total}"),
                    ink.detail,
                    false,
                )?;
            }
            if let Some(next) = f.data.tasks.iter().find(|task| !task.done) {
                c.text(19.0, 134.0, 113.0, 11.0, &next.title, ink.title, false)?;
            }
            ("盆景待办", "待办列表", "＋ 新增", "›")
        }
        Kind::Tide => {
            let timer = &f.data.tide;
            c.display(
                (37.0, 42.0, 170.0, 53.0),
                &timer.text(f.now),
                ink.title,
                true,
            )?;
            let seconds = timer.remaining_ms(f.now).div_ceil(1000);
            let phase = (60 - seconds.min(60)) % 8;
            let breath = if timer.running() {
                if phase < 4 {
                    format!("吸气 · {} 秒", 4 - phase)
                } else {
                    format!("呼气 · {} 秒", 8 - phase)
                }
            } else if seconds == 0 {
                "慢慢回到手边的事".to_owned()
            } else {
                "放松肩膀，跟随潮汐".to_owned()
            };
            c.text(30.0, 137.0, 184.0, 11.0, &breath, ink.detail, true)?;
            (
                "潮汐休息",
                timer_action(timer, f.now, "休息 1 分钟"),
                "重置",
                "",
            )
        }
        _ => {
            let timer = &f.data.focus;
            c.display(
                (18.0, 56.0, 112.0, 34.0),
                &timer.text(f.now),
                ink.title,
                false,
            )?;
            c.text(
                19.0,
                109.0,
                102.0,
                11.0,
                &format!("已完成 {} 轮", timer.completed()),
                ink.detail,
                false,
            )?;
            (
                "星仪专注",
                timer_action(timer, f.now, "开始专注"),
                "重置",
                "",
            )
        }
    };
    c.text(19.0, 16.0, 185.0, 12.0, label, ink.title, false)?;
    c.text(24.0, 168.0, 101.0, 12.0, primary, ink.accent, false)?;
    if !arrow.is_empty() {
        c.text(84.0, 164.0, 22.0, 17.0, arrow, ink.accent, false)?;
    }
    c.text(166.0, 168.0, 60.0, 12.0, secondary, ink.detail, true)?;
    Ok(())
}

fn timer_action<'a>(timer: &crate::Countdown, at: u64, begin: &'a str) -> &'a str {
    if timer.running() {
        "暂停"
    } else if (0..u64::from(timer.duration()) * 1000).contains(&timer.remaining_ms(at))
        && timer.remaining_ms(at) > 0
    {
        "继续"
    } else {
        begin
    }
}

fn curve(a: (f64, f64), b: (f64, f64), c: (f64, f64), d: (f64, f64)) -> Vec<(f64, f64)> {
    (0..=26)
        .map(|n| {
            let t = f64::from(n) / 26.0;
            let s = 1.0 - t;
            (
                s * s * s * a.0 + 3.0 * s * s * t * b.0 + 3.0 * s * t * t * c.0 + t * t * t * d.0,
                s * s * s * a.1 + 3.0 * s * s * t * b.1 + 3.0 * s * t * t * c.1 + t * t * t * d.1,
            )
        })
        .collect()
}

fn position(center: (f64, f64), r: f64, angle: f64) -> (f64, f64) {
    (center.0 + r * angle.sin(), center.1 - r * angle.cos())
}
fn title(c: &Canvas, t: &str, color: Color) {
    c.text(17.0, 14.0, 210.0, 16.0, t, color, false);
}
fn bottom(c: &Canvas, left: &str, right: Option<&str>) {
    c.text(19.0, 168.0, 109.0, 12.0, left, TEXT, false);
    if let Some(right) = right {
        c.text(166.0, 168.0, 60.0, 12.0, right, MUTED, true);
    }
}

fn clock(c: &Canvas, f: &Frame<'_>) {
    let palette = f.palette(Kind::Clock);
    let ink = card_ink(palette);
    let hub = (122.0, 98.0);
    c.ellipse(
        hub,
        (82.0, 82.0),
        None,
        Some(palette.map_or((180, 204, 233), |p| p.muted)),
    );
    for tick in 0..60 {
        let a = f64::from(tick) * std::f64::consts::TAU / 60.0;
        let major = tick % 5 == 0;
        c.line(
            &[
                position(hub, if major { 74.0 } else { 78.0 }, a),
                position(hub, 81.0, a),
            ],
            if major { 1.8 } else { 0.7 },
            if major { ink.title } else { ink.detail },
        );
        if major {
            let (x, y) = position(hub, 65.0, a);
            c.text(
                x - 13.0,
                y - 7.0,
                26.0,
                12.0,
                &if tick == 0 {
                    "12".to_owned()
                } else {
                    (tick / 5).to_string()
                },
                ink.title,
                true,
            );
        }
    }
    let sec = f64::from(f.local.wSecond)
        + if f.data.reduced_motion {
            0.0
        } else {
            f64::from(f.local.wMilliseconds) / 1000.0
        };
    let minute = f64::from(f.local.wMinute) + sec / 60.0;
    let hour = f64::from(f.local.wHour % 12) + minute / 60.0;
    let tau = std::f64::consts::TAU;
    c.line(
        &[hub, position(hub, 37.0, hour * tau / 12.0)],
        4.5,
        ink.title,
    );
    c.line(
        &[hub, position(hub, 56.0, minute * tau / 60.0)],
        2.5,
        ink.title,
    );
    c.line(
        &[
            position(hub, -10.0, sec * tau / 60.0),
            position(hub, 65.0, sec * tau / 60.0),
        ],
        1.1,
        palette.map_or((255, 177, 151), Palette::accent),
    );
    c.ellipse(
        hub,
        (4.0, 4.0),
        Some(palette.map_or(WARM, Palette::accent)),
        Some(ink.title),
    );
}

fn digital(c: &Canvas, f: &Frame<'_>) {
    let ink = card_ink(f.palette(Kind::DigitalClock));
    for (x, value) in [(66., f.local.wHour), (178., f.local.wMinute)] {
        c.text(
            x - 51.,
            42.,
            102.,
            68.,
            &format!("{value:02}"),
            ink.title,
            true,
        );
    }
    for y in [77., 101.] {
        c.ellipse((122., y), (2.4, 2.4), Some(ink.title), None);
    }
    c.text(18., 162., 208., 13., &local_date(f), ink.detail, true);
}

fn calendar(c: &Canvas, f: &Frame<'_>, year: bool) {
    let palette = f.palette(if year { Kind::YearDots } else { Kind::Calendar });
    let ink = card_ink(palette);
    let (first, offset, days) = month(f.date, if year { 0 } else { f.offset });
    let target = f.data.target.as_deref().and_then(parse_date);
    if year {
        c.text(
            18.,
            16.,
            208.,
            11.,
            &format!("{} · 今天", f.date.year()),
            ink.detail,
            false,
        );
        c.display(
            (18., 64., 93., 24.),
            &f.date.format("%m / %d").to_string(),
            ink.title,
            false,
        );
        for column in 0..7 {
            let x = 115.3 + f64::from(column) * 14.95;
            c.line(&[(x, 40.6), (x, 42.6)], 0.65, ink.detail);
        }
    } else {
        c.text(
            41.,
            15.,
            120.,
            16.,
            &format!("{}年{}月", first.year(), first.month()),
            ink.title,
            false,
        );
        c.display((163., 10., 27., 24.), "‹", ink.title, true);
        c.display((190., 10., 27., 24.), "›", ink.title, true);
        for (i, day) in ["一", "二", "三", "四", "五", "六", "日"]
            .iter()
            .enumerate()
        {
            c.text(31. + i as f64 * 26., 44., 26., 12., day, ink.detail, true);
        }
    }
    // Match the 42 Rainmeter cells in WidgetArt.inc and Calendar/Main.ini.
    let (first_x, step, top, row, size, radius, center) = if year {
        (120., 15., 51., 15., 9.3, 7.1, 6.45)
    } else {
        (44., 26., 68., 19., 12., 11., 8.)
    };
    for day in 1..=days {
        let cell = day - 1 + offset;
        let x = first_x + f64::from(cell % 7) * step;
        let y = top + f64::from(cell / 7) * row;
        let stamp = first.with_day(day).unwrap();
        let day_ink = if stamp == f.date {
            if let Some(p) = palette {
                c.ellipse((x, y + center), (radius, radius), Some(p.active), None);
                (255, 255, 255)
            } else if year {
                c.ellipse((x, y + center), (radius, radius), Some(WARM), None);
                (26, 40, 61)
            } else {
                c.ellipse(
                    (x, y + center),
                    (radius, radius),
                    Some((95, 117, 147)),
                    Some((230, 245, 255)),
                );
                ink.title
            }
        } else if year && stamp < f.date {
            ink.detail
        } else {
            ink.title
        };
        if year && Some(stamp) == target {
            c.ellipse(
                (x, y + 12.8),
                (1.3, 0.91),
                Some(palette.map_or(GREEN, |p| {
                    if stamp == f.date {
                        (255, 255, 255)
                    } else {
                        p.success()
                    }
                })),
                None,
            );
        }
        c.text(
            x - step * 0.5,
            y,
            step,
            size,
            &day.to_string(),
            day_ink,
            true,
        );
    }
    if year {
        let mut caption = match target {
            Some(d) if d == f.date => "就是今天".to_owned(),
            Some(d) if d > f.date => format!("还有 {} 天", (d - f.date).num_days()),
            Some(d) => format!("已过 {} 天", (f.date - d).num_days()),
            None => "记住一个值得期待的日子".to_owned(),
        };
        if target.is_some() && !f.data.target_title.is_empty() {
            caption = format!("{} · {caption}", f.data.target_title);
        }
        c.text(18., 140., 208., 11., &caption, ink.title, false);
        for (x, label) in [(17., "倒数日"), (126., "日历")] {
            if let Some(p) = palette {
                control(c, p, (x, 163., 101., 26.), 13., false);
                c.text(x, 168., 101., 12., label, p.ink, true);
            } else {
                card_action(c, x, 101., label);
            }
        }
    }
}

fn focus(c: &Canvas, f: &Frame<'_>) {
    let timer = &f.data.focus;
    let elapsed = 1. - timer.remaining_ms(f.now) as f64 / f64::from(timer.duration()) / 1000.;
    let palette = f.palette(Kind::Focus);
    let ink = card_ink(palette);
    if let Some(p) = palette {
        c.wash((16., 117., 212., 4.), 2., (p.ink, 40));
    } else {
        c.round((16., 117., 212., 4.), 2., Some((117, 139, 166)), None);
    }
    if elapsed > 0. {
        c.round((16., 117., 212. * elapsed, 4.), 2., Some(ink.accent), None);
    }
    for x in [16., 129.] {
        if let Some(p) = palette {
            control(c, p, (x, 146., 99., 32.), 10., x == 16.);
            continue;
        }
        c.round(
            (x, 146., 99., 32.),
            10.,
            Some((65, 86, 122)),
            Some((129, 152, 182)),
        );
    }
    focus_labels(c, f, ink);
}

fn battery(c: &Canvas, f: &Frame<'_>) {
    let palette = f.palette(Kind::Battery);
    let ink = card_ink(palette);
    let green = palette.map_or(GREEN, Palette::success);
    let low = palette.map_or((242, 142, 131), Palette::danger);
    let outline = if palette.is_some() && f.metrics.battery.is_some_and(|v| v < 20) {
        low
    } else {
        green
    };
    c.text(44.0, 17.0, 162.0, 16.0, "电池", ink.title, false);
    let body = (45., 61., 142., 45.);
    if let Some(p) = palette {
        c.wash(body, 10., p.control_tint());
    }
    c.round(
        body,
        10.,
        palette.is_none().then_some((47, 80, 100)),
        Some(outline),
    );
    c.round((190.0, 76.0, 5.0, 15.0), 2.0, Some(outline), None);
    if let Some(percent) = f.metrics.battery {
        c.round(
            (51.0, 67.0, 130.0 * f64::from(percent) / 100.0, 33.0),
            5.0,
            Some(if percent < 20 { low } else { green }),
            None,
        );
        c.text(
            44.0,
            117.0,
            156.0,
            33.0,
            &format!("{percent}%"),
            ink.title,
            false,
        );
        c.text(
            45.0,
            163.0,
            159.0,
            13.0,
            if f.metrics.plugged {
                "已连接电源"
            } else {
                "使用电池"
            },
            ink.detail,
            false,
        );
    } else {
        c.text(44.0, 126.0, 169.0, 18.0, "未检测到电池", ink.detail, false);
    }
}

fn system(c: &Canvas, f: &Frame<'_>) {
    let palette = f.palette(Kind::System);
    let ink = card_ink(palette);
    let memory = if palette.is_some() && f.data.theme == Theme::Sky {
        (99, 71, 171)
    } else {
        (212, 199, 246)
    };
    title(c, "系统性能", ink.title);
    let format = |value: Option<u8>| value.map_or("—".to_owned(), |v| format!("{v}%"));
    c.text(
        22.0,
        48.0,
        198.0,
        20.0,
        &format!("CPU  {}", format(f.metrics.cpu)),
        ink.title,
        false,
    );
    c.text(
        292.0,
        48.0,
        190.0,
        19.0,
        &format!("内存  {}", format(f.metrics.memory)),
        ink.title,
        false,
    );
    for (x, w, data, color) in [
        (22.0, 230.0, f.metrics.cpu, ink.accent),
        (292.0, 186.0, f.metrics.memory, memory),
    ] {
        if let Some(p) = palette {
            c.wash((x, 79., w, 3.), 1.5, (p.ink, 40));
        } else {
            c.round((x, 79.0, w, 3.0), 1.5, Some((98, 116, 150)), None);
        }
        if let Some(v) = data {
            c.round(
                (x, 79.0, (w * f64::from(v) / 100.0).max(0.2), 3.0),
                1.5,
                Some(color),
                None,
            );
        }
    }
    if let Some(p) = palette {
        c.wash((24., 124., 456., 1.), 0., (p.ink, 48));
    } else {
        c.line(&[(24.0, 124.0), (480.0, 124.0)], 1.0, (101, 119, 149));
    }
    if f.metrics.history.len() > 1 {
        let points: Vec<_> = f
            .metrics
            .history
            .iter()
            .enumerate()
            .map(|(i, v)| {
                (
                    24.0 + i as f64 * 456.0 / (f.metrics.history.len() - 1) as f64,
                    124.0 - f64::from(*v) * 0.34,
                )
            })
            .collect();
        c.line(&points, 1.3, ink.accent);
    }
    let rates = f
        .metrics
        .rates
        .map_or("网络速率  —".to_owned(), |(rx, tx)| {
            let units = |bytes: u64| match bytes {
                0..=1023 => format!("{bytes} B/s"),
                1024..=1_048_575 => format!("{:.1} KiB/s", bytes as f64 / 1024.),
                _ => format!("{:.1} MiB/s", bytes as f64 / 1_048_576.),
            };
            format!("↓ {}     ↑ {}", units(rx), units(tx))
        });
    c.text(22.0, 137.0, 452.0, 12.0, &rates, ink.detail, false);
}

pub(super) fn system_glass(canvas: &Canvas, frame: &Frame<'_>, pixels: &mut [u8]) {
    if art::paint(canvas, Kind::System, frame).is_none() {
        background(canvas, frame);
    }
    unsafe {
        let _ = windows::Win32::Graphics::Gdi::GdiFlush();
    }
    let background = pixels.to_vec();
    system(canvas, frame);
    rail_button(canvas, Kind::System, frame);
    unsafe {
        let _ = windows::Win32::Graphics::Gdi::GdiFlush();
    }
    // GDI draws text and graphs in straight RGB. Keep their coverage over the
    // translucent backing and submit premultiplied BGRA to the compositor.
    let base_alpha = if frame.data.theme == crate::Theme::Sky {
        92u16
    } else {
        116
    };
    for (pixel, base) in pixels.chunks_exact_mut(4).zip(background.chunks_exact(4)) {
        let covered = (0..3)
            .map(|c| {
                u16::from(pixel[c].saturating_sub(base[c])) * 255
                    / (255 - u16::from(base[c])).max(1)
            })
            .max()
            .unwrap_or(0);
        let alpha = base_alpha + (255 - base_alpha) * covered / 255;
        for c in 0..3 {
            // Subtract only the uncovered part of the original opaque glass.
            pixel[c] = (u16::from(pixel[c])
                .saturating_sub(u16::from(base[c]) * (255 - alpha) / 255))
            .min(alpha) as u8;
        }
        pixel[3] = alpha as u8;
    }
}

fn links(c: &Canvas, f: &Frame<'_>, kind: Kind) {
    let palette = f.palette(kind);
    let ink = card_ink(palette);
    let folder = kind == Kind::Folders;
    title(
        c,
        if folder {
            "常用位置"
        } else {
            "随手工具"
        },
        ink.title,
    );
    let (first, second, items) = if folder {
        (
            53.,
            100.,
            [
                ("桌面文件", "\u{e7f4}"),
                ("下载", "\u{e896}"),
                ("文档", "\u{e8a5}"),
                ("全部应用", "\u{e71d}"),
            ],
        )
    } else {
        (
            72.,
            123.,
            [
                ("截图", "\u{e722}"),
                ("剪贴板历史", "\u{e8c8}"),
                ("回收站", "\u{e74d}"),
                ("随手记", "\u{e70f}"),
            ],
        )
    };
    if !folder {
        c.text(16., 42., 208., 12., "常用操作，一点即达", ink.detail, false);
    }
    for (i, (label, icon)) in items.into_iter().enumerate() {
        let x = if i % 2 == 0 { 14. } else { 129. };
        let y = if i < 2 { first } else { second };
        if let Some(p) = palette {
            control(c, p, (x, y, 99., 34.), 10., false);
            c.icon(x + 8., y + 10., icon, ink.accent);
            c.text(x + 31., y + 10., 65., 12., label, ink.title, false);
        } else {
            c.button(x, y, 99., 34., label);
        }
    }
}

fn music(c: &Canvas, f: &Frame<'_>) {
    let palette = f.palette(Kind::Music);
    let ink = card_ink(palette);
    title(c, "当前曲目", ink.title);
    c.round((16.0, 60.0, 50.0, 50.0), 12.0, Some((155, 84, 120)), None);
    if let Some(cover) = f.picture {
        c.image(cover, (18.0, 62.0, 46.0, 46.0), 255);
    } else {
        c.text(16.0, 67.0, 50.0, 27.0, "♫", TEXT, true);
    }
    if let Some(media) = f.media {
        c.text(78.0, 63.0, 149.0, 16.0, &media.title, ink.title, false);
        c.text(78.0, 88.0, 149.0, 12.0, &media.artist, ink.detail, false);
        if let Some(action) = media.control() {
            if let Some(p) = palette {
                control(c, p, (78., 104., 82., 23.), 10., false);
                c.text(78., 108., 82., 12., action, p.ink, true);
            } else {
                c.button(78.0, 104.0, 82.0, 23.0, action);
            }
        }
    } else {
        c.text(78.0, 70.0, 149.0, 14.0, "等待播放", ink.detail, false);
    }
    let volume = f
        .volume
        .map_or_else(|| "声音设置".to_owned(), |v| format!("音量 {v}%"));
    c.text(18.0, 135.0, 117.0, 12.0, &volume, ink.detail, false);
    if f.volume.is_some() {
        c.text(151.0, 128.0, 36.0, 20.0, "−", ink.title, true);
        c.text(194.0, 128.0, 36.0, 20.0, "+", ink.title, true);
    }
}

fn photo(c: &Canvas, f: &Frame<'_>) {
    let (width, height) = (f64::from(f.size.0), f64::from(f.size.1));
    if let Some(image) = f.picture {
        c.fill(0.0, 0.0, width, height, (13, 25, 36));
        c.image(image, (1.0, 1.0, width - 2.0, height - 2.0), 255);
    } else {
        for i in 0..36 {
            c.fill(
                0.0,
                f64::from(i) * 5.5,
                width,
                6.2,
                mix((211, 187, 154), (108, 154, 185), f64::from(i) / 35.0),
            );
        }
        c.ellipse((185.0, 47.0), (26.0, 26.0), Some((255, 230, 184)), None);
        c.ellipse((55.0, 224.0), (160.0, 118.0), Some((57, 120, 126)), None);
        c.ellipse((208.0, 230.0), (145.0, 105.0), Some((32, 70, 79)), None);
    }
    if f.photo_empty {
        c.text(20.0, 163.0, 178.0, 12.0, "＋ 添加照片", TEXT, false);
    }
    c.round(
        (0.75, 0.75, width - 1.5, height - 1.5),
        23.0,
        None,
        Some((107, 146, 154)),
    );
}

fn moon(c: &Canvas, f: &Frame<'_>) {
    for (x, y) in [(42.0, 45.0), (197.0, 65.0), (56.0, 119.0), (180.0, 31.0)] {
        c.ellipse((x, y), (1.1, 1.1), Some(MUTED), None);
    }
    c.ellipse((122.0, 88.0), (64.0, 64.0), None, Some((142, 157, 192)));
    if let Some(image) = f.picture {
        c.image(image, (60.0, 26.0, 124.0, 124.0), 255);
    }
    let (phase, waxing) = f.moon;
    let label = match phase {
        x if x < 0.02 => "新月",
        x if x > 0.98 => "满月",
        x if (0.46..0.54).contains(&x) => {
            if waxing {
                "上弦月"
            } else {
                "下弦月"
            }
        }
        x if x < 0.5 => {
            if waxing {
                "峨眉月"
            } else {
                "残月"
            }
        }
        _ => {
            if waxing {
                "盈凸月"
            } else {
                "亏凸月"
            }
        }
    };
    c.text(
        7.0,
        157.0,
        230.0,
        13.0,
        &format!("{label}  {:.0}%", phase * 100.0),
        TEXT,
        true,
    );
    c.text(
        7.0,
        176.0,
        230.0,
        11.0,
        &format!("{} · 今夜月相", f.date.format("%m / %d")),
        MUTED,
        true,
    );
}

fn orb(c: &Canvas, f: &Frame<'_>) {
    let period = [8.4, 10.5, 12.0][f.data.orb_choice];
    let breath = (1.0 - (f.elapsed * std::f64::consts::TAU / period).cos()) * 0.5;
    let size = 180.0 + breath * 10.0;
    c.ellipse(
        (122.0, 151.0),
        (46.0 + breath * 4.0, 3.5),
        Some((100, 125, 180)),
        None,
    );
    if let Some(image) = f.picture {
        c.image(
            image,
            (122.0 - size / 2.0, 100.0 - size / 2.0, size, size),
            (225.0 + breath * 30.0) as u8,
        );
    }
}

fn sphere(c: &Canvas, x: f64, y: f64, r: f64, color: Color) {
    c.ellipse(
        (x, y),
        (r, r),
        Some(mix(color, (70, 84, 145), 0.31)),
        Some(mix(color, TEXT, 0.42)),
    );
    c.ellipse(
        (x - r * 0.16, y - r * 0.19),
        (r * 0.79, r * 0.72),
        Some(color),
        None,
    );
    c.ellipse(
        (x - r * 0.28, y - r * 0.33),
        (r * 0.23, r * 0.15),
        Some(TEXT),
        None,
    );
}

fn tide(c: &Canvas, f: &Frame<'_>) {
    let timer = &f.data.tide;
    let remaining = timer.remaining_ms(f.now);
    let phase = scene_seconds(60, remaining, f.data.reduced_motion);
    for i in 0..4 {
        let shift = f64::from(i) * 13.2;
        let wobble = (phase * std::f64::consts::PI / 4.0 + f64::from(i) * 0.45).sin() * 10.0;
        let top = curve(
            (38.0, 52.0 + shift),
            (90.0, 17.0 + shift + wobble),
            (144.0, 85.0 + shift - wobble),
            (204.0, 34.0 + shift),
        );
        let under = curve(
            (204.0, 47.0 + shift),
            (144.0, 99.0 + shift - wobble),
            (90.0, 30.0 + shift + wobble),
            (38.0, 66.0 + shift),
        );
        let ribbon: Vec<_> = top.iter().chain(&under).copied().collect();
        let edge = if i % 2 == 0 {
            (174, 196, 216)
        } else {
            (190, 184, 220)
        };
        c.polygon(
            &ribbon,
            if i % 2 == 0 {
                (96, 123, 151)
            } else {
                (125, 130, 164)
            },
            None,
        );
        c.line(&top, 1.1, edge);
    }
    c.text(17.0, 15.0, 180.0, 11.0, "给自己一分钟", TEXT, false);
    c.text(37.0, 106.0, 170.0, 29.0, &timer.text(f.now), TEXT, true);
    let breath = if timer.running() {
        if (60 - remaining.min(60_000).div_ceil(1000)) % 8 < 4 {
            "吸气"
        } else {
            "呼气"
        }
    } else {
        "放松肩膀，跟随潮汐"
    };
    c.text(17.0, 142.0, 210.0, 10.0, breath, MUTED, false);
    bottom(
        c,
        if timer.running() {
            "暂停"
        } else {
            "休息 1 分钟"
        },
        Some("重置"),
    );
}

fn sun(c: &Canvas, f: &Frame<'_>) {
    c.projected((24., -8.), (0.8, 0.8), |c| {
        let mut arc = curve((34.0, 137.0), (43.0, 18.0), (201.0, 18.0), (210.0, 137.0));
        arc.push((34.0, 137.0));
        c.polygon(&arc, (88, 111, 157), Some((194, 188, 207)));
        c.ellipse(
            (122.0, 138.0),
            (88.0, 8.0),
            Some((101, 119, 157)),
            Some((165, 177, 204)),
        );
        for i in 0..9 {
            let x = 46.0 + f64::from(i) * 19.0;
            c.line(&[(x, 137.0), (x, 143.0)], 0.8, MUTED);
        }
        if let Some(p) = f.daylight.and_then(|s| s.progress(f.now as i64)) {
            let (x, y) = (
                36.0 + 172.0 * p,
                135.0 - 88.0 * (std::f64::consts::PI * p).sin(),
            );
            c.ellipse((x, y), (30.0, 30.0), Some((153, 145, 161)), None);
            sphere(c, x, y, 12.0, WARM);
        }
    });
    daylight_labels(
        c,
        f,
        Ink {
            title: TEXT,
            detail: MUTED,
            accent: BLUE,
        },
    );
}

fn orrery(c: &Canvas, f: &Frame<'_>) {
    let timer = &f.data.focus;
    let elapsed = scene_seconds(
        timer.duration(),
        timer.remaining_ms(f.now),
        f.data.reduced_motion,
    );
    c.ellipse(
        (169.0, 123.0),
        (42.0, 7.0),
        Some((74, 97, 125)),
        Some((134, 155, 183)),
    );
    c.line(&[(169.0, 119.0), (169.0, 82.0)], 2.3, (210, 185, 149));
    for ring in 1..=3 {
        let r = f64::from(ring);
        let rx = (43.0 + r * 13.0) * 0.73;
        let ry = (20.0 + r * 5.0) * 0.74;
        let (sin, cos) = (-34.0 + r * 21.0).to_radians().sin_cos();
        let orbit = |a: f64| {
            let (y, x) = a.sin_cos();
            (
                169.0 + rx * x * cos - ry * y * sin,
                79.0 + rx * x * sin + ry * y * cos,
            )
        };
        let path: Vec<_> = (0..=60)
            .map(|i| orbit(f64::from(i) * std::f64::consts::TAU / 60.0))
            .collect();
        c.line(
            &path,
            if ring == 2 { 1.2 } else { 0.8 },
            mix((151, 160, 204), TEXT, r / 6.0),
        );
        let period = [60.0, 300.0, f64::from(timer.duration())][ring as usize - 1];
        let (x, y) = orbit(r * 2.15 + elapsed * std::f64::consts::TAU / period);
        sphere(
            c,
            x,
            y,
            4.0 + r,
            [BLUE, (217, 184, 241), WARM][ring as usize - 1],
        );
    }
    sphere(c, 169.0, 79.0, 14.0, WARM);
    c.text(16.0, 15.0, 210.0, 11.0, "只做眼前这一件", MUTED, false);
    c.text(17.0, 65.0, 113.0, 30.0, &timer.text(f.now), TEXT, false);
    c.text(
        17.0,
        142.0,
        210.0,
        11.0,
        &format!("已完成 {} 轮专注", timer.completed()),
        TEXT,
        false,
    );
    bottom(
        c,
        if timer.running() {
            "暂停"
        } else {
            "开始专注"
        },
        Some("重置"),
    );
}

fn hourglass(c: &Canvas, f: &Frame<'_>) {
    c.projected((57., 8.), (0.9, 0.72), |c| {
        let timer = &f.data.hourglass;
        let fraction = (timer.remaining_ms(f.now) as f64 / 1000.0 / f64::from(timer.duration()))
            .clamp(0.0, 1.0);
        let mut shell = curve((81.0, 24.0), (83.0, 61.0), (111.0, 73.0), (117.0, 87.0));
        shell.extend(curve(
            (117.0, 87.0),
            (109.0, 104.0),
            (81.0, 120.0),
            (81.0, 149.0),
        ));
        shell.extend(curve(
            (163.0, 149.0),
            (163.0, 120.0),
            (135.0, 104.0),
            (127.0, 87.0),
        ));
        shell.extend(curve(
            (127.0, 87.0),
            (132.0, 73.0),
            (161.0, 61.0),
            (163.0, 24.0),
        ));
        c.polygon(&shell, (88, 108, 154), Some((201, 212, 235)));
        let top = 87.0 - 55.0 * fraction.sqrt();
        let half = ((87.0 - top) * 0.68).clamp(1.0, 30.0);
        if fraction > 0.0 {
            c.polygon(
                &[(122.0 - half, top), (122.0 + half, top), (122.0, 86.0)],
                (228, 186, 137),
                None,
            );
            c.ellipse((122.0, top), (half, 2.0), Some(WARM), None);
        }
        if fraction < 1.0 {
            c.polygon(
                &[
                    (92.0, 145.0),
                    (122.0, 145.0 - 47.0 * (1.0 - fraction)),
                    (152.0, 145.0),
                ],
                (227, 181, 134),
                None,
            );
        }
        if timer.running() {
            for i in 0..4 {
                let phase = (f.elapsed * 1.6 + f64::from(i) * 0.25) % 1.0;
                c.ellipse(
                    (122.0, 89.0 + phase * (51.0 - 32.0 * (1.0 - fraction))),
                    (1.0, 1.8),
                    Some(WARM),
                    None,
                );
            }
        }
        for y in [23.0, 148.0] {
            c.ellipse((122.0, y), (43.0, 4.0), Some((158, 174, 207)), Some(TEXT));
        }
    });
    hourglass_labels(
        c,
        f,
        Ink {
            title: TEXT,
            detail: MUTED,
            accent: BLUE,
        },
    );
}

fn bonsai(c: &Canvas, f: &Frame<'_>) {
    let total = f.data.tasks.len();
    let done = f.data.tasks.iter().filter(|t| t.done).count();
    c.text(
        17.0,
        15.0,
        170.0,
        11.0,
        if done == 0 {
            "手边的事"
        } else {
            "做完一件，轻一点"
        },
        MUTED,
        false,
    );
    if total > 0 {
        c.text(
            182.0,
            34.0,
            50.0,
            11.0,
            &format!("{done} / {total}"),
            MUTED,
            true,
        );
    }
    let leaves = [
        (105.0, 59.0),
        (134.0, 53.0),
        (113.0, 43.0),
        (132.0, 33.0),
        (100.0, 71.0),
        (147.0, 67.0),
        (140.0, 80.0),
        (113.0, 81.0),
        (95.0, 48.0),
        (145.0, 40.0),
        (116.0, 25.0),
        (149.0, 79.0),
    ];
    c.ellipse((122.0, 109.0), (51.0, 7.0), Some((55, 78, 99)), None);
    c.line(
        &curve((119.0, 103.0), (128.0, 86.0), (113.0, 58.0), (127.0, 26.0)),
        2.4,
        (209, 198, 222),
    );
    let count = total.clamp(8, 12);
    for (i, &(x, y)) in leaves.iter().take(count).enumerate() {
        let side = if x < 122.0 { -1.0 } else { 1.0 };
        let rise = if i % 2 == 0 { 8.0 } else { 10.0 };
        c.line(
            &curve(
                (121.0, y + 18.0),
                (124.0 + side * 7.0, y + 13.0),
                (x - side * 4.0, y + 10.0),
                (x, y),
            ),
            1.0,
            (153, 171, 194),
        );
        let warm = total > 0 && i * total < done * count;
        let outward = (x + side * 13.0, y - rise);
        let mut shape = curve(
            (x, y),
            (x + side * 2.0, y - 13.0),
            (x + side * 10.0, y - 15.0),
            outward,
        );
        shape.extend(curve(
            outward,
            (x + side * 17.0, y - 2.0),
            (x + side * 8.0, y + 2.0),
            (x, y),
        ));
        c.polygon(
            &shape,
            if warm { (156, 148, 121) } else { (64, 97, 107) },
            Some(if warm {
                (194, 185, 158)
            } else {
                (120, 157, 163)
            }),
        );
        c.line(
            &[(x, y), (x + side * 11.0, y - rise + 1.0)],
            0.7,
            if warm {
                (194, 190, 162)
            } else {
                (131, 175, 171)
            },
        );
    }
    c.polygon(
        &[(98.0, 98.0), (147.0, 98.0), (142.0, 114.0), (105.0, 114.0)],
        (109, 129, 156),
        Some((170, 188, 211)),
    );
    c.ellipse(
        (122.0, 98.0),
        (25.0, 3.5),
        Some((114, 137, 161)),
        Some((176, 192, 210)),
    );
    let caption = if total == 0 {
        "小小待办".to_owned()
    } else if done == total {
        "都做好了".to_owned()
    } else {
        format!("{} 件待办", total - done)
    };
    c.text(18.0, 119.0, 208.0, 18.0, &caption, TEXT, true);
    let next = f
        .data
        .tasks
        .iter()
        .find(|t| !t.done)
        .map_or("留一点空白给自己", |t| t.title.as_str());
    c.text(17.0, 143.0, 209.0, 11.0, next, MUTED, false);
    bottom(c, "打开待办", Some("新增"));
}
