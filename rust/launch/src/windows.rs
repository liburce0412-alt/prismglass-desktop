use super::*;
use ring::rand::{SecureRandom, SystemRandom};
use std::{
    env,
    ffi::OsString,
    io,
    os::windows::process::CommandExt,
    process::{Child, Command, Stdio},
    ptr::null,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    thread,
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::{CloseHandle, HANDLE, WAIT_OBJECT_0, WAIT_TIMEOUT},
    System::Threading::{
        CreateEventW, OpenEventW, SetEvent, WaitForSingleObject, CREATE_NO_WINDOW,
        EVENT_MODIFY_STATE,
    },
    UI::WindowsAndMessaging::{MessageBoxW, MB_ICONERROR, MB_OK},
};

const PUBLISHER: &str = "https://github.com/liburce0412-alt/prismglass-desktop/releases/download";
const READY_ENV: &str = "PRISMGLASS_READY_EVENT";
fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

struct Event(HANDLE);
impl Drop for Event {
    fn drop(&mut self) {
        unsafe {
            CloseHandle(self.0);
        }
    }
}

fn prefix(product: &str) -> String {
    format!("Local\\PrismGlass.Ready.{product}.")
}

/// Notify only the launcher that started this instance, after its usable entry is ready.
pub fn signal_ready(product: &str) {
    let Ok(name) = env::var(READY_ENV) else {
        return;
    };
    if !name
        .strip_prefix(&prefix(product))
        .is_some_and(|suffix| hex(suffix, 32))
    {
        return;
    }
    let handle = unsafe { OpenEventW(EVENT_MODIFY_STATE, 0, wide(&name).as_ptr()) };
    if !handle.is_null() {
        let event = Event(handle);
        unsafe {
            SetEvent(event.0);
        }
    }
}

fn new_event(product: Product) -> Result<(String, Event)> {
    let mut nonce = [0u8; 16];
    SystemRandom::new()
        .fill(&mut nonce)
        .map_err(|_| anyhow::anyhow!("Windows RNG unavailable"))?;
    let suffix: String = nonce.iter().map(|b| format!("{b:02x}")).collect();
    let name = prefix(product.id()) + &suffix;
    let handle = unsafe { CreateEventW(null(), 1, 0, wide(&name).as_ptr()) };
    ensure!(!handle.is_null(), "cannot create host readiness event");
    Ok((name, Event(handle)))
}

#[derive(Default)]
struct Download {
    stopped: AtomicBool,
    child: Mutex<Option<Child>>,
}

impl Download {
    fn stop(&self) {
        self.stopped.store(true, Ordering::Release);
        if let Ok(mut slot) = self.child.lock() {
            if let Some(child) = slot.as_mut() {
                let _ = child.kill();
            }
        }
    }

    fn pipe(&self, command: &mut Command, maximum: u64, output: &mut dyn Write) -> Result<()> {
        let reader = {
            let mut slot = self
                .child
                .lock()
                .map_err(|_| anyhow::anyhow!("download lock failed"))?;
            ensure!(
                !self.stopped.load(Ordering::Acquire),
                "update check stopped"
            );
            let mut child = command
                .creation_flags(CREATE_NO_WINDOW)
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .spawn()?;
            let reader = child.stdout.take().context("download pipe")?;
            *slot = Some(child);
            reader
        };
        let result = io::copy(&mut reader.take(maximum + 1), output);
        let mut child = self
            .child
            .lock()
            .map_err(|_| anyhow::anyhow!("download lock failed"))?
            .take()
            .context("download process")?;
        if !matches!(&result, Ok(bytes) if *bytes <= maximum) {
            let _ = child.kill();
        }
        let status = child.wait()?;
        ensure!(result? <= maximum, "download exceeds expected size");
        ensure!(status.success(), "release download failed ({status})");
        Ok(())
    }
}

fn transfer(
    session: &Download,
    url: &str,
    maximum: u64,
    output: &mut dyn Write,
    certificate: Option<&Path>,
) -> Result<()> {
    let curl = PathBuf::from(env::var_os("SystemRoot").context("Windows directory missing")?)
        .join("System32/curl.exe");
    let mut command = Command::new(curl);
    command.args([
        "--disable",
        "--silent",
        "--show-error",
        "--fail",
        "--location",
        "--max-redirs",
        "5",
        "--proto",
        "=https",
        "--proto-redir",
        "=https",
        "--connect-timeout",
        "8",
        "--max-time",
        "300",
        "--user-agent",
        "PrismGlass-Update/1",
    ]);
    if let Some(cert) = certificate {
        command
            .arg("--cacert")
            .arg(cert)
            .arg("--noproxy")
            .arg("127.0.0.1");
    }
    session.pipe(command.args(["--url", url]), maximum, output)
}

