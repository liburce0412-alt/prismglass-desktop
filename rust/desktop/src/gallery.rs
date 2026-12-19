use std::{
    fs::File,
    io::Read,
    os::windows::ffi::OsStrExt,
    path::{Path, PathBuf},
};

use windows::{
    Win32::{
        Foundation::{HWND, RECT},
        System::Com::{CLSCTX_ALL, CoCreateInstance, CoTaskMemFree},
        UI::Shell::{DesktopWallpaper, IDesktopWallpaper},
    },
    core::{IUnknown, PCWSTR, PWSTR, w},
};

use crate::{
    Result,
    appearance::menu,
    desktop::{choose_file, save_json},
    wallpaper::Apartment,
};

const MAX_FAVORITES: usize = 80;
const MAX_SETTINGS_BYTES: u64 = 1_048_576;

fn favorites(root: &Path) -> Result<Vec<PathBuf>> {
    let file = match File::open(root.join("wallpapers.json")) {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error.into()),
    };
    let mut bytes = Vec::new();
    file.take(MAX_SETTINGS_BYTES + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_SETTINGS_BYTES {
        return Err("壁纸库设置文件过大".into());
    }
    let rows: Vec<PathBuf> = serde_json::from_slice(&bytes)?;
    if rows.len() > MAX_FAVORITES {
        return Err("壁纸库超过 80 张".into());
    }
    Ok(rows)
}

fn save(root: &Path, rows: &[PathBuf]) -> Result<()> {
    save_json(&root.join("wallpapers.json"), &serde_json::to_value(rows)?)
}

fn available(path: &Path) -> bool {
    path.is_absolute() && path.is_file()
}

fn add(root: &Path, mut rows: Vec<PathBuf>, chosen: Option<PathBuf>) -> Result<()> {
    let Some(path) = chosen else {
        return Ok(());
    };
    if !available(&path) {
        return Err("图片不可用".into());
    }
    if rows
        .iter()
        .any(|saved| saved.as_os_str().eq_ignore_ascii_case(path.as_os_str()))
    {
        return Ok(());
    }
    if rows.len() >= MAX_FAVORITES {
        return Err("最多收藏 80 张壁纸".into());
    }
    rows.push(path);
    save(root, &rows)
}

fn remove(root: &Path, mut rows: Vec<PathBuf>, index: usize) -> Result<()> {
    if index >= rows.len() {
        return Err("壁纸条目已变更".into());
    }
    rows.remove(index);
    save(root, &rows)
}

struct ShellString(PWSTR);

impl Drop for ShellString {
    fn drop(&mut self) {
        unsafe { CoTaskMemFree(Some(self.0.0.cast())) };
    }
}

fn wallpaper_service() -> Result<IDesktopWallpaper> {
    Ok(unsafe { CoCreateInstance(&DesktopWallpaper, None::<&IUnknown>, CLSCTX_ALL) }?)
}

fn monitor_records(service: &IDesktopWallpaper) -> Result<Vec<(RECT, String)>> {
    let mut records = Vec::new();
    for index in 0..unsafe { service.GetMonitorDevicePathCount()? } {
        let id = ShellString(unsafe { service.GetMonitorDevicePathAt(index)? });
        let key = PCWSTR(id.0.0);
        if let Ok(bounds) = unsafe { service.GetMonitorRECT(key) }
            && bounds.left < bounds.right
            && bounds.top < bounds.bottom
        {
            records.push((bounds, unsafe { key.to_string()? }));
        }
    }
    Ok(records)
}

fn unique_monitor(area: RECT, records: &[(RECT, String)]) -> Result<&str> {
    let mut matching = records.iter().filter(|(bounds, _)| *bounds == area);
    let id = matching.next().ok_or("Windows 壁纸服务未找到当前显示器")?;
    if matching.next().is_some() || id.1.is_empty() {
        return Err("无法单独选择此屏的壁纸".into());
    }
    Ok(&id.1)
}

fn resolve(service: &IDesktopWallpaper, area: RECT) -> Result<String> {
    let records = monitor_records(service)?;
    let id = unique_monitor(area, &records)?;
    let active = prismglass_display::active_targets()?;
    let selected = active
        .iter()
        .find(|target| target.path.eq_ignore_ascii_case(id))
        .ok_or("当前显示器已断开或不支持独立壁纸")?;
    if active
        .iter()
        .filter(|target| target.source.eq_ignore_ascii_case(&selected.source))
        .count()
        != 1
    {
        return Err("复制模式下无法单独调整此屏壁纸".into());
    }
    Ok(id.to_owned())
}

fn current_monitor(area: RECT) -> Result<String> {
    let _com = Apartment::new()?;
    resolve(&wallpaper_service()?, area)
}

fn apply_to_monitor(
    path: &Path,
    original: &str,
    current: &str,
    write: impl FnOnce(&str, &Path) -> Result<()>,
) -> Result<()> {
    if !available(path) {
        return Err("原壁纸图片已移动".into());
    }
    if !original.eq_ignore_ascii_case(current) {
        return Err("显示器已变化，请重新打开壁纸库".into());
    }
    write(current, path)
}

