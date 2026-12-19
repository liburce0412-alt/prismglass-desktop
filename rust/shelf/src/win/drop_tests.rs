use std::process::{Child, Command};

use serde_json::{Value, json};
use windows::{
    Win32::UI::Input::KeyboardAndMouse::{
        GetAsyncKeyState, INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE, KEYBD_EVENT_FLAGS,
        KEYBDINPUT, KEYEVENTF_KEYUP, MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP, MOUSEEVENTF_MOVE,
        MOUSEEVENTF_MOVE_NOCOALESCE, MOUSEINPUT, SendInput, VK_LBUTTON,
    },
    core::BOOL,
};

use super::{
    tests::{WINDOW_TESTS, wait_until},
    *,
};
use crate::tests::generated;

struct Dpi(windows::Win32::UI::HiDpi::DPI_AWARENESS_CONTEXT);
impl Drop for Dpi {
    fn drop(&mut self) {
        let _ = unsafe { SetThreadDpiAwarenessContext(self.0) };
    }
}

fn work_areas() -> Vec<(bool, RECT)> {
    unsafe extern "system" fn each(handle: HMONITOR, _: HDC, _: *mut RECT, data: LPARAM) -> BOOL {
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if unsafe { GetMonitorInfoW(handle, &mut info) }.as_bool() {
            let work = unsafe { &mut *(data.0 as *mut Vec<(bool, RECT)>) };
            work.push((info.dwFlags & MONITORINFOF_PRIMARY != 0, info.rcWork));
        }
        BOOL(1)
    }
    let mut work = Vec::new();
    unsafe {
        EnumDisplayMonitors(
            None,
            None,
            Some(each),
            LPARAM((&mut work as *mut _) as isize),
        )
    }
    .ok()
    .unwrap();
    work
}

fn pointer() -> POINT {
    let mut point = POINT::default();
    unsafe { GetCursorPos(&mut point) }.unwrap();
    point
}

fn window_at(point: POINT) -> HWND {
    unsafe { GetAncestor(WindowFromPoint(point), GA_ROOT) }
}

fn send(input: &[INPUT]) -> bool {
    unsafe { SendInput(input, size_of::<INPUT>() as i32) as usize == input.len() }
}

fn button(down: bool) -> INPUT {
    INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dwFlags: if down {
                    MOUSEEVENTF_LEFTDOWN
                } else {
                    MOUSEEVENTF_LEFTUP
                },
                ..Default::default()
            },
        },
    }
}

struct Interaction {
    original: POINT,
    position: POINT,
    window: HWND,
    pressed: bool,
}

impl Interaction {
    fn new() -> Self {
        assert!(
            unsafe { GetAsyncKeyState(VK_LBUTTON.0 as i32) } >= 0,
            "Mouse button already in use"
        );
        let original = pointer();
        Self {
            original,
            position: original,
            window: HWND::default(),
            pressed: false,
        }
    }

    fn owns_pointer(&self) -> bool {
        let actual = pointer();
        if self.window.is_invalid() {
            return actual == self.position;
        }
        (actual.x - self.position.x).abs() <= 2
            && (actual.y - self.position.y).abs() <= 2
            && window_at(actual) == self.window
    }

    fn move_into(&mut self, point: POINT, window: HWND) {
        assert!(
            self.owns_pointer(),
            "Pointer moved outside the controlled gesture"
        );
        assert_eq!(
            window_at(point),
            window,
            "The point is covered by another process"
        );
        unsafe { SetCursorPos(point.x, point.y) }.unwrap();
        self.position = point;
        self.window = window;
        wait_until(|| pointer() == point);
        if self.pressed {
            let adjacent = POINT {
                x: point.x + 2,
                y: point.y,
            };
            assert_eq!(window_at(adjacent), window);
            let tick = |dx| INPUT {
                r#type: INPUT_MOUSE,
                Anonymous: INPUT_0 {
                    mi: MOUSEINPUT {
                        dx,
                        dwFlags: MOUSEEVENTF_MOVE | MOUSEEVENTF_MOVE_NOCOALESCE,
                        ..Default::default()
                    },
                },
            };
            assert!(
                send(&[tick(1), tick(-1)]),
                "Desktop refused controlled motion events"
            );
            thread::sleep(Duration::from_millis(20));
            assert!(self.owns_pointer(), "Pointer departed the controlled point");
            unsafe { SetCursorPos(point.x, point.y) }.unwrap();
        }
    }

    fn down(&mut self, window: HWND) {
        assert_eq!(self.window, window);
        assert!(self.owns_pointer());
        assert!(
            send(&[button(true)]),
            "Desktop refused controlled mouse input"
        );
        self.pressed = true;
        wait_until(|| unsafe { GetAsyncKeyState(VK_LBUTTON.0 as i32) } < 0);
    }

    fn up(&mut self) {
        assert!(self.owns_pointer());
        assert!(
            send(&[button(false)]),
            "Desktop refused controlled mouse release"
        );
        self.pressed = false;
    }

