//! Match LyricBackgroundPalette.cs. The session thumbnail stays in memory.
//! Only three colours and a status are passed to the local renderers.
use super::*;
use crate::{
    island::Island,
    island_media::{Reading, Track},
};
use std::{
    sync::mpsc::{self, Receiver, TryRecvError},
    thread,
};
use windows::{
    Media::Control::GlobalSystemMediaTransportControlsSessionManager as Manager,
    Storage::Streams::{Buffer, DataReader, InputStreamOptions},
    Win32::{
        Graphics::Imaging::*,
        System::WinRT::{RO_INIT_MULTITHREADED, RoInitialize, RoUninitialize},
    },
};

type Colours = [String; 3];
fn neutral() -> Colours {
    ["#263f62", "#39595f", "#40365d"].map(str::to_string)
}

// The desktop already holds a raw monitor sample. Quantize at the 24 by 24
// sample centres instead of making a second full-size bitmap.
fn colours(pixels: &[u8], w: u32, h: u32) -> Colours {
    if w == 0 || h == 0 || u64::from(w) * u64::from(h) > pixels.len() as u64 / 4 {
        return neutral();
    }
    let mut votes = [0u32; 512];
    let mut order = Vec::new();
    for row in 0..24 {
        for col in 0..24 {
            let x = (2 * col + 1) * w / 48;
            let y = (2 * row + 1) * h / 48;
            let i = ((y * w + x) * 4) as usize;
            let [r, g, b, a] = pixels[i..i + 4] else {
                continue;
            };
            let hi = r.max(g).max(b);
            let lo = r.min(g).min(b);
            if a < 128 || hi < 18 || lo > 235 {
                continue;
            }
            let code =
                (usize::from(r / 32) << 6) | (usize::from(g / 32) << 3) | usize::from(b / 32);
            if votes[code] == 0 {
                order.push(code);
            }
            votes[code] += 128 + u32::from(hi - lo);
        }
    }
    order.sort_by_key(|&k| std::cmp::Reverse(votes[k]));
    let mut chosen = Vec::<[u8; 3]>::new();
    for code in order {
        let candidate = [6, 3, 0].map(|s| (((code >> s) & 7usize) * 32 + 16) as u8);
        if chosen.iter().any(|c| {
            c.iter()
                .zip(candidate)
                .map(|(&a, b)| u32::from(a.abs_diff(b)))
                .sum::<u32>()
                < 100
        }) {
            continue;
        }
        chosen.push(candidate);
        if chosen.len() == 3 {
            break;
        }
    }
    if chosen.is_empty() {
        return neutral();
    }
    std::array::from_fn(|i| {
        let [r, g, b] = chosen.get(i).unwrap_or(&chosen[0]);
        format!("#{r:02x}{g:02x}{b:02x}")
    })
}

fn thumbnail(bytes: &[u8]) -> Result<Colours> {
    if bytes.is_empty() || bytes.len() > 8_388_608 {
        return Err("封面大小无效".into());
    }
    let factory = super::catalog::factory()?;
    unsafe {
        let stream = factory.CreateStream()?;
        stream.InitializeFromMemory(bytes)?;
        let decoder = factory.CreateDecoderFromStream(
            &stream,
            std::ptr::null(),
            WICDecodeMetadataCacheOnDemand,
        )?;
        let frame = decoder.GetFrame(0)?;
        let (mut w, mut h) = (0, 0);
        frame.GetSize(&mut w, &mut h)?;
        if w == 0 || h == 0 || w > 16384 || h > 16384 || u64::from(w) * u64::from(h) > 100_000_000 {
            return Err("封面尺寸无效".into());
        }
        let scaler = factory.CreateBitmapScaler()?;
        scaler.Initialize(&frame, 24, 24, WICBitmapInterpolationModeFant)?;
        let rgba = factory.CreateFormatConverter()?;
        rgba.Initialize(
            &scaler,
            &GUID_WICPixelFormat32bppRGBA,
            WICBitmapDitherTypeNone,
            None::<&IWICPalette>,
            0.,
            WICBitmapPaletteTypeCustom,
        )?;
        let mut data = [0u8; 24 * 24 * 4];
        rgba.CopyPixels(std::ptr::null(), 24 * 4, &mut data)?;
        Ok(colours(&data, 24, 24))
    }
}

