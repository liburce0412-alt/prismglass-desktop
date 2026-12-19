use std::{
    fs,
    path::{Path, Prefix},
    ptr::null,
    sync::mpsc::{self, Receiver, TryRecvError},
    thread,
    time::{Duration, Instant, SystemTime},
};

use windows::{
    Win32::{
        Foundation::{GENERIC_READ, HWND, RECT},
        Graphics::{
            Gdi::{
                COLOR_DESKTOP, GetMonitorInfoW, GetSysColor, MONITOR_DEFAULTTONEAREST, MONITORINFO,
                MonitorFromWindow,
            },
            Imaging::*,
        },
        System::{
            Com::{
                CLSCTX_ALL, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance,
                CoInitializeEx, CoTaskMemFree, CoUninitialize,
            },
            Registry::{HKEY_CURRENT_USER, RRF_RT_REG_SZ, RegGetValueW},
        },
        UI::{
            Shell::*,
            WindowsAndMessaging::{
                GetSystemMetrics, SM_CXSCREEN, SM_CXVIRTUALSCREEN, SM_CYSCREEN, SM_CYVIRTUALSCREEN,
                SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN, SPI_GETDESKWALLPAPER,
                SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, SystemParametersInfoW,
            },
        },
    },
    core::{IUnknown, Interface, PCWSTR, PWSTR, w},
};

use crate::Result;

#[derive(Clone, Copy)]
pub struct Monitor {
    pub bounds: RECT,
    pub virtual_bounds: RECT,
}

pub fn monitor(hwnd: HWND) -> Result<Monitor> {
    unsafe {
        let handle = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        GetMonitorInfoW(handle, &mut info).ok()?;
        let x = GetSystemMetrics(SM_XVIRTUALSCREEN);
        let y = GetSystemMetrics(SM_YVIRTUALSCREEN);
        Ok(Monitor {
            bounds: info.rcMonitor,
            virtual_bounds: RECT {
                left: x,
                top: y,
                right: x + GetSystemMetrics(SM_CXVIRTUALSCREEN),
                bottom: y + GetSystemMetrics(SM_CYVIRTUALSCREEN),
            },
        })
    }
}

pub struct Wallpaper {
    pub pixels: Vec<u8>,
    pub width: u32,
    pub height: u32,
    pub transform: [f32; 4],
    pub border: [f32; 3],
    pub tile: bool,
    pub origin: &'static str,
}

pub struct Apartment;

impl Apartment {
    pub fn new() -> Result<Self> {
        unsafe {
            CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
        }
        Ok(Self)
    }
}

impl Drop for Apartment {
    fn drop(&mut self) {
        unsafe {
            CoUninitialize();
        }
    }
}

struct ShellString(PWSTR);

impl Drop for ShellString {
    fn drop(&mut self) {
        unsafe {
            CoTaskMemFree(Some(self.0.0.cast()));
        }
    }
}

fn transform(monitor: Monitor, size: [u32; 2], mode: DESKTOP_WALLPAPER_POSITION) -> [f32; 4] {
    let bounds = monitor.bounds;
    let space = if mode == DWPOS_SPAN {
        monitor.virtual_bounds
    } else {
        bounds
    };
    let [width, height] = [
        (space.right - space.left) as f32,
        (space.bottom - space.top) as f32,
    ];
    let mut image = size.map(|dimension| dimension as f32);
    match mode {
        DWPOS_STRETCH => image = [width, height],
        DWPOS_FIT | DWPOS_FILL | DWPOS_SPAN => {
            let (x, y) = (width / image[0], height / image[1]);
            let factor = if mode == DWPOS_FIT {
                x.min(y)
            } else {
                x.max(y)
            };
            image = image.map(|dimension| dimension * factor);
        }
        _ => {}
    }
    let origin = if mode == DWPOS_TILE {
        [0., 0.]
    } else {
        [(width - image[0]) / 2., (height - image[1]) / 2.]
    };
    [
        (bounds.right - bounds.left) as f32 / image[0],
        (bounds.bottom - bounds.top) as f32 / image[1],
        ((bounds.left - space.left) as f32 - origin[0]) / image[0],
        ((bounds.top - space.top) as f32 - origin[1]) / image[1],
    ]
}

