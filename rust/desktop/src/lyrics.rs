use std::{
    ffi::c_void,
    fs::File,
    io::Read,
    path::Path,
    ptr::null_mut,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
        mpsc::{self, Receiver, TryRecvError},
    },
    thread,
    time::{Duration, Instant},
};

use serde_json::{Value, json};
use windows::{
    Win32::Networking::WinHttp::*,
    core::{HSTRING, PCWSTR, w},
};

use crate::{Result, desktop, island::lyric_lines, island_media::Track};

pub const ONLINE: usize = 24;
pub const FIRST_PRESET: usize = 600;
const MAX_LRC: usize = 512 * 1024;
const MAX_REPLY: usize = 1024 * 1024;
const MAX_QUEUE: usize = 4 * 1024 * 1024;
const QQ_SEARCH: &str = "music.search.SearchCgiService";

pub struct Preset {
    key: &'static str,
    pub label: &'static str,
    pub face: &'static str,
    text: u32,
    accent: u32,
    strength: f32,
    pub entrance_ms: u64,
}

#[derive(Clone, Copy)]
pub enum Motion {
    Float,
    Wave,
    Spring,
    Flip,
    Blur,
    Ripple,
    Stretch,
    Fade,
}

impl Preset {
    pub fn colors(&self) -> ([f32; 4], [f32; 4]) {
        let rgba = |hex: u32, alpha| {
            [
                ((hex >> 16) & 255) as f32 / 255.,
                ((hex >> 8) & 255) as f32 / 255.,
                (hex & 255) as f32 / 255.,
                alpha,
            ]
        };
        (rgba(self.text, 1.), rgba(self.accent, self.strength))
    }

    pub fn secondary(&self) -> [f32; 4] {
        let [r, g, b]: [u8; 3] = match self.key {
            "aurora" => [212, 244, 255],
            "rose" => [234, 219, 255],
            "gold" => [242, 222, 194],
            "ink" => [228, 232, 241],
            "mint" => [214, 238, 229],
            "cinema" => [224, 224, 224],
            _ => [220, 234, 249],
        };
        [
            f32::from(r) / 255.,
            f32::from(g) / 255.,
            f32::from(b) / 255.,
            0.80,
        ]
    }

    pub fn motion(&self) -> Motion {
        match self.key {
            "aurora" => Motion::Wave,
            "rose" => Motion::Spring,
            "gold" => Motion::Flip,
            "ink" => Motion::Blur,
            "mint" => Motion::Ripple,
            "neon" => Motion::Stretch,
            "cinema" => Motion::Fade,
            _ => Motion::Float,
        }
    }
}

pub const PRESETS: [Preset; 8] = [
    Preset {
        key: "ice",
        label: "冰蓝白字",
        face: "Segoe UI Variable Display",
        text: 0xffffff,
        accent: 0x9edfff,
        strength: 0.30,
        entrance_ms: 230,
    },
    Preset {
        key: "aurora",
        label: "极光流彩",
        face: "Segoe UI Variable Display",
        text: 0xedfff8,
        accent: 0x7df0cc,
        strength: 0.45,
        entrance_ms: 390,
    },
    Preset {
        key: "rose",
        label: "玫瑰霓虹",
        face: "Segoe UI Variable Display",
        text: 0xfff0f8,
        accent: 0xff80c8,
        strength: 0.65,
        entrance_ms: 340,
    },
    Preset {
        key: "gold",
        label: "琥珀唱片",
        face: "SimSun",
        text: 0xfff2cb,
        accent: 0xffbc69,
        strength: 0.52,
        entrance_ms: 300,
    },
    Preset {
        key: "ink",
        label: "月白书笺",
        face: "KaiTi",
        text: 0xfffdf4,
        accent: 0xbdd6ff,
        strength: 0.12,
        entrance_ms: 450,
    },
    Preset {
        key: "mint",
        label: "薄荷圆舞",
        face: "YouYuan",
        text: 0xe3ffed,
        accent: 0x81edc5,
        strength: 0.40,
        entrance_ms: 360,
    },
    Preset {
        key: "neon",
        label: "电光轮廓",
        face: "Microsoft YaHei UI",
        text: 0xf3f1ff,
        accent: 0xbd9dff,
        strength: 0.60,
        entrance_ms: 330,
    },
    Preset {
        key: "cinema",
        label: "电影字幕",
        face: "Microsoft YaHei UI",
        text: 0xffffff,
        accent: 0xe0e0e0,
        strength: 0.,
        entrance_ms: 280,
    },
];

