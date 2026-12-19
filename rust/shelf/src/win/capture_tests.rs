use std::sync::atomic::AtomicBool;

use windows::Win32::{
    System::{
        StationsAndDesktops::{
            CloseDesktop, CreateDesktopW, DESKTOP_CONTROL_FLAGS, GetThreadDesktop, HDESK,
            SetThreadDesktop,
        },
        Threading::GetCurrentThreadId,
    },
    UI::Input::KeyboardAndMouse::MOD_SHIFT,
};

use super::{
    tests::{WINDOW_TESTS, enqueue, wait_until},
    *,
};
use crate::tests::generated;

struct Desktop {
    old: HDESK,
    active: HDESK,
}

impl Desktop {
    fn private() -> io::Result<Self> {
        unsafe {
            let old = GetThreadDesktop(GetCurrentThreadId()).map_err(other)?;
            let name = format!("PrismGlassScreenshotFixture-{}", std::process::id());
            let wide = name.encode_utf16().chain(Some(0)).collect::<Vec<_>>();
            let active = CreateDesktopW(
                PCWSTR(wide.as_ptr()),
                PCWSTR::null(),
                None,
                DESKTOP_CONTROL_FLAGS(0),
                0x83,
                None,
            )
            .map_err(other)?;
            if let Err(error) = SetThreadDesktop(active) {
                let _ = CloseDesktop(active);
                return Err(other(error));
            }
            // The target and fixture are per-monitor aware. Query their
            // physical rectangles and send physical pointer coordinates.
            SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
            Ok(Self { old, active })
        }
    }
}

impl Drop for Desktop {
    fn drop(&mut self) {
        unsafe {
            let _ = SetThreadDesktop(self.old);
            let _ = CloseDesktop(self.active);
        }
    }
}

unsafe extern "system" fn source_proc(hwnd: HWND, message: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        if message == WM_NCCREATE {
            let data = (*(l.0 as *const CREATESTRUCTW)).lpCreateParams;
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, data as isize);
        }
        let surface = (GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const Surface).as_ref();
        let Some(surface) = surface else {
            return DefWindowProcW(hwnd, message, w, l);
        };
        match message {
            WM_PRINTCLIENT => surface.draw(HDC(w.0 as _), client(hwnd)),
            WM_CLOSE => {
                let _ = DestroyWindow(hwnd);
            }
            WM_DESTROY => PostQuitMessage(0),
            _ => return DefWindowProcW(hwnd, message, w, l),
        }
    }
    LRESULT(1)
}

struct CaptureFixture {
    hwnd: HWND,
    worker: Option<JoinHandle<io::Result<()>>>,
}

impl CaptureFixture {
    fn start(desktop: &Desktop, image: Image) -> io::Result<Self> {
        let (ready, window) = mpsc::sync_channel(1);
        let desk = desktop.active.0 as isize;
        let worker = thread::spawn(move || unsafe {
            SetThreadDesktop(HDESK(desk as _)).map_err(other)?;
            SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
            let instance = HINSTANCE(GetModuleHandleW(None).map_err(other)?.0);
            let class = w!("PrismGlassIsolatedCaptureCanvas");
            if RegisterClassW(&WNDCLASSW {
                hInstance: instance,
                lpszClassName: class,
                lpfnWndProc: Some(source_proc),
                ..Default::default()
            }) == 0
            {
                return Err(io::Error::last_os_error());
            }
            let source = Surface::new(&image);
            let (width, height) = image.dimensions();
            let hwnd = CreateWindowExW(
                WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                class,
                w!("PrismGlass 截图验证画布"),
                WS_POPUP,
                38,
                70,
                width as i32,
                height as i32,
                None,
                None,
                Some(instance),
                Some((&source as *const Surface).cast()),
            )
            .map_err(other)?;
            ready.send(hwnd.0 as isize).map_err(other)?;
            let mut msg = MSG::default();
            while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
                DispatchMessageW(&msg);
            }
            UnregisterClassW(class, Some(instance)).map_err(other)?;
            Ok(())
        });
        match window.recv_timeout(Duration::from_secs(3)) {
            Ok(window) => Ok(Self {
                hwnd: HWND(window as _),
                worker: Some(worker),
            }),
            Err(error) => Err(worker
                .join()
                .ok()
                .and_then(Result::err)
                .unwrap_or_else(|| other(error))),
        }
    }
}

