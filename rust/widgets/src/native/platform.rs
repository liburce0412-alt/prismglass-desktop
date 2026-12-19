use std::{
    ffi::{OsStr, OsString},
    fs,
    io::{self, Read, Write},
    os::windows::ffi::{OsStrExt, OsStringExt},
    path::{Path, PathBuf},
    ptr::null_mut,
    time::{SystemTime, UNIX_EPOCH},
};

use windows::{
    Media::Control::{
        GlobalSystemMediaTransportControlsSession as Session,
        GlobalSystemMediaTransportControlsSessionManager as Manager,
        GlobalSystemMediaTransportControlsSessionMediaProperties as MediaProperties,
        GlobalSystemMediaTransportControlsSessionPlaybackStatus as PlayState,
    },
    Storage::Streams::DataReader,
    Win32::{
        Foundation::{FILETIME, HWND},
        Media::Audio::{
            Endpoints::IAudioEndpointVolume, IMMDeviceEnumerator, MMDeviceEnumerator, eMultimedia,
            eRender,
        },
        NetworkManagement::IpHelper::{FreeMibTable, GetIfTable2, MIB_IF_TABLE2},
        System::{
            Com::{CLSCTX_INPROC_SERVER, CoCreateInstance},
            Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS},
            SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX},
            Threading::GetSystemTimes,
            WinRT::{RO_INIT_MULTITHREADED, RoInitialize, RoUninitialize},
        },
        UI::{
            Controls::Dialogs::{
                CommDlgExtendedError, GetOpenFileNameW, OFN_ALLOWMULTISELECT, OFN_DONTADDTORECENT,
                OFN_EXPLORER, OFN_FILEMUSTEXIST, OFN_NOCHANGEDIR, OFN_NODEREFERENCELINKS,
                OFN_PATHMUSTEXIST, OPENFILENAMEW,
            },
            Input::KeyboardAndMouse::{
                INPUT, INPUT_0, INPUT_KEYBOARD, KEYBD_EVENT_FLAGS, KEYBDINPUT, KEYEVENTF_KEYUP,
                SendInput, VIRTUAL_KEY, VK_LWIN,
            },
            Shell::ShellExecuteW,
            WindowsAndMessaging::SW_SHOWNORMAL,
        },
    },
    core::{PCWSTR, PWSTR, w},
};

use super::{
    canvas::{Raster, error},
    draw::{Media, Metrics, Playback, PlaybackAction},
};

pub(super) fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}
pub(super) fn wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain([0]).collect()
}
#[derive(Default)]
pub(super) struct SystemReader {
    last_cpu: Option<(u64, u64)>,
    last_net: Option<(u64, u64, u64)>,
}

impl SystemReader {
    pub(super) fn read(&mut self, values: &mut Metrics, clock: u64, system: bool, battery: bool) {
        if battery {
            let mut status = SYSTEM_POWER_STATUS::default();
            values.battery = unsafe { GetSystemPowerStatus(&mut status) }
                .ok()
                .filter(|_| status.BatteryLifePercent <= 100 && status.BatteryFlag & 128 == 0)
                .map(|()| status.BatteryLifePercent);
            values.plugged = status.ACLineStatus == 1;
        }
        if !system {
            return;
        }
        let mut memory = MEMORYSTATUSEX {
            dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32,
            ..Default::default()
        };
        values.memory = unsafe { GlobalMemoryStatusEx(&mut memory) }
            .ok()
            .map(|()| memory.dwMemoryLoad.min(100) as u8);
        let (mut idle, mut kernel, mut user) = (
            FILETIME::default(),
            FILETIME::default(),
            FILETIME::default(),
        );
        if unsafe { GetSystemTimes(Some(&mut idle), Some(&mut kernel), Some(&mut user)) }.is_ok() {
            let stamp =
                |t: FILETIME| u64::from(t.dwHighDateTime) << 32 | u64::from(t.dwLowDateTime);
            let current = (stamp(idle), stamp(kernel).saturating_add(stamp(user)));
            if let Some((last_idle, last_total)) = self.last_cpu.replace(current) {
                let (id, total) = (
                    current.0.saturating_sub(last_idle),
                    current.1.saturating_sub(last_total),
                );
                values.cpu = (total > 0)
                    .then(|| ((total.saturating_sub(id) as u128 * 100) / u128::from(total)) as u8);
                if let Some(cpu) = values.cpu {
                    values.history.push(cpu);
                    if values.history.len() > 42 {
                        values.history.remove(0);
                    }
                }
            }
        }
        if let Some((down, up)) = net_bytes() {
            if let Some((last_down, last_up, last_time)) = self.last_net.replace((down, up, clock))
            {
                let span = clock.saturating_sub(last_time);
                values.rates = (span > 0 && down >= last_down && up >= last_up).then(|| {
                    (
                        (down - last_down).saturating_mul(1000) / span,
                        (up - last_up).saturating_mul(1000) / span,
                    )
                });
            }
        }
    }
}