    fn escape(&self, source: HWND, receiver: HWND) {
        assert!(self.owns_pointer());
        let foreground = unsafe { GetForegroundWindow() };
        assert!(
            [source, receiver].contains(&foreground),
            "The controlled drag lost foreground ownership"
        );
        let key = |release| INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: VK_ESCAPE,
                    dwFlags: if release {
                        KEYEVENTF_KEYUP
                    } else {
                        KEYBD_EVENT_FLAGS(0)
                    },
                    ..Default::default()
                },
            },
        };
        assert!(
            send(&[key(false), key(true)]),
            "Desktop refused controlled Escape"
        );
    }
}

impl Drop for Interaction {
    fn drop(&mut self) {
        if self.pressed {
            let _ = send(&[button(false)]);
        }
        if self.owns_pointer() {
            let _ = unsafe { SetCursorPos(self.original.x, self.original.y) };
        }
    }
}

struct Receiver {
    child: Child,
    hwnd: HWND,
    log: PathBuf,
}

impl Receiver {
    fn start(binary: &Path, log: PathBuf, png: &Path, monitor: RECT) -> Self {
        let child = Command::new(binary)
            .arg(&log)
            .arg(png)
            .arg((monitor.left + 190).to_string())
            .arg((monitor.top + 215).to_string())
            .spawn()
            .expect("start the independent Windows receiver");
        let mut app = Self {
            child,
            hwnd: HWND::default(),
            log,
        };
        wait_until(|| app.events("ready").len() == 1);
        let ready = &app.events("ready")[0];
        assert_eq!(ready["pid"].as_u64(), Some(u64::from(app.child.id())));
        assert_ne!(app.child.id(), std::process::id());
        app.hwnd = HWND(ready["hwnd"].as_i64().unwrap() as isize as _);
        assert!(unsafe { IsWindowVisible(app.hwnd) }.as_bool());
        app
    }

    fn events(&self, kind: &str) -> Vec<Value> {
        fs::read_to_string(&self.log)
            .unwrap_or_default()
            .lines()
            .filter_map(|line| serde_json::from_str::<Value>(line).ok())
            .filter(|record| record["event"] == kind)
            .collect()
    }

    fn tile(&self) -> POINT {
        let bounds = client(self.hwnd);
        let mut point = POINT {
            x: bounds.right / 2,
            y: bounds.bottom / 2,
        };
        assert!(unsafe { ClientToScreen(self.hwnd, &mut point) }.as_bool());
        point
    }
}