pub fn load(monitor: Monitor) -> Result<Wallpaper> {
    refresh_source(monitor, None)?
        .map(|(_, sample)| sample)
        .ok_or_else(|| "Initial wallpaper sample is missing".into())
}

pub(crate) fn neutral(_monitor: Monitor) -> Wallpaper {
    solid_color(
        unsafe { GetSysColor(COLOR_DESKTOP) },
        "Windows desktop background fallback",
    )
}

/// The isolated sidebar check displays this same image under the entire pair
/// of windows. Decoding it through WIC also tests the regular wallpaper path.
pub(crate) fn sidebar_fixture(monitor: Monitor, root: &Path) -> Result<Option<Wallpaper>> {
    let path = root.join("sidebar-qa-scene.png");
    if !path.is_file() {
        return Ok(None);
    }
    let name = path.to_str().ok_or("Invalid test scene path")?;
    Ok(Some(decode(name, monitor, DWPOS_STRETCH, 0, "sidebar fixture")?))
}

struct WallpaperSource {
    path: String,
    mode: DESKTOP_WALLPAPER_POSITION,
    background: u32,
    origin: &'static str,
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct Signature {
    path: String,
    mode: i32,
    background: u32,
    version: Option<(u64, SystemTime)>,
}

impl WallpaperSource {
    fn signature(&self) -> Signature {
        let path = Path::new(&self.path);
        let version = local_disk(path)
            .then(|| fs::metadata(path).ok())
            .flatten()
            .and_then(|info| Some((info.len(), info.modified().ok()?)));
        Signature {
            path: self.path.clone(),
            mode: self.mode.0,
            background: self.background,
            version,
        }
    }

    fn decode(&self, monitor: Monitor) -> Result<Wallpaper> {
        decode(&self.path, monitor, self.mode, self.background, self.origin)
    }
}

fn local_disk(path: &Path) -> bool {
    matches!(path.components().next(),
        Some(std::path::Component::Prefix(prefix)) if matches!(prefix.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_)))
}

fn desktop_source(monitor: Monitor) -> Result<WallpaperSource> {
    unsafe {
        let desktop: IDesktopWallpaper =
            CoCreateInstance(&DesktopWallpaper, None::<&IUnknown>, CLSCTX_ALL)?;
        let background = desktop.GetBackgroundColor()?.0;
        let mut matched = None;
        for index in 0..desktop.GetMonitorDevicePathCount()? {
            // Explorer may still list a disconnected output during a topology change.
            let Ok(key) = desktop.GetMonitorDevicePathAt(index) else {
                continue;
            };
            let key = ShellString(key);
            let Ok(rect) = desktop.GetMonitorRECT(PCWSTR(key.0.0)) else {
                continue;
            };
            if [rect.left, rect.top, rect.right, rect.bottom]
                == [
                    monitor.bounds.left,
                    monitor.bounds.top,
                    monitor.bounds.right,
                    monitor.bounds.bottom,
                ]
            {
                matched = Some(key);
                break;
            }
        }
        let key = matched.ok_or("No active Windows wallpaper monitor")?;
        let source = ShellString(desktop.GetWallpaper(PCWSTR(key.0.0))?);
        Ok(WallpaperSource {
            path: if source.0.0.is_null() {
                String::new()
            } else {
                PCWSTR(source.0.0).to_string()?
            },
            mode: desktop.GetPosition()?,
            background,
            origin: "Windows per-display wallpaper (WIC)",
        })
    }
}

fn desktop_preference(key: PCWSTR) -> String {
    let mut first = [0u16; 8];
    let mut bytes = size_of_val(&first) as u32;
    let result = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!("Control Panel\\Desktop"),
            key,
            RRF_RT_REG_SZ,
            None,
            Some(first.as_mut_ptr().cast()),
            Some(&mut bytes),
        )
    };
    if result.is_ok() {
        let length = first
            .iter()
            .position(|&unit| unit == 0)
            .unwrap_or(first.len());
        String::from_utf16_lossy(&first[..length])
    } else {
        String::new()
    }
}