fn net_bytes() -> Option<(u64, u64)> {
    unsafe {
        let mut table: *mut MIB_IF_TABLE2 = null_mut();
        if GetIfTable2(&mut table).0 != 0 || table.is_null() {
            return None;
        }
        // The interface table is an OS-allocated array with NumEntries contiguous rows.
        let sum = if (*table).NumEntries > 32_768 {
            None
        } else {
            let rows =
                std::slice::from_raw_parts((*table).Table.as_ptr(), (*table).NumEntries as usize);
            Some(
                rows.iter()
                    .filter(|row| row.OperStatus.0 == 1 && row.Type != 24)
                    .fold((0u64, 0u64), |(down, up), r| {
                        (
                            down.saturating_add(r.InOctets),
                            up.saturating_add(r.OutOctets),
                        )
                    }),
            )
        };
        FreeMibTable(table.cast());
        sum
    }
}

pub(super) enum Artwork {
    Retain,
    Replace(Option<Vec<u8>>),
}

pub(super) fn media(
    toggle: bool,
    previous: Option<&Media>,
    retry_cover: bool,
    source: Option<&str>,
) -> Option<(Media, Artwork)> {
    unsafe { RoInitialize(RO_INIT_MULTITHREADED) }.ok()?;
    struct Apartment;
    impl Drop for Apartment {
        fn drop(&mut self) {
            unsafe {
                RoUninitialize();
            }
        }
    }
    let _apartment = Apartment;
    let manager = Manager::RequestAsync().ok()?.get().ok()?;
    let session = match source {
        Some(expected) => manager.GetSessions().ok()?.into_iter().find(|session| {
            session
                .SourceAppUserModelId()
                .is_ok_and(|value| value == expected)
        })?,
        None => manager.GetCurrentSession().ok()?,
    };
    let properties = session.TryGetMediaPropertiesAsync().ok()?.get().ok()?;
    let title = properties.Title().ok()?.to_string();
    if title.trim().is_empty() {
        return None;
    }
    let artist = properties.Artist().unwrap_or_default().to_string();
    let (state, action) = playback(&session);
    let mut metadata = Media {
        app: session
            .SourceAppUserModelId()
            .unwrap_or_default()
            .to_string(),
        album: properties.AlbumTitle().unwrap_or_default().to_string(),
        title,
        artist,
        state,
        action,
    };
    if toggle
        && previous.is_some_and(|current| {
            current.same_track(&metadata) && current.action == metadata.action
        })
    {
        let request = match metadata.action {
            Some(PlaybackAction::Play) => session.TryPlayAsync(),
            Some(PlaybackAction::Pause) => session.TryPauseAsync(),
            Some(PlaybackAction::Toggle) => session.TryTogglePlayPauseAsync(),
            None => return Some((metadata, Artwork::Retain)),
        };
        let _ = request.and_then(|operation| operation.get());
        (metadata.state, metadata.action) = playback(&session);
    }
    let artwork = if retry_cover || previous.is_none_or(|value| !value.same_track(&metadata)) {
        Artwork::Replace(thumbnail(&properties))
    } else {
        Artwork::Retain
    };
    Some((metadata, artwork))
}

fn playback(session: &Session) -> (Playback, Option<PlaybackAction>) {
    let Ok(info) = session.GetPlaybackInfo() else {
        return (Playback::Unknown, None);
    };
    let state = match info.PlaybackStatus().ok() {
        Some(PlayState::Playing) => Playback::Playing,
        Some(PlayState::Paused) => Playback::Paused,
        Some(PlayState::Stopped) => Playback::Stopped,
        Some(PlayState::Opened) => Playback::Ready,
        Some(PlayState::Changing) => Playback::Changing,
        _ => Playback::Unknown,
    };
    let Ok(controls) = info.Controls() else {
        return (state, None);
    };
    let action = match state {
        Playback::Playing if controls.IsPauseEnabled().unwrap_or(false) => {
            Some(PlaybackAction::Pause)
        }
        Playback::Paused | Playback::Stopped | Playback::Ready
            if controls.IsPlayEnabled().unwrap_or(false) =>
        {
            Some(PlaybackAction::Play)
        }
        Playback::Playing | Playback::Paused | Playback::Stopped | Playback::Ready
            if controls.IsPlayPauseToggleEnabled().unwrap_or(false) =>
        {
            Some(PlaybackAction::Toggle)
        }
        _ => None,
    };
    (state, action)
}

