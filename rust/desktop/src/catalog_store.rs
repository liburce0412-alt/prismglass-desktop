//! Optimistic catalog writes. All cooperating desktop/workbench processes use
//! the same lock on a stable sidecar, not a replaceable data file.
use crate::Result;
use serde_json::Value;
use std::{
    fs::{self, File, OpenOptions},
    io::{self, Read},
    path::Path,
    sync::Arc,
};

const MAX_BYTES: usize = 4 * 1024 * 1024;
const DATA: &str = "app-center.json";
const LOCK: &str = "app-center.lock";

struct CatalogLock(File);

impl CatalogLock {
    fn acquire(root: &Path) -> Result<Self> {
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(root.join(LOCK))?;
        file.try_lock()
            .map_err(|e| format!("应用库正由另一窗口保存或无法锁定，请重试：{e}"))?;
        Ok(Self(file))
    }
}

impl Drop for CatalogLock {
    fn drop(&mut self) {
        // On Unix a forked child can retain the same open file description
        // until it execs, even with CLOEXEC. Closing only our descriptor can
        // leave a finished write's lock held. Unlock explicitly on every exit;
        // closing still provides the OS fallback without changing the result
        // of a write that has already been committed.
        let _ = self.0.unlock();
    }
}

#[derive(Default, Clone, PartialEq, Eq)]
pub(crate) struct Observed(Option<Arc<[u8]>>);

fn too_large() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        "应用库文件超过 4 MiB，原记录已保留",
    )
}

fn observe(root: &Path) -> Result<Observed> {
    let file = match File::open(root.join(DATA)) {
        Ok(file) => file,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Observed::default()),
        Err(e) => return Err(e.into()),
    };
    let mut bytes = Vec::new();
    file.take(MAX_BYTES as u64 + 1).read_to_end(&mut bytes)?;
    if bytes.len() > MAX_BYTES {
        return Err(too_large().into());
    }
    Ok(Observed(Some(bytes.into())))
}

impl Observed {
    fn json(&self) -> Result<Option<Value>> {
        let document: Option<Value> = self.0.as_deref().map(serde_json::from_slice).transpose()?;
        if document
            .as_ref()
            .is_some_and(|data| data["schema"].as_u64() != Some(1))
        {
            return Err("应用目录格式不可用，原记录已保留。".into());
        }
        Ok(document)
    }

    pub(crate) fn load(root: &Path) -> Result<(Self, Option<Value>)> {
        let state = observe(root)?;
        let json = state.json()?;
        Ok((state, json))
    }

    pub(crate) fn save(&mut self, root: &Path, known: Value) -> Result<()> {
        // The loaded schema is understood, but newer writers may add keys to it.
        let mut full = self.json()?.unwrap_or_else(|| serde_json::json!({}));
        let target = full.as_object_mut().ok_or("应用目录格式不可用")?;
        target.extend(known.as_object().ok_or("应用目录格式不可用")?.clone());
        let mut bytes = serde_json::to_vec_pretty(&full)?;
        bytes.push(b'\n');
        if bytes.len() > MAX_BYTES {
            return Err(too_large().into());
        }

        fs::create_dir_all(root)?;
        let _lock = CatalogLock::acquire(root)?;
        if *self != observe(root)? {
            return Err("应用库刚刚被外部修改，请刷新应用库或重新打开后重试。".into());
        }
        crate::settings_file::save_bytes(&root.join(DATA), &bytes)?;
        self.0 = Some(bytes.into());
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn stale_create_replace_delete_and_invalid_or_oversized_files_are_non_destructive() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path();
        let path = dir.join(DATA);
        let write = |state: &mut Observed, v| state.save(dir, json!({"schema":1,"next":v}));
        let mut saved = Observed::load(dir).unwrap().0;
        let mut earlier = saved.clone();
        write(&mut saved, 1).unwrap();
        let first = fs::read(&path).unwrap();
        assert!(write(&mut earlier, 2).is_err());
        assert_eq!(fs::read(&path).unwrap(), first);
        fs::write(&path, b"{\"schema\":1,\"future\":true}").unwrap();
        assert!(write(&mut saved, 2).is_err());
        let (mut fresh, current) = Observed::load(dir).unwrap();
        assert_eq!(current.unwrap()["future"], true);
        write(&mut fresh, 2).unwrap();
        assert_eq!(
            Observed::load(dir).unwrap().1.unwrap(),
            json!({"schema":1,"future":true,"next":2})
        );
        fs::remove_file(&path).unwrap();
        assert!(write(&mut fresh, 3).is_err() && !path.exists());
        for invalid in [b"not json".to_vec(), b"{\"schema\":2}".to_vec(), {
            let mut bytes = b"{\"schema\":1}".to_vec();
            bytes.resize(MAX_BYTES + 1, b' ');
            bytes
        }] {
            fs::write(&path, &invalid).unwrap();
            assert!(Observed::load(dir).is_err());
            assert!(write(&mut Observed::default(), 4).is_err());
            assert_eq!(fs::read(&path).unwrap(), invalid);
        }
    }