fn primary_source(monitor: Monitor) -> Result<WallpaperSource> {
    // This API returns the primary display's wallpaper path only.
    unsafe {
        let bounds = monitor.bounds;
        if bounds.left != 0
            || bounds.top != 0
            || bounds.right != GetSystemMetrics(SM_CXSCREEN)
            || bounds.bottom != GetSystemMetrics(SM_CYSCREEN)
        {
            return Err("The primary wallpaper API cannot identify this display".into());
        }
        let mut source = [0u16; 260];
        SystemParametersInfoW(
            SPI_GETDESKWALLPAPER,
            source.len() as u32,
            Some(source.as_mut_ptr().cast()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )?;
        let mode = if desktop_preference(w!("TileWallpaper")) == "1" {
            DWPOS_TILE
        } else {
            match desktop_preference(w!("WallpaperStyle")).as_str() {
                "0" => DWPOS_CENTER,
                "2" => DWPOS_STRETCH,
                "6" => DWPOS_FIT,
                "22" => DWPOS_SPAN,
                _ => DWPOS_FILL,
            }
        };
        Ok(WallpaperSource {
            path: PCWSTR(source.as_ptr()).to_string()?,
            mode,
            background: GetSysColor(COLOR_DESKTOP),
            origin: "Windows primary wallpaper (WIC)",
        })
    }
}

fn background_rgb(background: u32) -> [u8; 3] {
    [
        background as u8,
        (background >> 8) as u8,
        (background >> 16) as u8,
    ]
}

fn solid_color(background: u32, origin: &'static str) -> Wallpaper {
    let [red, green, blue] = background_rgb(background);
    Wallpaper {
        width: 1,
        height: 1,
        pixels: vec![blue, green, red, 255],
        transform: [1., 1., 0., 0.],
        border: [red, green, blue].map(|value| f32::from(value) / 255.),
        tile: false,
        origin,
    }
}

fn decode(
    path: &str,
    monitor: Monitor,
    mode: DESKTOP_WALLPAPER_POSITION,
    background: u32,
    origin: &'static str,
) -> Result<Wallpaper> {
    if path.is_empty() {
        return Ok(solid_color(background, "Windows solid color"));
    }
    if !local_disk(Path::new(path)) {
        return Err("Wallpaper source is outside the local filesystem".into());
    }
    unsafe {
        let border = background_rgb(background).map(|value| f32::from(value) / 255.);
        let source: Vec<u16> = path.encode_utf16().chain([0]).collect();
        let factory: IWICImagingFactory = CoCreateInstance(
            &CLSID_WICImagingFactory,
            None::<&IUnknown>,
            CLSCTX_INPROC_SERVER,
        )?;
        let decoder = factory.CreateDecoderFromFilename(
            PCWSTR(source.as_ptr()),
            None,
            GENERIC_READ,
            WICDecodeMetadataCacheOnDemand,
        )?;
        let frame = decoder.GetFrame(0)?;
        let mut width = 0;
        let mut height = 0;
        frame.GetSize(&mut width, &mut height)?;
        if width == 0 || height == 0 {
            return Err("Wallpaper has no pixels".into());
        }
        let dimensions = [width, height];
        let source = if width.max(height) > 2560 {
            let factor = 2560. / f64::from(width.max(height));
            width = (f64::from(width) * factor).round().max(1.) as u32;
            height = (f64::from(height) * factor).round().max(1.) as u32;
            let scaled = factory.CreateBitmapScaler()?;
            scaled.Initialize(&frame, width, height, WICBitmapInterpolationModeFant)?;
            scaled.cast::<IWICBitmapSource>()?
        } else {
            frame.cast::<IWICBitmapSource>()?
        };
        let converted = factory.CreateFormatConverter()?;
        converted.Initialize(
            &source,
            &GUID_WICPixelFormat32bppBGRA,
            WICBitmapDitherTypeNone,
            None::<&IWICPalette>,
            0.,
            WICBitmapPaletteTypeCustom,
        )?;
        let mut pixels = vec![0u8; width as usize * height as usize * 4];
        converted.CopyPixels(null(), width * 4, &mut pixels)?;
        Ok(Wallpaper {
            width,
            height,
            pixels,
            transform: transform(monitor, dimensions, mode),
            tile: mode == DWPOS_TILE,
            border,
            origin,
        })
    }
}

type Update = std::result::Result<Option<(Signature, Wallpaper)>, String>;

#[derive(Default)]
pub struct Refresh {
    current: Option<Signature>,
    pending: Option<Receiver<Update>>,
    due: Option<Instant>,
    last_error: Option<String>,
    requested: bool,
}

impl Refresh {
    pub fn request(&mut self) {
        self.requested = true;
    }

    pub fn poll(&mut self, monitor: Monitor, now: Instant) -> Option<Wallpaper> {
        let interval = Duration::from_secs(2);
        if let Some(receiver) = &self.pending {
            let result = match receiver.try_recv() {
                Ok(value) => value,
                Err(TryRecvError::Empty) => return None,
                Err(TryRecvError::Disconnected) => {
                    Err("Wallpaper refresh closed without a sample".into())
                }
            };
            self.pending = None;
            self.due = Some(now + interval);
            match result {
                Ok(sample) => {
                    self.last_error = None;
                    return sample.map(|(signature, wallpaper)| {
                        self.current = Some(signature);
                        wallpaper
                    });
                }
                Err(error) => {
                    if self.last_error.as_deref() != Some(&error) {
                        eprintln!("Wallpaper refresh · keeping previous screen sample · {error}");
                    }
                    self.last_error = Some(error);
                }
            }
        }
        let due = *self.due.get_or_insert(now + interval);
        if self.requested || now >= due {
            self.due = Some(now + interval);
            let known = (!self.requested).then(|| self.current.clone()).flatten();
            let (send, receive) = mpsc::sync_channel(1);
            let started = thread::Builder::new()
                .name("PrismGlass wallpaper refresh".into())
                .spawn(move || {
                    let update = refresh_source(monitor, known.as_ref());
                    let _ = send.send(update.map_err(|error| error.to_string()));
                });
            if started.is_ok() {
                self.pending = Some(receive);
                self.requested = false;
            }
        }
        None
    }
}

fn refresh_source(
    monitor: Monitor,
    known: Option<&Signature>,
) -> Result<Option<(Signature, Wallpaper)>> {
    let _com = Apartment::new()?;
    refresh_with_fallback(monitor, known, || desktop_source(monitor), || {
        primary_source(monitor)
    })
}

fn refresh_with_fallback(
    monitor: Monitor,
    known: Option<&Signature>,
    desktop: impl Fn() -> Result<WallpaperSource>,
    primary: impl Fn() -> Result<WallpaperSource>,
) -> Result<Option<(Signature, Wallpaper)>> {
    refresh_with(monitor, known, desktop).or_else(|error| {
        refresh_with(monitor, known, primary).map_err(|fallback| {
            format!("Desktop wallpaper service: {error}. Primary wallpaper: {fallback}").into()
        })
    })
}

fn refresh_with(
    monitor: Monitor,
    known: Option<&Signature>,
    source: impl Fn() -> Result<WallpaperSource>,
) -> Result<Option<(Signature, Wallpaper)>> {
    let current = source()?;
    let stamp = current.signature();
    if known == Some(&stamp) {
        return Ok(None);
    }
    let new_image = current.decode(monitor)?;
    if source()?.signature() != stamp {
        return Err("Wallpaper changed during sample preparation".into());
    }
    Ok(Some((stamp, new_image)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wallpaper_reloads_a_replaced_file_and_keeps_an_unchanged_source() -> Result<()> {
        let _com = Apartment::new()?;
        let directory = tempfile::tempdir()?;
        let path = directory.path().join("wallpaper.png");
        let save = |size: u32, color: [u8; 3]| -> Result<()> {
            let file = fs::File::create(&path)?;
            let mut encoder = png::Encoder::new(file, size, size);
            encoder.set_color(png::ColorType::Rgb);
            encoder.set_depth(png::BitDepth::Eight);
            encoder
                .write_header()?
                .write_image_data(&color.repeat((size * size) as usize))?;
            Ok(())
        };
        let bounds = RECT {
            left: -1280,
            top: -80,
            right: 0,
            bottom: 720,
        };
        let monitor = Monitor {
            bounds,
            virtual_bounds: bounds,
        };
        let source = || {
            Ok(WallpaperSource {
                path: path.to_string_lossy().into_owned(),
                mode: DWPOS_FILL,
                background: 0,
                origin: "wallpaper refresh fixture",
            })
        };
        let non_primary = refresh_with_fallback(monitor, None, source, || primary_source(monitor));
        assert!(matches!(non_primary, Err(error) if error.to_string().contains(
            "The primary wallpaper API cannot identify this display"
        )));
        let fallback = || {
            Ok(WallpaperSource {
                path: String::new(),
                mode: DWPOS_FILL,
                background: 0x0005_0201,
                origin: "primary wallpaper refresh fixture",
            })
        };
        // An unavailable WIC image selects the primary source when it is available.
        let (fallback_stamp, fallback_image) = refresh_with_fallback(monitor, None, source, fallback)?
            .ok_or("primary fallback missing")?;
        assert_eq!(fallback_image.pixels, &[5, 2, 1, 255]);
        assert!(refresh_with_fallback(monitor, Some(&fallback_stamp), source, fallback)?.is_none());

        save(2, [222, 45, 10])?;
        let (first, image) = refresh_with_fallback(monitor, Some(&fallback_stamp), source, fallback)?
            .ok_or("recovered wallpaper missing")?;
        assert_eq!(&image.pixels[..4], &[10, 45, 222, 255]);
        assert!(refresh_with(monitor, Some(&first), source)?.is_none());
        save(3, [12, 78, 206])?;
        let (second, image) =
            refresh_with(monitor, Some(&first), source)?.ok_or("updated wallpaper missing")?;
        assert_eq!(&image.pixels[..4], &[206, 78, 12, 255]);
        assert_ne!(first, second);
        assert!(refresh_with(monitor, Some(&second), source)?.is_none());
        Ok(())
    }

    #[test]
    fn a_dark_desktop_color_is_a_valid_source_without_primary_fallback() -> Result<()> {
        let monitor = Monitor {
            bounds: RECT::default(),
            virtual_bounds: RECT::default(),
        };
        let dark = || {
            Ok(WallpaperSource {
                path: String::new(),
                mode: DWPOS_FILL,
                background: 0x0003_0201,
                origin: "desktop color fixture",
            })
        };
        let (stamp, sample) = refresh_with_fallback(monitor, None, dark, || {
            panic!("A configured solid color must not fall back")
        })?
        .ok_or("desktop color missing")?;
        assert_eq!([sample.width, sample.height], [1, 1]);
        assert_eq!(sample.pixels, [3, 2, 1, 255]);
        assert_eq!(sample.transform, [1., 1., 0., 0.]);
        assert_eq!(sample.border, [1. / 255., 2. / 255., 3. / 255.]);
        assert_eq!(sample.origin, "Windows solid color");
        assert!(refresh_with(monitor, Some(&stamp), dark)?.is_none());
        Ok(())
    }

    #[test]
    fn span_shares_image_coordinates_and_center_keeps_natural_size() {
        let screen = |left| RECT {
            left,
            top: 0,
            right: left + 1920,
            bottom: 1080,
        };
        let virtual_bounds = RECT {
            left: -1920,
            top: 0,
            right: 1920,
            bottom: 1080,
        };
        let monitor = |left| Monitor {
            bounds: screen(left),
            virtual_bounds,
        };
        assert_eq!(
            transform(monitor(-1920), [3840, 1080], DWPOS_SPAN),
            [0.5, 1., 0., 0.]
        );
        assert_eq!(
            transform(monitor(0), [3840, 1080], DWPOS_SPAN),
            [0.5, 1., 0.5, 0.]
        );
        assert_eq!(
            transform(monitor(0), [960, 540], DWPOS_CENTER),
            [2., 2., -0.5, -0.5]
        );
    }
}