fn thumbnail(properties: &MediaProperties) -> Option<Vec<u8>> {
    const MAX_BYTES: u64 = 4 * 1024 * 1024;
    let stream = properties
        .Thumbnail()
        .ok()?
        .OpenReadAsync()
        .ok()?
        .get()
        .ok()?;
    let size = stream.Size().ok()?;
    if size == 0 || size > MAX_BYTES {
        return None;
    }
    let reader = DataReader::CreateDataReader(&stream.GetInputStreamAt(0).ok()?).ok()?;
    if reader.LoadAsync(size as u32).ok()?.get().ok()? as u64 != size {
        return None;
    }
    let mut image = vec![0u8; size as usize];
    reader.ReadBytes(&mut image).ok()?;
    Some(image)
}

pub(super) fn volume(step: i8) -> io::Result<u8> {
    let scalar = unsafe {
        let devices: IMMDeviceEnumerator =
            CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_INPROC_SERVER).map_err(error)?;
        let device = devices
            .GetDefaultAudioEndpoint(eRender, eMultimedia)
            .map_err(error)?;
        let endpoint: IAudioEndpointVolume =
            device.Activate(CLSCTX_INPROC_SERVER, None).map_err(error)?;
        let mut scalar = endpoint.GetMasterVolumeLevelScalar().map_err(error)?;
        if step != 0 {
            scalar = (scalar + f32::from(step) / 100.0).clamp(0.0, 1.0);
            endpoint
                .SetMasterVolumeLevelScalar(scalar, std::ptr::null())
                .map_err(error)?;
        }
        scalar
    };
    Ok((scalar.clamp(0.0, 1.0) * 100.0).round() as u8)
}

pub(super) fn launch(hwnd: HWND, program: &str, arg: Option<&OsStr>) -> io::Result<()> {
    let file = wide(program);
    let params = arg.map(|v| v.encode_wide().chain([0]).collect::<Vec<_>>());
    let h = unsafe {
        ShellExecuteW(
            Some(hwnd),
            w!("open"),
            PCWSTR(file.as_ptr()),
            params
                .as_ref()
                .map_or(PCWSTR::null(), |p| PCWSTR(p.as_ptr())),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        )
    };
    if h.0 as isize > 32 {
        Ok(())
    } else {
        Err(io::Error::other("Windows 无法打开此入口"))
    }
}

pub fn clipboard_history() -> io::Result<()> {
    let key = |code: VIRTUAL_KEY, up: bool| INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: code,
                dwFlags: if up {
                    KEYEVENTF_KEYUP
                } else {
                    KEYBD_EVENT_FLAGS(0)
                },
                ..Default::default()
            },
        },
    };
    let v = VIRTUAL_KEY(b'V' as u16);
    let commands = [
        key(VK_LWIN, false),
        key(v, false),
        key(v, true),
        key(VK_LWIN, true),
    ];
    if unsafe { SendInput(&commands, std::mem::size_of::<INPUT>() as i32) } == 4 {
        return Ok(());
    }
    let _ = unsafe { SendInput(&commands[2..], std::mem::size_of::<INPUT>() as i32) };
    Err(io::Error::other("无法打开 Windows 剪贴板历史"))
}

pub(super) fn pick_photo(hwnd: HWND) -> io::Result<Option<PathBuf>> {
    Ok(pick_photos(hwnd, false)?.into_iter().next())
}

