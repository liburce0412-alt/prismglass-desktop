use std::{
    cell::RefCell,
    collections::BTreeMap,
    ffi::{OsStr, OsString},
    io::{self, BufRead, Read, Write},
    os::windows::{ffi::OsStringExt, process::CommandExt},
    path::Path,
    process::{Child, ChildStdin, Command, Stdio},
    rc::Rc,
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

use serde_json::{Value, json};
use windows::{
    Win32::{
        Foundation::{CloseHandle, FILETIME, HANDLE, HWND, POINT, RECT},
        System::Threading::{
            CREATE_NO_WINDOW, GetProcessTimes, OpenProcess, PROCESS_NAME_WIN32,
            PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
        },
        UI::WindowsAndMessaging::*,
    },
    core::{PWSTR, w},
};

use crate::{
    Result,
    stage::{Identity, close_rect, placement, window_rect},
};

const SIZE: u64 = 4096;
const MARK: windows::core::PCWSTR = w!("PrismGlass.RustDesktop.WindowRecovery.v1");

#[derive(Clone, Copy)]
pub enum Position {
    Bounds(RECT),
    Minimized(RECT),
    Restored(RECT),
    Maximized(RECT),
}

impl Position {
    pub fn observe(hwnd: HWND) -> Result<Self> {
        unsafe {
            if IsIconic(hwnd).as_bool() {
                return Ok(Self::Minimized(placement(hwnd)?.rcNormalPosition));
            }
            if IsZoomed(hwnd).as_bool() {
                return Ok(Self::Maximized(window_rect(hwnd)?));
            }
        }
        Ok(Self::Bounds(window_rect(hwnd)?))
    }

    pub fn matches(self, hwnd: HWND) -> bool {
        unsafe {
            let iconic = IsIconic(hwnd).as_bool();
            let maximized = IsZoomed(hwnd).as_bool();
            match self {
                Self::Minimized(rect) => {
                    iconic && placement(hwnd).is_ok_and(|p| close_rect(p.rcNormalPosition, rect))
                }
                Self::Maximized(rect) => {
                    maximized && !iconic && window_rect(hwnd).is_ok_and(|p| close_rect(p, rect))
                }
                Self::Restored(rect) => {
                    !iconic
                        && !maximized
                        && placement(hwnd).is_ok_and(|p| close_rect(p.rcNormalPosition, rect))
                }
                Self::Bounds(rect) => {
                    !iconic && !maximized && window_rect(hwnd).is_ok_and(|p| close_rect(p, rect))
                }
            }
        }
    }

    fn wire(self) -> Value {
        match self {
            Self::Bounds(r) => json!([0, coordinates(r)]),
            Self::Minimized(r) => json!([1, coordinates(r)]),
            Self::Restored(r) => json!([2, coordinates(r)]),
            Self::Maximized(r) => json!([3, coordinates(r)]),
        }
    }

    fn read(value: &Value) -> Option<Self> {
        let rect = rect(&value[1])?;
        Some(match value[0].as_u64()? {
            0 => Self::Bounds(rect),
            1 => Self::Minimized(rect),
            2 => Self::Restored(rect),
            3 => Self::Maximized(rect),
            _ => return None,
        })
    }
}

#[derive(Clone, Copy)]
enum Effect {
    Place {
        saved: WINDOWPLACEMENT,
        prior: Position,
        next: Position,
    },
    Shell(crate::desktop_icons::ShellLayer),
}

struct Record {
    window: HWND,
    identity: Identity,
    effect: Effect,
}

impl Record {
    fn wire(&self) -> Value {
        let effect = match self.effect {
            Effect::Shell(crate::desktop_icons::ShellLayer::Icons) => json!([0]),
            Effect::Shell(crate::desktop_icons::ShellLayer::Taskbar) => json!([2]),
            Effect::Place { saved, prior, next } => json!([
                1,
                [
                    saved.flags.0,
                    saved.showCmd,
                    [saved.ptMinPosition.x, saved.ptMinPosition.y],
                    [saved.ptMaxPosition.x, saved.ptMaxPosition.y],
                    coordinates(saved.rcNormalPosition)
                ],
                prior.wire(),
                next.wire()
            ]),
        };
        json!([
            self.window.0 as usize as u64,
            self.identity.process,
            self.identity.thread,
            self.identity.birth,
            effect
        ])
    }

    fn read(value: &Value) -> Option<Self> {
        let window = HWND(usize::try_from(value[0].as_u64()?).ok()? as _);
        let identity = Identity {
            process: u32::try_from(value[1].as_u64()?).ok()?,
            thread: u32::try_from(value[2].as_u64()?).ok()?,
            birth: value[3].as_u64()?,
        };
        let data = &value[4];
        let effect = match data[0].as_u64()? {
            0 => Effect::Shell(crate::desktop_icons::ShellLayer::Icons),
            2 => Effect::Shell(crate::desktop_icons::ShellLayer::Taskbar),
            1 => {
                let original = &data[1];
                let saved = WINDOWPLACEMENT {
                    length: size_of::<WINDOWPLACEMENT>() as u32,
                    flags: WINDOWPLACEMENT_FLAGS(u32::try_from(original[0].as_u64()?).ok()?),
                    showCmd: u32::try_from(original[1].as_u64()?).ok()?,
                    ptMinPosition: point(&original[2])?,
                    ptMaxPosition: point(&original[3])?,
                    rcNormalPosition: rect(&original[4])?,
                };
                Effect::Place {
                    saved,
                    prior: Position::read(&data[2])?,
                    next: Position::read(&data[3])?,
                }
            }
            _ => return None,
        };
        Some(Self {
            window,
            identity,
            effect,
        })
    }

    fn recover(self, owner: HANDLE) {
        if !is_owned(self.window, self.identity, owner) {
            return;
        }
        let complete = match self.effect {
            Effect::Place { saved, prior, next } => {
                (!prior.matches(self.window) && !next.matches(self.window))
                    || restore_placement(self.window, saved).is_ok()
            }
            Effect::Shell(layer) => layer.reveal(self.window),
        };
        if complete {
            release(self.window, self.identity, owner);
        }
    }
}

fn coordinate(value: &Value) -> Option<i32> {
    i32::try_from(value.as_i64()?).ok()
}

fn point(value: &Value) -> Option<POINT> {
    Some(POINT {
        x: coordinate(&value[0])?,
        y: coordinate(&value[1])?,
    })
}

fn rect(value: &Value) -> Option<RECT> {
    Some(RECT {
        left: coordinate(&value[0])?,
        top: coordinate(&value[1])?,
        right: coordinate(&value[2])?,
        bottom: coordinate(&value[3])?,
    })
}

fn coordinates(bounds: RECT) -> [i32; 4] {
    [bounds.left, bounds.top, bounds.right, bounds.bottom]
}

struct Process(HANDLE);
impl Drop for Process {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

fn owner_marker(pid: u32, verify_image: bool) -> Result<HANDLE> {
    unsafe {
        let process = Process(OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid)?);
        let mut origin = FILETIME::default();
        let (mut exit, mut kernel, mut user) = (origin, origin, origin);
        GetProcessTimes(process.0, &mut origin, &mut exit, &mut kernel, &mut user)?;
        if verify_image {
            let mut name = [0u16; 32_768];
            let mut length = name.len() as u32;
            QueryFullProcessImageNameW(
                process.0,
                PROCESS_NAME_WIN32,
                PWSTR(name.as_mut_ptr()),
                &mut length,
            )?;
            let name = OsString::from_wide(&name[..length as usize]);
            let ours = std::env::current_exe()?;
            if !Path::new(&name)
                .to_string_lossy()
                .eq_ignore_ascii_case(&ours.to_string_lossy())
            {
                return Err("窗口复原只接受同一 PrismGlass 宿主".into());
            }
        }
        let birth = (u64::from(origin.dwHighDateTime) << 32) | u64::from(origin.dwLowDateTime);
        Ok(HANDLE(((birth ^ (u64::from(pid) << 21)) as usize | 1) as _))
    }
}

fn is_owned(window: HWND, identity: Identity, marker: HANDLE) -> bool {
    if Identity::of(window) != Some(identity) {
        return false;
    }
    unsafe { GetPropW(window, MARK) == marker }
}

fn release(window: HWND, identity: Identity, marker: HANDLE) {
    if is_owned(window, identity, marker) {
        unsafe {
            let _ = RemovePropW(window, MARK);
        }
    }
}

pub fn restore_placement(window: HWND, mut saved: WINDOWPLACEMENT) -> Result<()> {
    saved.flags |= WPF_ASYNCWINDOWPLACEMENT;
    unsafe {
        SetWindowPlacement(window, &saved)?;
    }
    Ok(())
}

struct Watcher {
    pipe: ChildStdin,
    child: Child,
    marker: HANDLE,
}

impl Watcher {
    fn spawn() -> Result<Self> {
        let pid = std::process::id();
        let marker = owner_marker(pid, false)?;
        let mut child = Command::new(std::env::current_exe()?)
            .arg("--window-recovery")
            .arg(pid.to_string())
            .arg((marker.0 as usize).to_string())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW.0)
            .spawn()?;
        let pipe = child.stdin.take().ok_or("窗口复原无法接收所有权")?;
        let mut output = child.stdout.take().ok_or("窗口复原无法发送就绪状态")?;
        let (ready, confirmation) = mpsc::sync_channel(1);
        thread::Builder::new()
            .name("PrismGlass window recovery readiness".into())
            .spawn(move || {
                let mut value = [0];
                let _ = ready.send(output.read_exact(&mut value).is_ok() && value[0] == 1);
            })?;
        if !matches!(confirmation.recv_timeout(Duration::from_secs(1)), Ok(true)) {
            let _ = child.kill();
            let _ = child.wait();
            return Err("窗口复原进程未就绪。".into());
        }
        Ok(Self {
            pipe,
            child,
            marker,
        })
    }

    fn protect(&mut self, record: &Record) -> Result<()> {
        if self.child.try_wait()?.is_some() {
            return Err("窗口复原进程已退出".into());
        }
        if Identity::of(record.window) != Some(record.identity) {
            return Err("窗口在复原前已变化".into());
        }
        let current = unsafe { GetPropW(record.window, MARK) };
        if !current.is_invalid() && current != self.marker {
            return Err("该窗口正在由另一 PrismGlass 会话复原".into());
        }
        let new = current.is_invalid();
        if new {
            unsafe {
                SetPropW(record.window, MARK, Some(self.marker))?;
            }
        }
        let mut message = serde_json::to_vec(&record.wire())?;
        message.push(b'\n');
        if let Err(error) = self.pipe.write_all(&message) {
            if new {
                release(record.window, record.identity, self.marker);
            }
            return Err(error.into());
        }
        Ok(())
    }
}

