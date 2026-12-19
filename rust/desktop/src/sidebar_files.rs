// Right shelf, Files. Browse only directories the user picked, or entries
// previously returned by the current page. Keep directory enumeration off the
// frame thread and bounded to one batch, even for a filter with no matches.
use super::*;
use crate::host::workspace::browser::Browser;
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    fs::{self, ReadDir},
    os::windows::fs::MetadataExt,
};
use windows::Win32::{
    Storage::FileSystem::{
        FILE_ATTRIBUTE_HIDDEN, FILE_ATTRIBUTE_REPARSE_POINT, FILE_ATTRIBUTE_SYSTEM,
        GetLogicalDrives,
    },
    System::Com::CoTaskMemFree,
    UI::Shell::{
        FOLDERID_Desktop, FOLDERID_Documents, FOLDERID_Downloads, KNOWN_FOLDER_FLAG,
        SHGetKnownFolderPath,
    },
};

const SKIP: u32 =
    FILE_ATTRIBUTE_HIDDEN.0 | FILE_ATTRIBUTE_SYSTEM.0 | FILE_ATTRIBUTE_REPARSE_POINT.0;
const MAX_PAGE: usize = 80;
const SCAN_LIMIT: usize = 1200;

#[derive(Default)]
pub(super) struct Files {
    current: PathBuf,
    offered: HashMap<PathBuf, bool>,
    filter: String,
    history: Vec<PathBuf>,
    remaining: Option<ReadDir>,
    pending: Option<Receiver<std::result::Result<Batch, String>>>,
}

struct Batch {
    path: PathBuf,
    filter: String,
    remember: bool,
    append: bool,
    entries: Vec<Value>,
    remaining: Option<ReadDir>,
    scanned: usize,
}