fn apply(path: &Path, area: RECT, original: &str) -> Result<()> {
    let _com = Apartment::new()?;
    let service = wallpaper_service()?;
    let current = resolve(&service, area)?;
    apply_to_monitor(path, original, &current, |device, file| {
        let monitor: Vec<_> = device.encode_utf16().chain([0]).collect();
        let file: Vec<_> = file.as_os_str().encode_wide().chain([0]).collect();
        unsafe { service.SetWallpaper(PCWSTR(monitor.as_ptr()), PCWSTR(file.as_ptr())) }?;
        Ok(())
    })
}

pub fn open(owner: HWND, root: &Path, area: RECT) -> Result<()> {
    let rows = favorites(root)?;
    let original = current_monitor(area);
    let labels: Vec<_> = std::iter::once("添加图片…".to_owned())
        .chain(rows.iter().map(|path| {
            path.file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned()
        }))
        .collect();
    let items: Vec<_> = labels.iter().map(|label| (label.as_str(), false)).collect();
    let Some(choice) = menu(owner, &items)? else {
        return Ok(());
    };
    if choice == 0 {
        let file = choose_file(
            owner,
            w!("壁纸图片\0*.png;*.jpg;*.jpeg;*.bmp;*.jpe\0"),
            w!("添加到桌面壁纸库"),
        )?;
        return add(root, rows, file);
    }
    let index = choice - 1;
    match menu(owner, &[("设为此屏壁纸", false), ("从收藏移除", false)])? {
        Some(0) => apply(rows.get(index).ok_or("壁纸条目已变更")?, area, &original?),
        Some(1) => remove(root, rows, index),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_image(path: &Path, color: [u8; 3]) -> Result<()> {
        let mut encoder = png::Encoder::new(File::create(path)?, 16, 9);
        encoder.set_color(png::ColorType::Rgb);
        encoder.set_depth(png::BitDepth::Eight);
        encoder
            .write_header()?
            .write_image_data(&color.repeat(144))?;
        Ok(())
    }

    #[test]
    fn favorites_use_owned_files_and_cancel_is_a_noop() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let root = temp.path();
        let file = root.join("fixture.png");
        sample_image(&file, [28, 67, 124])?;
        add(root, favorites(root)?, None)?;
        assert!(!root.join("wallpapers.json").exists());
        add(root, favorites(root)?, Some(file.clone()))?;
        add(root, favorites(root)?, Some(file.clone()))?;
        assert_eq!(favorites(root)?, [file.clone()]);
        let missing = root.join("missing.png");
        assert!(add(root, favorites(root)?, Some(missing)).is_err());
        remove(root, favorites(root)?, 0)?;
        assert!(favorites(root)?.is_empty());
        assert!(file.is_file());
        Ok(())
    }

    #[test]
    fn stale_paths_and_changed_or_ambiguous_monitors_never_apply() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let root = temp.path();
        let missing = root.join("removed.png");
        save(root, &[missing.clone()])?;
        assert_eq!(favorites(root)?, [missing.clone()]);
        let never = |_: &str, _: &Path| panic!("an invalid target or stale file cannot write");
        assert!(apply_to_monitor(&missing, "internal", "internal", never).is_err());
        remove(root, favorites(root)?, 0)?;
        let file = root.join("fixture.png");
        sample_image(&file, [88, 38, 63])?;
        assert!(apply_to_monitor(&file, "internal", "external", never).is_err());
        let internal = RECT {
            left: 2560,
            top: -164,
            right: 5120,
            bottom: 1436,
        };
        let external = RECT {
            left: 0,
            top: 0,
            right: 2560,
            bottom: 1440,
        };
        let mut records = vec![(external, "external".into()), (internal, "internal".into())];
        let id = unique_monitor(internal, &records)?;
        apply_to_monitor(&file, "internal", id, |monitor, image| {
            assert_eq!(monitor, "internal");
            assert_eq!(image, file);
            Ok(())
        })?;
        records.push((internal, "mirror".into()));
        assert!(unique_monitor(internal, &records).is_err());
        Ok(())
    }

    #[test]
    #[ignore = "Reads the real Windows wallpaper monitor identities without changing wallpaper"]
    fn current_wallpaper_coordinates_match_distinct_active_physical_targets() -> Result<()> {
        let _com = Apartment::new()?;
        let service = wallpaper_service()?;
        let records = monitor_records(&service)?;
        let active = prismglass_display::active_targets()?;
        let physical: Vec<_> = active.iter().filter(|target| target.physical).collect();
        if physical.len() < 2 {
            return Err(
                "Need two independent physical targets for this read-only validation".into(),
            );
        }
        for target in physical {
            let record = records
                .iter()
                .find(|(_, id)| id.eq_ignore_ascii_case(&target.path))
                .ok_or("Windows did not expose this target in the wallpaper API")?;
            assert!(resolve(&service, record.0)?.eq_ignore_ascii_case(&target.path));
            let id: Vec<_> = record.1.encode_utf16().chain([0]).collect();
            let _path = ShellString(unsafe { service.GetWallpaper(PCWSTR(id.as_ptr()))? });
            eprintln!(
                "Read-only wallpaper routing matched {} at {:?}",
                target.source, record.0
            );
        }
        Ok(())
    }
}