#[derive(Clone)]
pub struct Settings {
    pub enabled: bool,
    pub online: bool,
    pub preset: usize,
    pub offset_ms: i64,
    pub hold_gaps: bool,
    pub appearance: Value,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            enabled: false,
            online: false,
            preset: 0,
            offset_ms: 0,
            hold_gaps: true,
            appearance: Value::Null,
        }
    }
}

impl Settings {
    pub fn style(&self) -> Value {
        if self.appearance.is_object() {
            return self.appearance.clone();
        }
        match PRESETS[self.preset].key {
            "aurora" => {
                json!({"color":"#edfff8","accent":"#7df0cc","secondary":"#d4f4ff","texture":"shimmer","effect":"wave","glow":45})
            }
            "rose" => {
                json!({"color":"#fff0f8","accent":"#ff80c8","secondary":"#eadbff","texture":"neon","effect":"spring","glow":65})
            }
            "gold" => {
                json!({"font":"song","color":"#fff2cb","accent":"#ffbc69","secondary":"#f2dec2","texture":"gradient","effect":"flip","spacing":4})
            }
            "ink" => {
                json!({"font":"kai","color":"#fffdf4","accent":"#bdd6ff","secondary":"#e4e8f1","effect":"blur","glow":12,"spacing":5,"weight":500})
            }
            "mint" => {
                json!({"font":"round","color":"#e3ffed","accent":"#81edc5","secondary":"#d6eee5","texture":"gradient","effect":"ripple","glow":40})
            }
            "neon" => {
                json!({"font":"display","color":"#f3f1ff","accent":"#bd9dff","texture":"outline","effect":"stretch","glow":60,"weight":800})
            }
            "cinema" => {
                json!({"font":"hei","fontSize":24,"color":"#ffffff","secondary":"#e0e0e0","effect":"fade","glow":0,"weight":600,"spacing":0})
            }
            _ => json!({}),
        }
    }

    pub fn set_style(&mut self, text: &str) -> Result<()> {
        if text.len() > 2048 {
            return Err("歌词外观数据过大".into());
        }
        let value: Value = serde_json::from_str(text)?;
        let fields = value.as_object().ok_or("歌词外观内容无效")?;
        for (key, v) in fields {
            let choice = |values: &str| {
                v.as_str()
                    .is_some_and(|s| values.split('|').any(|t| t == s))
            };
            let range = |a, b| v.as_i64().is_some_and(|n| (a..=b).contains(&n));
            let valid = match key.as_str() {
                "font" => choice("sans|humanist|hei|song|kai|round|mono|display"),
                "layout" => choice("duo|single|split|stack"),
                "align" => choice("left|center|right"),
                "effect" => choice(
                    "float|spring|fade|flip|slide|zoom|blur|wave|ripple|cascade|stretch|none",
                ),
                "texture" => choice("solid|gradient|shimmer|neon|outline"),
                "widthMode" => choice("adaptive|fixed"),
                "backgroundTheme" => choice("album|wallpaper|transparent|ocean|pine|sand|violet"),
                "color" | "secondary" | "accent" => v.as_str().is_some_and(|s| {
                    s.len() == 7
                        && s.starts_with('#')
                        && s[1..].bytes().all(|c| c.is_ascii_hexdigit())
                }),
                "fontSize" => range(18, 32),
                "weight" => range(400, 900),
                "spacing" => range(-2, 12),
                "intensity" | "glow" | "backgroundOpacity" => range(0, 100),
                "speed" => range(50, 180),
                "width" => range(420, 1200),
                "secondaryOpacity" => range(30, 100),
                "backgroundMotion" => v.is_boolean(),
                _ => false,
            };
            if !valid {
                return Err(format!("无效的歌词外观参数 {key}").into());
            }
        }
        self.preset = match value["effect"].as_str() {
            Some("wave") => 1,
            Some("spring") => 2,
            Some("flip") => 3,
            Some("blur") => 4,
            Some("ripple") => 5,
            Some("stretch") => 6,
            Some("fade") => 7,
            _ => 0,
        };
        self.appearance = value;
        Ok(())
    }