fn while_desktop_updates_allowed<T>(
    root: &Path,
    session: &Download,
    operation: impl FnOnce() -> Result<T>,
) -> Result<T> {
    thread::scope(|scope| {
        let (done, finished) = std::sync::mpsc::channel::<()>();
        scope.spawn(move || loop {
            match finished.recv_timeout(Duration::from_millis(100)) {
                Ok(_) | Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                    if !update_policy::automatic(root, Product::Desktop).unwrap_or(false) {
                        session.stop(); // stop even a currently stalled payload subprocess
                        break;
                    }
                }
            }
        });
        let result = operation();
        drop(done);
        result
    })
}

fn check(
    root: &Path,
    product: Product,
    session: &Download,
    manual: bool,
) -> Result<update_policy::Check> {
    let automatic = update_policy::automatic(root, product)?;
    if !manual && !automatic {
        return Ok(update_policy::Check {
            available: None,
            staged: false,
        });
    }
    // Companion retains its previous manual-check behavior; only Desktop changes.
    let companion_manual = manual && product == Product::Companion;
    let allowed_at_start = companion_manual || automatic;
    let operation = || {
        update_policy::query(
            root,
            product,
            PUBLISHER,
            || {
                Ok(allowed_at_start
                    && (companion_manual || update_policy::automatic(root, product)?))
            },
            |url, limit, out| transfer(session, url, limit, out, None),
        )
    };
    if product == Product::Desktop && automatic {
        while_desktop_updates_allowed(root, session, operation)
    } else {
        operation()
    }
}

fn host(root: &Path, product: Product, release: &Release, args: &[OsString]) -> Command {
    let directory = release.dir(root);
    let mut command = Command::new(directory.join(product.files()[0]));
    command
        .current_dir(directory)
        .env_remove(READY_ENV)
        .args(args);
    command
}

fn run_trial(root: &Path, product: Product, release: &Release, args: &[OsString]) -> Result<Child> {
    verify_release(root, product, release)?;
    let (name, event) = new_event(product)?;
    let mut child = host(root, product, release, args)
        .env(READY_ENV, name)
        .spawn()?;
    let started = Instant::now();
    loop {
        match unsafe { WaitForSingleObject(event.0, 100) } {
            WAIT_OBJECT_0 => return Ok(child),
            WAIT_TIMEOUT if started.elapsed() < Duration::from_secs(60) => {
                if let Some(status) = child.try_wait()? {
                    bail!("candidate exited before readiness ({status})")
                }
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                bail!("candidate never reported readiness")
            }
        }
    }
}

fn companion_data(args: &[OsString]) -> Result<PathBuf> {
    if let Some(arg) = args.windows(2).find(|pair| pair[0] == "--data-dir") {
        let path = PathBuf::from(&arg[1]);
        ensure!(path.is_absolute(), "invalid companion data directory");
        return Ok(path);
    }
    Ok(
        PathBuf::from(env::var_os("LOCALAPPDATA").context("missing LOCALAPPDATA")?)
            .join("PrismGlassCompanion"),
    )
}