impl Drop for Receiver {
    fn drop(&mut self) {
        if thread::panicking() {
            eprintln!(
                "Controlled receiver records: {}",
                fs::read_to_string(&self.log).unwrap_or_default()
            );
        }
        if !self.hwnd.is_invalid() {
            let _ = unsafe { PostMessageW(Some(self.hwnd), WM_CLOSE, WPARAM(0), LPARAM(0)) };
            let deadline = Instant::now() + Duration::from_millis(700);
            while Instant::now() < deadline {
                if self.child.try_wait().ok().flatten().is_some() {
                    return;
                }
                thread::sleep(Duration::from_millis(20));
            }
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn source_card(hwnd: HWND) -> POINT {
    let mut packed = 0;
    let result = unsafe {
        SendMessageTimeoutW(
            hwnd,
            WM_ACTION,
            WPARAM(TEST_CARD_POINT),
            LPARAM(0),
            SMTO_ABORTIFHUNG,
            1000,
            Some(&mut packed),
        )
    };
    assert!(result.0 != 0 && packed != 0, "shelf has no accessible card");
    let mut point = POINT {
        x: i32::from(packed as i16),
        y: i32::from((packed >> 16) as i16),
    };
    assert!(unsafe { ClientToScreen(hwnd, &mut point) }.as_bool());
    point
}

fn drag(source: HWND, receiver: &Receiver, cancel: bool) -> (POINT, POINT) {
    let start = source_card(source);
    let dpi = unsafe { GetDpiForWindow(source) };
    let threshold = (92 * dpi / 96) as i32;
    let fixed = POINT {
        x: start.x,
        y: start.y + threshold,
    };
    let end = receiver.tile();
    let enters = receiver.events("enter").len();
    let leaves = receiver.events("leave").len();
    let drops = receiver.events("drop").len();
    let mut input = Interaction::new();
    input.move_into(start, source);
    input.down(source);
    eprintln!("Hit shelf card at {start:?}, {dpi} DPI");
    thread::sleep(Duration::from_millis(70));
    input.move_into(fixed, source);
    thread::sleep(Duration::from_millis(135));
    input.move_into(end, receiver.hwnd);
    eprintln!("Reached owned receiver at {end:?}, cancellation={cancel}");
    wait_until(|| {
        receiver
            .events("enter")
            .get(enters)
            .is_some_and(|value| value["accepted"] == true)
    });
    if cancel {
        input.escape(source, receiver.hwnd);
        wait_until(|| receiver.events("leave").len() > leaves);
        input.up();
        assert_eq!(receiver.events("drop").len(), drops);
    } else {
        input.up();
        wait_until(|| receiver.events("drop").len() > drops);
    }
    assert_eq!(source_card(source), start);
    (start, end)
}

#[test]
#[ignore = "Temporarily uses the pointer inside two own windows on the active Windows desktop"]
fn cross_process_ole_drop_and_escape_keep_the_card_on_mixed_dpi_displays() {
    let _windows = WINDOW_TESTS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let _dpi =
        Dpi(unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) });
    let binary = PathBuf::from(
        std::env::var_os("PRISMGLASS_SHELF_DROP_RECEIVER")
            .expect("build and pass the isolated receiver path"),
    );
    assert!(binary.is_absolute() && binary.is_file());
    let monitors = work_areas();
    let primary = monitors
        .iter()
        .find(|(main, _)| *main)
        .expect("has primary display")
        .1;
    let secondary = monitors
        .iter()
        .find(|(main, _)| !*main)
        .expect("needs a second active display")
        .1;
    let scratch = tempfile::tempdir().unwrap();
    let root = scratch.path().join("source");
    let shelf_root = root.join("shelf");
    let sample = generated(160, 120, 37);
    let path = {
        let mut store = Shelf::open(&shelf_root).unwrap();
        let card = store.save(&sample).unwrap();
        store.path(card).unwrap()
    };
    let shell_path = PathBuf::from(
        path.to_string_lossy()
            .strip_prefix(r"\\?\")
            .unwrap_or(&path.to_string_lossy()),
    );
    let original = fs::read(&path).unwrap();
    let layout = fs::read(shelf_root.join("shelf.json")).unwrap();

    let mut options = ShelfOptions::new(root);
    options.capture_shortcut = None;
    options.shelf_shortcut = None;
    options.reveal_at_top_edge = false;
    let shelf = start(options).unwrap();
    shelf.show().unwrap();
    let source = HWND(shelf.window.load(Ordering::Acquire) as _);
    wait_until(|| unsafe { IsWindowVisible(source) }.as_bool());
    let put_source = |area: RECT| unsafe {
        SetWindowPos(
            source,
            Some(HWND_TOPMOST),
            area.left + 48,
            area.top + 65,
            1020,
            550,
            SWP_NOACTIVATE,
        )
        .unwrap();
        GetDpiForWindow(source)
    };
    let mut all = Vec::new();
    for (step, (origin, destination)) in [(primary, secondary), (secondary, primary)]
        .into_iter()
        .enumerate()
    {
        let source_dpi = put_source(origin);
        let receiver = Receiver::start(
            &binary,
            scratch.path().join(format!("receiver-{step}.ndjson")),
            &shell_path,
            destination,
        );
        let receiver_dpi = unsafe { GetDpiForWindow(receiver.hwnd) };
        assert_ne!(
            source_dpi, receiver_dpi,
            "two displays must use different effective DPI"
        );
        let (start, end) = drag(source, &receiver, false);
        let events = receiver.events("drop");
        assert_eq!(events.len(), 1);
        assert_eq!(
            events[0]["path"].as_str().map(PathBuf::from),
            Some(shell_path.clone())
        );
        let drop_x = events[0]["x"].as_i64().unwrap();
        let drop_y = events[0]["y"].as_i64().unwrap();
        assert!((drop_x - i64::from(end.x)).abs() <= 2);
        assert!((drop_y - i64::from(end.y)).abs() <= 2);
        assert_eq!(Image::open_png(&shell_path).unwrap(), sample);
        drag(source, &receiver, true);
        assert_eq!(receiver.events("drop").len(), 1);
        assert_eq!(fs::read(&path).unwrap(), original);
        assert_eq!(fs::read(shelf_root.join("shelf.json")).unwrap(), layout);
        all.push(json!({"source_dpi":source_dpi,"receiver_dpi":receiver_dpi,"from":[start.x,start.y],"to":[drop_x,drop_y],"received_path":events[0]["path"],"pixels":[160,120],"cancel_drag_leave":true,"record_after_cancel":"unchanged","receiver_pid":receiver.child.id(),"source_pid":std::process::id()}));
    }
    shelf.close().unwrap();
    shelf.wait().unwrap();
    let reopened = Shelf::open(&shelf_root).unwrap();
    assert_eq!(reopened.cards().len(), 1);
    assert_eq!(reopened.path(0), Some(path));
    if let Some(proof) = std::env::var_os("PRISMGLASS_SHELF_PROOF_DIR").map(PathBuf::from) {
        fs::write(
            proof.join("external-ole-mixed-dpi.json"),
            serde_json::to_vec_pretty(&all).unwrap(),
        )
        .unwrap();
    }
}