    pub fn load(root: &Path) -> Self {
        let data = File::open(root.join("dock-lyrics.json"))
            .ok()
            .and_then(|file| serde_json::from_reader::<_, Value>(file.take(4096)).ok());
        let Some(data) = data else {
            return Self::default();
        };
        if data["schema"].as_u64() != Some(1) {
            return Self::default();
        }
        let mut settings = Self {
            enabled: data["enabled"] == true,
            online: data["online"].as_bool() == Some(true),
            offset_ms: data["offsetMs"].as_i64().unwrap_or(0).clamp(-5000, 5000),
            hold_gaps: data["holdGaps"] != false,
            appearance: Value::Null,
            preset: data["preset"]
                .as_str()
                .and_then(|key| PRESETS.iter().position(|entry| entry.key == key))
                .unwrap_or(0),
        };
        if data["appearance"].is_object() {
            let _ = settings.set_style(&data["appearance"].to_string());
        }
        settings
    }

    pub fn save(&self, root: &Path) -> Result<()> {
        desktop::save_json(
            &root.join("dock-lyrics.json"),
            &json!({"schema":1, "online":self.online, "preset":PRESETS[self.preset].key,
                "enabled":self.enabled,"offsetMs":self.offset_ms,"holdGaps":self.hold_gaps,"appearance":self.appearance}),
        )
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Key {
    revision: u64,
    source: String,
    title: String,
    artist: String,
    album: String,
    duration_ms: u64,
}

impl Key {
    pub fn new(track: &Track, duration_ms: u64) -> Option<Self> {
        if ![&track.title, &track.artist, &track.album]
            .iter()
            .all(|value| !value.trim().is_empty())
            || !(1000..=3_600_000).contains(&duration_ms)
        {
            return None;
        }
        Some(Self {
            revision: track.revision,
            source: track.source.clone(),
            title: track.title.clone(),
            artist: track.artist.clone(),
            album: track.album.clone(),
            duration_ms,
        })
    }

    pub fn matches(&self, track: &Track) -> bool {
        self.revision == track.revision
            && self.source == track.source
            && self.title == track.title
            && self.artist == track.artist
            && self.album == track.album
    }
}

pub type Lines = Vec<(u64, String)>;

#[derive(Default)]
pub struct Online {
    key: Option<Key>,
    generation: Arc<AtomicU64>,
    pending: Option<Receiver<(u64, Option<Lines>)>>,
    tried: bool,
    loaded: Option<Lines>,
}

impl Online {
    pub fn stop(&mut self) {
        self.set_key(None);
    }

    fn set_key(&mut self, key: Option<Key>) {
        if self.key != key {
            self.generation.fetch_add(1, Ordering::AcqRel);
            self.key = key;
            self.tried = false;
            self.loaded = None;
        }
    }

    pub fn tick(&mut self, key: Option<Key>, playing: bool) {
        self.set_key(key);
        if let Some(reply) = &self.pending {
            match reply.try_recv() {
                Ok((generation, lines)) => {
                    self.pending.take();
                    if self.generation.load(Ordering::Acquire) == generation {
                        self.loaded = lines;
                    }
                }
                Err(TryRecvError::Disconnected) => {
                    self.pending.take();
                }
                Err(TryRecvError::Empty) => return,
            }
        }
        let Some(key) = self
            .key
            .as_ref()
            .filter(|_| playing && !self.tried)
            .cloned()
        else {
            return;
        };
        self.tried = true;
        let generation = self.generation.clone();
        let current = generation.load(Ordering::Acquire);
        let (send, receive) = mpsc::sync_channel(1);
        if thread::Builder::new()
            .name("PrismGlass lyric matching".into())
            .spawn(move || {
                let authorized = || generation.load(Ordering::Acquire) == current;
                let deadline = Instant::now() + Duration::from_secs(12);
                let lines = lookup(
                    &key,
                    |request| {
                        authorized()
                            .then(|| get_reply(request, deadline, &authorized))
                            .flatten()
                    },
                    || authorized().then(read_queue).flatten(),
                );
                let _ = send.send((current, lines));
            })
            .is_ok()
        {
            self.pending = Some(receive);
        }
    }

    pub fn lines(&self, track: &Track, duration_ms: u64) -> Option<&Lines> {
        (self
            .key
            .as_ref()
            .is_some_and(|key| key.matches(track) && key.duration_ms == duration_ms))
        .then_some(self.loaded.as_ref())
        .flatten()
    }
}

impl Drop for Online {
    fn drop(&mut self) {
        self.generation.fetch_add(1, Ordering::Release);
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Provider {
    Lrclib,
    QqMusic,
    QqLyrics,
    NetEase,
}

struct Request {
    provider: Provider,
    path: String,
    json: Option<Value>,
}

fn read_queue() -> Option<Value> {
    let local = std::env::var_os("LOCALAPPDATA")?;
    let path = Path::new(&local).join("Netease/CloudMusic/webdata/file/playingList");
    let mut bytes = Vec::new();
    File::open(path)
        .ok()?
        .take((MAX_QUEUE + 1) as u64)
        .read_to_end(&mut bytes)
        .ok()?;
    if bytes.len() > MAX_QUEUE {
        return None;
    }
    serde_json::from_slice(bytes.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(&bytes)).ok()
}

fn html_text(text: &str) -> String {
    let mut decoded = String::with_capacity(text.len());
    let mut rest = text;
    while let Some((prefix, suffix)) = rest.split_once('&') {
        decoded.push_str(prefix);
        rest = suffix;
        let entity = suffix.find(';').filter(|length| *length <= 12);
        let Some(index) = entity else {
            decoded.push('&');
            continue;
        };
        let name = &suffix[..index];
        let value = match name {
            "amp" => Some('&'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "nbsp" => Some(' '),
            _ => name
                .strip_prefix("#x")
                .and_then(|hex| u32::from_str_radix(hex, 16).ok())
                .or_else(|| {
                    name.strip_prefix('#')
                        .and_then(|number| number.parse().ok())
                })
                .and_then(char::from_u32),
        };
        if let Some(value) = value {
            decoded.push(value);
            rest = &suffix[index + 1..];
        } else {
            decoded.push('&');
        }
    }
    decoded.push_str(rest);
    decoded
}

fn normalized(text: &str) -> String {
    html_text(text)
        .split_whitespace()
        .map(str::to_lowercase)
        .collect::<Vec<_>>()
        .join(" ")
}

fn named(value: &Value, key: &str) -> bool {
    value
        .as_str()
        .is_some_and(|name| !name.trim().is_empty() && normalized(name) == normalized(key))
}

fn number(value: &Value) -> Option<f64> {
    value
        .as_f64()
        .or_else(|| value.as_str()?.parse().ok())
        .filter(|value| value.is_finite() && *value > 0.)
}

fn matches_duration(value_ms: Option<f64>, key: &Key) -> bool {
    value_ms.is_some_and(|ms| (ms - key.duration_ms as f64).abs() <= 1000.)
}

fn confirmed_lines(text: &str, key: &Key) -> Option<Lines> {
    if text.len() > MAX_LRC {
        return None;
    }
    let lines = lyric_lines(text);
    (!lines.is_empty() && lines.last()?.0 <= key.duration_ms + 1000).then_some(lines)
}

fn array(value: &Value) -> &[Value] {
    value.as_array().map_or(&[], Vec::as_slice)
}

fn same_artists(artists: &[Value], expected: &str) -> bool {
    if artists.is_empty() || artists.len() > 8 {
        return false;
    }
    let expected = normalized(expected);
    let mut signatures = vec![Vec::new()];
    for artist in artists {
        let names: Vec<_> = ["name", "title"]
            .into_iter()
            .filter_map(|field| artist[field].as_str())
            .filter(|name| !name.trim().is_empty())
            .collect();
        if names.is_empty() {
            return false;
        }
        signatures = signatures
            .into_iter()
            .flat_map(|parts| {
                names.iter().map(move |name| {
                    let mut next = parts.clone();
                    next.push(*name);
                    next
                })
            })
            .collect();
    }
    signatures.into_iter().any(|parts| {
        [" / ", "/", "、", ", ", " & ", "; ", "；"]
            .into_iter()
            .any(|delimiter| normalized(&parts.join(delimiter)) == expected)
    })
}

fn cloudmusic_id(queue: &Value, key: &Key) -> Option<u64> {
    let mut id = None;
    for entry in array(&queue["list"]) {
        let track = &entry["track"];
        let artists = track
            .get("artists")
            .or_else(|| track.get("ar"))
            .unwrap_or(&Value::Null);
        if !named(&track["name"], &key.title)
            || (!named(&track["album"]["name"], &key.album)
                && !named(&track["al"]["name"], &key.album))
            || !same_artists(array(artists), &key.artist)
            || !matches_duration(
                number(&track["duration"]).or_else(|| number(&track["dt"])),
                key,
            )
        {
            continue;
        }
        let selected = track["id"]
            .as_u64()
            .or_else(|| track["id"].as_str()?.parse().ok())?;
        if selected == 0 || id.is_some_and(|previous| previous != selected) {
            return None;
        }
        id = Some(selected);
    }
    id
}

fn qq_version(value: &Value, key: &Key) -> bool {
    let name = if value["title"]
        .as_str()
        .is_some_and(|title| !title.trim().is_empty())
    {
        &value["title"]
    } else {
        &value["name"]
    };
    named(name, &key.title)
        && (named(&value["album"]["name"], &key.album)
            || named(&value["album"]["title"], &key.album))
        && matches_duration(
            number(&value["interval"]).map(|seconds| seconds * 1000.),
            key,
        )
}

fn qq_candidates(list: &[Value], key: &Key, depth: u8, mids: &mut Vec<String>) {
    for item in list {
        if let Some(mid) = item["mid"].as_str() {
            if mid.len() == 14
                && mid.bytes().all(|byte| byte.is_ascii_alphanumeric())
                && qq_version(item, key)
                && !mids.iter().any(|prior| prior == mid)
            {
                mids.push(mid.into());
            }
        }
        if depth < 4 && mids.len() <= 5 {
            qq_candidates(array(&item["grp"]), key, depth + 1, mids);
        }
        if mids.len() > 5 {
            break;
        }
    }
}

fn qq_lookup(key: &Key, mut request: impl FnMut(Request) -> Option<Value>) -> Option<Lines> {
    let post = |data| Request {
        provider: Provider::QqMusic,
        path: "/cgi-bin/musicu.fcg".into(),
        json: Some(data),
    };
    let reply = request(post(json!({(QQ_SEARCH): {
        "module":QQ_SEARCH, "method":"DoSearchForQQMusicDesktop",
        "param":{"search_type":0, "query":format!("{} {}",key.title,key.artist), "page_num":1, "num_per_page":50}
    }})))?;
    let search = &reply[QQ_SEARCH];
    if reply["code"].as_u64() != Some(0) || search["code"].as_u64() != Some(0) {
        return None;
    }
    let mut mids = Vec::new();
    qq_candidates(
        array(&search["data"]["body"]["song"]["list"]),
        key,
        0,
        &mut mids,
    );
    if mids.len() > 5 {
        return None;
    }
    let mut exact = None;
    for mid in mids {
        let reply = request(post(json!({"detail":{
            "module":"music.pf_song_detail_svr","method":"get_song_detail_yqq",
            "param":{"song_mid":mid,"song_type":0,"song_id":""}
        }})))?;
        let detail = &reply["detail"];
        let track = &detail["data"]["track_info"];
        if reply["code"].as_u64() != Some(0)
            || detail["code"].as_u64() != Some(0)
            || track["mid"].as_str() != Some(&mid)
        {
            return None;
        }
        if qq_version(track, key) && same_artists(array(&track["singer"]), &key.artist) {
            if exact.is_some() {
                return None;
            }
            exact = Some(mid);
        }
    }
    let mid = exact?;
    let lyric = request(Request {
        provider: Provider::QqLyrics,
        path: format!(
            "/lyric/fcgi-bin/fcg_query_lyric_new.fcg?songmid={mid}&g_tk=5381&format=json&inCharset=utf8&outCharset=utf-8&nobase64=1"
        ),
        json: None,
    })?;
    if lyric["code"].as_u64() != Some(0) || lyric["retcode"].as_u64() != Some(0) {
        return None;
    }
    confirmed_lines(&html_text(lyric["lyric"].as_str()?), key)
}

fn escape_query(value: &str) -> String {
    use std::fmt::Write;
    let mut form = String::new();
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric() || b"-._~".contains(&byte) {
            form.push(char::from(byte));
        } else {
            let _ = write!(&mut form, "%{byte:02X}");
        }
    }
    form
}

fn lookup(
    key: &Key,
    mut request: impl FnMut(Request) -> Option<Value>,
    queue: impl FnOnce() -> Option<Value>,
) -> Option<Lines> {
    let basename = key.source.rsplit(['\\', '/']).next()?;
    if basename.eq_ignore_ascii_case("QQMusic.exe") {
        return qq_lookup(key, request);
    }
    if basename.to_ascii_lowercase().contains("cloudmusic") {
        if let Some(id) = queue().and_then(|value| cloudmusic_id(&value, key)) {
            if let Some(lines) = request(Request {
                provider: Provider::NetEase,
                path: format!("/api/song/lyric?id={id}&lv=1&kv=0&tv=0"),
                json: None,
            })
            .and_then(|value| {
                (value["code"].as_u64() == Some(200)).then_some(())?;
                confirmed_lines(value["lrc"]["lyric"].as_str()?, key)
            }) {
                return Some(lines);
            }
        }
    }
    let record = request(Request {
        provider: Provider::Lrclib,
        path: format!(
            "/api/get?track_name={}&artist_name={}&album_name={}&duration={}",
            escape_query(&key.title),
            escape_query(&key.artist),
            escape_query(&key.album),
            (key.duration_ms + 500) / 1000,
        ),
        json: None,
    })?;
    if !named(&record["trackName"], &key.title)
        || !named(&record["artistName"], &key.artist)
        || !named(&record["albumName"], &key.album)
        || !matches_duration(
            number(&record["duration"]).map(|seconds| seconds * 1000.),
            key,
        )
    {
        return None;
    }
    confirmed_lines(record["syncedLyrics"].as_str()?, key)
}

struct Handle(*mut c_void);
impl Handle {
    fn owned(handle: *mut c_void) -> Result<Self> {
        if handle.is_null() {
            return Err(windows::core::Error::from_win32().into());
        }
        Ok(Self(handle))
    }

    fn remaining(&self, deadline: Instant) -> Result<()> {
        let remaining = deadline
            .saturating_duration_since(Instant::now())
            .as_millis() as i32;
        if remaining <= 0 {
            return Err("歌词请求已超时".into());
        }
        let timeout = remaining.min(3500);
        unsafe {
            WinHttpSetTimeouts(self.0, timeout, timeout, timeout, timeout)?;
        }
        Ok(())
    }

    fn option(&self, key: u32, value: u32) -> Result<()> {
        unsafe {
            WinHttpSetOption(Some(self.0), key, Some(&value.to_ne_bytes()))?;
        }
        Ok(())
    }
}
impl Drop for Handle {
    fn drop(&mut self) {
        unsafe {
            let _ = WinHttpCloseHandle(self.0);
        }
    }
}

fn get_reply(request: Request, deadline: Instant, authorized: &impl Fn() -> bool) -> Option<Value> {
    let (host, referrer) = match request.provider {
        Provider::Lrclib => (w!("lrclib.net"), PCWSTR::null()),
        Provider::QqMusic => (w!("u.y.qq.com"), w!("https://y.qq.com/")),
        Provider::QqLyrics => (w!("c.y.qq.com"), w!("https://y.qq.com/")),
        Provider::NetEase => (w!("music.163.com"), PCWSTR::null()),
    };
    let body = request
        .json
        .map(|json| serde_json::to_vec(&json))
        .transpose()
        .ok()?;
    let verb = if body.is_some() {
        w!("POST")
    } else {
        w!("GET")
    };
    let headers = if body.is_some() {
        "Accept: application/json\r\nContent-Type: application/json; charset=utf-8\r\n"
    } else {
        "Accept: application/json\r\n"
    };
    let headers: Vec<_> = headers.encode_utf16().collect();
    let path = HSTRING::from(request.path);
    unsafe {
        let session = Handle::owned(WinHttpOpen(
            w!("PrismGlass Desktop lyrics"),
            WINHTTP_ACCESS_TYPE_NO_PROXY,
            PCWSTR::null(),
            PCWSTR::null(),
            0,
        ))
        .ok()?;
        session.option(WINHTTP_OPTION_CONNECT_RETRIES, 1).ok()?;
        session.remaining(deadline).ok()?;
        let connection = Handle::owned(WinHttpConnect(session.0, host, 443, 0)).ok()?;
        let request = Handle::owned(WinHttpOpenRequest(
            connection.0,
            verb,
            &path,
            PCWSTR::null(),
            referrer,
            std::ptr::null(),
            WINHTTP_FLAG_SECURE | WINHTTP_FLAG_ESCAPE_DISABLE,
        ))
        .ok()?;
        request
            .option(
                WINHTTP_OPTION_DISABLE_FEATURE,
                WINHTTP_DISABLE_AUTHENTICATION
                    | WINHTTP_DISABLE_COOKIES
                    | WINHTTP_DISABLE_REDIRECTS,
            )
            .ok()?;
        request.remaining(deadline).ok()?;
        let size = body.as_ref().map_or(0, |body| body.len() as u32);
        if !authorized() {
            return None;
        }
        WinHttpSendRequest(
            request.0,
            Some(&headers),
            body.as_ref().map(|body| body.as_ptr().cast()),
            size,
            size,
            0,
        )
        .ok()?;
        request.remaining(deadline).ok()?;
        WinHttpReceiveResponse(request.0, null_mut()).ok()?;
        let mut status = 0u32;
        let mut length = size_of_val(&status) as u32;
        WinHttpQueryHeaders(
            request.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            PCWSTR::null(),
            Some((&mut status as *mut u32).cast()),
            &mut length,
            null_mut(),
        )
        .ok()?;
        if status != 200 {
            return None;
        }
        let mut bytes = Vec::new();
        let mut scratch = [0; 8192];
        loop {
            if !authorized() {
                return None;
            }
            request.remaining(deadline).ok()?;
            let limit = (MAX_REPLY + 1 - bytes.len()).min(scratch.len()) as u32;
            let mut read = 0u32;
            WinHttpReadData(request.0, scratch.as_mut_ptr().cast(), limit, &mut read).ok()?;
            if read == 0 {
                break;
            }
            bytes.extend_from_slice(scratch.get(..read as usize)?);
            if bytes.len() > MAX_REPLY {
                return None;
            }
        }
        serde_json::from_slice(&bytes).ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn song(source: &str) -> Track {
        Track {
            revision: 9,
            source: source.into(),
            title: "甲 & 乙".into(),
            artist: "甲 / 乙".into(),
            album: "原版".into(),
            status: "播放中",
            controls: [None; 3],
        }
    }

    #[test]
    fn consent_and_all_eight_styles_persist_in_preview_settings() -> Result<()> {
        let private = tempfile::tempdir()?;
        assert!(!Settings::load(private.path()).online);
        for (preset, style) in PRESETS.iter().enumerate() {
            Settings {
                online: false,
                preset,
                ..Default::default()
            }
            .save(private.path())?;
            let restored = Settings::load(private.path());
            assert_eq!(restored.preset, preset);
            assert!(!restored.online);
            assert_ne!(style.colors().0, style.colors().1);
        }
        Settings {
            online: true,
            preset: 4,
            ..Default::default()
        }
        .save(private.path())?;
        assert!(Settings::load(private.path()).online);
        Ok(())
    }

    #[test]
    fn lrclib_requires_matching_version_escapes_metadata_and_rejects_wrong_timings() {
        let key = Key::new(&song("A.Player"), 42_000).unwrap();
        let mut response = json!({
            "trackName":"甲 & 乙", "artistName":"甲 / 乙", "albumName":"原版", "duration":42.4,
            "syncedLyrics":"[00:01.250]第一句\n[00:04.00]第二句"
        });
        let fetch = |response: &Value| {
            lookup(
                &key,
                |request| {
                    assert!(request.provider == Provider::Lrclib);
                    assert!(
                        request
                            .path
                            .contains("track_name=%E7%94%B2%20%26%20%E4%B9%99&artist_name=")
                    );
                    Some(response.clone())
                },
                || panic!("unexpected queue read"),
            )
        };
        assert_eq!(fetch(&response).unwrap()[1], (4000, "第二句".into()));
        response["albumName"] = json!("现场版");
        assert!(fetch(&response).is_none());
        response["albumName"] = json!("原版");
        response["syncedLyrics"] = json!("[00:44.000]别的版本");
        assert!(fetch(&response).is_none());
    }

    #[test]
    fn qq_uses_one_verified_mid_and_rejects_ambiguous_or_missing_details() {
        let key = Key::new(&song("C:/fixture/QQMusic.exe"), 42_000).unwrap();
        let first = "00123456789ABC";
        let other = "00123456789DEF";
        for (artist, expected_calls, success) in
            [("其他", 4, true), ("甲", 3, false), ("", 3, true)]
        {
            let mut calls = 0;
            let lines = lookup(
                &key,
                |request| {
                    calls += 1;
                    let track = |mid| json!({"mid":mid,"title":"甲 &amp; 乙","interval":42,"album":{"name":"原版"}});
                    let mut grouped = track(first);
                    grouped["grp"] = json!([track(other)]);
                    match calls {
                        1 => Some(
                            json!({"code":0,(QQ_SEARCH):{"code":0,"data":{"body":{"song":{"list":if artist.is_empty() { vec![track(first)] } else { vec![grouped] }}}}}}),
                        ),
                        _ if request.provider == Provider::QqMusic => {
                            let mid = request
                                .json
                                .as_ref()?
                                .pointer("/detail/param/song_mid")?
                                .as_str()?;
                            let mut track = track(mid);
                            track["singer"] = json!([{"name":"艺名","title":if mid == first {"甲"} else {artist}},{"name":"乙"}]);
                            Some(json!({"code":0,"detail":{"code":0,"data":{"track_info":track}}}))
                        }
                        _ => {
                            assert!(request.provider == Provider::QqLyrics);
                            assert!(request.path.contains("songmid=00123456789ABC&"));
                            Some(json!({"code":0,"retcode":0,"lyric":"[00:01.40]甲 &amp; 乙"}))
                        }
                    }
                },
                || panic!("QQ must not read another player's queue"),
            );
            assert_eq!(calls, expected_calls);
            assert_eq!(lines.is_some(), success);
            if let Some(lines) = lines {
                assert_eq!(lines[0], (1400, "甲 & 乙".into()));
            }
        }
        let mut calls = 0;
        assert!(
            lookup(
                &key,
                |request| {
                    calls += 1;
                    assert!(request.provider == Provider::QqMusic);
                    None
                },
                || None
            )
            .is_none()
        );
        assert_eq!(calls, 1);
    }

    #[test]
    fn netease_needs_one_local_version_and_only_sends_that_id() {
        let key = Key::new(&song("cloudmusic.exe"), 42_000).unwrap();
        let track = |id, album| {
            json!({
                "track":{"name":"甲 & 乙","artists":[{"name":"甲"},{"name":"乙"}],
                    "album":{"name":album}, "duration":42000,"id":id}
            })
        };
        for (album, expected) in [("现场版", Provider::NetEase), ("原版", Provider::Lrclib)] {
            let lyrics = lookup(
                &key,
                |request| {
                    assert!(request.provider == expected);
                    if request.provider == Provider::NetEase {
                        assert_eq!(request.path, "/api/song/lyric?id=101&lv=1&kv=0&tv=0");
                        Some(json!({"code":200,"lrc":{"lyric":"[00:02.02]第一句"}}))
                    } else {
                        None
                    }
                },
                || Some(json!({"list":[track(101, "原版"), track(202, album)]})),
            );
            assert_eq!(lyrics.is_some(), expected == Provider::NetEase);
        }
    }

    #[test]
    fn cancelling_during_a_lookup_disallows_its_reply() {
        let mut online = Online::default();
        let track = song("Test.Player");
        let key = Key::new(&track, 42_000).unwrap();
        online.set_key(Some(key.clone()));
        let generation = online.generation.load(Ordering::Acquire);
        let (tx, rx) = mpsc::sync_channel(1);
        online.pending = Some(rx);
        online.stop();
        assert_ne!(online.generation.load(Ordering::Acquire), generation);
        tx.send((generation, Some(vec![(0, "过期".into())])))
            .unwrap();
        online.tick(Some(key), false);
        assert!(online.lines(&track, 42_000).is_none());
        assert!(!online.tried);
    }
}