fn run(root: &Path, product: Product, args: &[OsString]) -> Result<i32> {
    let installed = seed(root, product)?;
    let guard = lock_file(&root.join("host.lock"))?;
    let switch_owner = match guard.try_lock() {
        Ok(()) => true,
        Err(std::fs::TryLockError::WouldBlock) => false,
        Err(std::fs::TryLockError::Error(error)) => return Err(error.into()),
    };
    let mut settings = state(root, product)?;
    let current = settings.active.clone().unwrap_or(installed);
    let first = args.first().and_then(|arg| arg.to_str()).unwrap_or("");
    match first {
        "--update-status" => {
            println!(
                "{}",
                serde_json::json!({"active":current, "previous":settings.previous,
                "pending":offered(root, product, &settings, &current)?, "failed":settings.failed,
                "automatic":update_policy::automatic(root, product)?})
            );
            return Ok(0);
        }
        "--check-updates" => {
            let checked = check(root, product, &Download::default(), true)?;
            println!("staged={}", checked.staged);
            if product == Product::Desktop {
                if let Some(version) = checked.available {
                    println!("available={version}");
                }
            }
            return Ok(0);
        }
        "--can-maintain" => {
            ensure!(switch_owner, "application is running");
            return Ok(0);
        }
        "--remove-update-files" => {
            ensure!(switch_owner, "application is running");
            remove_versions(root, product)?;
            return Ok(0);
        }
        "--automatic-updates" => {
            let enabled = match args.get(1).and_then(|arg| arg.to_str()) {
                Some("on") => true,
                Some("off") => false,
                _ => bail!("use --automatic-updates on or off"),
            };
            update_policy::set_automatic(root, product, enabled)?;
            return Ok(0);
        }
        "--rollback" => {
            ensure!(switch_owner, "close this application before rolling back");
            rollback(root, product)?;
            return Ok(0);
        }
        "--version" | "--build-info" | "--help" | "-h" => {
            return Ok(host(root, product, &current, args)
                .status()?
                .code()
                .unwrap_or(1))
        }
        _ => {}
    }
    if !switch_owner {
        // An existing product instance handles activation. Never switch builds under its process.
        host(root, product, &current, args).spawn()?;
        return Ok(0);
    }
    let mut process = None;
    let pending = offered(root, product, &settings, &current).unwrap_or_else(|error| {
        let _ = fs::write(root.join("last-update-error.txt"), error.to_string());
        None
    });
    let stream_guard = if product == Product::Companion && pending.is_some() {
        let data = companion_data(args)?;
        fs::create_dir_all(&data)?;
        match lock_companion_stream(&data) {
            Ok(file) => Some(file),
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => None,
            Err(error) => return Err(error.into()),
        }
    } else {
        None
    };
    if let Some(candidate) =
        pending.filter(|_| product == Product::Desktop || stream_guard.is_some())
    {
        settings.failed = Some(candidate.clone());
        write(&root.join("active.json"), &settings)?;
        match run_trial(root, product, &candidate, args) {
            Ok(child) => {
                settings.previous = Some(current.clone());
                settings.active = Some(candidate);
                settings.failed = None;
                write(&root.join("active.json"), &settings)?;
                process = Some(child);
            }
            Err(error) => {
                let _ = fs::write(root.join("last-update-error.txt"), error.to_string());
            }
        }
    }
    drop(stream_guard);
    let mut child = match process {
        Some(child) => child,
        None => host(root, product, &current, args).spawn()?,
    };
    let downloads = Arc::new(Download::default());
    let updater =
        if (args.is_empty() || first == "--hidden") && update_policy::automatic(root, product)? {
            let root = root.to_owned();
            let session = Arc::clone(&downloads);
            Some(thread::spawn(move || {
                if let Err(error) = check(&root, product, &session, false) {
                    if !session.stopped.load(Ordering::Acquire) {
                        let _ = fs::write(root.join("last-update-error.txt"), error.to_string());
                    }
                }
            }))
        } else {
            None
        };
    let status = child.wait();
    downloads.stop();
    if let Some(task) = updater {
        let _ = task.join();
    }
    Ok(status?.code().unwrap_or(1))
}

fn ordinary(path: &Path) -> bool {
    use std::os::windows::fs::MetadataExt;
    fs::symlink_metadata(path).is_ok_and(|m| m.file_attributes() & 0x400 == 0)
}

fn remove_versions(root: &Path, product: Product) -> Result<()> {
    let versions = root.join("versions");
    ensure!(
        ordinary(root) && ordinary(&versions),
        "unexpected installation directory"
    );
    for entry in fs::read_dir(&versions)? {
        let folder = entry?.path();
        let manifest = folder.join("manifest.json");
        if !ordinary(&folder) || !ordinary(&manifest) {
            continue;
        }
        let Ok(record) = read::<Manifest>(&manifest) else {
            continue;
        };
        if record.validate(product).is_err() || record.release.dir(root) != folder {
            continue;
        }
        for asset in &record.files {
            let path = folder.join(&asset.path);
            if ordinary(path.parent().unwrap()) && ordinary(&path) && verify(&path, asset).is_ok() {
                fs::remove_file(path)?;
            }
        }
        fs::remove_file(manifest)?;
        let _ = fs::remove_dir(folder.join("media"));
        let _ = fs::remove_dir(folder);
    }
    Ok(())
}