fn check_directory(path: &Path) -> Result<()> {
    let text = path.to_string_lossy();
    if !path.is_absolute()
        || text.len() > 4096
        || text.starts_with(r"\\?\")
        || text.starts_with(r"\\.\")
        || path
            .components()
            .any(|part| matches!(part, std::path::Component::ParentDir))
    {
        return Err("请选择有效的文件夹".into());
    }
    for part in path.ancestors() {
        let attrs = fs::symlink_metadata(part)?;
        if !attrs.is_dir() || part.parent().is_some() && attrs.file_attributes() & SKIP != 0 {
            return Err("隐藏、系统或链接目录请在资源管理器中查看".into());
        }
    }
    Ok(())
}

fn home() -> Vec<Value> {
    let mut entries = Vec::new();
    for (id, label) in [
        (&FOLDERID_Desktop, "桌面"),
        (&FOLDERID_Documents, "文档"),
        (&FOLDERID_Downloads, "下载"),
    ] {
        if let Ok(pointer) = unsafe { SHGetKnownFolderPath(id, KNOWN_FOLDER_FLAG(0), None) } {
            let path = unsafe { pointer.to_string() };
            unsafe { CoTaskMemFree(Some(pointer.0.cast())) }
            if let Ok(path) = path {
                entries.push(json!({"name":label,"path":path,"directory":true}));
            }
        }
    }
    let drives = unsafe { GetLogicalDrives() };
    for letter in b'A'..=b'Z' {
        if (drives & (1 << (letter - b'A'))) != 0 {
            let path = format!("{}:\\", letter as char);
            entries.push(json!({"name":format!("{path} 驱动器"),"path":path,"directory":true}));
        }
    }
    entries
}

fn scan(
    path: PathBuf,
    filter: String,
    remember: bool,
    remaining: Option<ReadDir>,
) -> Result<Batch> {
    let append = remaining.is_some();
    let mut batch = Batch {
        path,
        filter,
        remember,
        append,
        entries: vec![],
        remaining: None,
        scanned: 0,
    };
    if batch.path.as_os_str().is_empty() {
        batch.entries = home();
        return Ok(batch);
    }
    check_directory(&batch.path)?;
    let mut dir = match remaining {
        Some(iter) => iter,
        None => fs::read_dir(&batch.path)?,
    };
    let needle = batch.filter.to_lowercase();
    while batch.entries.len() < MAX_PAGE && batch.scanned < SCAN_LIMIT {
        let Some(next) = dir.next() else {
            return Ok(batch);
        };
        batch.scanned += 1;
        let Ok(item) = next else { continue };
        let Some(name) = item.file_name().to_str().map(str::to_owned) else {
            continue;
        };
        if !name.to_lowercase().contains(&needle) {
            continue;
        }
        let Ok(attrs) = item.metadata() else { continue };
        if attrs.file_attributes() & SKIP != 0 {
            continue;
        }
        let raw = windows::Win32::Foundation::FILETIME {
            dwLowDateTime: attrs.last_write_time() as u32,
            dwHighDateTime: (attrs.last_write_time() >> 32) as u32,
        };
        let mut local = windows::Win32::Foundation::FILETIME::default();
        let modified = if unsafe {
            windows::Win32::Storage::FileSystem::FileTimeToLocalFileTime(&raw, &mut local)
        }
        .is_ok()
        {
            let ticks = (u64::from(local.dwHighDateTime) << 32) | u64::from(local.dwLowDateTime);
            let seconds = (ticks / 10_000_000) as i64 - 11_644_473_600;
            chrono::DateTime::from_timestamp(seconds, 0)
                .map(|t| t.format("%Y/%m/%d %H:%M").to_string())
                .unwrap_or_default()
        } else {
            String::new()
        };
        batch.entries.push(json!({"name":name,"directory":attrs.is_dir(),"path":item.path(),"size":attrs.len(),"modified":modified}));
    }
    batch.remaining = Some(dir);
    Ok(batch)
}

impl Files {
    pub(super) fn poll(&mut self, view: &Browser) -> Result<()> {
        let Some(result) = self.pending.as_ref().map(|p| p.try_recv()) else {
            return Ok(());
        };
        let data = match result {
            Err(mpsc::TryRecvError::Empty) => return Ok(()),
            Err(_) => Err("文件读取中断".to_owned()),
            Ok(value) => value,
        };
        self.pending = None;
        let batch = match data {
            Ok(batch) => batch,
            Err(error) => return view.send(json!({"type":"page","error":error})),
        };
        if batch.remember && batch.path != self.current {
            if self.history.len() >= 128 {
                self.history.remove(0);
            }
            self.history.push(self.current.clone());
        }
        if !batch.append {
            self.offered.clear();
        }
        self.current = batch.path;
        self.filter = batch.filter;
        self.remaining = batch.remaining;
        for entry in &batch.entries {
            if let Some(path) = entry["path"].as_str() {
                self.offered.insert(path.into(), entry["directory"] == true);
            }
        }
        view.send(json!({"type":"page","append":batch.append,"entries":batch.entries,
            "path":self.current,"parent":self.current.parent().unwrap_or(Path::new("")),"more":self.remaining.is_some(),
            "scanned":batch.scanned,"error":"","canBack":!self.history.is_empty()}))
    }

    pub(super) fn dispatch(
        &mut self,
        owner: HWND,
        view: &Browser,
        action: &str,
        value: &str,
    ) -> Result<bool> {
        let mut remember = false;
        let mut filter = String::new();
        let mut cursor = None;
        let target = match action {
            "home" => PathBuf::new(),
            "pick" => {
                let Some(path) = crate::addons::pick_directory(owner, w!("选择要浏览的文件夹"))?
                else {
                    return Ok(false);
                };
                remember = true;
                path
            }
            "open" => {
                let path = PathBuf::from(value);
                let folder = self
                    .offered
                    .get(&path)
                    .copied()
                    .ok_or("此文件未在当前列表中，请刷新页面")?;
                if !folder {
                    check_directory(&self.current)?;
                    let attrs = fs::symlink_metadata(&path)?;
                    if path.parent() != Some(self.current.as_path())
                        || !attrs.is_file()
                        || attrs.file_attributes() & SKIP != 0
                    {
                        return Err("文件已移动或不可用".into());
                    }
                    crate::local_tools::shell(owner, value)?;
                    return Ok(true);
                }
                remember = true;
                path
            }
            "up" => {
                remember = true;
                self.current
                    .parent()
                    .map(Path::to_owned)
                    .unwrap_or_default()
            }
            "back" => {
                let Some(path) = self.history.pop() else {
                    return Ok(false);
                };
                path
            }
            "filter" if !self.current.as_os_str().is_empty() => {
                filter = value.trim().chars().take(100).collect();
                self.current.clone()
            }
            "more" => {
                let Some(iter) = self.remaining.take() else {
                    return Ok(false);
                };
                cursor = Some(iter);
                filter = self.filter.clone();
                self.current.clone()
            }
            "explorer" => {
                if self.current.as_os_str().is_empty() {
                    crate::local_tools::shell(owner, "shell:MyComputerFolder")?;
                } else {
                    check_directory(&self.current)?;
                    crate::local_tools::shell(owner, &self.current.to_string_lossy())?;
                }
                return Ok(false);
            }
            "copy" if !self.current.as_os_str().is_empty() => {
                crate::host::workspace::clipboard(owner, &self.current.to_string_lossy())?;
                return Ok(false);
            }
            _ => return Ok(false),
        };
        let (tx, rx) = mpsc::channel();
        thread::Builder::new()
            .name("PrismGlass file shelf".into())
            .spawn(move || {
                let _ = tx.send(scan(target, filter, remember, cursor).map_err(|e| e.to_string()));
            })?;
        self.pending = Some(rx);
        view.send(json!({"type":"loading"}))?;
        Ok(false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn file_pages_stop_at_80_preserve_the_iterator_and_do_not_descend() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        for index in 0..96 {
            fs::write(tmp.path().join(format!("record-{index}.txt")), "ok")?;
        }
        let child = tmp.path().join("subfolder");
        fs::create_dir(&child)?;
        fs::write(child.join("record-excluded.txt"), "")?;
        let first = scan(tmp.path().into(), "record-".into(), true, None)?;
        assert_eq!(first.entries.len(), 80);
        let next = scan(tmp.path().into(), "record-".into(), false, first.remaining)?;
        assert_eq!(next.entries.len(), 16);
        assert!(next.append && next.remaining.is_none());
        assert!(check_directory(Path::new("../sibling")).is_err());
        assert!(check_directory(&child.join("..")).is_err());
        Ok(())
    }
}
