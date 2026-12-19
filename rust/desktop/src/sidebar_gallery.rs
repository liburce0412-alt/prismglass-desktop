// The original Life page keeps up to 30 local URLs. Resolve a single photo on
// demand, under this data root only. Never expose the file picker path to HTML.
use super::*;
use std::{
    fs,
    io::{Read, Write},
    os::windows::fs::{MetadataExt, OpenOptionsExt},
};
use windows::Win32::Storage::FileSystem::{
    FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_OPEN_REPARSE_POINT,
};

const MAX_IMAGE: u64 = 16 * 1024 * 1024;

fn format(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("png")
    } else if bytes.starts_with(&[0xff, 0xd8, 0xff]) {
        Some("jpg")
    } else if bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP") {
        Some("webp")
    } else {
        None
    }
}

fn image_bytes(path: &Path) -> Result<Vec<u8>> {
    let file = fs::OpenOptions::new()
        .read(true)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0)
        .open(path)?;
    let metadata = file.metadata()?;
    if !metadata.is_file() || metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0 {
        return Err("请选择本地图片文件".into());
    }
    if metadata.len() > MAX_IMAGE {
        return Err("图片不能大于 16 MB".into());
    }
    let mut bytes = Vec::with_capacity(metadata.len() as usize);
    file.take(MAX_IMAGE + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_IMAGE || format(&bytes).is_none() {
        return Err("请选择不大于 16 MB 的 PNG、JPEG 或 WebP 图片".into());
    }
    Ok(bytes)
}

fn valid_collection(folder: &Path) -> bool {
    fs::symlink_metadata(folder)
        .is_ok_and(|m| m.is_dir() && m.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 == 0)
}

pub(in crate::host) fn photo_resource(folder: &Path, name: &str) -> Option<Vec<u8>> {
    let leaf = name.strip_prefix("collection/")?;
    let (id, ext) = leaf.split_once('.')?;
    if id.len() != 32
        || !id.bytes().all(|v| v.is_ascii_hexdigit())
        || !matches!(ext, "png" | "jpg" | "jpeg" | "webp")
        || !valid_collection(folder)
    {
        return None;
    }
    let path = folder.join(leaf);
    if !fs::canonicalize(&path)
        .ok()?
        .starts_with(fs::canonicalize(folder).ok()?)
    {
        return None;
    }
    let bytes = image_bytes(&path).ok()?;
    let kind = format(&bytes)?;
    if kind != ext && !(ext == "jpeg" && kind == "jpg") {
        return None;
    }
    Some(bytes)
}

fn import(root: &Path, source: &Path) -> Result<String> {
    let bytes = image_bytes(source)?;
    let ext = format(&bytes).ok_or("未知的图片格式")?;
    let folder = root.join("collection");
    fs::create_dir_all(&folder)?;
    if !valid_collection(&folder) {
        return Err("相册目录不可用".into());
    }
    let id = windows::core::GUID::new()?.to_u128();
    let leaf = format!("{id:032x}.{ext}");
    let mut tmp = tempfile::NamedTempFile::new_in(&folder)?;
    tmp.write_all(&bytes)?;
    tmp.persist_noclobber(folder.join(&leaf))?;
    Ok(format!("collection/{leaf}"))
}

impl Host<'_> {
    pub(super) fn sidebar_photo(&mut self, index: usize) -> Result<()> {
        let Some(page) = self.screens[index].rails[0]
            .page
            .as_ref()
            .filter(|p| p.requested == Some("life"))
        else {
            return Ok(());
        };
        let Some(file) = crate::desktop::choose_file(
            page.popup.0,
            w!("图片\0*.png;*.jpg;*.jpeg;*.webp\0"),
            w!("选择相册图片"),
        )?
        else {
            return Ok(());
        };
        let leaf = import(&self.data_root, &file)?;
        let url = format!("{}{leaf}", crate::host::workspace::browser::ORIGIN);
        page.view
            .send(serde_json::json!({"type":"gallery","url":url}))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn gallery_only_serves_exact_image_names_from_its_private_directory() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let folder = tmp.path().join("collection");
        let photo = tmp.path().join("chosen.png");
        let png = include_bytes!("../../../assets/Brand/prismglass-icon-refined-256.png");
        fs::write(&photo, png)?;
        let name = import(tmp.path(), &photo)?;
        assert_eq!(
            photo_resource(&folder, &name).as_deref(),
            Some(png.as_slice())
        );
        let id = name
            .trim_start_matches("collection/")
            .trim_end_matches(".png");
        for leaf in [
            "../chosen.png",
            "chosen.png",
            "nested/item.jpg",
            "/x.png",
            "%2e%2e%2fsecret.png",
            "..\\chosen.png",
        ] {
            assert!(photo_resource(&folder, &format!("collection/{leaf}")).is_none());
        }
        for suffix in [
            ".jpg",
            ".webp",
            ".png.exe",
            ".png:stream",
            ".png/../x.png",
            ".svg",
            ".PNG",
        ] {
            assert!(photo_resource(&folder, &format!("collection/{id}{suffix}")).is_none());
        }
        let copy = tmp.path().join(&name);
        fs::write(&copy, "<svg/>")?;
        assert!(photo_resource(&folder, &name).is_none());
        fs::File::create(&copy)?.set_len(MAX_IMAGE + 1)?;
        assert!(photo_resource(&folder, &name).is_none());
        Ok(())
    }
}
