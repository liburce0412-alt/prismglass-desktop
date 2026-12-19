use std::{
    sync::mpsc::{self, Receiver, SyncSender},
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use windows::{
    Media::Control::{
        GlobalSystemMediaTransportControlsSession as Session,
        GlobalSystemMediaTransportControlsSessionManager as Manager,
        GlobalSystemMediaTransportControlsSessionPlaybackStatus as Playback,
    },
    Win32::System::WinRT::{RO_INIT_MULTITHREADED, RoInitialize, RoUninitialize},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Command {
    Previous,
    Play,
    Pause,
    Toggle,
    Next,
}

impl Command {
    pub fn label(self) -> &'static str {
        match self {
            Self::Previous => "上一首",
            Self::Play => "播放",
            Self::Pause => "暂停",
            Self::Toggle => "播放／暂停",
            Self::Next => "下一首",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Track {
    pub revision: u64,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub source: String,
    pub status: &'static str,
    pub controls: [Option<Command>; 3],
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Reading {
    #[default]
    Idle,
    Unavailable,
    Active(Track),
}

enum Query {
    Read,
    Control(Track, Command),
}

struct Reply {
    reading: Reading,
    timeline: Option<Timeline>,
    control: bool,
    failure: Option<&'static str>,
}

struct Timeline {
    position_ms: u64,
    end_ms: u64,
    sampled: Instant,
    playing: bool,
}

fn timeline(session: &Session, playing: bool) -> Option<Timeline> {
    let props = session.GetTimelineProperties().ok()?;
    let start = props.StartTime().ok()?.Duration;
    let mut tick = props.Position().ok()?.Duration.saturating_sub(start).max(0);
    let end = props.EndTime().ok()?.Duration.saturating_sub(start).max(0);
    if playing {
        let utc = props.LastUpdatedTime().ok()?.UniversalTime;
        let unix = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .ok()?
            .as_nanos()
            / 100;
        let current = i64::try_from(unix)
            .ok()?
            .checked_add(116_444_736_000_000_000)?;
        if utc > 116_444_736_000_000_000 && current >= utc {
            tick = tick.saturating_add(current - utc);
        }
    }
    if end > 0 {
        tick = tick.min(end);
    }
    Some(Timeline {
        position_ms: (tick / 10_000) as u64,
        end_ms: (end / 10_000) as u64,
        sampled: Instant::now(),
        playing,
    })
}

pub enum Change {
    Track(String),
    Failure(&'static str),
}

struct Apartment;
impl Drop for Apartment {
    fn drop(&mut self) {
        unsafe { RoUninitialize() };
    }
}

fn metadata(session: &Session, revision: u64) -> Option<Track> {
    let data = session.TryGetMediaPropertiesAsync().ok()?.get().ok()?;
    // Use the same Windows media transport state and capabilities as the Music widget.
    let title: String = data.Title().ok()?.to_string().chars().take(150).collect();
    if title.trim().is_empty() {
        return None;
    }
    let artist = data.Artist().unwrap_or_default().to_string();
    let artist: String = artist.chars().take(100).collect();
    let album: String = data
        .AlbumTitle()
        .unwrap_or_default()
        .to_string()
        .chars()
        .take(150)
        .collect();
    let source = session
        .SourceAppUserModelId()
        .unwrap_or_default()
        .to_string();
    let info = session.GetPlaybackInfo().ok();
    let state = info.as_ref().and_then(|info| info.PlaybackStatus().ok());
    let status = match state {
        Some(Playback::Playing) => "播放中",
        Some(Playback::Paused) => "已暂停",
        Some(Playback::Stopped) => "已停止",
        Some(Playback::Opened) => "就绪",
        Some(Playback::Changing) => "正在切换",
        _ => "状态未知",
    };
    let controls = info
        .and_then(|info| info.Controls().ok())
        .map(|control| {
            let transport = match state {
                Some(Playback::Playing) if control.IsPauseEnabled().unwrap_or(false) => {
                    Some(Command::Pause)
                }
                Some(Playback::Paused | Playback::Stopped | Playback::Opened)
                    if control.IsPlayEnabled().unwrap_or(false) =>
                {
                    Some(Command::Play)
                }
                Some(
                    Playback::Playing | Playback::Paused | Playback::Stopped | Playback::Opened,
                ) if control.IsPlayPauseToggleEnabled().unwrap_or(false) => Some(Command::Toggle),
                _ => None,
            };
            [
                control
                    .IsPreviousEnabled()
                    .unwrap_or(false)
                    .then_some(Command::Previous),
                transport,
                control
                    .IsNextEnabled()
                    .unwrap_or(false)
                    .then_some(Command::Next),
            ]
        })
        .unwrap_or_default();
    Some(Track {
        revision,
        title: title.replace(['\r', '\n', '\t'], " "),
        artist: artist.replace(['\r', '\n', '\t'], " "),
        album: album.replace(['\r', '\n', '\t'], " "),
        source,
        status,
        controls,
    })
}

fn apply(session: &Session, action: Command) -> bool {
    let operation = match action {
        Command::Previous => session.TrySkipPreviousAsync(),
        Command::Play => session.TryPlayAsync(),
        Command::Pause => session.TryPauseAsync(),
        Command::Toggle => session.TryTogglePlayPauseAsync(),
        Command::Next => session.TrySkipNextAsync(),
    };
    operation
        .and_then(|operation| operation.get())
        .unwrap_or(false)
}

fn worker(read: Receiver<Query>, write: SyncSender<Reply>, preferred: Option<String>) {
    let apartment = unsafe { RoInitialize(RO_INIT_MULTITHREADED) }
        .ok()
        .map(|()| Apartment);
    let mut manager: Option<Manager> = None;
    let mut source: Option<(Session, u64)> = None;
    let mut revision = 0;
    while let Ok(query) = read.recv() {
        let control = matches!(&query, Query::Control(..));
        if apartment.is_some() && manager.is_none() {
            manager = Manager::RequestAsync().and_then(|value| value.get()).ok();
        }
        let active = manager
            .as_ref()
            .and_then(|manager| match preferred.as_deref() {
                Some(expected) => manager.GetSessions().ok()?.into_iter().find(|session| {
                    session
                        .SourceAppUserModelId()
                        .is_ok_and(|source| source == expected)
                }),
                None => manager.GetCurrentSession().ok(),
            });
        match &active {
            Some(session) if source.as_ref().is_none_or(|(last, _)| last != session) => {
                revision += 1;
                source = Some((session.clone(), revision));
            }
            None => source = None,
            _ => {}
        }
        let mut reading = if manager.is_none() {
            Reading::Unavailable
        } else {
            source
                .as_ref()
                .and_then(|(session, revision)| metadata(session, *revision))
                .map_or(Reading::Idle, Reading::Active)
        };
        let failure = match query {
            Query::Read => None,
            Query::Control(expected, command) => match (&reading, &source) {
                (Reading::Active(current), Some((session, revision)))
                    if *current == expected && current.controls.contains(&Some(command)) =>
                {
                    if apply(session, command) {
                        if let Some(track) = metadata(session, *revision) {
                            reading = Reading::Active(track);
                        }
                        None
                    } else {
                        Some("播放器没有接受媒体操作")
                    }
                }
                _ => Some("媒体会话已变化，请重新选择"),
            },
        };
        let timeline = match (&reading, &source) {
            (Reading::Active(track), Some((session, _))) => {
                timeline(session, track.status == "播放中")
            }
            _ => None,
        };
        if write
            .send(Reply {
                reading,
                timeline,
                control,
                failure,
            })
            .is_err()
        {
            break;
        }
    }
}

struct Bus {
    query: SyncSender<Query>,
    replies: Receiver<Reply>,
    in_flight: u8,
    commanding: bool,
    next: Instant,
}

#[derive(Default)]
pub struct Controller {
    bus: Option<Bus>,
    pub reading: Reading,
    timeline: Option<Timeline>,
}

impl Controller {
    pub fn start(&mut self, now: Instant) {
        self.start_with_source(now, None);
    }

    fn start_with_source(&mut self, now: Instant, preferred: Option<String>) {
        if self.bus.is_some() {
            return;
        }
        // One passive read and one explicit control may be outstanding together.
        let (query, requests) = mpsc::sync_channel(2);
        let (send, replies) = mpsc::sync_channel(1);
        if thread::Builder::new()
            .name("PrismGlass media control".into())
            .spawn(move || worker(requests, send, preferred))
            .is_ok()
        {
            self.bus = Some(Bus {
                query,
                replies,
                in_flight: 0,
                commanding: false,
                next: now,
            });
        } else {
            self.reading = Reading::Unavailable;
        }
    }

    pub fn active_request(&self) -> bool {
        self.bus.as_ref().is_some_and(|bus| bus.commanding)
    }

    pub fn tick(&mut self, now: Instant, enabled: bool) -> Option<Change> {
        let bus = self.bus.as_mut()?;
        let mut change = None;
        match bus.replies.try_recv() {
            Ok(reply) => {
                bus.in_flight = bus.in_flight.saturating_sub(1);
                if reply.control {
                    bus.commanding = false;
                }
                if let Some(error) = reply.failure {
                    change = Some(Change::Failure(error));
                } else if let (Reading::Active(last), Reading::Active(track)) =
                    (&self.reading, &reply.reading)
                {
                    if last.revision != track.revision
                        || last.title != track.title
                        || last.artist != track.artist
                        || last.album != track.album
                    {
                        change = Some(Change::Track(track.title.clone()));
                    }
                }
                self.reading = reply.reading;
                self.timeline = reply.timeline;
            }
            Err(mpsc::TryRecvError::Disconnected) => {
                self.bus = None;
                self.reading = Reading::Unavailable;
                self.timeline = None;
                return None;
            }
            Err(mpsc::TryRecvError::Empty) => {}
        }
        if enabled
            && bus.in_flight == 0
            && now >= bus.next
            && bus.query.try_send(Query::Read).is_ok()
        {
            bus.in_flight = 1;
            bus.next = now + Duration::from_millis(1200);
        }
        change
    }

    pub fn control(&mut self, expected: Track, command: Command) -> bool {
        let Some(bus) = self.bus.as_mut() else {
            return false;
        };
        if bus.commanding
            || bus
                .query
                .try_send(Query::Control(expected, command))
                .is_err()
        {
            return false;
        }
        bus.in_flight += 1;
        bus.commanding = true;
        true
    }

    pub fn position_ms(&self, now: Instant) -> Option<u64> {
        let timeline = self.timeline.as_ref()?;
        let elapsed = now.saturating_duration_since(timeline.sampled);
        if elapsed > Duration::from_secs(5) {
            return None;
        }
        let position = timeline.position_ms.saturating_add(if timeline.playing {
            elapsed.as_millis() as u64
        } else {
            0
        });
        Some(if timeline.end_ms > 0 {
            position.min(timeline.end_ms)
        } else {
            position
        })
    }

    pub fn duration_ms(&self, now: Instant) -> Option<u64> {
        let timeline = self.timeline.as_ref()?;
        (timeline.end_ms > 0
            && now.saturating_duration_since(timeline.sampled) <= Duration::from_secs(5))
        .then_some(timeline.end_ms)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, path::Path};
    use windows::{
        Media::{
            Core::MediaSource,
            MediaPlaybackType,
            Playback::{MediaPlaybackItem, MediaPlaybackState, MediaPlayer},
        },
        Storage::StorageFile,
        Win32::UI::Shell::SetCurrentProcessExplicitAppUserModelID,
        core::{HSTRING, PCWSTR},
    };

    fn until<T>(mut read: impl FnMut() -> Option<T>, label: &str) -> T {
        let limit = Instant::now() + Duration::from_secs(6);
        loop {
            if let Some(value) = read() {
                return value;
            }
            assert!(Instant::now() < limit, "Timed out waiting for {label}");
            thread::sleep(Duration::from_millis(30));
        }
    }

    fn silent_sample() -> Vec<u8> {
        const SIZE: u32 = 80_000;
        let mut wave = b"RIFF".to_vec();
        wave.extend((SIZE + 36).to_le_bytes());
        wave.extend(b"WAVEfmt ");
        wave.extend(16u32.to_le_bytes());
        wave.extend([1, 0, 1, 0]);
        wave.extend(8000u32.to_le_bytes());
        wave.extend(16000u32.to_le_bytes());
        wave.extend([2, 0, 16, 0]);
        wave.extend(b"data");
        wave.extend(SIZE.to_le_bytes());
        wave.resize(44 + SIZE as usize, 0);
        wave
    }

    #[test]
    #[ignore = "Registers a temporary muted synthetic Windows media session"]
    fn reads_and_controls_only_the_owned_silent_windows_session() {
        unsafe { RoInitialize(RO_INIT_MULTITHREADED) }.unwrap();
        let _apartment = Apartment;
        let app = format!("PrismGlass.Validation.NativeIsland.{}", std::process::id());
        let app_wide: Vec<_> = app.encode_utf16().chain([0]).collect();
        unsafe { SetCurrentProcessExplicitAppUserModelID(PCWSTR(app_wide.as_ptr())) }.unwrap();
        let directory = tempfile::tempdir().unwrap();
        let wav = directory.path().join("silence.wav");
        fs::write(&wav, silent_sample()).unwrap();
        let media_file =
            StorageFile::GetFileFromPathAsync(&HSTRING::from(wav.to_string_lossy().as_ref()))
                .unwrap()
                .get()
                .unwrap();
        let source = MediaSource::CreateFromStorageFile(&media_file).unwrap();
        let item = MediaPlaybackItem::Create(&source).unwrap();
        let properties = item.GetDisplayProperties().unwrap();
        properties.SetType(MediaPlaybackType::Music).unwrap();
        let title = format!("PrismGlass Island fixture {}", std::process::id());
        let music = properties.MusicProperties().unwrap();
        music.SetTitle(&HSTRING::from(&title)).unwrap();
        music.SetArtist(&HSTRING::from("PrismGlass 测试")).unwrap();
        item.ApplyDisplayProperties(&properties).unwrap();
        let player = MediaPlayer::new().unwrap();
        player.SetIsMuted(true).unwrap();
        player.SetIsLoopingEnabled(true).unwrap();
        player.SetSource(&item).unwrap();
        player.Play().unwrap();
        let playback = player.PlaybackSession().unwrap();
        let manager = Manager::RequestAsync().unwrap().get().unwrap();
        let executable = std::env::current_exe().unwrap();
        let identifier = until(
            || {
                manager.GetSessions().ok()?.into_iter().find_map(|session| {
                    let id = session.SourceAppUserModelId().ok()?.to_string();
                    (id == app || Path::new(&id).file_name() == executable.file_name())
                        .then_some(id)
                })
            },
            "the test process's Windows media session",
        );
        let mut controller = Controller::default();
        controller.start_with_source(Instant::now(), Some(identifier));
        let phase = |controller: &mut Controller, command: Command| {
            until(
                || {
                    controller.tick(Instant::now(), true);
                    match &controller.reading {
                        Reading::Active(track)
                            if track.title == title
                                && track.artist == "PrismGlass 测试"
                                && track.controls.contains(&Some(command)) =>
                        {
                            Some(track.clone())
                        }
                        _ => None,
                    }
                },
                command.label(),
            )
        };
        let playing = phase(&mut controller, Command::Pause);
        assert_eq!(playing.status, "播放中");
        let mut stale = playing.clone();
        stale.title.push('旧');
        assert!(controller.control(stale, Command::Pause));
        until(
            || match controller.tick(Instant::now(), true) {
                Some(Change::Failure(_)) => Some(()),
                _ => None,
            },
            "the stale snapshot being rejected",
        );
        assert_eq!(
            playback.PlaybackState().unwrap(),
            MediaPlaybackState::Playing
        );
        assert!(controller.control(playing, Command::Pause));
        let paused = phase(&mut controller, Command::Play);
        assert_eq!(paused.status, "已暂停");
        assert_eq!(
            playback.PlaybackState().unwrap(),
            MediaPlaybackState::Paused
        );
        assert!(controller.control(paused, Command::Play));
        let resumed = phase(&mut controller, Command::Pause);
        assert_eq!(resumed.status, "播放中");
        assert_eq!(
            playback.PlaybackState().unwrap(),
            MediaPlaybackState::Playing
        );
        // Exercise the same LRC import and timing path used by the Dock and
        // island. The real SMTC timeline belongs to this muted player.
        let lyrics_file = directory.path().join("fixture.lrc");
        fs::write(&lyrics_file, "[00:00.00]第一行\n[00:02.50]第二行\n").unwrap();
        let mut island = crate::island::Island::with_lyric_settings(directory.path());
        island.media = controller;
        island.load_lyrics(&lyrics_file).unwrap();
        let line = until(
            || {
                let now = Instant::now();
                island.media.tick(now, true);
                island.current_lyric(now).map(|line| line.text.to_owned())
            },
            "local LRC on the Windows session timeline",
        );
        assert!(matches!(line.as_str(), "第一行" | "第二行"));
        player.Close().unwrap();
        println!(
            "Windows media transport read, pause/resume, and stale operation verified on a muted test player"
        );
    }
}