    #[cfg(unix)]
    #[test]
    fn dropping_catalog_guard_unlocks_even_with_an_inherited_file_description() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path();
        let lock = CatalogLock::acquire(dir).unwrap();
        // dup shares the same open file description as a pre-exec inherited
        // descriptor does. Keeping it live makes the race deterministic.
        let inherited = lock.0.try_clone().unwrap();
        assert!(CatalogLock::acquire(dir).is_err(), "guard did not lock");
        drop(lock);

        Observed::default()
            .save(dir, json!({"schema":1,"owner":"next"}))
            .unwrap();
        assert_eq!(Observed::load(dir).unwrap().1.unwrap()["owner"], "next");
        drop(inherited);
    }

    #[test]
    fn independent_process_rejects_busy_store_then_retries_after_handle_close() {
        const KEY: &str = "PRISMGLASS_CATALOG_TEST_OWNED_DIR";
        const STEP: &str = "PRISMGLASS_CATALOG_TEST_EXPECT_LOCK";
        if let (Some(dir), Ok(step)) = (std::env::var_os(KEY), std::env::var(STEP)) {
            let dir = std::path::PathBuf::from(dir);
            assert_eq!(dir.parent(), Some(std::env::temp_dir().as_path()));
            assert!(
                dir.file_name()
                    .unwrap()
                    .to_string_lossy()
                    .starts_with("prismglass-catalog-process-")
            );
            // This child reads the synthetic initial revision, not a stale local copy.
            let (mut seen, json) = Observed::load(&dir).unwrap();
            assert_eq!(json.unwrap(), json!({"schema":1,"owner":"parent"}));
            let result = seen.save(&dir, json!({"schema":1,"owner":"child"}));
            if step == "busy" {
                assert!(result.unwrap_err().to_string().contains("无法锁定"));
            } else {
                assert_eq!(step, "free");
                result.unwrap();
            }
            return;
        }
        let root = tempfile::Builder::new()
            .prefix("prismglass-catalog-process-")
            .tempdir()
            .unwrap();
        let dir = root.path();
        Observed::default()
            .save(dir, json!({"schema":1,"owner":"parent"}))
            .unwrap();
        let original = fs::read(dir.join(DATA)).unwrap();
        let attempt = |expected| {
            let result = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact","catalog_store::tests::independent_process_rejects_busy_store_then_retries_after_handle_close","--nocapture"])
                .env(KEY,dir).env(STEP,expected).output().unwrap();
            assert!(
                result.status.success(),
                "{}",
                String::from_utf8_lossy(&result.stderr)
            );
            assert!(String::from_utf8_lossy(&result.stdout).contains("1 passed"));
        };
        let held = CatalogLock::acquire(dir).unwrap();
        attempt("busy");
        assert_eq!(fs::read(dir.join(DATA)).unwrap(), original);
        drop(held);
        attempt("free");
        assert_eq!(Observed::load(dir).unwrap().1.unwrap()["owner"], "child");
    }

    #[test]
    fn same_revision_competing_writers_cannot_overwrite_one_another_and_can_retry() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path();
        let mut initial = Observed::default();
        initial.save(dir, json!({"schema":1})).unwrap();
        let barrier = std::sync::Barrier::new(2);
        let outcomes = std::thread::scope(|threads| {
            let jobs = [("one", 1), ("two", 2)].map(|(key, n)| {
                let mut state = initial.clone();
                let barrier = &barrier;
                threads.spawn(move || {
                    barrier.wait();
                    let saved = state.save(dir, json!({"schema":1,(key):n}));
                    (key, n, saved.map_err(|error| error.to_string()))
                })
            });
            jobs.map(|job| job.join().unwrap())
        });
        assert_eq!(
            outcomes
                .iter()
                .filter(|(_, _, result)| result.is_ok())
                .count(),
            1,
            "exclusive catalog write outcomes: {outcomes:?}"
        );
        let (lost, n, error) = outcomes
            .into_iter()
            .find_map(|(key, n, result)| result.err().map(|error| (key, n, error)))
            .unwrap();
        assert!(
            error.contains("无法锁定") || error.contains("外部修改"),
            "{error}"
        );
        let winner_bytes = fs::read(dir.join(DATA)).unwrap();
        let error = initial.save(dir, json!({"schema":1,(lost):n})).unwrap_err();
        assert!(error.to_string().contains("外部修改"), "{error}");
        assert_eq!(fs::read(dir.join(DATA)).unwrap(), winner_bytes);
        let (mut refreshed, seen) = Observed::load(dir).unwrap();
        assert!(seen.unwrap().get(lost).is_none());
        refreshed.save(dir, json!({"schema":1,(lost):n})).unwrap();
        let both = Observed::load(dir).unwrap().1.unwrap();
        assert_eq!(both, json!({"schema":1,"one":1,"two":2}));
        let stable = fs::read(dir.join(DATA)).unwrap();
        assert!(
            refreshed
                .save(dir, json!({"schema":1,"tooBig":"x".repeat(MAX_BYTES)}))
                .is_err()
        );
        assert_eq!(fs::read(dir.join(DATA)).unwrap(), stable);
    }
}