fn cover(track: &Track) -> Result<Colours> {
    struct Apartment;
    impl Drop for Apartment {
        fn drop(&mut self) {
            unsafe { RoUninitialize() }
        }
    }
    unsafe { RoInitialize(RO_INIT_MULTITHREADED)? };
    let _guard = Apartment;
    let session = Manager::RequestAsync()?.get()?.GetCurrentSession()?;
    if session.SourceAppUserModelId()?.to_string() != track.source {
        return Err("播放器已变化".into());
    }
    let data = session.TryGetMediaPropertiesAsync()?.get()?;
    let clean = |value: HSTRING, n| {
        value
            .to_string()
            .chars()
            .take(n)
            .collect::<String>()
            .replace(['\r', '\n', '\t'], " ")
    };
    if clean(data.Title()?, 150) != track.title
        || clean(data.Artist().unwrap_or_default(), 100) != track.artist
        || clean(data.AlbumTitle().unwrap_or_default(), 150) != track.album
    {
        return Err("当前曲目已变化".into());
    }
    let stream = data.Thumbnail()?.OpenReadAsync()?.get()?;
    let length = stream.Size()?;
    if !(1..=8_388_608).contains(&length) {
        return Err("封面大小无效".into());
    }
    let input = stream.GetInputStreamAt(0)?;
    let buffer = Buffer::Create(length as u32)?;
    let read = input
        .ReadAsync(&buffer, length as u32, InputStreamOptions::None)?
        .get()?;
    if u64::from(read.Length()?) != length {
        return Err("未能读完封面".into());
    }
    let mut bytes = vec![0; length as usize];
    DataReader::FromBuffer(&read)?.ReadBytes(&mut bytes)?;
    thumbnail(&bytes)
}

#[derive(Default)]
pub(in crate::host) struct Palette {
    wallpaper: Option<(u64, Colours)>,
    track: Option<Track>,
    pending: Option<Receiver<Option<Colours>>>,
    album: Option<Colours>,
    again: Option<Instant>,
}

impl Palette {
    pub(super) fn wallpaper(
        &mut self,
        generation: u64,
        pixels: &[u8],
        w: u32,
        h: u32,
        monitor: bool,
    ) {
        if monitor || self.wallpaper.as_ref().is_none_or(|p| p.0 != generation) {
            self.wallpaper = Some((generation, colours(pixels, w, h)));
        }
    }
    pub(super) fn snapshot(&mut self, island: &Island) -> Value {
        let use_album = island.lyric_settings.appearance["backgroundTheme"] == "album";
        let active = match &island.media.reading {
            Reading::Active(track) if use_album => Some(track),
            _ => None,
        };
        if self.track.as_ref().zip(active).is_none_or(|(a, b)| {
            a.revision != b.revision
                || a.source != b.source
                || a.title != b.title
                || a.artist != b.artist
                || a.album != b.album
        }) {
            self.track = active.cloned();
            self.album = None;
            self.again = None;
            self.pending = None;
        }
        if let Some(rx) = &self.pending {
            match rx.try_recv() {
                Err(TryRecvError::Empty) => {}
                result => {
                    self.album = result.ok().flatten();
                    self.pending = None;
                }
            }
        }
        let now = Instant::now();
        if let Some(track) = active
            && self.pending.is_none()
            && self.album.is_none()
            && self.again.is_none_or(|time| now >= time)
        {
            let (tx, rx) = mpsc::sync_channel(1);
            let requested = track.clone();
            self.again = Some(now + Duration::from_secs(20));
            if thread::Builder::new()
                .name("PrismGlass cover palette".into())
                .spawn(move || {
                    let _ = tx.send(cover(&requested).ok());
                })
                .is_ok()
            {
                self.pending = Some(rx);
            }
        }
        let background = self
            .wallpaper
            .as_ref()
            .map(|p| p.1.clone())
            .unwrap_or_else(neutral);
        json!({"album":self.album.as_ref().unwrap_or(&background),"wallpaper":background,
            "status":if self.album.is_some(){"使用当前专辑的配色"}else{"暂无专辑封面 · 跟随壁纸"}})
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn background_ignores_text_and_keeps_distinct_quantized_colours() {
        let data = [
            [255, 255, 255, 255],
            [0, 0, 0, 255],
            [255, 0, 255, 1],
            [230, 0, 0, 255],
            [20, 155, 30, 255],
            [35, 28, 145, 255],
        ]
        .concat();
        assert_eq!(colours(&data, 6, 1), ["#f01010", "#109010", "#301090"]);
        assert_eq!(colours(&data[..12], 3, 1), neutral());
        assert_eq!(
            colours(&data[12..16], 1, 1),
            ["#f01010", "#f01010", "#f01010"]
        );
    }
    #[test]
    fn wic_cover_uses_the_same_palette_and_rejects_junk() {
        let _apartment = crate::app_center::library::Apartment::enter();
        let data = [25, 82, 162, 255].repeat(24 * 24);
        let png = encode_png(24, 24, &data, png::Compression::Fast).unwrap();
        assert_eq!(thumbnail(&png).unwrap(), ["#1050b0", "#1050b0", "#1050b0"]);
        assert!(thumbnail(&[]).is_err());
        assert!(thumbnail(b"not an image").is_err());
    }
}