// The pipe belongs to the GUI process. Its reader stays alive long enough to restore owned
// foreign HWNDs on both normal teardown and abrupt GUI-process exit.
#[derive(Clone, Default)]
pub struct Recovery(Rc<RefCell<Option<Watcher>>>);

impl Recovery {
    fn protect(&self, record: Record) -> Result<()> {
        let mut watch = self.0.borrow_mut();
        if watch.is_none() {
            *watch = Some(Watcher::spawn()?);
        }
        watch.as_mut().unwrap().protect(&record)
    }

    pub fn place(
        &self,
        window: HWND,
        identity: Identity,
        saved: WINDOWPLACEMENT,
        prior: Position,
        next: Position,
    ) -> Result<()> {
        self.protect(Record {
            window,
            identity,
            effect: Effect::Place { saved, prior, next },
        })
    }

    pub fn shell(
        &self,
        window: HWND,
        identity: Identity,
        layer: crate::desktop_icons::ShellLayer,
    ) -> Result<()> {
        self.protect(Record {
            window,
            identity,
            effect: Effect::Shell(layer),
        })
    }

    pub fn release(&self, window: HWND, identity: Identity) {
        if let Some(watch) = self.0.borrow().as_ref() {
            release(window, identity, watch.marker);
        }
    }

    pub fn owns(&self, window: HWND, identity: Identity) -> bool {
        self.0
            .borrow()
            .as_ref()
            .is_some_and(|watch| is_owned(window, identity, watch.marker))
    }
}