pub fn pick_photos(hwnd: HWND, multiple: bool) -> io::Result<Vec<PathBuf>> {
    let mut name = vec![0u16; 32768];
    let mut prompt = OPENFILENAMEW {
        lStructSize: std::mem::size_of::<OPENFILENAMEW>() as u32,
        hwndOwner: hwnd,
        lpstrFile: PWSTR(name.as_mut_ptr()),
        nMaxFile: name.len() as u32,
        lpstrFilter: w!("照片 (JPG/PNG)\0*.jpg;*.jpeg;*.png\0"),
        lpstrTitle: if multiple { w!("添加桌面照片") } else { w!("更换这张照片") },
        Flags: OFN_NOCHANGEDIR
            | OFN_FILEMUSTEXIST
            | OFN_PATHMUSTEXIST
            | OFN_NODEREFERENCELINKS
            | OFN_DONTADDTORECENT
            | OFN_EXPLORER,
        ..Default::default()
    };
    if multiple {
        prompt.Flags |= OFN_ALLOWMULTISELECT;
    }
    if !unsafe { GetOpenFileNameW(&mut prompt) }.as_bool() {
        let reason = unsafe { CommDlgExtendedError() }.0;
        return if reason == 0 {
            Ok(Vec::new())
        } else {
            Err(io::Error::other(format!("Windows 文件选择器未完成 ({reason})")))
        };
    }
    selected_photo_paths(&name, multiple)
}

fn selected_photo_paths(name: &[u16], multiple: bool) -> io::Result<Vec<PathBuf>> {
    use std::path::Component;
    // Explorer returns a full path for one item, or a directory followed by file names.
    let mut paths = name
        .split(|&c| c == 0)
        .take_while(|s| !s.is_empty())
        .map(|s| PathBuf::from(OsString::from_wide(s)));
    let first = paths.next().filter(|path| path.is_absolute())
        .ok_or_else(|| io::Error::other("Windows 未返回完整照片路径"))?;
    let mut other = Vec::new();
    for leaf in paths {
        let mut name = leaf.components();
        if !multiple || !matches!(name.next(), Some(Component::Normal(_))) || name.next().is_some() {
            return Err(io::Error::other("Windows 返回了无效照片选项"));
        }
        other.push(first.join(leaf));
    }
    Ok(if other.is_empty() { vec![first] } else { other })
}

pub(super) fn photo_file(path: &Path) -> io::Result<(Vec<u8>, Raster)> {
    const LIMIT: u64 = 24 * 1024 * 1024;
    use std::path::{Component, Prefix};
    if !path.is_absolute()
        || !matches!(path.components().next(),Some(Component::Prefix(prefix)) if matches!(prefix.kind(),Prefix::Disk(_) | Prefix::VerbatimDisk(_)))
    {
        return Err(io::Error::other("请选择本机磁盘上的 JPG 或 PNG 照片"));
    }
    let mut bytes = vec![];
    let file = fs::File::open(path)?;
    if !file.metadata()?.is_file() {
        return Err(io::Error::other("请选择普通图片文件"));
    }
    file.take(LIMIT + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > LIMIT {
        return Err(io::Error::other("照片文件超过 24 MiB"));
    }
    if !(bytes.starts_with(b"\x89PNG\r\n\x1a\n") || bytes.starts_with(&[255, 216, 255])) {
        return Err(io::Error::other("请选择 JPG 或 PNG 图片"));
    }
    let bitmap = Raster::decode(&bytes, 880).map_err(error)?;
    Ok((bytes, bitmap))
}

pub(super) fn store_photo(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut next = tempfile::NamedTempFile::new_in(
        path.parent()
            .ok_or_else(|| io::Error::other("照片目录不可用"))?,
    )?;
    next.write_all(bytes)?;
    next.as_file().sync_all()?;
    next.persist(path).map_err(|e| e.error)?;
    Ok(())
}

#[cfg(test)]
mod photo_picker_tests {
    use super::*;

    #[test]
    fn explorer_photo_result_preserves_unicode_multi_paths_and_rejects_invalid_leaves() {
        let absolute = r"C:\synthetic fixture\蓝色 card.png";
        assert_eq!(selected_photo_paths(&wide(absolute), false).unwrap(), [PathBuf::from(absolute)]);
        assert_eq!(selected_photo_paths(&wide(absolute), true).unwrap(), [PathBuf::from(absolute)]);
        let multiple = wide("C:\\synthetic fixture\0蓝色 card.png\0第二张.jpg\0");
        assert_eq!(selected_photo_paths(&multiple, true).unwrap(), [
            PathBuf::from(absolute),
            PathBuf::from(r"C:\synthetic fixture\第二张.jpg"),
        ]);
        assert!(selected_photo_paths(&multiple, false).is_err());
        assert!(selected_photo_paths(&wide("C:\\synthetic fixture\0..\\escape.png\0"), true).is_err());
        assert!(selected_photo_paths(&wide("C:\\synthetic fixture\0D:\\escape.png\0"), true).is_err());
    }
}