#[cfg(test)]
#[test]
fn exit_cancels_a_stalled_download() {
    let download = Arc::new(Download::default());
    let worker = Arc::clone(&download);
    let stalled = thread::spawn(move || {
        let system = PathBuf::from(env::var_os("SystemRoot").unwrap());
        let mut command =
            Command::new(system.join("System32/WindowsPowerShell/v1.0/powershell.exe"));
        command.args([
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            "Start-Sleep -Seconds 15",
        ]);
        worker.pipe(&mut command, 128, &mut io::sink()).is_err()
    });
    let start = Instant::now();
    while download.child.lock().unwrap().is_none() && start.elapsed() < Duration::from_secs(5) {
        thread::sleep(Duration::from_millis(5));
    }
    assert!(download.child.lock().unwrap().is_some());
    let closing = Instant::now();
    download.stop();
    assert!(stalled.join().unwrap());
    assert!(closing.elapsed() < Duration::from_secs(3));
}

#[cfg(test)]
#[test]
#[ignore = "Test-ProductUpdate.ps1 supplies two real builds and an isolated, verified TLS origin"]
fn fetch_local_release() -> Result<()> {
    let root =
        PathBuf::from(env::var_os("PRISMGLASS_TEST_INSTALL").context("missing test install")?);
    let cert = PathBuf::from(env::var_os("PRISMGLASS_TEST_CA").context("missing test CA")?);
    let port: u16 = env::var("PRISMGLASS_TEST_PORT")?.parse()?;
    let product = match env::var("PRISMGLASS_TEST_PRODUCT")?.as_str() {
        "desktop" => Product::Desktop,
        "companion" => Product::Companion,
        _ => bail!("unknown test product"),
    };
    let session = Download::default();
    let result = update_policy::query(
        &root,
        product,
        &format!("https://127.0.0.1:{port}"),
        || Ok(true), // explicit isolated fixture, not production consent
        |url, size, out| transfer(&session, url, size, out, Some(&cert)),
    );
    if env::var_os("PRISMGLASS_TEST_CORRUPT").is_some() {
        ensure!(
            result.is_err() && !root.join("active.json").exists(),
            "corrupt release was accepted"
        );
    } else {
        ensure!(result?.staged, "expected a new release");
    }
    Ok(())
}

pub fn launch(product: Product) -> i32 {
    let args: Vec<_> = env::args_os().skip(1).collect();
    let result = env::current_exe().map_err(Into::into).and_then(|exe| {
        run(
            exe.parent().context("missing install directory")?,
            product,
            &args,
        )
    });
    match result {
        Ok(code) => code,
        Err(error) => {
            let message = format!("PrismGlass 启动或更新失败\n{error:#}");
            eprintln!("{message}");
            if args.is_empty() {
                unsafe {
                    MessageBoxW(
                        std::ptr::null_mut(),
                        wide(&message).as_ptr(),
                        wide("PrismGlass").as_ptr(),
                        MB_OK | MB_ICONERROR,
                    );
                }
            }
            1
        }
    }
}

#[cfg(test)]
mod fixture_lifecycle;

#[cfg(test)]
#[test]
fn revoking_desktop_updates_stops_an_inflight_synthetic_payload() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let root = temp.path().to_owned();
    update_policy::set_automatic(&root, Product::Desktop, true)?;
    let session = Arc::new(Download::default());
    let worker = Arc::clone(&session);
    let dir = root.clone();
    let process = thread::spawn(move || {
        while_desktop_updates_allowed(&dir, &worker, || {
            let system = PathBuf::from(env::var_os("SystemRoot").unwrap());
            let mut command =
                Command::new(system.join("System32/WindowsPowerShell/v1.0/powershell.exe"));
            command.args([
                "-NoProfile",
                "-NonInteractive",
                "-Command",
                "Start-Sleep -Seconds 15",
            ]);
            worker.pipe(&mut command, 128, &mut io::sink())
        })
    });
    let start = Instant::now();
    while session.child.lock().unwrap().is_none() && start.elapsed() < Duration::from_secs(5) {
        thread::sleep(Duration::from_millis(5));
    }
    assert!(session.child.lock().unwrap().is_some());
    let before = Instant::now();
    update_policy::set_automatic(&root, Product::Desktop, false)?;
    assert!(process.join().unwrap().is_err());
    assert!(before.elapsed() < Duration::from_secs(5));
    assert!(!root.join("offered.json").exists());
    Ok(())
}