pub fn watch(mut args: impl Iterator<Item = OsString>) -> Result<()> {
    let next = |args: &mut dyn Iterator<Item = OsString>| -> Result<u64> {
        Ok(args
            .next()
            .as_deref()
            .and_then(OsStr::to_str)
            .ok_or("缺少窗口复原归属")?
            .parse()?)
    };
    let pid = u32::try_from(next(&mut args)?)?;
    let token = usize::try_from(next(&mut args)?)?;
    let marker = owner_marker(pid, true)?;
    if marker.0 as usize != token || args.next().is_some() {
        return Err("窗口复原归属不匹配".into());
    }
    io::stdout().write_all(&[1])?;
    io::stdout().flush()?;
    unsafe {
        let _ = windows::Win32::UI::HiDpi::SetThreadDpiAwarenessContext(
            windows::Win32::UI::HiDpi::DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
        );
    }
    let input = io::stdin();
    let mut reader = input.lock();
    let mut records = BTreeMap::new();
    let mut bytes = Vec::new();
    loop {
        bytes.clear();
        match reader.by_ref().take(SIZE).read_until(b'\n', &mut bytes) {
            Ok(0) | Err(_) => break,
            Ok(_) if bytes.last() != Some(&b'\n') => break,
            _ => {}
        }
        if let Ok(value) = serde_json::from_slice::<Value>(&bytes) {
            if let Some(record) = Record::read(&value) {
                records.insert(record.window.0 as usize, record);
            }
        }
    }
    for record in records.into_values() {
        record.recover(marker);
    }
    Ok(())
}

