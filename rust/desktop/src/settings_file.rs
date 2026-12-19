//! Atomic settings storage shared by Windows host features. Pure filesystem
//! behavior is testable on other hosts; only Windows sharing retries are special.
use crate::Result;
use std::{fs, io::{self, Read, Write}, path::{Path, PathBuf}, thread, time::Duration};

pub fn save_json(target: &Path, data: &serde_json::Value) -> Result<()> {
    save_with(target, |file| {
        serde_json::to_writer_pretty(&mut *file, data)?;
        file.write_all(b"\n")?;
        Ok(())
    })
}

pub(super) fn save_bytes(target: &Path, bytes: &[u8]) -> Result<()> {
    save_with(target, |file| Ok(file.write_all(bytes)?))
}

fn save_with(target: &Path, write: impl FnOnce(&mut tempfile::NamedTempFile) -> Result<()>) -> Result<()> {
    let directory = target.parent().ok_or("Settings directory is unavailable")?;
    fs::create_dir_all(directory)?;
    let mut file = tempfile::NamedTempFile::new_in(directory)?;
    write(&mut file)?;
    file.as_file().sync_all()?;
    persist_json(file, target)
}

pub(super) fn persist_json(file: tempfile::NamedTempFile, target: &Path) -> Result<()> {
    persist_checked(file, target, || Ok(()), false)
}

fn persist_checked(
    mut file: tempfile::NamedTempFile,
    target: &Path,
    mut verify: impl FnMut() -> Result<()>,
    must_be_absent: bool,
) -> Result<()> {
    let mut backoff = [10, 20, 40, 80, 150].into_iter();
    loop {
        verify()?;
        let result = if must_be_absent { file.persist_noclobber(target) } else { file.persist(target) };
        let failure = match result {
            Ok(_) => return Ok(()),
            Err(failure) => failure,
        };
        // Win32 can return access denied if a reader omits FILE_SHARE_DELETE.
        let blocked = transient_share_error(&failure.error);
        let (true, Some(delay)) = (blocked, backoff.next()) else {
            return Err(format!(
                "Could not replace settings file {}: {}",
                target.display(),
                failure.error
            )
            .into());
        };
        file = failure.file;
        thread::sleep(Duration::from_millis(delay));
    }
}


/// Explicit, byte-exact compare-and-replace for one workbench-owned file.
/// This does not claim an atomic CAS against programs that ignore the app.
pub struct FileEdit {
    target: PathBuf,
    limit: u64,
    previous: Option<Vec<u8>>,
    proposed: Vec<u8>,
    written: bool,
}

impl FileEdit {
    pub fn capture(target: PathBuf, limit: u64, proposed: Vec<u8>) -> Result<Self> {
        if proposed.len() as u64 > limit {
            return Err("设置文件过大，未覆盖原文件".into());
        }
        let previous = Self::read(&target, limit)?;
        Ok(Self { target, limit, previous, proposed, written: false })
    }

    pub fn previous(&self) -> Option<&[u8]> {
        self.previous.as_deref()
    }

    pub fn was_written(&self) -> bool {
        self.written
    }

    pub fn save(&mut self) -> Result<()> {
        self.replace(self.previous.as_deref(), &self.proposed)?;
        self.written = true;
        Ok(())
    }

    pub fn rollback(&mut self) -> Result<()> {
        if !self.written {
            return Ok(());
        }
        if let Some(previous) = &self.previous {
            self.replace(Some(&self.proposed), previous)?;
        } else {
            self.verify(Some(&self.proposed))?;
            fs::remove_file(&self.target)?;
        }
        self.written = false;
        Ok(())
    }

