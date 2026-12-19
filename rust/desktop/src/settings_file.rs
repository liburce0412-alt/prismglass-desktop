//! Atomic settings storage shared by Windows host features. Pure filesystem
//! behavior is testable on other hosts; only Windows sharing retries are special.
use crate::Result;
use std::{fs, io::Write, path::Path, thread, time::Duration};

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

pub(super) fn persist_json(mut file: tempfile::NamedTempFile, target: &Path) -> Result<()> {
    let mut backoff = [10, 20, 40, 80, 150].into_iter();
    loop {
        let failure = match file.persist(target) {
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