fn fixture_move(window: HWND, bounds: RECT) -> Result<()> {
    unsafe {
        SetWindowPos(
            window,
            None,
            bounds.left,
            bounds.top,
            bounds.right - bounds.left,
            bounds.bottom - bounds.top,
            SWP_NOACTIVATE | SWP_NOZORDER | SWP_ASYNCWINDOWPOS,
        )?;
    }
    Ok(())
}

fn moved(bounds: RECT) -> RECT {
    RECT {
        left: bounds.left + 37,
        top: bounds.top + 31,
        right: bounds.right + 37,
        bottom: bounds.bottom + 31,
    }
}

pub fn verify_owner(args: impl Iterator<Item = OsString>) -> Result<()> {
    crate::host::require_isolated_desktop()?;
    unsafe {
        let _ = windows::Win32::UI::HiDpi::SetThreadDpiAwarenessContext(
            windows::Win32::UI::HiDpi::DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
        );
    }
    let args: Vec<_> = args.collect();
    if args.len() != 2 {
        return Err("Recovery fixture requires two synthetic windows".into());
    }
    let recovery = Recovery::default();
    for value in args {
        let hwnd = HWND(
            value
                .to_str()
                .ok_or("Invalid fixture window")?
                .parse::<usize>()? as _,
        );
        let mut title = [0u16; 64];
        let len = unsafe { GetWindowTextW(hwnd, &mut title) }.max(0) as usize;
        if String::from_utf16_lossy(&title[..len]) != "PrismGlass synthetic stage window" {
            return Err("Recovery fixture refused a non-test window".into());
        }
        let identity = Identity::of(hwnd).ok_or("Recovery fixture window closed")?;
        let before = window_rect(hwnd)?;
        let after = moved(before);
        recovery.place(
            hwnd,
            identity,
            placement(hwnd)?,
            Position::Bounds(before),
            Position::Bounds(after),
        )?;
        fixture_move(hwnd, after)?;
    }
    io::stdout().write_all(&[1])?;
    io::stdout().flush()?;
    // The test harness terminates this one process while its watcher owns two records.
    let _ = io::stdin().read(&mut [0u8; 1]);
    Ok(())
}

pub fn verify_crash(first: HWND, second: HWND) -> Result<()> {
    struct Actor(Child);
    impl Drop for Actor {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    let wait = |condition: &dyn Fn() -> bool| {
        let limit = Instant::now() + Duration::from_secs(3);
        loop {
            for window in [first, second] {
                unsafe {
                    let mut message = MSG::default();
                    while PeekMessageW(&mut message, Some(window), 0, 0, PM_REMOVE).as_bool() {
                        DispatchMessageW(&message);
                    }
                }
            }
            if condition() {
                return Ok::<_, Box<dyn std::error::Error>>(());
            }
            if Instant::now() > limit {
                return Err("Timed out reading the native recovery fixture".into());
            }
            thread::sleep(Duration::from_millis(15));
        }
    };
    let (before, other) = (window_rect(first)?, window_rect(second)?);
    let mut actor = Actor(
        Command::new(std::env::current_exe()?)
            .arg("--verify-recovery-owner")
            .args([first, second].map(|hwnd| (hwnd.0 as usize).to_string()))
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW.0)
            .spawn()?,
    );
    wait(&|| {
        Position::Bounds(moved(before)).matches(first)
            && Position::Bounds(moved(other)).matches(second)
    })?;
    let manual = moved(moved(other));
    fixture_move(second, manual)?;
    wait(&|| Position::Bounds(manual).matches(second))?;
    actor.0.kill()?;
    let status = actor.0.wait()?;
    if status.success() {
        return Err("Recovery fixture owner exited normally".into());
    }
    wait(&|| {
        Position::Bounds(before).matches(first)
            && Position::Bounds(manual).matches(second)
            && unsafe { GetPropW(first, MARK).is_invalid() && GetPropW(second, MARK).is_invalid() }
    })?;
    println!(
        "Stage recovery · forcibly stopped the owned test process · restored its live window · preserved the independently moved window"
    );
    Ok(())
}