    fn read(target: &Path, limit: u64) -> Result<Option<Vec<u8>>> {
        let metadata = match fs::symlink_metadata(target) {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error.into()),
        };
        if !metadata.is_file() || metadata.len() > limit {
            return Err("设置文件不是普通文件或过大，未覆盖原文件".into());
        }
        let mut bytes = Vec::new();
        fs::File::open(target)?.take(limit + 1).read_to_end(&mut bytes)?;
        if bytes.len() as u64 > limit {
            return Err("设置文件过大，未覆盖原文件".into());
        }
        Ok(Some(bytes))
    }

    fn verify(&self, expected: Option<&[u8]>) -> Result<()> {
        if Self::read(&self.target, self.limit)?.as_deref() != expected {
            return Err(io::Error::new(io::ErrorKind::WouldBlock,
                "设置文件已被其他入口更改，未覆盖较新的内容").into());
        }
        Ok(())
    }

    fn replace(&self, expected: Option<&[u8]>, bytes: &[u8]) -> Result<()> {
        let directory = self.target.parent().ok_or("Settings directory is unavailable")?;
        fs::create_dir_all(directory)?;
        let mut file = tempfile::NamedTempFile::new_in(directory)?;
        file.write_all(bytes)?;
        file.as_file().sync_all()?;
        persist_checked(file, &self.target, || self.verify(expected), expected.is_none())
    }
}


#[cfg(windows)]
fn transient_share_error(error: &std::io::Error) -> bool {
    use windows::Win32::Foundation::{ERROR_ACCESS_DENIED, ERROR_LOCK_VIOLATION, ERROR_SHARING_VIOLATION, WIN32_ERROR};
    matches!(error.raw_os_error().map(|code| WIN32_ERROR(code as u32)),
        Some(ERROR_ACCESS_DENIED | ERROR_LOCK_VIOLATION | ERROR_SHARING_VIOLATION))
}

#[cfg(not(windows))]
fn transient_share_error(_: &std::io::Error) -> bool { false }

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn guarded_edit_and_rollback_preserve_the_exact_version_from_any_other_writer() -> Result<()> {
        let root = tempfile::tempdir()?;
        let file = root.path().join("dock.json");
        let base = br#"{"edgeOffset":20}"#;
        let other_bytes_same_value = br#"{ "edgeOffset": 20 }"#;
        let next = br#"{"edgeOffset":40}"#;
        fs::write(&file, base)?;
        let mut stale = FileEdit::capture(file.clone(), 1024, next.to_vec())?;
        assert_eq!(stale.previous(), Some(base.as_slice()));
        fs::write(&file, other_bytes_same_value)?;
        assert!(stale.save().is_err());
        assert!(!stale.was_written());
        assert_eq!(fs::read(&file)?, other_bytes_same_value);

        let mut edited = FileEdit::capture(file.clone(), 1024, next.to_vec())?;
        edited.save()?;
        assert!(edited.was_written());
        assert_eq!(fs::read(&file)?, next);
        fs::write(&file, b"third writer during failing multi-file save")?;
        assert!(edited.rollback().is_err());
        assert_eq!(fs::read(&file)?, b"third writer during failing multi-file save");

        fs::remove_file(&file)?;
        let mut created = FileEdit::capture(file.clone(), 1024, next.to_vec())?;
        fs::write(&file, b"other creator")?;
        assert!(created.save().is_err());
        assert_eq!(fs::read(&file)?, b"other creator");
        fs::remove_file(&file)?;
        created.save()?;
        created.rollback()?;
        assert!(!file.exists());

        fs::write(&file, other_bytes_same_value)?;
        let mut edited = FileEdit::capture(file.clone(), 1024, next.to_vec())?;
        edited.save()?;
        edited.rollback()?;
        assert_eq!(fs::read(&file)?, other_bytes_same_value);
        Ok(())
    }

    #[test]
    fn partial_write_fails_without_destroying_last_good_settings() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("settings.json");
        let previous = serde_json::json!({"future":"保留", "theme":"Sky"});
        save_json(&path, &previous).unwrap();
        let result = save_with(&path, |temp| {
            temp.write_all(b"{")?;
            Err(std::io::Error::other("synthetic interrupted write").into())
        });
        assert!(result.is_err());
        let reopened: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        assert_eq!(reopened, previous);
        assert_eq!(fs::read_dir(root.path()).unwrap().count(), 1);
        let next = serde_json::json!({"future":"保留", "theme":"Astro"});
        save_bytes(&path, &crate::appearance_file::encode(&next).unwrap()).unwrap();
        assert_eq!(crate::appearance_file::decode(fs::File::open(&path).unwrap()).unwrap(), next);
    }
}