impl Drop for CaptureFixture {
    fn drop(&mut self) {
        if let Some(worker) = self.worker.take() {
            unsafe {
                let _ = PostMessageW(Some(self.hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
            }
            let _ = worker.join();
        }
    }
}

#[test]
fn isolated_ole_text_and_file_formats_remain_separate() -> io::Result<()> {
    use file_drag::{Format, Payload, Target};
    use std::{cell::Cell, rc::Rc};
    use windows::Win32::Foundation::POINTL;
    let _guard = WINDOW_TESTS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let _private = Desktop::private()?;
    let _ole = file_drag::Apartment::enter()?;
    let root = tempfile::tempdir()?;
    let file = root.path().join("入口.txt");
    fs::write(&file, "测试")?;
    let window = unsafe {
        CreateWindowExW(
            WS_EX_TOOLWINDOW,
            w!("STATIC"),
            w!("OLE Fixture"),
            WS_POPUP | WS_VISIBLE,
            0,
            0,
            320,
            80,
            None,
            None,
            None,
            None,
        )
    }
    .map_err(other)?;
    let kind = Rc::new(Cell::new(None));
    let active = kind.clone();
    let calls = Rc::new(Cell::new(0));
    let received = calls.clone();
    let token = "8ae6a7c8-8933-4567-915e-deadbeefcafe";
    let target = Target::register_session(
        window,
        move || active.get(),
        move |payload, point, commit| {
            let valid = match payload {
                Payload::File(path) => path.file_name().is_some_and(|name| name == "入口.txt"),
                Payload::WebToken(text) => text == token,
            };
            if !valid || point.x != 82 || point.y != 30 {
                return false;
            }
            if commit {
                received.set(received.get() + 1);
            }
            true
        },
    )?;
    let point = POINTL { x: 82, y: 30 };
    assert!(!target.verify_web_token(token, point, true)?);
    assert!(!target.verify_payload(&file, point)?);
    kind.set(Some(Format::WebToken));
    assert!(!target.verify_web_token("different", point, true)?);
    assert!(!target.verify_web_token(&file.to_string_lossy(), point, true)?);
    assert!(!target.verify_payload(&file, point)?);
    assert!(target.verify_web_token(token, point, false)?);
    assert_eq!(calls.get(), 0);
    assert!(target.verify_web_token(token, point, true)?);
    assert_eq!(calls.get(), 1);
    kind.set(Some(Format::File));
    assert!(!target.verify_web_token(token, point, true)?);
    assert!(target.verify_payload(&file, point)?);
    assert_eq!(calls.get(), 2);
    drop(target);
    unsafe { DestroyWindow(window) }.map_err(other)?;
    Ok(())
}

#[test]
#[ignore = "Uses only generated artwork, native controls and a non-input desktop"]
fn isolated_markup_colors_history_text_and_hold_to_edit() -> io::Result<()> {
    let _guard = WINDOW_TESTS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let private = Desktop::private()?;
    let temporary = tempfile::tempdir()?;
    let mut pixels = Vec::with_capacity(640 * 480 * 4);
    for y in 0..480 {
        for x in 0..640 {
            pixels.extend([50 + (x / 5) as u8, 80 + (y / 5) as u8, 150, 255]);
        }
    }
    let original = Image::from_rgba(640, 480, pixels)?;
    let fixture = CaptureFixture::start(&private, original.clone())?;
    let mut options = ShelfOptions::new(temporary.path().to_owned());
    options.desktop = Some(private.active.0 as isize);
    options.fixture_capture = Some(fixture.hwnd.0 as isize);
    options.capture_shortcut = None;
    options.shelf_shortcut = None;
    options.reveal_at_top_edge = false;
    let shelf = start(options)?;
    let hwnd = HWND(shelf.window.load(Ordering::Acquire) as _);
    let visible = || unsafe { IsWindowVisible(hwnd) }.as_bool();
    let style = || unsafe { GetWindowLongPtrW(hwnd, GWL_STYLE) } as u32;
    let editor = || visible() && style() & WS_POPUP.0 == 0;
    let start = Instant::now();
    let verify_sample = |serial: u64, dark: bool, bgra: [u8; 4]| {
        let now = start + Duration::from_millis(serial * 100);
        let mut calls = 0;
        wait_until(|| {
            let _ = shelf.refresh_backdrops(
                now,
                dark,
                |_| Some(serial),
                |area, radius, contrast| {
                    assert_eq!((radius, contrast), (0., 0.));
                    calls += 1;
                    let (w, h) = (area.right - area.left, area.bottom - area.top);
                    if editor() {
                        assert_eq!((w, h), (client(hwnd).right, client(hwnd).bottom));
                    } else {
                        assert!(h < client(hwnd).bottom);
                    }
                    Some(bgra.repeat((w * h) as usize))
                },
            );
            calls == 1
        });
        let rgb = [bgra[2], bgra[1], bgra[0]];
        wait_until(|| {
            gdi::window_proof(hwnd, None).is_ok_and(|image| {
                image
                    .rgba()
                    .chunks_exact(4)
                    .filter(|px| px[..3] == rgb)
                    .take(500)
                    .count()
                    == 500
            })
        });
        assert!(
            shelf
                .refresh_backdrops(
                    now,
                    dark,
                    |_| Some(serial),
                    |_, _, _| panic!("stationary editor resampled")
                )
                .is_none()
        );
    };
    let button = |id| unsafe { GetDlgItem(Some(hwnd), id) }.unwrap();
    let click = |id| unsafe {
        SendMessageW(button(id), BM_CLICK, None, None);
    };
    let mouse = |kind, x: i32, y: i32| unsafe {
        SendMessageW(
            hwnd,
            kind,
            None,
            Some(LPARAM(x as isize | ((y as isize) << 16))),
        );
    };
    let snapshot = |name: &str| -> io::Result<()> {
        let key = (unsafe { GetWindowLongPtrW(hwnd, GWL_EXSTYLE) } as u32 & WS_EX_LAYERED.0 != 0)
            .then_some(shelf_key());
        let image = gdi::window_proof(hwnd, key)?;
        assert!(
            image
                .rgba()
                .chunks_exact(4)
                .any(|pixel| pixel != &image.rgba()[..4])
        );
        if let Some(dir) = std::env::var_os("PRISMGLASS_WIDGET_PROOF_DIR").map(PathBuf::from) {
            fs::create_dir_all(&dir)?;
            image.write_png(fs::File::create(dir.join(format!("{name}.png")))?)?;
        }
        Ok(())
    };
    shelf.show()?;
    wait_until(visible);
    verify_sample(1, false, [237, 214, 190, 255]);
    snapshot("shelf-empty")?;
    shelf.capture()?;
    wait_until(|| visible() && is_crop_overlay(hwnd));
    assert_eq!(style() & WS_CAPTION.0, 0);
    assert!(
        shelf
            .refresh_backdrops(
                start + Duration::from_secs(1),
                false,
                |_| Some(2),
                |_, _, _| panic!("crop overlay sampled the desktop")
            )
            .is_none()
    );
    mouse(WM_LBUTTONDOWN, 10, 12);
    mouse(WM_MOUSEMOVE, 630, 468);
    snapshot("shelf-selection")?;
    mouse(WM_LBUTTONUP, 630, 468);
    wait_until(editor);
    assert_eq!(style() & WS_CAPTION.0, 0);
    assert_ne!(style() & WS_MAXIMIZEBOX.0, 0);
    let area = client(hwnd);
    verify_sample(2, false, [242, 219, 194, 255]);
    snapshot("shelf-editor")?;
    let dpi = unsafe { GetDpiForWindow(hwnd) } as i32;
    let resize = |w, h| unsafe {
        SetWindowPos(
            hwnd,
            None,
            0,
            0,
            w,
            h,
            SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
        )
        .unwrap();
    };
    resize(720 * dpi / 96, 520 * dpi / 96);
    verify_sample(3, false, [243, 215, 196, 255]);
    snapshot("shelf-editor-minimum")?;
    resize(area.right, area.bottom);
    verify_sample(4, false, [242, 219, 194, 255]);
    let spot = |kind, x, y| mouse(kind, area.right * x / 100, area.bottom * y / 100);
    click(123);
    click(132);
    spot(WM_LBUTTONDOWN, 23, 28);
    spot(WM_MOUSEMOVE, 45, 47);
    snapshot("shelf-arrow-preview")?;
    spot(WM_LBUTTONUP, 45, 47);
    click(111);
    click(121);
    click(130);
    spot(WM_LBUTTONDOWN, 48, 35);
    spot(WM_LBUTTONUP, 76, 56);
    click(112);
    click(125);
    spot(WM_LBUTTONDOWN, 28, 68);
    let input = button(TEXT_ID as i32);
    assert!(unsafe { IsWindowVisible(input) }.as_bool());
    unsafe { SetWindowTextW(input, w!("PrismGlass 标注")) }.map_err(other)?;
    snapshot("shelf-text")?;
    enqueue(input, WM_KEYDOWN, VK_RETURN.0 as usize, None);
    wait_until(|| !unsafe { IsWindowVisible(input) }.as_bool());
    click(113);
    spot(WM_LBUTTONDOWN, 52, 40);
    spot(WM_LBUTTONUP, 70, 50);
    click(114);
    click(115);
    snapshot("shelf-annotated")?;
    let check = |right: bool, wrapped: bool| {
        let mut origin = POINT::default();
        assert!(unsafe { ClientToScreen(hwnd, &mut origin) }.as_bool());
        let (left, end) = chrome::header_insets(hwnd);
        assert_eq!(left > 0, !right);
        assert_eq!(end > 0, right);
        let bounds = |id| {
            let mut rect = RECT::default();
            unsafe {
                GetWindowRect(button(id), &mut rect).unwrap();
            }
            rect
        };
        let width = client(hwnd).right;
        let dpi = unsafe { GetDpiForWindow(hwnd) } as i32;
        let baseline = origin.y + 32 * dpi / 96;
        wait_until(|| {
            let first = bounds(110);
            let save = bounds(116);
            first.left - origin.x >= left
                && first.left - origin.x <= left + 12 * dpi / 96
                && (save.top >= baseline) == wrapped
                && (wrapped || save.right <= origin.x + width - end)
        });
        let mut boxes = Vec::<RECT>::new();
        for &(id, _) in TOOLBAR.iter().filter(|(id, _)| *id >= 110) {
            let r = bounds(id);
            assert!(r.left >= origin.x && r.right <= origin.x + width && r.right > r.left);
            if r.top < baseline {
                assert!(r.left >= origin.x + left && r.right <= origin.x + width - end);
            }
            assert!(boxes.iter().all(|other| other.right <= r.left
                || other.left >= r.right
                || other.bottom <= r.top
                || other.top >= r.bottom));
            boxes.push(r);
            if unsafe { windows::Win32::UI::Input::KeyboardAndMouse::IsWindowEnabled(button(id)) }
                .as_bool()
            {
                let x = (r.left + r.right) / 2;
                let y = (r.top + r.bottom) / 2;
                let point = LPARAM(((y as isize & 0xffff) << 16) | (x as isize & 0xffff));
                let hit = unsafe { SendMessageW(hwnd, WM_NCHITTEST, None, Some(point)).0 as u32 };
                assert_eq!(hit, HTCLIENT, "toolbar button {id}");
            }
        }
    };
    check(false, false);
    shelf.set_dark(true)?;
    chrome::set_right(true);
    check(true, false);
    verify_sample(5, true, [68, 39, 25, 255]);
    snapshot("shelf-annotated-Astro-right")?;
    resize(720 * dpi / 96, 520 * dpi / 96);
    check(true, true);
    verify_sample(6, true, [79, 48, 32, 255]);
    snapshot("shelf-annotated-Astro-right-minimum")?;
    chrome::set_right(false);
    check(false, true);
    resize(area.right, area.bottom);
    check(false, false);
    click(116);
    wait_until(|| visible() && style() & WS_POPUP.0 != 0);
    verify_sample(7, true, [73, 47, 34, 255]);
    assert_eq!(style() & WS_CAPTION.0, 0);
    let at = point(LPARAM(
        unsafe { SendMessageW(hwnd, WM_ACTION, Some(WPARAM(TEST_CARD_POINT)), None) }.0,
    ));
    mouse(WM_MOUSEMOVE, at.x, at.y);
    snapshot("shelf-hover")?;
    mouse(WM_LBUTTONDOWN, at.x, at.y);
    mouse(WM_MOUSEMOVE, at.x + 2, at.y + 1);
    wait_until(editor);
    mouse(WM_LBUTTONUP, at.x, at.y);
    assert_eq!(style() & WS_CAPTION.0, 0);
    snapshot("shelf-hold-edit")?;
    click(117);
    wait_until(|| visible() && style() & WS_POPUP.0 != 0);
    shelf.close()?;
    shelf.wait().unwrap();
    let saved = Shelf::open(&temporary.path().join("shelf"))?;
    assert_eq!(saved.cards().len(), 1);
    let image = Image::open_png(&saved.path(0).unwrap())?;
    assert_eq!(image.dimensions(), (620, 456));
    assert_eq!(
        &image.rgba()[..4],
        &original.rgba()[(12 * 640 + 10) * 4..(12 * 640 + 11) * 4]
    );
    for rgb in [markup::COLORS[3], markup::COLORS[1], markup::COLORS[5]] {
        assert!(
            image.rgba().chunks_exact(4).any(|pixel| pixel[..3] == rgb),
            "missing {rgb:?}"
        );
    }
    Ok(())
}

#[test]
fn hover_reveal_folds_and_explicit_shelf_keeps_draggable_cards() -> io::Result<()> {
    let _guard = WINDOW_TESTS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let private = Desktop::private()?;
    let temporary = tempfile::tempdir()?;
    let mut options = ShelfOptions::new(temporary.path().to_owned());
    options.desktop = Some(private.active.0 as isize);
    options.capture_shortcut = None;
    options.shelf_shortcut = None;
    options.reveal_at_top_edge = false;
    options.display_scope = Some(RECT {
        left: 20,
        top: 20,
        right: 1100,
        bottom: 810,
    });
    let shelf = start(options)?;
    let hwnd = HWND(shelf.window.load(Ordering::Acquire) as _);
    let visible = || unsafe { IsWindowVisible(hwnd) }.as_bool();
    let sample = |x: i32, y: i32| unsafe {
        SendMessageW(
            hwnd,
            WM_ACTION,
            Some(WPARAM(TEST_EDGE)),
            Some(LPARAM((x as isize & 0xffff) | ((y as isize) << 16))),
        );
    };
    sample(560, 20);
    thread::sleep(Duration::from_millis(290));
    sample(560, 20);
    wait_until(visible);
    let compact = client(hwnd);
    let dpi = unsafe { GetDpiForWindow(hwnd) }.max(96) as i32;
    assert!(compact.bottom <= 150 * dpi / 96);
    let mut key = Default::default();
    let mut flags = Default::default();
    unsafe { GetLayeredWindowAttributes(hwnd, Some(&mut key), None, Some(&mut flags)) }
        .map_err(other)?;
    assert_eq!((key, flags), (shelf_key(), LWA_COLORKEY));
    sample(560, 720);
    thread::sleep(Duration::from_millis(600));
    sample(560, 720);
    wait_until(|| !visible());
    shelf.show()?;
    wait_until(visible);
    sample(560, 720);
    thread::sleep(Duration::from_millis(600));
    sample(560, 720);
    assert!(visible());
    let hide = unsafe { GetDlgItem(Some(hwnd), 106) }.map_err(other)?;
    unsafe {
        SendMessageW(hide, BM_CLICK, None, None);
    }
    wait_until(|| !visible());

    let png = temporary.path().join("photo.png");
    let source = generated(100, 64, 150);
    source.write_png(fs::File::create(&png)?)?;
    shelf.import_png(png)?;
    wait_until(|| {
        visible() && unsafe { GetWindowLongPtrW(hwnd, GWL_EXSTYLE) } as u32 & WS_EX_LAYERED.0 == 0
    });
    enqueue(hwnd, WM_COMMAND, 116, None);
    let folder = temporary.path().join("shelf");
    wait_until(|| folder.join("shelf.json").is_file());
    let card = || {
        let entries: Vec<crate::Card> =
            serde_json::from_slice(&fs::read(folder.join("shelf.json")).unwrap()).unwrap();
        entries[0].position()
    };
    let before = card();
    let loc = unsafe { SendMessageW(hwnd, WM_ACTION, Some(WPARAM(TEST_CARD_POINT)), None) };
    let pos = point(LPARAM(loc.0));
    let moved = Point {
        x: pos.x + (client(hwnd).right / 12).max(52),
        y: pos.y,
    };
    enqueue(hwnd, WM_LBUTTONDOWN, 0, Some(pos));
    enqueue(hwnd, WM_MOUSEMOVE, 0, Some(moved));
    enqueue(hwnd, WM_LBUTTONUP, 0, Some(moved));
    wait_until(|| (card() - before).abs() > 0.03);
    shelf.close()?;
    shelf.wait().expect("shelf window thread exits normally");
    let saved = Shelf::open(&folder)?;
    assert_eq!(Image::open_png(&saved.path(0).unwrap())?, source);
    Ok(())
}

#[test]
#[ignore = "Exercises the scoped screenshot route on a non-input desktop"]
fn internal_scope_bounds_selection_and_suspends_shelf_inputs() -> io::Result<()> {
    let _guard = WINDOW_TESTS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let private = Desktop::private()?;
    let _ = unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    let temporary = tempfile::tempdir()?;
    let source = generated(360, 245, 181);
    let fixture = CaptureFixture::start(&private, source.clone())?;
    let rect = |hwnd| {
        let mut area = RECT::default();
        unsafe { GetWindowRect(hwnd, &mut area) }.unwrap();
        area
    };
    let src = rect(fixture.hwnd);
    let scope = RECT {
        left: src.left + 34,
        top: src.top + 16,
        right: src.right + 650,
        bottom: src.bottom + 500,
    };
    let test_key = Shortcut {
        modifiers: (MOD_CONTROL | MOD_ALT | MOD_SHIFT).0,
        key: 0x86,
    };
    let mut options = ShelfOptions::new(temporary.path().to_owned());
    options.desktop = Some(private.active.0 as isize);
    options.fixture_capture = Some(fixture.hwnd.0 as isize);
    options.display_scope = Some(RECT::default());
    options.set_sources(ShelfSources {
        capture_shortcut: Some(test_key),
        reveal_at_top_edge: false,
        ..Default::default()
    });
    let shelf = start(options)?;
    let hwnd = HWND(shelf.window.load(Ordering::Acquire) as _);
    let popup = || is_crop_overlay(hwnd);
    let visible = || unsafe { IsWindowVisible(hwnd) }.as_bool();
    let register = || unsafe {
        RegisterHotKey(
            None,
            912,
            HOT_KEY_MODIFIERS(test_key.modifiers) | MOD_NOREPEAT,
            test_key.key,
        )
    };
    register().map_err(other)?;
    unsafe { UnregisterHotKey(None, 912) }.map_err(other)?;
    shelf.show()?;
    shelf.capture()?;
    thread::sleep(Duration::from_millis(150));
    assert!(!visible() && !popup());

    shelf.set_display_scope(Some(scope))?;
    wait_until(visible);
    let actual = rect(hwnd);
    assert!(
        actual.left >= scope.left
            && actual.top >= scope.top
            && actual.right <= scope.right
            && actual.bottom <= scope.bottom
    );
    assert!(
        register().is_err(),
        "capture key must be acquired only while the inner display is present"
    );
    assert_eq!(
        top_edge(
            Some(scope),
            POINT {
                x: scope.left,
                y: scope.top
            }
        ),
        Some(scope)
    );
    assert_eq!(
        top_edge(
            Some(scope),
            POINT {
                x: scope.left - 1,
                y: scope.top
            }
        ),
        None
    );
    assert_eq!(top_edge(Some(RECT::default()), POINT { x: 0, y: 0 }), None);

    shelf.system_snip()?;
    let visible_capture = RECT {
        left: scope.left,
        top: scope.top,
        right: src.right,
        bottom: src.bottom,
    };
    wait_until(|| popup() && rect(hwnd) == visible_capture);
    shelf.set_display_scope(Some(RECT::default()))?;
    wait_until(|| !visible() && !popup());
    let mut acquired = false;
    wait_until(|| {
        acquired |= register().is_ok();
        acquired
    });
    unsafe { UnregisterHotKey(None, 912) }.map_err(other)?;
    let directory = temporary.path().join("shelf");
    assert!(fs::read_dir(directory.join("images"))?.next().is_none());

    shelf.set_display_scope(Some(scope))?;
    shelf.capture()?;
    wait_until(|| popup() && rect(hwnd) == visible_capture);
    let from = Point { x: 11, y: 12 };
    let to = Point { x: 160, y: 140 };
    enqueue(hwnd, WM_LBUTTONDOWN, 0, Some(from));
    enqueue(hwnd, WM_LBUTTONUP, 0, Some(to));
    enqueue(hwnd, WM_COMMAND, 116, None);
    let saved = directory.join("shelf.json");
    wait_until(|| saved.exists());
    let cards: Vec<crate::Card> = serde_json::from_slice(&fs::read(saved)?)?;
    assert_eq!(cards.len(), 1);
    let image = Image::open_png(&directory.join("images").join(cards[0].file()))?;
    assert_eq!(
        image,
        source.crop(Region {
            left: from.x + scope.left - src.left,
            top: from.y + scope.top - src.top,
            right: to.x + scope.left - src.left,
            bottom: to.y + scope.top - src.top,
        })?
    );
    eprintln!(
        "scoped shelf and top-edge hit test retained physical coordinates; disconnect revoked the hotkey and canceled crop; restored crop matched owned source pixels"
    );
    Ok(())
}

#[test]
#[ignore = "Only paints owned synthetic pixels on a separate non-input Windows desktop"]
fn shelf_capture_from_native_fixture_cancels_annotates_and_saves() -> io::Result<()> {
    let _guard = WINDOW_TESTS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let private = Desktop::private()?;
    let temporary = tempfile::tempdir()?;
    let source = generated(360, 245, 205);
    let fixture = CaptureFixture::start(&private, source.clone())?;
    let disabled = Arc::new(AtomicBool::new(false));
    let mut options = ShelfOptions::new(temporary.path().to_owned());
    options.desktop = Some(private.active.0 as isize);
    options.fixture_capture = Some(fixture.hwnd.0 as isize);
    let shortcut = Shortcut {
        modifiers: (MOD_CONTROL | MOD_ALT | MOD_SHIFT).0,
        key: 0x87,
    };
    options.set_sources(ShelfSources {
        capture_shortcut: Some(shortcut),
        ..Default::default()
    });
    let receipt = disabled.clone();
    options.disable = Some(Box::new(move || {
        receipt.store(true, Ordering::Release);
        Ok(())
    }));
    let shelf = start(options)?;
    let hwnd = HWND(shelf.window.load(Ordering::Acquire) as _);
    let popup = || is_crop_overlay(hwnd);
    let register = || unsafe {
        RegisterHotKey(
            None,
            911,
            HOT_KEY_MODIFIERS(shortcut.modifiers) | MOD_NOREPEAT,
            shortcut.key,
        )
    };
    assert!(
        register().is_err(),
        "shelf must own the synthetic test hotkey"
    );
    shelf.capture()?;
    wait_until(popup);
    enqueue(hwnd, WM_KEYDOWN, VK_ESCAPE.0 as usize, None);
    wait_until(|| !popup());
    let directory = temporary.path().join("shelf");
    assert!(fs::read_dir(directory.join("images"))?.next().is_none());

    enqueue(hwnd, WM_HOTKEY, HOT_CAPTURE as usize, None);
    wait_until(popup);
    let from = Point { x: 21, y: 17 };
    let to = Point { x: 221, y: 167 };
    // Turn off the inputs while the screenshot is open. The selection remains usable.
    shelf.configure(ShelfSources::default())?;
    let mut acquired = false;
    wait_until(|| {
        if !acquired && register().is_ok() {
            acquired = true;
        }
        acquired
    });
    unsafe { UnregisterHotKey(None, 911) }.map_err(other)?;
    assert!(popup());
    enqueue(hwnd, WM_LBUTTONDOWN, 0, Some(from));
    enqueue(hwnd, WM_MOUSEMOVE, 0, Some(to));
    enqueue(hwnd, WM_LBUTTONUP, 0, Some(to));
    enqueue(hwnd, WM_COMMAND, 116, None);
    wait_until(|| directory.join("shelf.json").exists());
    let cards = || -> io::Result<Vec<crate::Card>> {
        let bytes = fs::read(directory.join("shelf.json"))?;
        serde_json::from_slice(&bytes).map_err(other)
    };
    let original_path = directory.join("images").join(cards()?[0].file());
    let plain = Image::open_png(&original_path)?;
    assert_eq!(plain, source.crop(Region::between(from, to))?);

    shelf.capture()?;
    wait_until(popup);
    enqueue(hwnd, WM_LBUTTONDOWN, 0, Some(from));
    enqueue(hwnd, WM_LBUTTONUP, 0, Some(to));
    wait_until(|| {
        !popup()
            && unsafe { IsWindowVisible(hwnd) }.as_bool()
            && unsafe { GetWindowLongPtrW(hwnd, GWL_STYLE) } as u32 & WS_POPUP.0 == 0
    });
    enqueue(hwnd, WM_COMMAND, 111, None);
    let bounds = client(hwnd);
    enqueue(
        hwnd,
        WM_LBUTTONDOWN,
        0,
        Some(Point {
            x: bounds.right * 2 / 5,
            y: bounds.bottom / 2,
        }),
    );
    enqueue(
        hwnd,
        WM_LBUTTONUP,
        0,
        Some(Point {
            x: bounds.right * 3 / 5,
            y: bounds.bottom * 2 / 3,
        }),
    );
    enqueue(hwnd, WM_COMMAND, 114, None);
    enqueue(hwnd, WM_COMMAND, 115, None);
    enqueue(hwnd, WM_COMMAND, 116, None);
    wait_until(|| cards().is_ok_and(|saved| saved.len() == 2));
    let latest = directory.join("images").join(cards()?[1].file());
    let annotated = Image::open_png(&latest)?;
    assert_eq!(annotated.dimensions(), (200, 150));
    assert_ne!(annotated, plain);
    assert_eq!(Image::open_png(&original_path)?, plain);
    if let Some(proof) = std::env::var_os("PRISMGLASS_SHELF_PROOF_DIR").map(PathBuf::from) {
        annotated.write_png(fs::File::create(
            proof.join("isolated-selection-annotated.png"),
        )?)?;
    }
    enqueue(hwnd, WM_COMMAND, 105, None);
    shelf
        .wait()
        .map_err(|_| io::Error::other("shelf did not close"))?;
    assert!(disabled.load(Ordering::Acquire));
    eprintln!(
        "Normal capture entry sampled only the isolated owned HWND; verified Esc, 200×150, saved rectangle, undo/redo, reconfiguration, and disable."
    );
    Ok(())
}
#[test]
fn shelf_clears_the_reserved_top_surface() {
    let area = RECT {
        left: -1600,
        top: -900,
        right: 0,
        bottom: 0,
    };
    assert_eq!(shelf_top(area, area.top, 10), -900);
    assert_eq!(shelf_top(area, -830, 10), -820);
    assert_eq!(shelf_top(area, -470, 10), -460);
}

#[test]
fn real_shelf_clears_marked_window_in_both_open_orders_and_after_it_hides() -> io::Result<()> {
    let _guard = WINDOW_TESTS.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    // This test never switches the input desktop or captures any image.
    let desk = Desktop::private()?;
    let root = tempfile::tempdir()?;
    let area = RECT { left: 20, top: 20, right: 980, bottom: 680 };
    let mut options = ShelfOptions::new(root.path().to_owned());
    options.desktop = Some(desk.active.0 as isize);
    options.display_scope = Some(area);
    options.capture_shortcut = None;
    options.shelf_shortcut = None;
    options.reveal_at_top_edge = false;
    let shelf = start(options)?;
    let rail = HWND(shelf.window.load(Ordering::Acquire) as _);
    let top = || -> i32 {
        let mut bounds = RECT::default();
        unsafe { GetWindowRect(rail, &mut bounds) }.unwrap();
        bounds.top
    };
    let island = unsafe {
        CreateWindowExW(WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE, w!("STATIC"), w!("Top fixture"),
            WS_POPUP, area.left + 100, area.top, 300, 60, None, None, None, None)
    }.map_err(other)?;
    struct Top(HWND);
    impl Drop for Top {
        fn drop(&mut self) { unsafe {
            let _ = RemovePropW(self.0, TOP_SURFACE);
            let _ = DestroyWindow(self.0);
        } }
    }
    let island = Top(island);
    unsafe { SetPropW(island.0, TOP_SURFACE, Some(windows::Win32::Foundation::HANDLE(1usize as _))) }.map_err(other)?;
    let gap = dpi_scale(rail, 8);
    // Opening a shelf beneath an already-visible island reads its marked region.
    unsafe { let _ = ShowWindow(island.0, SW_SHOWNOACTIVATE); }
    shelf.show()?;
    wait_until(|| unsafe { IsWindowVisible(rail) }.as_bool() && top() >= area.top + 60 + gap);
    unsafe { let _ = ShowWindow(island.0, SW_HIDE); }
    wait_until(|| top() == area.top);
    // Reserve before showing/enlarging the island: the move must be synchronous.
    reserve_top_surface(island.0, 175)?;
    assert!(top() >= area.top + 175 + gap);
    unsafe {
        SetWindowPos(island.0, None, 0, 0, 300, 175,
            SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOZORDER | SWP_SHOWWINDOW).map_err(other)?;
    }
    // After the temporary reservation expires, the live marked footprint takes over.
    thread::sleep(Duration::from_millis(380));
    assert!(top() >= area.top + 175 + gap);
    // Drag the *already visible* island downward. Reserve the destination while
    // the HWND is still in its original position; no polling delay is allowed.
    let moved = RECT { left: area.left + 100, top: area.top + 100,
        right: area.left + 400, bottom: area.top + 275 };
    reserve_top_surface_at(island.0, moved)?;
    assert!(top() >= moved.bottom + gap);
    unsafe {
        SetWindowPos(island.0, None, moved.left, moved.top, 300, 175,
            SWP_NOACTIVATE | SWP_NOZORDER).map_err(other)?;
    }
    thread::sleep(Duration::from_millis(380));
    assert!(top() >= moved.bottom + gap);
    // The toolbar's buttons remain inside the relocated shelf.
    let control = unsafe { GetDlgItem(Some(rail), 106) }.map_err(other)?;
    let mut button = RECT::default();
    unsafe { GetWindowRect(control, &mut button) }.map_err(other)?;
    assert!(unsafe { IsWindowVisible(control) }.as_bool() && button.top >= top());
    unsafe { let _ = ShowWindow(island.0, SW_HIDE); }
    wait_until(|| top() == area.top);
    shelf.close()?;
    shelf.wait().map_err(|_| io::Error::other("shelf worker did not stop"))?;
    Ok(())
}
