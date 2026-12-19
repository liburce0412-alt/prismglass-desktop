use super::*;
use windows::Win32::System::{
    StationsAndDesktops::{
        CloseDesktop, CreateDesktopW, DESKTOP_CONTROL_FLAGS, GetThreadDesktop, HDESK,
        SetThreadDesktop,
    },
    Threading::GetCurrentThreadId,
};

static WINDOWS: Mutex<()> = Mutex::new(());

struct Dpi(windows::Win32::UI::HiDpi::DPI_AWARENESS_CONTEXT);

impl Dpi {
    fn physical_pixels() -> Self {
        Self(unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) })
    }
}

impl Drop for Dpi {
    fn drop(&mut self) {
        let _ = unsafe { SetThreadDpiAwarenessContext(self.0) };
    }
}

struct PrivateDesktop(HDESK, HDESK);

impl PrivateDesktop {
    fn new(options: &mut WidgetOptions) -> windows::core::Result<Self> {
        unsafe {
            let thread = GetCurrentThreadId();
            let original = GetThreadDesktop(thread)?;
            let name = wide(&format!(
                "PrismGlassWidgets-{}-{thread}",
                std::process::id()
            ));
            let created = CreateDesktopW(
                PCWSTR(name.as_ptr()),
                PCWSTR::null(),
                None,
                DESKTOP_CONTROL_FLAGS(0),
                0x83,
                None,
            )?;
            if let Err(error) = SetThreadDesktop(created) {
                let _ = CloseDesktop(created);
                return Err(error);
            }
            options.desktop = Some(created.0 as isize);
            SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
            Ok(Self(original, created))
        }
    }
}

impl Drop for PrivateDesktop {
    fn drop(&mut self) {
        unsafe {
            let _ = SetThreadDesktop(self.0);
            let _ = CloseDesktop(self.1);
        }
    }
}

fn wait_until(mut condition: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(4);
    while !condition() {
        assert!(
            Instant::now() < deadline,
            "native widget event did not arrive"
        );
        thread::sleep(Duration::from_millis(20));
    }
}

fn frame(handle: &WidgetHandle, kind: Kind) -> Option<(HWND, u32)> {
    handle
        .bus
        .frames
        .lock()
        .ok()?
        .get(&kind)
        .map(|&(h, p)| (HWND(h as _), p))
}

fn saved(root: &std::path::Path) -> Option<crate::model::Data> {
    serde_json::from_slice(&fs::read(root.join("widgets.json")).ok()?).ok()
}

fn visibility(handle: &WidgetHandle, kind: Kind) -> bool {
    frame(handle, kind).is_some_and(|(hwnd, _)| unsafe { IsWindowVisible(hwnd) }.as_bool())
}

#[test]
#[ignore = "Only presents owned widgets on a non-input Windows desktop"]
fn internal_scope_keeps_windows_on_screen_and_preserves_saved_layout() {
    let _window = WINDOWS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path().to_owned();
    let mut state = State::open(&root).unwrap();
    let external = Layout {
        x: 1936,
        y: -88,
        scale: 125,
        visible: true,
    };
    state.data.layouts.insert(Kind::Weather, external);
    state.save().unwrap();
    drop(state);

    let mut options = WidgetOptions::new(root.clone());
    options.display_scope = Some(RECT::default());
    let _private = PrivateDesktop::new(&mut options).unwrap();
    unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    let live = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let subscription = live.clone();
    options.weather_visibility = Some(Box::new(move |enabled| {
        subscription.store(enabled, Ordering::Release)
    }));
    let handle = start(options).unwrap();
    let manager = HWND(handle.bus.window.load(Ordering::Acquire) as _);
    let personal = || HWND(handle.bus.personal.load(Ordering::Acquire) as _);
    let visible = |window| unsafe { IsWindowVisible(window) }.as_bool();
    let rect = |hwnd| {
        let mut bounds = RECT::default();
        unsafe { GetWindowRect(hwnd, &mut bounds) }.unwrap();
        bounds
    };
    let active = RECT {
        left: 120,
        top: 92,
        right: 1120,
        bottom: 836,
    };
    let inside = |window, area: RECT| {
        let r = rect(window);
        r.left >= area.left && r.top >= area.top && r.right <= area.right && r.bottom <= area.bottom
    };
    handle.show_manager().unwrap();
    handle.open_personal(PersonalPage::Notes).unwrap();
    handle.show_widget(Kind::DigitalClock).unwrap();
    wait_until(|| saved(&root).is_some_and(|data| data.layouts.contains_key(&Kind::DigitalClock)));
    assert!(!visible(manager) && !visible(personal()) && !live.load(Ordering::Acquire));
    assert!(!visibility(&handle, Kind::Weather) && !visibility(&handle, Kind::DigitalClock));

    handle.set_display_scope(Some(active)).unwrap();
    wait_until(|| {
        visible(manager)
            && visible(personal())
            && visibility(&handle, Kind::Weather)
            && visibility(&handle, Kind::DigitalClock)
    });
    let personal_window = personal();
    let weather = frame(&handle, Kind::Weather).unwrap().0;
    let clock = frame(&handle, Kind::DigitalClock).unwrap().0;
    for hwnd in [manager, personal_window, weather, clock] {
        assert!(
            inside(hwnd, active),
            "window outside the initial scope: {:?}",
            rect(hwnd)
        );
    }
    assert!(live.load(Ordering::Acquire));

    handle.set_display_scope(Some(RECT::default())).unwrap();
    wait_until(|| {
        ![manager, personal_window, weather, clock]
            .into_iter()
            .any(visible)
            && !live.load(Ordering::Acquire)
    });
    let paints = frame(&handle, Kind::DigitalClock).unwrap().1;
    thread::sleep(Duration::from_millis(1100));
    assert_eq!(frame(&handle, Kind::DigitalClock).unwrap().1, paints);

    let moved = RECT {
        left: 168,
        top: 109,
        right: 1128,
        bottom: 757,
    };
    handle.set_display_scope(Some(moved)).unwrap();
    wait_until(|| {
        [manager, personal_window, weather, clock]
            .into_iter()
            .all(visible)
            && live.load(Ordering::Acquire)
    });
    assert_eq!(personal(), personal_window);
    for hwnd in [manager, personal_window, weather, clock] {
        assert!(
            inside(hwnd, moved),
            "window outside the restored scope: {:?}",
            rect(hwnd)
        );
    }
    let layout = saved(&root).unwrap().layouts[&Kind::Weather];
    assert_eq!(
        (layout.x, layout.y, layout.scale, layout.visible),
        (external.x, external.y, external.scale, true)
    );
    eprintln!(
        "native manager, personal panel and two tiles confined before and after disconnect; persisted weather position retained and the weather subscription paused"
    );
    handle.close().unwrap();
    handle.wait().unwrap();
}

fn png(path: &std::path::Path, w: u32, h: u32, pixels: &[u8]) {
    let mut encoder = png::Encoder::new(fs::File::create(path).unwrap(), w, h);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder.write_header().unwrap();
    writer.write_image_data(pixels).unwrap();
    writer.finish().unwrap();
}

#[test]
fn restored_static_widget_has_a_frame_and_repeated_sync_leaves_settings_at_rest() {
    let _guard = WINDOWS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let dir = tempfile::tempdir().unwrap();
    let mut state = State::open(dir.path()).unwrap();
    state.data.layouts.insert(
        Kind::Folders,
        Layout {
            x: 16,
            y: 16,
            scale: 100,
            visible: true,
        },
    );
    state.save().unwrap();
    let theme = state.data.theme;
    let reduced = state.data.reduced_motion;
    drop(state);
    let mut options = WidgetOptions::new(dir.path().to_owned());
    let _desktop = PrivateDesktop::new(&mut options).unwrap();
    let handle = start(options).unwrap();
    assert!(frame(&handle, Kind::Folders).unwrap().1 > 0);
    let settings = dir.path().join("widgets.json");
    let marker = std::time::SystemTime::UNIX_EPOCH + Duration::from_secs(1_500_000_000);
    fs::OpenOptions::new()
        .write(true)
        .open(&settings)
        .unwrap()
        .set_modified(marker)
        .unwrap();
    handle.set_theme(theme).unwrap();
    handle.set_reduced_motion(reduced).unwrap();
    handle.set_daylight(None).unwrap();
    handle.set_weather(None).unwrap();
    handle.show_manager().unwrap();
    let manager = HWND(handle.bus.window.load(Ordering::Acquire) as _);
    wait_until(|| unsafe { IsWindowVisible(manager) }.as_bool());
    assert_eq!(fs::metadata(settings).unwrap().modified().unwrap(), marker);
    handle.close().unwrap();
    handle.wait().unwrap();
}

fn contact_sheet(root: &std::path::Path, name: &str, images: &[(u32, u32, Vec<u8>)]) {
    let margin = 10;
    let height = images.iter().map(|image| image.1).max().unwrap() + margin * 2;
    let width = images.iter().map(|image| image.0 + margin).sum::<u32>() + margin;
    let mut sheet = [18, 26, 42, 255].repeat((width * height) as usize);
    let mut x = margin;
    for (w, h, pixels) in images {
        for y in 0..*h {
            let start = ((y + margin) * width + x) * 4;
            let source = y * w * 4;
            sheet[start as usize..(start + w * 4) as usize]
                .copy_from_slice(&pixels[source as usize..(source + w * 4) as usize]);
        }
        x += w + margin;
    }
    png(&root.join(name), width, height, &sheet);
}

fn photo(path: &std::path::Path, w: u32, h: u32) {
    let mut pixels = Vec::new();
    for y in 0..h {
        for x in 0..w {
            let fx = x as f64 / w as f64;
            let fy = y as f64 / h as f64;
            let sun = ((fx - 0.71) * 1.2).powi(2) + (fy - 0.25).powi(2) < 0.014;
            let hill = fy > 0.65 + 0.15 * (fx * 7.0).sin();
            let foreground = fy > 0.78 + 0.16 * ((fx - 0.24) * 4.2).cos();
            let color = if sun {
                [247, 220, 164]
            } else if foreground {
                [40, 77, 75]
            } else if hill {
                [79, 128, 124]
            } else {
                [
                    (88.0 + 110.0 * fy) as u8,
                    (134.0 + 39.0 * fy) as u8,
                    (166.0 - 31.0 * fy) as u8,
                ]
            };
            pixels.extend([color[0], color[1], color[2], 255]);
        }
    }
    png(path, w, h, &pixels);
}

#[test]
fn windows_frames_sleep_when_hidden_and_restore_without_restarting_countdown() {
    let _window = WINDOWS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let directory = tempfile::tempdir().unwrap();
    {
        let mut state = State::open(directory.path()).unwrap();
        state.data.focus.toggle(now() - 1_498_400);
        state.save().unwrap();
    }
    let handle = start(WidgetOptions::new(directory.path().to_owned())).unwrap();
    handle.toggle(Kind::Folders).unwrap();
    handle.toggle(Kind::Focus).unwrap();
    handle.toggle(Kind::BreathingOrb).unwrap();
    wait_until(|| {
        [Kind::Folders, Kind::Focus, Kind::BreathingOrb]
            .into_iter()
            .all(|kind| visibility(&handle, kind))
    });
    let folder = frame(&handle, Kind::Folders).unwrap().1;
    let active = frame(&handle, Kind::BreathingOrb).unwrap().1;
    wait_until(|| frame(&handle, Kind::BreathingOrb).unwrap().1 >= active + 2);
    assert_eq!(frame(&handle, Kind::Folders).unwrap().1, folder);
    handle.toggle(Kind::Focus).unwrap();
    handle.toggle(Kind::BreathingOrb).unwrap();
    wait_until(|| {
        saved(directory.path()).is_some_and(|s| {
            !s.layouts[&Kind::Focus].visible && !s.layouts[&Kind::BreathingOrb].visible
        })
    });
    let frozen = frame(&handle, Kind::BreathingOrb).unwrap().1;
    wait_until(|| {
        saved(directory.path())
            .is_some_and(|s| s.focus.completed() == 1 && s.focus.remaining_ms(now()) == 0)
    });
    assert_eq!(frame(&handle, Kind::BreathingOrb).unwrap().1, frozen);
    handle.toggle(Kind::BreathingOrb).unwrap();
    wait_until(|| frame(&handle, Kind::BreathingOrb).unwrap().1 > frozen);
    handle.set_reduced_motion(true).unwrap();
    wait_until(|| saved(directory.path()).is_some_and(|s| s.reduced_motion));
    thread::sleep(Duration::from_millis(80));
    let still = frame(&handle, Kind::BreathingOrb).unwrap().1;
    thread::sleep(Duration::from_millis(170));
    assert_eq!(frame(&handle, Kind::BreathingOrb).unwrap().1, still);
    handle.close().unwrap();
    handle.wait().unwrap();
    let after = State::open(directory.path()).unwrap();
    assert_eq!(after.data.focus.completed(), 1);
}

#[test]
fn windows_layout_photos_and_artwork_render_and_reopen() {
    let _dpi = Dpi::physical_pixels();
    let _window = WINDOWS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path().join("state");
    {
        let mut state = State::open(&root).unwrap();
        state.data.focus=serde_json::from_value(serde_json::json!({"duration":1500,"left_ms":1_300_000,"deadline_ms":null,"completed":2})).unwrap();
        state.data.tasks = [
            ("完成交互检查", true),
            ("校对设计稿的最后一页", false),
            ("整理测试证据", false),
        ]
        .into_iter()
        .map(|(title, done)| Task {
            title: title.to_owned(),
            done,
        })
        .collect();
        state.data.layouts.insert(
            Kind::Bonsai,
            Layout {
                x: 227,
                y: 180,
                scale: 100,
                visible: false,
            },
        );
        state.save().unwrap();
    }
    let file = directory.path().join("wide.png");
    photo(&file, 200, 120);
    let portrait = directory.path().join("portrait.png");
    photo(&portrait, 100, 190);
    let original = fs::read(&file).unwrap();
    let handle = start(WidgetOptions::new(root.clone())).unwrap();
    handle
        .set_daylight(Some(Daylight {
            city: "南昌市 · 江西".to_owned(),
            sunrise_ms: 1_795_214_620_000,
            sunset_ms: 1_795_252_839_000,
            expires_ms: 1_795_258_000_000,
            utc_offset_seconds: 28_800,
        }))
        .unwrap();
    handle.import_photo(Kind::Photo, file.clone()).unwrap();
    handle.import_photo(Kind::Photo2, portrait.clone()).unwrap();
    let kinds = [
        Kind::Bonsai,
        Kind::Tide,
        Kind::Orrery,
        Kind::Photo,
        Kind::Photo2,
        Kind::Moon,
        Kind::BreathingOrb,
        Kind::SunPath,
    ];
    for kind in kinds {
        handle.toggle(kind).unwrap();
    }
    wait_until(|| kinds.iter().all(|&kind| visibility(&handle, kind)));
    let board = frame(&handle, Kind::Bonsai).unwrap().0;
    let mut rect = RECT::default();
    unsafe { GetWindowRect(board, &mut rect) }.unwrap();
    assert_eq!((rect.left, rect.top), (227, 180));
    let pointer = |x: i32, y: i32| LPARAM(((y as isize) << 16) | (x as isize & 0xffff));
    unsafe {
        SendMessageW(
            board,
            WM_LBUTTONDOWN,
            Some(WPARAM(1)),
            Some(pointer(19, 21)),
        );
        SendMessageW(board, WM_MOUSEMOVE, Some(WPARAM(1)), Some(pointer(49, 45)));
        SendMessageW(board, WM_LBUTTONUP, Some(WPARAM(0)), Some(pointer(49, 45)));
    }
    wait_until(|| {
        saved(&root).is_some_and(|state| {
            let layout = state.layouts[&Kind::Bonsai];
            (layout.x, layout.y) == (257, 204)
        })
    });
    let size = |kind: Kind| {
        let hwnd = frame(&handle, kind).unwrap().0;
        let r = client(hwnd);
        let dpi = f64::from(unsafe { GetDpiForWindow(hwnd) }.max(96)) / 96.0;
        (
            (f64::from(r.right) / dpi).round() as i32,
            (f64::from(r.bottom) / dpi).round() as i32,
        )
    };
    assert_eq!(size(Kind::Photo), (290, 178));
    assert_eq!(size(Kind::Photo2), (157, 290));
    assert_eq!(fs::read(root.join("photo-1.source")).unwrap(), original);
    assert_eq!(fs::read(&file).unwrap(), original);
    let mut rendered = Vec::new();
    for kind in kinds {
        let hwnd = frame(&handle, kind).unwrap().0;
        let (w, h, pixels) = canvas::own_window_pixels(hwnd).unwrap();
        assert!(
            pixels.chunks_exact(4).any(|p| p[0] > 140 && p[1] > 140),
            "{kind:?} needs visible graphical content"
        );
        rendered.push((w, h, pixels));
    }
    let rotated = directory.path().join("rotated-exif.jpg");
    fs::write(
        &rotated,
        include_bytes!("../../validation/fixtures/exif-orientation-6.jpg"),
    )
    .unwrap();
    handle.import_photo(Kind::Photo3, rotated).unwrap();
    handle.toggle(Kind::Photo3).unwrap();
    wait_until(|| visibility(&handle, Kind::Photo3));
    assert_eq!(size(Kind::Photo3), (150, 290));
    if let Some(proof) = std::env::var_os("PRISMGLASS_WIDGET_PROOF_DIR").map(PathBuf::from) {
        fs::create_dir_all(&proof).unwrap();
        let w = rendered.iter().map(|item| item.0).max().unwrap() + 12;
        let h = rendered.iter().map(|item| item.1).max().unwrap() + 12;
        let mut sheet = [16, 25, 38, 255].repeat((w * h * 8) as usize);
        for (index, (width, height, pixels)) in rendered.iter().enumerate() {
            let left = (index % 4) as u32 * w + 6;
            let top = (index / 4) as u32 * h + 6;
            for y in 0..*height {
                let dest = ((top + y) * (w * 4) + left) * 4;
                let source = y * width * 4;
                sheet[dest as usize..(dest + width * 4) as usize]
                    .copy_from_slice(&pixels[source as usize..(source + width * 4) as usize]);
            }
        }
        png(&proof.join("native-components.png"), w * 4, h * 2, &sheet);
        for (index, kind) in kinds.into_iter().take(4).enumerate() {
            let (w, h, pixels) = &rendered[index];
            png(&proof.join(format!("native-{kind:?}.png")), *w, *h, pixels);
        }
        let templates = [
            Kind::Clock,
            Kind::DigitalClock,
            Kind::Focus,
            Kind::Calendar,
            Kind::YearDots,
            Kind::Hourglass,
            Kind::Battery,
            Kind::System,
            Kind::Folders,
            Kind::Tools,
            Kind::Photo4,
            Kind::Photo5,
            Kind::Photo6,
        ];
        for kind in templates {
            handle.toggle(kind).unwrap();
        }
        wait_until(|| templates.iter().all(|&kind| visibility(&handle, kind)));
        let snapshots = templates
            .map(|kind| canvas::own_window_pixels(frame(&handle, kind).unwrap().0).unwrap());
        let (w, h, pixels) = &snapshots[10];
        png(&proof.join("native-Photo.png"), *w, *h, pixels);
        handle
            .import_photo(
                Kind::Photo4,
                PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                    .join("../../src/LiquidDesktop/companion-web/companion-scene.jpg"),
            )
            .unwrap();
        wait_until(|| size(Kind::Photo4) == (290, 220));
        let mut attention = snapshots[..3].to_vec();
        attention.push(canvas::own_window_pixels(frame(&handle, Kind::Photo4).unwrap().0).unwrap());
        contact_sheet(&proof, "clock-focus-photo.png", &attention);
        contact_sheet(&proof, "calendar-timers.png", &snapshots[3..6]);
        contact_sheet(&proof, "system-utilities.png", &snapshots[6..10]);
        for kind in templates {
            handle.toggle(kind).unwrap();
        }
        wait_until(|| templates.iter().all(|&kind| !visibility(&handle, kind)));
    }
    handle.toggle(Kind::Photo2).unwrap();
    wait_until(|| !visibility(&handle, Kind::Photo2));
    assert!(visibility(&handle, Kind::Photo));
    handle.close().unwrap();
    handle.wait().unwrap();
    let after = saved(&root).unwrap();
    assert_eq!(
        (
            after.layouts[&Kind::Bonsai].x,
            after.layouts[&Kind::Bonsai].y
        ),
        (257, 204)
    );
    assert!(after.layouts[&Kind::Photo].visible && !after.layouts[&Kind::Photo2].visible);
    let reopened = start(WidgetOptions::new(root.clone())).unwrap();
    wait_until(|| visibility(&reopened, Kind::Photo));
    assert!(!visibility(&reopened, Kind::Photo2));
    reopened.close().unwrap();
    reopened.wait().unwrap();
}

#[test]
fn windows_drag_to_second_active_monitor_and_restore_owned_layout() {
    use windows::core::BOOL;

    unsafe extern "system" fn monitor(
        handle: HMONITOR,
        _: HDC,
        _: *mut RECT,
        data: LPARAM,
    ) -> BOOL {
        let screens = unsafe { &mut *(data.0 as *mut Vec<(HMONITOR, MONITORINFO)>) };
        let mut info = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if unsafe { GetMonitorInfoW(handle, &mut info) }.as_bool() {
            screens.push((handle, info));
        }
        true.into()
    }

    let _window = WINDOWS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let _dpi = Dpi::physical_pixels();
    let mut screens = Vec::<(HMONITOR, MONITORINFO)>::new();
    unsafe {
        EnumDisplayMonitors(
            None,
            None,
            Some(monitor),
            LPARAM((&mut screens as *mut _) as isize),
        )
    }
    .ok()
    .unwrap();
    let Some((second, secondary)) = screens
        .iter()
        .find(|(_, info)| info.dwFlags & MONITORINFOF_PRIMARY == 0)
    else {
        eprintln!("当前会话只有一个活动屏幕，双屏拖动未运行");
        return;
    };
    let (_, primary) = screens
        .iter()
        .find(|(_, info)| info.dwFlags & MONITORINFOF_PRIMARY != 0)
        .unwrap();
    let old = (primary.rcWork.left + 40, primary.rcWork.top + 80);
    let destination = (secondary.rcWork.left + 80, secondary.rcWork.top + 80);
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path().to_owned();
    {
        let mut state = State::open(&root).unwrap();
        state.data.layouts.insert(
            Kind::Bonsai,
            Layout {
                x: old.0,
                y: old.1,
                scale: 100,
                visible: true,
            },
        );
        state.save().unwrap();
    }
    let handle = start(WidgetOptions::new(root.clone())).unwrap();
    wait_until(|| visibility(&handle, Kind::Bonsai));
    let first = frame(&handle, Kind::Bonsai).unwrap().0;
    let start_dpi = unsafe { GetDpiForWindow(first) };
    let rect = |window| {
        let mut area = RECT::default();
        unsafe { GetWindowRect(window, &mut area) }.unwrap();
        area
    };
    let initial = rect(first);
    assert_eq!((initial.left, initial.top), old);
    let point = |x: i32, y: i32| LPARAM((isize::from(y as i16) << 16) | (x as isize & 0xffff));
    let (dx, dy) = (destination.0 - old.0, destination.1 - old.1);
    assert!(i16::try_from(dx + 19).is_ok() && i16::try_from(dy + 21).is_ok());
    unsafe {
        SendMessageW(first, WM_LBUTTONDOWN, Some(WPARAM(1)), Some(point(19, 21)));
        SendMessageW(
            first,
            WM_MOUSEMOVE,
            Some(WPARAM(1)),
            Some(point(19 + dx, 21 + dy)),
        );
        SendMessageW(first, WM_LBUTTONUP, Some(WPARAM(0)), Some(point(19, 21)));
    }
    eprintln!(
        "cross-monitor drag: {initial:?} -> {:?}, expected {destination:?}, saved {:?}",
        rect(first),
        saved(&root).map(|state| state.layouts[&Kind::Bonsai])
    );
    wait_until(|| {
        saved(&root).is_some_and(|state| {
            let layout = state.layouts[&Kind::Bonsai];
            (layout.x, layout.y) == destination
        })
    });
    let end_dpi = unsafe { GetDpiForWindow(first) };
    let check = |window: HWND| {
        assert_eq!(
            unsafe { MonitorFromWindow(window, MONITOR_DEFAULTTONULL) },
            *second
        );
        assert_eq!(unsafe { GetDpiForWindow(window) }, end_dpi);
        let mut rect = RECT::default();
        unsafe { GetWindowRect(window, &mut rect) }.unwrap();
        assert_eq!((rect.left, rect.top), destination);
        let (w, h) = (rect.right - rect.left, rect.bottom - rect.top);
        let dpi = f64::from(end_dpi) / 96.0;
        assert_eq!(
            (w, h),
            ((244. * dpi).round() as i32, (196. * dpi).round() as i32)
        );
        (w, h)
    };
    let raster = check(first);
    handle.close().unwrap();
    handle.wait().unwrap();
    let restarted = start(WidgetOptions::new(root)).unwrap();
    wait_until(|| visibility(&restarted, Kind::Bonsai));
    let window = frame(&restarted, Kind::Bonsai).unwrap().0;
    assert_eq!(check(window), raster);
    if let Some(dir) = std::env::var_os("PRISMGLASS_WIDGET_PROOF_DIR").map(PathBuf::from) {
        let (w, h, pixels) = canvas::own_window_pixels(window).unwrap();
        png(&dir.join("bonsai-second-monitor.png"), w, h, &pixels);
        fs::write(dir.join("dual-monitor.txt"), format!(
            "Active monitors: {}\nPrimary work area: {:?}\nSecondary work area: {:?}\nOwn window position: {old:?} -> {destination:?}\nGetDpiForWindow: {start_dpi} -> {end_dpi}\nRestored on second monitor after restart; client pixels: {raster:?}\n", screens.len(), primary.rcWork, secondary.rcWork,
        )).unwrap();
    }
    restarted.close().unwrap();
    restarted.wait().unwrap();
}

#[test]
fn year_dots_reports_calendar_and_its_physical_center_to_the_sidebar_owner() {
    let _window = WINDOWS.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let dir = tempfile::tempdir().unwrap();
    let mut options = WidgetOptions::new(dir.path().into());
    let (send, receive) = mpsc::channel();
    options.open_rail = Some(Box::new(move |kind, center| {
        let _ = send.send((kind, [center.x, center.y]));
    }));
    let _private = PrivateDesktop::new(&mut options).unwrap();
    let handle = start(options).unwrap();
    handle.show_widget(Kind::YearDots).unwrap();
    wait_until(|| visibility(&handle, Kind::YearDots));
    let year = frame(&handle, Kind::YearDots).unwrap().0;
    let mut bounds = RECT::default();
    unsafe { GetWindowRect(year, &mut bounds) }.unwrap();
    click_year_dots_calendar(year);
    let (kind, point) = receive.recv_timeout(Duration::from_secs(2)).unwrap();
    assert_eq!(kind, Kind::Calendar);
    assert_eq!(point, [
        bounds.left + (bounds.right - bounds.left) / 2,
        bounds.top + (bounds.bottom - bounds.top) / 2,
    ]);
    assert!(!visibility(&handle, Kind::Calendar));
    handle.close().unwrap();
    handle.wait().unwrap();
}

fn click_year_dots_calendar(hwnd: HWND) {
    let dpi = unsafe { GetDpiForWindow(hwnd) }.max(96);
    let x = (178 * dpi / 96) as isize;
    let y = (176 * dpi / 96) as isize;
    let at = LPARAM((y << 16) | x);
    unsafe {
        SendMessageW(hwnd, WM_LBUTTONDOWN, Some(WPARAM(1)), Some(at));
        SendMessageW(hwnd, WM_LBUTTONUP, Some(WPARAM(0)), Some(at));
    }
}

#[test]
fn year_dots_calendar_button_opens_without_toggling_an_existing_calendar_off() {
    let _window = WINDOWS.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let dir = tempfile::tempdir().unwrap();
    let mut options = WidgetOptions::new(dir.path().into());
    let _private = PrivateDesktop::new(&mut options).unwrap();
    let handle = start(options).unwrap();
    handle.show_widget(Kind::YearDots).unwrap();
    wait_until(|| visibility(&handle, Kind::YearDots));
    let year = frame(&handle, Kind::YearDots).unwrap().0;
    click_year_dots_calendar(year);
    wait_until(|| visibility(&handle, Kind::Calendar));
    let original = frame(&handle, Kind::Calendar).unwrap().0;
    click_year_dots_calendar(year);
    // The mouse messages have been dispatched synchronously to the widget
    // thread. A broken toggle would have persisted disabled and hidden it.
    assert!(visibility(&handle, Kind::Calendar));
    assert_eq!(frame(&handle, Kind::Calendar).unwrap().0, original);
    assert!(saved(dir.path()).unwrap().layouts[&Kind::Calendar].visible);
    handle.close().unwrap();
    handle.wait().unwrap();
}

#[test]
fn windows_native_ambient_actions_move_art_then_reduce_to_a_stable_scene() {
    let _window = WINDOWS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path().join("ambient");
    let mut state = State::open(&root).unwrap();
    state.data.tasks = [
        ("完成交互检查", true),
        ("校对设计稿的最后一页", false),
        ("整理测试证据", false),
    ]
    .into_iter()
    .map(|(title, done)| Task {
        title: title.to_owned(),
        done,
    })
    .collect();
    state.data.focus = serde_json::from_value(
        serde_json::json!({"duration":1500,"left_ms":1_300_000,"deadline_ms":null,"completed":2}),
    )
    .unwrap();
    let kinds = [Kind::Bonsai, Kind::Tide, Kind::Orrery];
    for (i, kind) in kinds.into_iter().enumerate() {
        state.data.layouts.insert(
            kind,
            Layout {
                x: 100 + i as i32 * 254,
                y: 100,
                scale: 100,
                visible: false,
            },
        );
    }
    state.save().unwrap();
    drop(state);
    let mut options = WidgetOptions::new(root.clone());
    let _private = PrivateDesktop::new(&mut options).unwrap();
    let handle = start(options).unwrap();
    for kind in kinds {
        handle.toggle(kind).unwrap();
    }
    wait_until(|| kinds.iter().all(|&kind| visibility(&handle, kind)));
    let windows = kinds.map(|kind| frame(&handle, kind).unwrap().0);
    let dpi = windows.map(|window| unsafe { GetDpiForWindow(window) });
    assert!(dpi[0] > 0 && dpi.iter().all(|&value| value == dpi[0]));
    let pixels = || windows.map(|hwnd| canvas::own_window_pixels(hwnd).unwrap());
    let still = pixels();
    let sky_sample = (30 * still[0].0 / 244 + still[0].0 * (38 * still[0].1 / 196)) as usize * 4;
    assert!(
        still[0].2[sky_sample + 1] > 100 && still[0].2[sky_sample + 2] > 130,
        "Sky Bonsai must use the Direct2D landscape"
    );
    let proof = std::env::var_os("PRISMGLASS_WIDGET_PROOF_DIR").map(PathBuf::from);
    if let Some(dir) = &proof {
        contact_sheet(dir, "ambient-redesign-sky.png", &still);
    }
    handle.set_theme(Theme::Astro).unwrap();
    wait_until(|| saved(&root).is_some_and(|data| data.theme == Theme::Astro));
    let dark = pixels();
    assert!(dark[0].2[sky_sample + 1] < 80 && dark[0].2[sky_sample + 2] < 125);
    if let Some(dir) = &proof {
        contact_sheet(dir, "ambient-redesign-astro.png", &dark);
        fs::write(dir.join("ambient-dpi.txt"), format!("Owned Win32 HWND WM_PRINTCLIENT\nDirect2D primitive antialiasing; DirectWrite grayscale/Natural\nSingle physical-pixel blit; WIC premultiplied BGRA asset\nDPI for Bonsai, Tide, Orrery: {dpi:?}\nLogical dimensions: 244×196\nRaster dimensions: {}×{}\n", still[0].0, still[0].1)).unwrap();
    }
    handle.set_theme(Theme::Sky).unwrap();
    wait_until(|| saved(&root).is_some_and(|data| data.theme == Theme::Sky));
    let click = |hwnd: HWND, x: i32, y: i32| {
        let dpi = unsafe { GetDpiForWindow(hwnd) } as f64 / 96.;
        let x = (f64::from(x) * dpi).round() as isize;
        let y = (f64::from(y) * dpi).round() as isize;
        let packed = LPARAM((y << 16) | x);
        unsafe {
            SendMessageW(hwnd, WM_LBUTTONDOWN, Some(WPARAM(1)), Some(packed));
            SendMessageW(hwnd, WM_LBUTTONUP, Some(WPARAM(0)), Some(packed));
        }
    };
    click(windows[0], 174, 175);
    let edit =
        unsafe { FindWindowExW(Some(windows[0]), None, w!("EDIT"), PCWSTR::null()) }.unwrap();
    unsafe {
        SetWindowTextW(edit, w!("新增一个用来验收的事项")).unwrap();
        SendMessageW(
            windows[0],
            WM_COMMAND,
            Some(WPARAM(INPUT_SAVE)),
            Some(LPARAM(0)),
        );
    }
    click(windows[1], 48, 174);
    click(windows[2], 52, 174);
    wait_until(|| {
        saved(&root).is_some_and(|data| {
            data.tasks.len() == 4 && data.tide.running() && data.focus.running()
        })
    });
    let motion = std::env::var_os("PRISMGLASS_WIDGET_MOTION_DIR").map(PathBuf::from);
    let first = pixels();
    if let Some(dir) = &motion {
        fs::create_dir_all(dir).unwrap();
        contact_sheet(dir, "frame-000.png", &still);
        contact_sheet(dir, "frame-001.png", &first);
        for index in 2..24 {
            thread::sleep(Duration::from_millis(59));
            contact_sheet(dir, &format!("frame-{index:03}.png"), &pixels());
        }
    } else {
        thread::sleep(Duration::from_millis(240));
    }
    let changed_pixels =
        |index: usize, before: &(u32, u32, Vec<u8>), after: &(u32, u32, Vec<u8>)| {
            let (area_x, area_y) = [
                (120..235, 26..147),
                (24..221, 103..134),
                (126..229, 50..140),
            ][index]
                .clone();
            let mut count = 0;
            for y in area_y {
                for x in area_x.clone() {
                    let x = x * before.0 as usize / 244;
                    let y = y * before.1 as usize / 196;
                    let position = (y * before.0 as usize + x) * 4;
                    count += usize::from(
                        before.2[position..position + 3] != after.2[position..position + 3],
                    );
                }
            }
            count
        };
    let moving = pixels();
    for (index, (before, after)) in first.iter().zip(&moving).enumerate() {
        assert!(
            changed_pixels(index, before, after) > 4,
            "{} artwork did not advance outside its text area",
            kinds[index].title()
        );
    }
    handle.set_reduced_motion(true).unwrap();
    wait_until(|| saved(&root).is_some_and(|data| data.reduced_motion));
    let settled = pixels();
    thread::sleep(Duration::from_millis(280));
    let later = pixels();
    if let Some(dir) = &motion {
        contact_sheet(dir, "reduced-first.png", &settled);
        contact_sheet(dir, "reduced-later.png", &later);
    }
    for (index, (before, after)) in settled.iter().zip(&later).enumerate() {
        // Direct2D occasionally rounds a single antialiased edge sample
        // differently on the same static ellipse. Also test phase exactly.
        let changed = changed_pixels(index, before, after);
        eprintln!(
            "{:?}  active={}  reduced={changed}",
            kinds[index],
            changed_pixels(index, &first[index], &moving[index])
        );
        assert!(
            changed <= 1,
            "{} artwork moved in reduced-motion mode",
            kinds[index].title()
        );
    }
    handle.close().unwrap();
    handle.wait().unwrap();
}

#[test]
fn reduced_motion_holds_decorative_phase_at_zero_while_timers_advance() {
    for duration in [60, 1500] {
        for left in [0, 1, 999, 1230, u64::from(duration) * 1000] {
            assert_eq!(draw::scene_seconds(duration, left, true), 0.);
        }
        assert_eq!(
            draw::scene_seconds(duration, 500, false),
            f64::from(duration) - 0.5
        );
    }
}

#[test]
fn windows_personal_tools_save_notes_tasks_date_links_and_terrarium() {
    let _window = WINDOWS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path().to_owned();
    {
        let mut state = State::open(&root).unwrap();
        state.data.focus = serde_json::from_value(
            serde_json::json!({"duration":1500,"left_ms":1500000,"deadline_ms":null,"completed":3}),
        )
        .unwrap();
        state.save().unwrap();
    }
    let mut options = WidgetOptions::new(root.clone());
    let _private = std::env::var_os("PRISMGLASS_WIDGET_PRIVATE_DESKTOP")
        .map(|_| PrivateDesktop::new(&mut options).unwrap());
    let handle = start(options).unwrap();
    handle.show_personal().unwrap();
    wait_until(|| handle.bus.personal.load(Ordering::Acquire) != 0);
    eprintln!("Opened native personal tools");
    let window = HWND(handle.bus.personal.load(Ordering::Acquire) as _);
    let lookup =
        |class, label, after| unsafe { FindWindowExW(Some(window), after, class, label) }.ok();
    let child = |class, label, after| lookup(class, label, after).unwrap();
    let click = |label: PCWSTR| unsafe {
        SendMessageW(child(w!("BUTTON"), label, None), BM_CLICK, None, None);
        eprintln!("Completed personal tool command {}", label.display());
    };
    let edit = |value, after| {
        let found = child(w!("EDIT"), PCWSTR::null(), after);
        unsafe { SetWindowTextW(found, value) }.unwrap();
        found
    };
    let note = "测试随手记\r\n第二行";
    let wide_note = wide(note);
    edit(PCWSTR(wide_note.as_ptr()), None);
    click(w!("保存随手记"));
    assert_eq!(fs::read_to_string(root.join("随手记.txt")).unwrap(), note);
    click(w!("重新载入"));
    let input = child(w!("EDIT"), PCWSTR::null(), None);
    let count = || unsafe {
        SendMessageW(
            input,
            windows::Win32::UI::Controls::EM_GETLINECOUNT,
            None,
            None,
        )
        .0
    };
    assert_eq!(count(), 2);
    let scrollbar = || unsafe { GetWindowLongPtrW(input, GWL_STYLE) as u32 & WS_VSCROLL.0 != 0 };
    assert!(!scrollbar(), "short notes do not need a scrollbar");
    let long = "长笔记\n".repeat(40);
    handle
        .sidebar_action(SidebarAction::SaveNote {
            previous: note.into(),
            text: long.clone(),
        })
        .unwrap();
    wait_until(|| count() == 41 && scrollbar());
    let lf = "第一行\n第二行";
    handle
        .sidebar_action(SidebarAction::SaveNote {
            previous: long,
            text: lf.into(),
        })
        .unwrap();
    wait_until(|| count() == 2 && !scrollbar());
    click(w!("保存随手记"));
    assert_eq!(fs::read_to_string(root.join("随手记.txt")).unwrap(), lf);
    click(w!("事项"));
    edit(w!("测试事项"), None);
    click(w!("添加事项"));
    wait_until(|| {
        lookup(w!("LISTBOX"), PCWSTR::null(), None)
            .is_some_and(|list| unsafe { SendMessageW(list, LB_GETCOUNT, None, None).0 == 1 })
    });
    unsafe {
        SendMessageW(
            child(w!("LISTBOX"), PCWSTR::null(), None),
            LB_SETCURSEL,
            Some(WPARAM(0)),
            None,
        );
    }
    click(w!("切换完成状态"));
    handle.apply_settings(None, None, None).unwrap();
    assert!(saved(&root).unwrap().tasks[0].done);
    if _private.is_some() {
        // Exercise both answers on our private fixture's own confirmation.
        for answer in [IDNO, IDYES] {
            let list = child(w!("LISTBOX"), PCWSTR::null(), None);
            unsafe {
                SendMessageW(list, LB_SETCURSEL, Some(WPARAM(0)), None);
                PostMessageW(
                    Some(child(w!("BUTTON"), w!("删除选中项"), None)),
                    BM_CLICK,
                    WPARAM(0),
                    LPARAM(0),
                )
                .unwrap();
            }
            let popup =
                || unsafe { FindWindowW(w!("#32770"), w!("PrismGlass")).unwrap_or_default() };
            wait_until(|| unsafe { !popup().is_invalid() && IsWindowVisible(popup()).as_bool() });
            let question = popup();
            eprintln!("Found confirmation; replying {answer:?}");
            let mut pid = 0;
            unsafe {
                assert_eq!(
                    GetWindowThreadProcessId(question, Some(&mut pid)),
                    GetWindowThreadProcessId(window, None)
                );
                assert_eq!(pid, std::process::id());
                assert_eq!(GetWindow(question, GW_OWNER).unwrap(), window);
                let choice = GetDlgItem(Some(question), answer.0).unwrap();
                SendMessageW(choice, BM_CLICK, None, None);
            }
            wait_until(|| !unsafe { IsWindowVisible(question) }.as_bool());
            handle.apply_settings(None, None, None).unwrap();
            assert_eq!(saved(&root).unwrap().tasks.is_empty(), answer == IDYES);
        }
    }
    click(w!("倒数日"));
    let title = edit(w!("交付日"), None);
    edit(w!("2030-02-03"), Some(title));
    click(w!("保存倒数日"));
    let date = saved(&root).unwrap();
    assert_eq!(date.target.as_deref(), Some("2030-02-03"));
    assert_eq!(date.target_title, "交付日");
    handle.apply_settings(None, None, None).unwrap();
    click(w!("清除倒数日"));
    handle.apply_settings(None, None, None).unwrap();
    assert!(saved(&root).unwrap().target.is_none());
    click(w!("收藏链接"));
    let title = edit(w!("验收地址"), None);
    edit(w!("https://example.invalid/prismglass"), Some(title));
    click(w!("添加链接"));
    assert_eq!(
        saved(&root).unwrap().links[0].url,
        "https://example.invalid/prismglass"
    );
    wait_until(|| {
        lookup(w!("LISTBOX"), PCWSTR::null(), None)
            .is_some_and(|list| unsafe { SendMessageW(list, LB_GETCOUNT, None, None).0 == 1 })
    });
    unsafe {
        SendMessageW(
            child(w!("LISTBOX"), PCWSTR::null(), None),
            LB_SETCURSEL,
            Some(WPARAM(0)),
            None,
        );
    }
    click(w!("删除选中链接"));
    let restore = w!("恢复最近移除的链接 · 验收地址");
    wait_until(|| lookup(w!("BUTTON"), restore, None).is_some());
    assert!(saved(&root).unwrap().links.is_empty());
    click(restore);
    wait_until(|| lookup(w!("BUTTON"), restore, None).is_none());
    let data = saved(&root).unwrap();
    assert_eq!(data.links[0].title, "验收地址");
    assert!(data.removed_link.is_none());
    click(w!("生态瓶"));
    let garden_list = |index: usize| {
        let mut after = None;
        for _ in 0..=index {
            after = Some(lookup(w!("LISTBOX"), PCWSTR::null(), after)?);
        }
        after
    };
    for expected in 1..=3 {
        let label = w!("浇水 · 1 滴");
        let current = child(w!("BUTTON"), label, None);
        click(label);
        // Watering posts REFRESH_PAGE after the save. The replacement water
        // button is created before the decor and achievement lists. Queue an
        // empty settings command on the same UI thread to await the full rebuild.
        handle.apply_settings(None, None, None).unwrap();
        wait_until(|| {
            let Some(data) = saved(&root) else {
                return false;
            };
            data.garden.plants[0].waterings == expected
                && lookup(w!("BUTTON"), label, None).is_some_and(|button| button != current)
                && lookup(w!("BUTTON"), w!("领取种子"), None).is_some()
                && garden_list(2).is_some_and(|list| {
                    let count = unsafe { SendMessageW(list, LB_GETCOUNT, None, None).0 };
                    count == data.garden.achievements().len() as isize
                })
        });
    }
    let plant = saved(&root).unwrap();
    assert_eq!(
        (
            plant.garden.drops,
            plant.garden.seeds,
            plant.garden.plants[0].stage()
        ),
        (0, 1, 1)
    );
    let select = |list_index: usize, item_index: usize| unsafe {
        let list = garden_list(list_index).expect("missing garden list after page refresh");
        assert_eq!(
            SendMessageW(list, LB_SETCURSEL, Some(WPARAM(item_index)), None).0,
            item_index as isize
        );
    };
    select(2, 0);
    click(w!("领取种子"));
    handle.apply_settings(None, None, None).unwrap();
    assert_eq!(saved(&root).unwrap().garden.seeds, 2);
    select(0, 1);
    click(w!("选中／解锁植物"));
    handle.apply_settings(None, None, None).unwrap();
    assert_eq!(saved(&root).unwrap().garden.active, 1);
    edit(w!("小石莲"), None);
    click(w!("命名"));
    handle.apply_settings(None, None, None).unwrap();
    assert_eq!(saved(&root).unwrap().garden.plants[1].label, "小石莲");
    select(1, 1);
    click(w!("更换瓶景"));
    handle.apply_settings(None, None, None).unwrap();
    let garden = saved(&root).unwrap().garden;
    assert_eq!(garden.seeds, 0);
    assert_eq!(garden.plants[1].decor, 1);
    handle.open_personal(PersonalPage::Notes).unwrap();
    wait_until(|| lookup(w!("BUTTON"), w!("保存随手记"), None).is_some());
    assert_eq!(
        handle.bus.personal.load(Ordering::Acquire),
        window.0 as isize
    );
    let before = handle.bus.personal_paints.load(Ordering::Acquire);
    changed(window);
    wait_until(|| handle.bus.personal_paints.load(Ordering::Acquire) > before);
    assert!(unsafe { IsWindowVisible(window) }.as_bool());
    handle.close().unwrap();
    handle.wait().unwrap();
    let state = State::open(&root).unwrap();
    assert_eq!(state.data.garden.plants[0].waterings, 3);
    assert_eq!(state.data.garden.drops, 0);
    if _private.is_some() {
        assert!(state.data.tasks.is_empty());
    } else {
        assert!(state.data.tasks[0].done);
    }
    assert_eq!(state.data.links.len(), 1);
}

#[test]
fn isolated_sidebar_updates_share_personal_data_without_overwriting_a_draft() {
    let _window = WINDOWS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    let mut options = WidgetOptions::new(root.to_owned());
    let _private = PrivateDesktop::new(&mut options).unwrap();
    let handle = start(options).unwrap();
    handle.show_personal().unwrap();
    wait_until(|| handle.bus.personal.load(Ordering::Acquire) != 0);
    let window = HWND(handle.bus.personal.load(Ordering::Acquire) as _);
    let input = unsafe { FindWindowExW(Some(window), None, w!("EDIT"), PCWSTR::null()) }.unwrap();
    unsafe { SetWindowTextW(input, w!("窗口里的草稿")) }.unwrap();
    let action = |value| handle.sidebar_action(value);
    action(SidebarAction::SaveNote {
        previous: String::new(),
        text: "侧栏\r\n第二行".into(),
    })
    .unwrap();
    assert!(
        action(SidebarAction::SaveNote {
            previous: String::new(),
            text: "旧版本".into()
        })
        .is_err()
    );
    let mut buf = [0u16; 64];
    let len = unsafe { GetWindowTextW(input, &mut buf) } as usize;
    assert_eq!(String::from_utf16_lossy(&buf[..len]), "窗口里的草稿");
    action(SidebarAction::AddTask("校对".into())).unwrap();
    action(SidebarAction::CompleteTask("校对".into())).unwrap();
    assert!(action(SidebarAction::CompleteTask("校对".into())).is_err());
    for url in ["https://example.invalid/a", "https://example.invalid/b"] {
        action(SidebarAction::AddLink {
            title: "文档".into(),
            url: url.into(),
        })
        .unwrap();
    }
    assert!(action(SidebarAction::OpenLink("文档".into())).is_err());
    assert!(
        action(SidebarAction::AddLink {
            title: "文件".into(),
            url: "file:///test".into()
        })
        .is_err()
    );
    assert!(
        action(SidebarAction::SaveDate {
            title: "无效日期".into(),
            date: "2028-02-30".into()
        })
        .is_err()
    );
    action(SidebarAction::SaveDate {
        title: "闰日".into(),
        date: "2028-02-29".into(),
    })
    .unwrap();
    assert!(action(SidebarAction::Water).is_err());
    let summary = crate::sidebar_summary(root).unwrap();
    assert_eq!(summary.note_text, "侧栏\r\n第二行");
    assert_eq!(summary.note, "侧栏");
    assert_eq!(summary.open_tasks, 0);
    assert_eq!(summary.links, ["文档", "文档"]);
    assert!(summary.date.unwrap().contains("2028-02-29"));
    // Clear from the native companion control after the sidebar write.
    // sidebar_summary is the production source of the WebView snapshot.
    handle.open_personal(PersonalPage::Countdown).unwrap();
    let clear = || unsafe {
        FindWindowExW(Some(window), None, w!("BUTTON"), w!("清除倒数日")).ok()
    };
    wait_until(|| clear().is_some_and(|button| unsafe { IsWindowVisible(button).as_bool() }));
    let button = clear().unwrap();
    unsafe { SendMessageW(button, BM_CLICK, None, None); }
    wait_until(|| crate::sidebar_summary(root).is_ok_and(|current| current.date.is_none()));
    assert!(saved(root).unwrap().target.is_none());
    assert_eq!(summary.task_items, [("校对".to_owned(), true)]);
    let toggle = || SidebarAction::ToggleTask {
        index: 0,
        expected: vec![("校对".into(), true)],
    };
    action(toggle()).unwrap();
    assert!(action(toggle()).is_err(), "reject stale task status");
    assert!(
        action(SidebarAction::RemoveTask {
            index: 0,
            expected: vec![("旧项".into(), false)],
        })
        .is_err()
    );
    action(SidebarAction::RemoveTask {
        index: 0,
        expected: vec![("校对".into(), false)],
    })
    .unwrap();
    let (title, url) = summary.link_items[1].clone();
    let remove = |index| SidebarAction::RemoveLink {
        index,
        title: title.clone(),
        url: url.clone(),
    };
    assert!(
        action(remove(0)).is_err(),
        "reject a different link with the same name"
    );
    action(remove(1)).unwrap();
    let next = crate::sidebar_summary(root).unwrap();
    assert_eq!(next.removed_link, Some((title.clone(), url.clone())));
    assert!(next.task_items.is_empty());
    assert!(
        action(SidebarAction::OpenLinkAt {
            index: 0,
            title: title.clone(),
            url: url.clone()
        })
        .is_err()
    );
    assert!(
        action(SidebarAction::RestoreLink {
            title: title.clone(),
            url: "https://example.invalid/a".into()
        })
        .is_err()
    );
    action(SidebarAction::RestoreLink { title, url }).unwrap();
    assert_eq!(
        crate::sidebar_summary(root).unwrap().link_items,
        summary.link_items
    );
    handle.close().unwrap();
    handle.wait().unwrap();
}

#[test]
#[ignore = "Renders every native personal page and the manager on a non-input desktop"]
fn private_manager_and_personal_pages_in_both_themes() {
    manager_and_personal_pages(false);
}

#[test]
#[ignore = "Briefly opens only this test's own windows on the independent internal panel"]
fn internal_panel_dwm_manager_and_personal() {
    manager_and_personal_pages(true);
}

fn internal_work_area() -> RECT {
    unsafe extern "system" fn monitor(
        handle: HMONITOR,
        _: HDC,
        _: *mut RECT,
        data: LPARAM,
    ) -> windows::core::BOOL {
        let mut info = MONITORINFOEXW::default();
        info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
        if unsafe { GetMonitorInfoW(handle, &mut info.monitorInfo) }.as_bool() {
            let len = info
                .szDevice
                .iter()
                .position(|&x| x == 0)
                .unwrap_or(info.szDevice.len());
            let device = String::from_utf16_lossy(&info.szDevice[..len]);
            let monitors = unsafe { &mut *(data.0 as *mut Vec<(String, RECT)>) };
            monitors.push((device, info.monitorInfo.rcWork));
        }
        windows::core::BOOL(1)
    }
    let targets = prismglass_display::active_targets().unwrap();
    let mut monitors: Vec<(String, RECT)> = Vec::new();
    assert!(
        unsafe { EnumDisplayMonitors(None, None, Some(monitor), LPARAM((&raw mut monitors) as _)) }
            .as_bool()
    );
    monitors
        .into_iter()
        .find_map(|(device, area)| {
            prismglass_display::is_independent_internal(&device, &targets).then_some(area)
        })
        .expect("no independent internal display")
}

fn button_bounds(window: HWND, id: i32) -> RECT {
    let mut bounds = RECT::default();
    unsafe {
        let button = GetDlgItem(Some(window), id).unwrap();
        GetWindowRect(button, &mut bounds).unwrap();
    }
    bounds
}

fn hit_test(window: HWND, x: i32, y: i32) -> u32 {
    let point = LPARAM(((y as isize & 0xffff) << 16) | (x as isize & 0xffff));
    unsafe { SendMessageW(window, WM_NCHITTEST, None, Some(point)).0 as u32 }
}

fn check_header(window: HWND, ids: &[i32], right: bool) {
    let mut origin = POINT::default();
    assert!(unsafe { ClientToScreen(window, &mut origin) }.as_bool());
    let width = client(window).right;
    let (left, end) = chrome::header_insets(window);
    let scale = |v| (v * (unsafe { GetDpiForWindow(window) } as i32) + 48) / 96;
    assert_eq!(right, end > 0);
    assert_eq!(!right, left > 0);
    wait_until(|| {
        let mut cursor = origin.x + left;
        ids.iter().all(|&id| {
            let button = button_bounds(window, id);
            let valid = button.left >= cursor
                && button.right <= origin.x + width - end
                && button.right > button.left
                && (id != 805 || button.right >= origin.x + width - end - scale(38));
            cursor = button.right;
            valid
        })
    });
    for &id in ids {
        let r = button_bounds(window, id);
        assert_eq!(
            hit_test(window, (r.left + r.right) / 2, (r.top + r.bottom) / 2),
            HTCLIENT,
            "header button {id}"
        );
    }
    let close_x = origin.x + if right { width - scale(21) } else { scale(21) };
    let lamp = hit_test(window, close_x, origin.y + scale(22));
    assert_eq!(lamp, HTCLOSE);
    assert_ne!(hit_test(window, close_x, origin.y + scale(11)), HTCLOSE);
    let drag_y = if ids.len() == 1 { 22 } else { 62 };
    assert_eq!(
        hit_test(window, origin.x + width / 2, origin.y + scale(drag_y)),
        HTCAPTION
    );
}

fn manager_and_personal_pages(presented: bool) {
    let _window = WINDOWS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    let proof = std::env::var_os("PRISMGLASS_WIDGET_PROOF_DIR").map(PathBuf::from);
    let mut state = State::open(root).unwrap();
    fs::write(state.notes(), "周五 16:30 图书馆还书\r\n记得带上借书证").unwrap();
    state.data.tasks.push(crate::model::Task {
        title: "整理相册".into(),
        done: false,
    });
    state.data.tasks.push(crate::model::Task {
        title: "预约自习室".into(),
        done: true,
    });
    state.data.links.push(crate::personal::Link {
        title: "开发文档".into(),
        url: "https://example.org/guide".into(),
    });
    state.data.target_title = "新年".into();
    state.data.target = Some("2030-01-01".into());
    state.save().unwrap();
    drop(state);
    let mut options = WidgetOptions::new(root.to_owned());
    options.media_source = Some("PrismGlass.PrivateWidgetFixture".into());
    unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    let _private = if presented {
        let area = internal_work_area();
        eprintln!("Dedicated sample process on internal work area {area:?}");
        options.display_scope = Some(area);
        None
    } else {
        Some(PrivateDesktop::new(&mut options).unwrap())
    };
    let handle = start(options).unwrap();
    handle.focus_action(FocusAction::Preset(5)).unwrap();
    wait_until(|| saved(root).is_some_and(|d| !d.focus.running() && d.focus.duration() == 300));
    handle.focus_action(FocusAction::Start(15)).unwrap();
    wait_until(|| saved(root).is_some_and(|d| d.focus.running() && d.focus.duration() == 900));
    assert!(!visibility(&handle, Kind::Focus));
    handle.focus_action(FocusAction::Toggle).unwrap();
    wait_until(|| saved(root).is_some_and(|d| !d.focus.running()));
    handle.focus_action(FocusAction::Reset).unwrap();
    let photo = root.join("fixture.png");
    png(&photo, 20, 16, &[88, 146, 164, 255].repeat(320));
    handle.import_photo(Kind::Photo6, photo.clone()).unwrap();
    let save = || {
        handle
            .apply_settings(
                Some(vec![Kind::Photo6]),
                Some(vec![Kind::Photo6]),
                Some(true),
            )
            .unwrap()
    };
    save();
    let modified = || {
        fs::metadata(root.join("widgets.json"))
            .unwrap()
            .modified()
            .unwrap()
    };
    let timestamp = modified();
    save();
    assert_eq!(timestamp, modified());
    handle.apply_settings(None, None, Some(false)).unwrap();
    let data = crate::widget_settings(root).unwrap();
    assert!(!data.layout_locked);
    assert_eq!(data.visible, [Kind::Photo6]);
    assert_eq!(data.auto_hide, [Kind::Photo6]);
    assert!(
        data.photos
            .iter()
            .any(|(k, p)| *k == Kind::Photo6 && p != &photo)
    );
    handle.set_layout_locked(true).unwrap();
    wait_until(|| saved(root).is_some_and(|data| data.layout_locked));
    assert_eq!(saved(root).unwrap().focus.remaining_ms(now()), 900_000);
    handle.show_manager().unwrap();
    let manager = HWND(handle.bus.window.load(Ordering::Acquire) as _);
    wait_until(|| unsafe { IsWindowVisible(manager) }.as_bool());
    let capture = |window: HWND, name: String, theme: Theme| {
        assert_eq!(
            unsafe { GetWindowLongPtrW(window, GWL_STYLE) } as u32 & WS_CAPTION.0,
            0
        );
        if presented {
            let area = internal_work_area();
            let mut bounds = RECT::default();
            unsafe {
                GetWindowRect(window, &mut bounds).unwrap();
                assert!(
                    bounds.left >= area.left
                        && bounds.top >= area.top
                        && bounds.right <= area.right
                        && bounds.bottom <= area.bottom
                );
                SetWindowPos(
                    window,
                    Some(HWND_TOPMOST),
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                )
                .unwrap();
            }
            thread::sleep(Duration::from_millis(240));
        }
        let (width, height, pixels) = canvas::captured_window(window, presented).unwrap();
        assert!(pixels.chunks_exact(4).any(|color| color != &pixels[..4]));
        if let Some(folder) = &proof {
            let folder = if presented {
                folder.join("internal-dwm")
            } else {
                folder.clone()
            };
            fs::create_dir_all(&folder).unwrap();
            png(&folder.join(format!("{name}.png")), width, height, &pixels);
        }
        if presented {
            unsafe {
                SetWindowPos(
                    window,
                    Some(HWND_NOTOPMOST),
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                )
                .unwrap();
            }
        }
        // A blank first frame still has correctly colored traffic lights.
        // Check the page and actual child-control surfaces independently.
        let palette = manager::Palette::new(theme);
        let count = |(r, g, b): canvas::Color| {
            pixels
                .chunks_exact(4)
                .filter(|px| {
                    px[0].abs_diff(r) <= 2 && px[1].abs_diff(g) <= 2 && px[2].abs_diff(b) <= 2
                })
                .count()
        };
        assert!(
            count(palette.bg) > pixels.len() / 40,
            "{name} did not draw its page"
        );
        assert!(count(palette.ink) > 90, "{name} did not draw labels");
        if name.contains("notes") || name.contains("links") || name.contains("tasks") {
            let x = width / 2;
            let y = height * 2 / 3;
            let offset = ((x + width * y) * 4) as usize;
            let (r, g, b) = palette.field;
            assert_eq!(
                &pixels[offset..offset + 3],
                &[r, g, b],
                "{name} retained old control content"
            );
        }
    };
    for theme in [Theme::Sky, Theme::Astro] {
        handle.set_theme(theme).unwrap();
        wait_until(|| saved(root).is_some_and(|data| data.theme == theme));
        check_header(manager, &[805], false);
        capture(manager, format!("manager-{theme:?}"), theme);
        for (page, title, action) in [
            (PersonalPage::Notes, "notes", w!("保存随手记")),
            (PersonalPage::Tasks, "tasks", w!("添加事项")),
            (PersonalPage::Countdown, "countdown", w!("保存倒数日")),
            (PersonalPage::Links, "links", w!("添加链接")),
            (PersonalPage::Garden, "garden", w!("浇水 · 1 滴")),
        ] {
            handle.open_personal(page).unwrap();
            let panel = || HWND(handle.bus.personal.load(Ordering::Acquire) as _);
            wait_until(|| unsafe {
                IsWindowVisible(panel()).as_bool()
                    && FindWindowExW(Some(panel()), None, w!("BUTTON"), action).is_ok()
            });
            let tabs = [1000, 1001, 1002, 1003, 1004];
            check_header(panel(), &tabs, false);
            capture(panel(), format!("personal-{title}-{theme:?}"), theme);
            if page == PersonalPage::Notes {
                chrome::set_right(true);
                check_header(manager, &[805], true);
                check_header(panel(), &tabs, true);
                capture(panel(), format!("personal-{title}-{theme:?}-right"), theme);
                if !presented {
                    let r = client(manager);
                    let dpi = unsafe { GetDpiForWindow(manager) } as i32;
                    let resize = |width, height| unsafe {
                        SetWindowPos(
                            manager,
                            None,
                            0,
                            0,
                            width,
                            height,
                            SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
                        )
                        .unwrap();
                    };
                    resize(748 * dpi / 96, 580 * dpi / 96);
                    check_header(manager, &[805], true);
                    capture(manager, format!("manager-{theme:?}-right-minimum"), theme);
                    resize(r.right, r.bottom);
                }
                chrome::set_right(false);
                check_header(manager, &[805], false);
                check_header(panel(), &tabs, false);
            }
        }
        let panel = HWND(handle.bus.personal.load(Ordering::Acquire) as _);
        unsafe {
            SendMessageW(panel, WM_CLOSE, None, None);
        }
        wait_until(|| !unsafe { IsWindowVisible(panel) }.as_bool());
    }
    let click = |id: usize| unsafe {
        let button = GetDlgItem(Some(manager), id as i32).unwrap();
        assert!(
            IsWindowVisible(button).as_bool(),
            "hidden manager command {id}"
        );
        SendMessageW(button, BM_CLICK, None, None);
    };
    if presented {
        handle.remove_photo(Kind::Photo6).unwrap();
    } else {
        click(415);
    }
    wait_until(|| {
        crate::widget_settings(root)
            .is_ok_and(|data| data.photos.is_empty() && !data.visible.contains(&Kind::Photo6))
    });
    assert!(photo.is_file());
    if !presented {
        handle
            .apply_settings(Some(vec![]), Some(vec![]), Some(false))
            .unwrap();
        for (index, kind) in Kind::ALL.into_iter().enumerate() {
            for enabled in [true, false] {
                click(TOGGLE_BASE + index);
                let after = crate::widget_settings(root).unwrap();
                assert_eq!(
                    after.visible.contains(&kind),
                    enabled,
                    "{kind:?} visibility"
                );
                click(AUTO_HIDE_BASE + index);
                let after = crate::widget_settings(root).unwrap();
                assert_eq!(
                    after.auto_hide.contains(&kind),
                    enabled,
                    "{kind:?} auto-hide"
                );
            }
        }
        for (id, theme) in [(801, Theme::Sky), (802, Theme::Astro)] {
            click(id);
            assert_eq!(saved(root).unwrap().theme, theme);
        }
        let reduced = saved(root).unwrap().reduced_motion;
        for enabled in [true, false] {
            click(803);
            assert_eq!(saved(root).unwrap().reduced_motion, reduced ^ enabled);
            click(806);
            assert_eq!(saved(root).unwrap().layout_locked, enabled);
        }
        click(805);
        let panel = HWND(handle.bus.personal.load(Ordering::Acquire) as _);
        assert!(unsafe { IsWindowVisible(panel) }.as_bool());
        click(804);
        assert!(!unsafe { IsWindow(Some(manager)) }.as_bool());
    } else {
        handle.close().unwrap();
    }
    handle.wait().unwrap();
}

#[test]
fn isolated_music_card_uses_theme_ink_on_sampled_backdrops() {
    let _guard = WINDOWS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let directory = tempfile::tempdir().unwrap();
    let mut options = WidgetOptions::new(directory.path().to_owned());
    options.media_source = Some("PrismGlass.PrivateWidgetFixture".into());
    let _private = PrivateDesktop::new(&mut options).unwrap();
    unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }
        .ok()
        .unwrap();
    let _apartment = Apartment;
    // show(Music) would enumerate real media sessions and query system volume.
    // Give the native paint path a fixed session and a never-shown client area.
    let mut host = Host::new(options, Arc::new(Bus::default()), HINSTANCE::default()).unwrap();
    host.volume = Some(42);
    let (w, h) = Kind::Music.size();
    let (width, height) = (2 * w, 2 * h);
    let hwnd = unsafe {
        CreateWindowExW(
            WS_EX_TOOLWINDOW,
            w!("STATIC"),
            w!("PrismMusicFixture"),
            WS_POPUP,
            0,
            0,
            width,
            height,
            None,
            None,
            None,
            None,
        )
    }
    .unwrap();
    let proof = std::env::var_os("PRISMGLASS_WIDGET_PROOF_DIR").map(PathBuf::from);
    let mut captures = Vec::new();
    for (theme, bgra, state) in [
        (Theme::Sky, [248, 233, 211, 255], draw::Playback::Playing),
        (Theme::Astro, [66, 43, 32, 255], draw::Playback::Paused),
    ] {
        host.state.data.theme = theme;
        host.media = Some(Media {
            app: host.media_source.clone().unwrap(),
            title: "沿途的风".into(),
            artist: "PrismGlass".into(),
            state,
            action: Some(draw::PlaybackAction::Toggle),
            ..Media::default()
        });
        art::invalidate_backdrop(Kind::Music);
        let count = (width * height) as usize;
        host.backdrops.insert(
            Surface::Card(Kind::Music),
            Raster::backdrop(width, height, &bgra.repeat(count)).unwrap(),
        );
        let mut pixels = unsafe {
            let mut address = std::ptr::null_mut();
            let bitmap = canvas::pixel_bitmap(None, width, height, &mut address).unwrap();
            let dc = CreateCompatibleDC(None);
            assert!(!dc.is_invalid() && !address.is_null());
            let old = SelectObject(dc, bitmap.into());
            host.paint(hwnd, Some(Kind::Music), dc, false);
            GdiFlush().ok().unwrap();
            let bytes = std::slice::from_raw_parts(address.cast::<u8>(), count * 4).to_vec();
            SelectObject(dc, old);
            let _ = DeleteObject(bitmap.into());
            let _ = DeleteDC(dc);
            bytes
        };
        for px in pixels.chunks_exact_mut(4) {
            px.swap(0, 2);
            px[3] = 255;
        }
        captures.push((theme, bgra, pixels));
    }
    art::release();
    unsafe { DestroyWindow(hwnd) }.unwrap();
    for (theme, [b, g, r, _], pixels) in captures {
        if let Some(dir) = &proof {
            fs::create_dir_all(dir).unwrap();
            png(
                &dir.join(format!("Music-{theme:?}.png")),
                width as u32,
                height as u32,
                &pixels,
            );
        }
        let rgb = |x: i32, y: i32| {
            let i = ((y * width + x) * 4) as usize;
            [pixels[i], pixels[i + 1], pixels[i + 2]]
        };
        assert_eq!(rgb(2 * 190, 2 * 25), [r, g, b], "stale {theme:?} backdrop");
        let (red, green, blue) = manager::Palette::new(theme).ink;
        for (label, left, top, right, bottom) in [
            ("heading", 18, 14, 100, 38),
            ("track title", 86, 43, 225, 66),
            ("play/pause", 96, 106, 135, 122),
        ] {
            let mut hits = 0;
            for y in 2 * top..2 * bottom {
                for x in 2 * left..2 * right {
                    let [r, g, b] = rgb(x, y);
                    if r.abs_diff(red) <= 12 && g.abs_diff(green) <= 12 && b.abs_diff(blue) <= 12 {
                        hits += 1;
                    }
                }
            }
            assert!(
                hits >= 20,
                "{theme:?} {label} has only {hits} matching text pixels"
            );
        }
    }
}

#[test]
fn only_illustrated_cards_force_a_dark_backdrop() {
    for kind in Kind::ALL {
        let art = kind.photo().is_some()
            || matches!(
                kind,
                Kind::Weather
                    | Kind::Moon
                    | Kind::BreathingOrb
                    | Kind::Bonsai
                    | Kind::Tide
                    | Kind::SunPath
                    | Kind::Orrery
                    | Kind::Hourglass
            );
        assert_eq!(
            Surface::Card(kind).contrast(),
            if art { 0.82 } else { 0. },
            "{kind:?}"
        );
    }
    assert_eq!(Surface::Manager.contrast(), 0.);
    assert_eq!(Surface::Personal.contrast(), 0.);
}

#[test]
fn isolated_backdrops_refresh_only_visible_windows_and_coalesce_updates() {
    let _window = WINDOWS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    let mut options = WidgetOptions::new(root.to_owned());
    let _private = PrivateDesktop::new(&mut options).unwrap();
    let sink = unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            w!("STATIC"),
            w!("PrismBackdropTest"),
            WINDOW_STYLE::default(),
            0,
            0,
            0,
            0,
            Some(HWND_MESSAGE),
            None,
            None,
            None,
        )
    }
    .unwrap();
    options.renderer = Some(sink.0 as isize);
    let handle = start(options).unwrap();
    handle.show_widget(Kind::Calendar).unwrap();
    handle.show_manager().unwrap();
    handle.show_personal().unwrap();
    wait_until(|| {
        handle.bus.personal.load(Ordering::Acquire) != 0 && frame(&handle, Kind::Calendar).is_some()
    });
    let panel = HWND(handle.bus.personal.load(Ordering::Acquire) as _);
    let manager = HWND(handle.bus.window.load(Ordering::Acquire) as _);
    let calendar = frame(&handle, Kind::Calendar).unwrap().0;
    let mut card_area = RECT::default();
    unsafe { GetWindowRect(calendar, &mut card_area) }.unwrap();
    let start = Instant::now();
    let render = |offset, generation, color: [u8; 4]| {
        let mut count = 0;
        let next = handle.refresh_backdrops(
            start + Duration::from_millis(offset),
            false,
            |_| Some(generation),
            |area, radius, contrast| {
                assert_eq!(contrast, 0.);
                assert_eq!(radius > 0., area == card_area);
                count += 1;
                Some(color.repeat(((area.right - area.left) * (area.bottom - area.top)) as usize))
            },
        );
        (count, next)
    };
    let sky = [152, 97, 68, 255];
    let night = [99, 41, 35, 255];
    assert_eq!(render(0, 1, sky), (3, None));
    let verify = |bgra: [u8; 4]| {
        handle.apply_settings(None, None, None).unwrap();
        for window in [calendar, manager, panel] {
            let (w, h, pixels) = canvas::captured_window(window, false).unwrap();
            let expected = [bgra[2], bgra[1], bgra[0]];
            let count = pixels
                .chunks_exact(4)
                .filter(|p| (0..3).all(|i| p[i].abs_diff(expected[i]) <= 2))
                .count();
            assert!(
                count as u32 > w * h / 20,
                "no sampled background on {window:?}"
            );
            if window == calendar {
                let (r, g, b) = manager::Palette::new(Theme::Sky).ink;
                let titles = pixels
                    .chunks_exact(4)
                    .filter(|p| {
                        p[0].abs_diff(r) < 10 && p[1].abs_diff(g) < 10 && p[2].abs_diff(b) < 10
                    })
                    .count();
                assert!(titles > 20, "calendar did not switch to Sky ink ({titles})");
            }
        }
    };
    verify(sky);
    assert_eq!(render(5, 1, sky), (0, None));
    let early = render(16, 2, night);
    assert_eq!(early.0, 0);
    assert!(early.1.is_some());
    assert_eq!(render(100, 2, night), (3, None));
    verify(night);
    // Inverse pairs have the same average. The native EDIT brush must follow
    // the actual sample, including across generations with identical palettes.
    for flip in [false, true] {
        let offset = if flip { 300 } else { 200 };
        let stripe = |x: i32, y: i32, w: i32, h: i32| {
            if (x >= w / 2) ^ (y >= h / 2) ^ flip {
                228u8
            } else {
                116u8
            }
        };
        handle.refresh_backdrops(
            start + Duration::from_millis(offset),
            false,
            |_| Some(offset),
            |area, _, _| {
                let w = area.right - area.left;
                let h = area.bottom - area.top;
                let mut bytes = vec![255; (w * h * 4) as usize];
                for (i, px) in bytes.chunks_exact_mut(4).enumerate() {
                    px[..3].fill(stripe(i as i32 % w, i as i32 / w, w, h));
                }
                Some(bytes)
            },
        );
        handle.apply_settings(None, None, None).unwrap();
        let (w, h, pixels) = canvas::captured_window(panel, false).unwrap();
        // The parent pattern must cross the edit boundary without shifting.
        // Probe the four pixels around the exact intersection as well.
        for (x, y) in [
            (w / 3, h / 3),
            (w / 3, h * 2 / 3),
            (w * 2 / 3, h * 2 / 3),
            (w / 2 - 1, h / 2 - 1),
            (w / 2, h / 2 - 1),
            (w / 2 - 1, h / 2),
            (w / 2, h / 2),
        ] {
            let sample = stripe(x as i32, y as i32, w as i32, h as i32);
            let expected = (u16::from(sample) * (255 - 82) / 255 + 82) as u8;
            let i = ((y * w + x) * 4) as usize;
            assert!(
                pixels[i].abs_diff(expected) <= 3,
                "stale edit field at {x},{y}: {} vs {expected}",
                pixels[i]
            );
        }
    }
    handle.toggle(Kind::Calendar).unwrap();
    wait_until(|| !visibility(&handle, Kind::Calendar));
    unsafe {
        SendMessageW(panel, WM_CLOSE, None, None);
    }
    assert_eq!(render(400, 401, sky), (1, None));
    handle.set_theme(Theme::Astro).unwrap();
    handle.apply_settings(None, None, None).unwrap();
    assert!(handle.dark());
    handle.close().unwrap();
    handle.wait().unwrap();
    unsafe {
        DestroyWindow(sink).unwrap();
    }
}

#[test]
fn all_24_widget_lifecycles_show_hide_show_and_restore_without_screen_reads() {
    let _window = WINDOWS.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    let scope = RECT { left: 120, top: 110, right: 1420, bottom: 1010 };
    let opts = || {
        let mut options = WidgetOptions::new(root.to_owned());
        options.display_scope = Some(scope);
        options.lifecycle_fixture = true;
        options
    };
    let mut options = opts();
    let _desktop = PrivateDesktop::new(&mut options).unwrap();
    let private = options.desktop;
    let reopen = || {
        let mut options = opts();
        options.desktop = private;
        start(options).unwrap()
    };
    {
        let mut state = State::open(root).unwrap();
        state.data.reduced_motion = true;
        state.add_task("合成测试事项").unwrap();
        state.data.target_title = "合成测试日期".into();
        state.data.target = Some("2030-04-10".into());
        state.save().unwrap();
    }
    assert_eq!(Kind::ALL.len(), 24);
    let disk = |kind: Kind, phase: &str| {
        let bytes = fs::read(root.join("widgets.json"))
            .unwrap_or_else(|error| panic!("{kind:?} · {phase}: read committed config: {error}"));
        let snapshot: crate::model::Data = serde_json::from_slice(&bytes)
            .unwrap_or_else(|error| panic!("{kind:?} · {phase}: invalid committed config: {error}"));
        snapshot.layouts.get(&kind).copied()
            .unwrap_or_else(|| panic!("{kind:?} · {phase}: config has no entry"))
    };
    let wait = |host: &WidgetHandle, kind: Kind, show: bool, phase: &str| {
        // Read the file after the actor acknowledges the production command
        // or restart. Don't overlap atomic replacement every 15 ms.
        let layout = disk(kind, phase);
        assert_eq!(layout.visible, show, "{kind:?} · {phase}: committed config visibility, layout={layout:?}");
        let deadline = Instant::now() + Duration::from_secs(8);
        while visibility(host, kind) != show {
            assert!(Instant::now() < deadline,
                "{kind:?} · {phase}: HWND visible={} expected={show}; disk visible={}; last HWND/paint count={:?}; manager alive={}",
                visibility(host, kind), layout.visible, frame(host, kind),
                host.bus.window.load(Ordering::Acquire) != 0);
            thread::sleep(Duration::from_millis(15));
        }
    };
    let command = |host: &WidgetHandle, kind: Kind, show: bool, phase: &str| {
        host.confirm(|reply| Command::Lifecycle(show, kind, reply))
            .unwrap_or_else(|e| panic!("{kind:?} · {phase}: native command failed: {e} ({:?})", e.raw_os_error()));
        wait(host, kind, show, phase);
    };
    let bounds = |host: &WidgetHandle, kind| {
        let (hwnd, frames) = frame(host, kind).unwrap();
        assert!(frames > 0, "{kind:?} has not painted");
        assert_eq!(unsafe { GetWindowThreadProcessId(hwnd, None) },
            unsafe { GetWindowThreadProcessId(HWND(host.bus.window.load(Ordering::Acquire) as _), None) });
        let mut rect = RECT::default();
        unsafe { GetWindowRect(hwnd, &mut rect) }.unwrap();
        assert!(
            rect.left >= scope.left && rect.top >= scope.top && rect.right <= scope.right
                && rect.bottom <= scope.bottom && rect.left < rect.right && rect.top < rect.bottom,
            "{kind:?} window outside the synthetic work area: {rect:?}"
        );
        (hwnd, rect)
    };

    let coordinates = |layout: Layout| (layout.x, layout.y, layout.scale, layout.visible);

    let handle = start(options).unwrap();
    let mut layout = std::collections::BTreeMap::new();
    for (i, kind) in Kind::ALL.into_iter().enumerate() {
        command(&handle, kind, true, "initial show");
        let (window, rect) = bounds(&handle, kind);
        let mut initial = saved(root).unwrap().layouts[&kind];
        command(&handle, kind, false, "hide");
        assert_eq!(frame(&handle, kind).unwrap().0, window, "{kind:?} destroyed instead of hiding");
        command(&handle, kind, true, "show again");
        assert_eq!(bounds(&handle, kind), (window, rect));
        // Keep half visible for the first restart, half for the second.
        if i % 2 == 1 {
            command(&handle, kind, false, "save hidden for restart");
            initial.visible = false;
        }
        layout.insert(kind, initial);
        println!("WIDGET_LIFECYCLE kind={kind:?} show=true hide=true reopen_same_window=true");
    }
    handle.close().unwrap();
    handle.wait().unwrap();

    let handle = reopen();
    for (kind, expected) in &layout {
        wait(&handle, *kind, expected.visible, "first restart");
        assert_eq!(coordinates(saved(root).unwrap().layouts[kind]), coordinates(*expected));
        if expected.visible {
            bounds(&handle, *kind);
        } else {
            assert!(frame(&handle, *kind).is_none(), "{kind:?} painted even though startup state is hidden");
        }
    }
    let enabled = Kind::ALL.into_iter().filter(|kind| !layout[kind].visible).collect();
    handle.apply_settings(Some(enabled), None, Some(true)).unwrap();
    for (kind, expected) in &mut layout {
        expected.visible = !expected.visible;
        wait(&handle, *kind, expected.visible, "swap via manager settings");
    }
    handle.close().unwrap();
    handle.wait().unwrap();

    let handle = reopen();
    for (kind, expected) in &layout {
        wait(&handle, *kind, expected.visible, "second restart");
        assert_eq!(coordinates(saved(root).unwrap().layouts[kind]), coordinates(*expected));
        if expected.visible { bounds(&handle, *kind); }
    }
    assert!(saved(root).unwrap().layout_locked);
    handle.close().unwrap();
    handle.wait().unwrap();
    println!("WIDGET_LIFECYCLE restored_all_24_across_two_starts=true");
    // Intentionally not exercised: live battery/network/weather/media, photo
    // picker and slot content, system shortcuts, drawing accuracy and cross-screen drag.
}

#[test]
#[ignore = "Collect every desktop card in both themes on a non-input desktop"]
fn private_all_widget_cards() {
    use crate::{WeatherSky, WeatherTile};
    let _window = WINDOWS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    let mut state = State::open(root).unwrap();
    for (title, done) in [
        ("采购清单", true),
        ("预约自习室", false),
        ("归还借书", false),
    ] {
        state.data.tasks.push(crate::model::Task {
            title: title.into(),
            done,
        });
    }
    state.data.target_title = "新年".into();
    state.data.target = Some("2030-01-01".into());
    state.data.reduced_motion = true;
    state.save().unwrap();
    drop(state);
    let mut options = WidgetOptions::new(root.to_owned());
    let (rail, requests) = mpsc::channel();
    let (weather, weather_changes) = mpsc::channel();
    let (actions, received) = mpsc::channel();
    let capture = actions.clone();
    options.capture_action = Some(Box::new(move || {
        let _ = capture.send("capture");
    }));
    options.weather_action = Some(Box::new(move || {
        let _ = actions.send("weather");
    }));
    options.weather_visibility = Some(Box::new(move |active| {
        let _ = weather.send(active);
    }));
    options.open_rail = Some(Box::new(move |kind, point| {
        let _ = rail.send((kind, point.x, point.y));
    }));
    options.media_source = Some("PrismGlass.PrivateWidgetFixture".into());
    let _private = PrivateDesktop::new(&mut options).unwrap();
    let handle = start(options).unwrap();
    let local_day = ((now() as i64 + 28_800_000) / 86_400_000) * 86_400_000 - 28_800_000;
    handle
        .set_daylight(Some(Daylight {
            city: "南昌".into(),
            sunrise_ms: local_day + 22_200_000,
            sunset_ms: local_day + 63_600_000,
            expires_ms: local_day + 86_400_000,
            utc_offset_seconds: 28_800,
        }))
        .unwrap();
    handle
        .set_weather(Some(WeatherTile {
            city: "南昌".into(),
            sky: WeatherSky::Cloud,
            condition: "多云".into(),
            night: Some(false),
            status: "固定样例",
            source: String::new(),
            sample_local: None,
            temperature: Some(15.),
            high: Some(17.),
            low: Some(9.),
            humidity: Some(63.),
            expires_ms: Some(now() + 60_000),
            ready: true,
            expired: false,
        }))
        .unwrap();
    for ((width, height), kind) in [(440, 270), (210, 390), (340, 340), (410, 280), (350, 410)]
        .into_iter()
        .zip(Kind::PHOTOS.into_iter().skip(1))
    {
        let path = root.join(format!("{kind:?}.png"));
        photo(&path, width, height);
        if let Some(proof) = std::env::var_os("PRISMGLASS_WIDGET_PROOF_DIR") {
            let dir = PathBuf::from(proof).join("fixture-photos");
            fs::create_dir_all(&dir).unwrap();
            fs::copy(&path, dir.join(format!("{kind:?}.png"))).unwrap();
        }
        handle.import_photo(kind, path).unwrap();
    }
    let proof = std::env::var_os("PRISMGLASS_WIDGET_PROOF_DIR")
        .map(|root| PathBuf::from(root).join("cards"));
    if let Some(path) = &proof {
        fs::create_dir_all(path).unwrap();
    }
    for theme in [Theme::Sky, Theme::Astro] {
        handle.set_theme(theme).unwrap();
        wait_until(|| saved(root).is_some_and(|data| data.theme == theme));
        let mut sheet = Vec::new();
        for (index, kind) in Kind::ALL.into_iter().enumerate() {
            handle
                .apply_settings(Some(vec![kind]), Some(vec![]), Some(false))
                .unwrap();
            wait_until(|| visibility(&handle, kind) && frame(&handle, kind).is_some());
            let hwnd = frame(&handle, kind).unwrap().0;
            let (width, height, pixels) = canvas::own_window_pixels(hwnd).unwrap();
            if let Some(path) = &proof {
                let dpi = unsafe { GetDpiForWindow(hwnd) }.to_string();
                if index == 0 && theme == Theme::Sky {
                    fs::write(path.join("dpi.txt"), &dpi).unwrap();
                }
                assert_eq!(fs::read_to_string(path.join("dpi.txt")).unwrap(), dpi);
            }
            let dpi = unsafe { GetDpiForWindow(hwnd) } as i32;
            let click = |x: i32, y: i32| {
                let pos = LPARAM(((y * dpi / 96) as isize) << 16 | (x * dpi / 96) as isize);
                unsafe {
                    SendMessageW(hwnd, WM_LBUTTONDOWN, Some(WPARAM(1)), Some(pos));
                    SendMessageW(hwnd, WM_LBUTTONUP, Some(WPARAM(0)), Some(pos));
                }
            };
            if kind == Kind::Hourglass {
                assert_eq!(saved(root).unwrap().hourglass.duration(), 300);
                for (x, seconds) in [(94, 900), (150, 1500), (206, 3000), (38, 300)] {
                    click(x, 140);
                    let timer = saved(root).unwrap().hourglass;
                    assert_eq!(timer.duration(), seconds);
                    assert!(!timer.running());
                }
                click(48, 174);
                assert!(saved(root).unwrap().hourglass.running());
                click(48, 174);
                assert!(!saved(root).unwrap().hourglass.running());
                click(196, 174);
                assert_eq!(saved(root).unwrap().hourglass.remaining_ms(now()), 300_000);
            }
            if kind == Kind::Focus {
                for (x, seconds) in [(84, 300), (31, 1500)] {
                    click(x, 132);
                    let timer = saved(root).unwrap().focus;
                    assert_eq!(timer.duration(), seconds);
                    assert!(!timer.running());
                }
                click(65, 162);
                assert!(saved(root).unwrap().focus.running());
                click(65, 162);
                assert!(!saved(root).unwrap().focus.running());
                click(178, 162);
                assert_eq!(saved(root).unwrap().focus.remaining_ms(now()), 1_500_000);
            }
            if kind == Kind::Calendar {
                click(176, 23);
                let (_, _, previous) = canvas::own_window_pixels(hwnd).unwrap();
                assert!(pixels != previous);
                click(204, 23);
                let (_, _, current) = canvas::own_window_pixels(hwnd).unwrap();
                assert!(pixels == current);
            }
            if kind == Kind::Tools {
                click(60, 83);
                assert_eq!(
                    received.recv_timeout(Duration::from_secs(1)).unwrap(),
                    "capture"
                );
            }
            if matches!(kind, Kind::SunPath | Kind::Weather) {
                click(100, 174);
                assert_eq!(
                    received.recv_timeout(Duration::from_secs(1)).unwrap(),
                    "weather"
                );
            }
            if matches!(kind, Kind::YearDots | Kind::Tools | Kind::Bonsai) {
                let (x, y, label) = match kind {
                    Kind::Tools => (176, 139, w!("保存随手记")),
                    Kind::Bonsai => (50, 173, w!("添加事项")),
                    _ => (50, 173, w!("保存倒数日")),
                };
                click(x, y);
                let panel = HWND(handle.bus.personal.load(Ordering::Acquire) as _);
                unsafe {
                    assert!(IsWindowVisible(panel).as_bool());
                    assert!(FindWindowExW(Some(panel), None, w!("BUTTON"), label).is_ok());
                    SendMessageW(panel, WM_CLOSE, None, None);
                }
                if kind == Kind::YearDots {
                    click(174, 173);
                    wait_until(|| visibility(&handle, Kind::Calendar));
                    click(174, 173);
                    wait_until(|| !visibility(&handle, Kind::Calendar));
                }
            }
            assert!(width > 80 && height > 80);
            assert!(
                pixels.chunks_exact(4).any(|px| px[0] > 120 && px[1] > 120),
                "{kind:?} rendered blank"
            );
            if matches!(
                kind,
                Kind::Weather
                    | Kind::Music
                    | Kind::Focus
                    | Kind::System
                    | Kind::Folders
                    | Kind::Tools
            ) {
                let dpi = unsafe { GetDpiForWindow(hwnd) } as i32;
                let mut bounds = RECT::default();
                let click = LPARAM(
                    ((21 * dpi / 96) as isize) << 16 | ((kind.size().0 - 20) * dpi / 96) as isize,
                );
                unsafe {
                    GetWindowRect(hwnd, &mut bounds).unwrap();
                    SendMessageW(hwnd, WM_LBUTTONDOWN, Some(WPARAM(1)), Some(click));
                    SendMessageW(hwnd, WM_LBUTTONUP, Some(WPARAM(0)), Some(click));
                }
                assert_eq!(
                    requests.recv_timeout(Duration::from_secs(1)).unwrap(),
                    (
                        kind,
                        (bounds.left + bounds.right) / 2,
                        (bounds.top + bounds.bottom) / 2
                    )
                );
            }
            if let Some(path) = &proof {
                png(
                    &path.join(format!("{kind:?}-{theme:?}.png")),
                    width,
                    height,
                    &pixels,
                );
                sheet.push((width, height, pixels));
                if sheet.len() == 4 {
                    contact_sheet(
                        path,
                        &format!("sheet-{}-{theme:?}.png", 1 + index / 4),
                        &sheet,
                    );
                    sheet.clear();
                }
            }
        }
    }
    let _ = weather_changes.try_iter().last();
    for (cards, live) in [
        (vec![Kind::SunPath, Kind::Weather], true),
        (vec![Kind::SunPath], true),
        (vec![], false),
    ] {
        handle.apply_settings(Some(cards), None, None).unwrap();
        handle.apply_settings(None, None, None).unwrap();
        assert_eq!(weather_changes.try_iter().last(), Some(live));
    }
    handle.close().unwrap();
    handle.wait().unwrap();
}

#[test]
#[ignore = "Creates an isolated non-input desktop and draws fixed weather data"]
fn windows_weather_draws_all_scenes_and_stops_on_expiry_or_hide() {
    use crate::{WeatherSky, WeatherTile};
    let _window = WINDOWS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path().to_owned();
    let mut options = WidgetOptions::new(root.clone());
    let _private = PrivateDesktop::new(&mut options).unwrap();
    let activity = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let receipt = activity.clone();
    options.weather_visibility = Some(Box::new(move |on| receipt.store(on, Ordering::Release)));
    let handle = start(options).unwrap();
    handle.show_widget(Kind::Weather).unwrap();
    handle.show_widget(Kind::Weather).unwrap();
    wait_until(|| activity.load(Ordering::Acquire) && visibility(&handle, Kind::Weather));
    handle.set_reduced_motion(true).unwrap();
    wait_until(|| saved(&root).is_some_and(|data| data.reduced_motion));
    let weather = |sky, condition: &str, night| WeatherTile {
        city: "南昌 · 固定画面测试".into(),
        sky,
        condition: condition.to_owned(),
        night: Some(night),
        status: "固定样例",
        source: String::new(),
        sample_local: None,
        temperature: Some(15.),
        high: Some(17.),
        low: Some(9.),
        humidity: Some(63.),
        expires_ms: Some(now() + 20_000),
        ready: true,
        expired: false,
    };
    let snap = || canvas::own_window_pixels(frame(&handle, Kind::Weather).unwrap().0).unwrap();
    let mut captures = Vec::new();
    let mut prior = snap();
    let scenarios = [
        (WeatherSky::Clear, "晴", false),
        (WeatherSky::Cloud, "多云", false),
        (WeatherSky::Rain, "雨", false),
        (WeatherSky::Snow, "雪", false),
        (WeatherSky::Clear, "晴", true),
    ];
    for (sky, label, night) in scenarios {
        let paint = frame(&handle, Kind::Weather).unwrap().1;
        handle
            .set_weather(Some(weather(sky, label, night)))
            .unwrap();
        wait_until(|| frame(&handle, Kind::Weather).unwrap().1 > paint);
        let pixels = snap();
        assert!(prior.2 != pixels.2, "fixture {sky:?} did not repaint");
        prior = pixels.clone();
        captures.push(pixels);
    }
    if let Some(proof) = std::env::var_os("PRISMGLASS_WIDGET_PROOF_DIR").map(PathBuf::from) {
        contact_sheet(&proof, "weather-native-fixed-scenes.png", &captures);
    }
    handle.set_reduced_motion(false).unwrap();
    wait_until(|| saved(&root).is_some_and(|data| !data.reduced_motion));
    for (sky, label, night) in scenarios {
        let before = frame(&handle, Kind::Weather).unwrap().1;
        handle
            .set_weather(Some(weather(sky, label, night)))
            .unwrap();
        wait_until(|| frame(&handle, Kind::Weather).unwrap().1 > before);
        let first = snap();
        wait_until(|| snap().2 != first.2);
        eprintln!("Native weather field advanced for {sky:?}, night={night}");
    }
    handle.set_reduced_motion(true).unwrap();
    wait_until(|| saved(&root).is_some_and(|data| data.reduced_motion));
    let still = snap();
    thread::sleep(Duration::from_millis(200));
    assert!(
        still.2 == snap().2,
        "reduced motion must freeze the weather art"
    );
    let mut old = weather(WeatherSky::Snow, "雪", false);
    old.expires_ms = Some(now() + 500);
    let paint = frame(&handle, Kind::Weather).unwrap().1;
    handle.set_weather(Some(old)).unwrap();
    wait_until(|| frame(&handle, Kind::Weather).unwrap().1 > paint);
    let fresh = snap();
    wait_until(|| snap().2 != fresh.2);
    let expired = snap();
    thread::sleep(Duration::from_millis(160));
    assert!(expired.2 == snap().2, "expired scenes must stop repainting");
    handle.toggle(Kind::Weather).unwrap();
    wait_until(|| !activity.load(Ordering::Acquire) && !visibility(&handle, Kind::Weather));
    handle.close().unwrap();
    handle.wait().unwrap();
    eprintln!(
        "Five owned weather scenes rendered, rain moved, then reduced motion and expiry produced stable pixels."
    );
}

#[test]
fn windows_system_renders_metrics_on_per_pixel_glass() {
    let _guard = WINDOWS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let directory = tempfile::tempdir().unwrap();
    let mut options = WidgetOptions::new(directory.path().to_owned());
    let _private = PrivateDesktop::new(&mut options).unwrap();
    let handle = start(options).unwrap();
    handle.show_widget(Kind::System).unwrap();
    wait_until(|| frame(&handle, Kind::System).is_some_and(|(_, paints)| paints > 0));
    let (hwnd, _) = frame(&handle, Kind::System).unwrap();
    assert!(unsafe { GetWindowLongPtrW(hwnd, GWL_EXSTYLE) } as u32 & WS_EX_LAYERED.0 != 0);
    let mut flags = LAYERED_WINDOW_ATTRIBUTES_FLAGS::default();
    assert!(
        unsafe { GetLayeredWindowAttributes(hwnd, None, None, Some(&mut flags)) }.is_err(),
        "the supported Windows compositor should present the per-pixel surface"
    );
    let dpi = unsafe { GetDpiForWindow(hwnd) }.max(96);
    let (width, height, image) = canvas::own_window_pixels(hwnd).unwrap();
    assert_eq!(width, (504 * dpi + 48) / 96);
    assert_eq!(height, (168 * dpi + 48) / 96);
    assert!(
        image
            .chunks_exact(4)
            .filter(|p| p[0] > 220 && p[1] > 220 && p[2] > 220)
            .count()
            > 30,
        "the actual native surface should contain legible metric text"
    );
    handle.close().unwrap();
    handle.wait().unwrap();
}

#[test]
fn windows_clock_and_photo_render_both_themes_at_native_size() {
    let _window = WINDOWS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path().join("theme-check");
    let photo = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../src/LiquidDesktop/companion-web/companion-scene.jpg");
    let source = fs::read(&photo).unwrap();
    let mut options = WidgetOptions::new(root.clone());
    let _private = PrivateDesktop::new(&mut options).unwrap();
    let handle = start(options).unwrap();
    handle.import_photo(Kind::Photo2, photo).unwrap();
    let kinds = [Kind::Clock, Kind::DigitalClock, Kind::Photo, Kind::Photo2];
    for kind in kinds {
        handle.toggle(kind).unwrap();
    }
    wait_until(|| kinds.into_iter().all(|kind| visibility(&handle, kind)));
    let images =
        || kinds.map(|kind| canvas::own_window_pixels(frame(&handle, kind).unwrap().0).unwrap());
    let sky = images();
    handle.set_theme(Theme::Astro).unwrap();
    wait_until(|| saved(&root).is_some_and(|data| data.theme == Theme::Astro));
    let astro = images();
    for (light, dark) in sky.iter().zip(&astro) {
        assert_eq!((light.0, light.1), (dark.0, dark.1));
        assert_ne!(
            light.2, dark.2,
            "each native window must apply the selected theme"
        );
    }
    for (kind, image, expected) in [
        (Kind::Photo, &sky[2], (244, 196)),
        (Kind::Photo2, &sky[3], (290, 220)),
    ] {
        let dpi = unsafe { GetDpiForWindow(frame(&handle, kind).unwrap().0) }.max(96);
        let logical = |physical: u32| (physical * 96 + dpi / 2) / dpi;
        assert_eq!((logical(image.0), logical(image.1)), expected);
    }
    assert_eq!(fs::read(root.join("photo-2.source")).unwrap(), source);
    if let Some(proof) = std::env::var_os("PRISMGLASS_WIDGET_PROOF_DIR").map(PathBuf::from) {
        contact_sheet(&proof, "clock-photos-sky.png", &sky);
        contact_sheet(&proof, "clock-photos-astro.png", &astro);
    }
    handle.close().unwrap();
    handle.wait().unwrap();
}

#[test]
#[ignore = "Registers a temporary silent Windows media session using generated files"]
fn windows_playing_and_paused_cover_use_an_actual_silent_system_media_session() {
    use windows::{
        Media::{
            Control::GlobalSystemMediaTransportControlsSessionManager as SessionManager,
            Core::MediaSource,
            MediaPlaybackType,
            Playback::{MediaPlaybackItem, MediaPlaybackState, MediaPlayer},
        },
        Storage::{StorageFile, Streams::RandomAccessStreamReference},
        Win32::{
            System::WinRT::{RO_INIT_MULTITHREADED, RoInitialize, RoUninitialize},
            UI::Shell::SetCurrentProcessExplicitAppUserModelID,
        },
        core::HSTRING,
    };
    struct MediaApartment;
    impl Drop for MediaApartment {
        fn drop(&mut self) {
            unsafe { RoUninitialize() };
        }
    }

    let _window = WINDOWS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let directory = tempfile::tempdir().unwrap();
    unsafe { RoInitialize(RO_INIT_MULTITHREADED) }.unwrap();
    let _apartment = MediaApartment;
    let app = "PrismGlass.Validation.SilentWidgetSession";
    let raw_id = wide(app);
    unsafe { SetCurrentProcessExplicitAppUserModelID(PCWSTR(raw_id.as_ptr())) }.unwrap();

    let silent_file = directory.path().join("silent.wav");
    let data_len = 160_000u32;
    let mut wav = b"RIFF".to_vec();
    wav.extend((data_len + 36).to_le_bytes());
    wav.extend(b"WAVEfmt ");
    wav.extend(16u32.to_le_bytes());
    wav.extend(1u16.to_le_bytes());
    wav.extend(1u16.to_le_bytes());
    wav.extend(8_000u32.to_le_bytes());
    wav.extend(16_000u32.to_le_bytes());
    wav.extend(2u16.to_le_bytes());
    wav.extend(16u16.to_le_bytes());
    wav.extend(b"data");
    wav.extend(data_len.to_le_bytes());
    wav.resize(44 + data_len as usize, 0);
    fs::write(&silent_file, wav).unwrap();
    let cover_file = directory.path().join("cover.png");
    photo(&cover_file, 160, 160);
    let store_file = |file: &std::path::Path| {
        StorageFile::GetFileFromPathAsync(&HSTRING::from(file.to_string_lossy().as_ref()))
            .and_then(|request| request.get())
            .unwrap()
    };
    let source = MediaSource::CreateFromStorageFile(&store_file(&silent_file)).unwrap();
    let item = MediaPlaybackItem::Create(&source).unwrap();
    let props = item.GetDisplayProperties().unwrap();
    props.SetType(MediaPlaybackType::Music).unwrap();
    props
        .MusicProperties()
        .unwrap()
        .SetTitle(&HSTRING::from("暮色列车"))
        .unwrap();
    props
        .MusicProperties()
        .unwrap()
        .SetArtist(&HSTRING::from("PrismGlass 测试录音室"))
        .unwrap();
    props
        .MusicProperties()
        .unwrap()
        .SetAlbumTitle(&HSTRING::from("合成验收素材"))
        .unwrap();
    props
        .SetThumbnail(
            &RandomAccessStreamReference::CreateFromFile(&store_file(&cover_file)).unwrap(),
        )
        .unwrap();
    item.ApplyDisplayProperties(&props).unwrap();
    let player = MediaPlayer::new().unwrap();
    player.SetIsMuted(true).unwrap();
    player.SetIsLoopingEnabled(true).unwrap();
    player.SetSource(&item).unwrap();
    player.Play().unwrap();
    let playback = player.PlaybackSession().unwrap();
    wait_until(|| playback.PlaybackState().ok() == Some(MediaPlaybackState::Playing));
    eprintln!("generated silent MediaPlayer stream reached Playing");

    let manager = SessionManager::RequestAsync().unwrap().get().unwrap();
    let test_exe = std::env::current_exe().unwrap();
    let exe_name = test_exe.file_name().unwrap().to_string_lossy();
    let known_session = || {
        manager.GetSessions().ok()?.into_iter().find_map(|session| {
            let id = session.SourceAppUserModelId().ok()?.to_string();
            let owned = id == app
                || std::path::Path::new(&id)
                    .file_name()
                    .is_some_and(|name| name == exe_name.as_ref());
            owned.then_some(id)
        })
    };
    wait_until(|| known_session().is_some());
    let actual_source = known_session().unwrap();
    eprintln!(
        "Windows exposed the controlled session with {} identity",
        if actual_source == app {
            "application"
        } else {
            "executable"
        }
    );

    let root = directory.path().join("widget-state");
    let mut options = WidgetOptions::new(root.clone());
    options.media_source = Some(actual_source.clone());
    let handle = start(options).unwrap();
    handle.toggle(Kind::Music).unwrap();
    let found = |state| {
        handle.bus.media.lock().is_ok_and(|value| {
            value.as_ref().is_some_and(|(media, cover)| {
                media.state == state
                    && media.app == actual_source
                    && media.title == "暮色列车"
                    && media.artist == "PrismGlass 测试录音室"
                    && *cover
            })
        })
    };
    wait_until(|| found(draw::Playback::Playing));
    eprintln!("widget read the controlled title, artist, cover and Playing state");
    let hwnd = frame(&handle, Kind::Music).unwrap().0;
    let snap = |name: &str| {
        if let Some(proof) = std::env::var_os("PRISMGLASS_WIDGET_PROOF_DIR").map(PathBuf::from) {
            let (w, h, pixels) = canvas::own_window_pixels(hwnd).unwrap();
            png(&proof.join(name), w, h, &pixels);
        }
    };
    snap("music-sky-playing.png");
    let click = || unsafe {
        let dpi = GetDpiForWindow(hwnd).max(96) as isize;
        let point = LPARAM((((116 * dpi + 48) / 96) << 16) | ((111 * dpi + 48) / 96));
        SendMessageW(hwnd, WM_LBUTTONDOWN, Some(WPARAM(1)), Some(point));
        SendMessageW(hwnd, WM_LBUTTONUP, Some(WPARAM(0)), Some(point));
    };
    handle.set_theme(Theme::Astro).unwrap();
    wait_until(|| saved(&root).is_some_and(|data| data.theme == Theme::Astro));
    click();
    wait_until(|| {
        playback.PlaybackState().ok() == Some(MediaPlaybackState::Paused)
            && found(draw::Playback::Paused)
    });
    snap("music-astro-paused.png");
    eprintln!("widget click changed the actual player to Paused");
    click();
    wait_until(|| {
        playback.PlaybackState().ok() == Some(MediaPlaybackState::Playing)
            && found(draw::Playback::Playing)
    });
    player.Close().unwrap();
    wait_until(|| handle.bus.media.lock().is_ok_and(|value| value.is_none()));
    eprintln!("closing the own player removed its metadata and cover");
    snap("music-astro-idle.png");
    handle.close().unwrap();
    handle.wait().unwrap();
}

#[test]
fn workbench_settings_compare_on_widget_owner_then_allow_reviewed_retry() {
    let _window = WINDOWS.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    let mut options = WidgetOptions::new(root.to_owned());
    options.display_scope = Some(RECT { left: 100, top: 100, right: 1100, bottom: 900 });
    options.lifecycle_fixture = true;
    let _desktop = PrivateDesktop::new(&mut options).unwrap();
    let handle = start(options).unwrap();

    let saved_settings = || crate::widget_settings(root).unwrap();
    let draft_base = saved_settings();
    assert!(!draft_base.layout_locked);
    // Another entry point saves on the same owner before the workbench command.
    handle.apply_settings(None, Some(vec![Kind::Battery]), None).unwrap();
    let file = root.join("widgets.json");
    let bytes = fs::read(&file).unwrap();
    let stale = handle.apply_settings_if_current(draft_base, None, None, Some(true)).unwrap_err();
    assert_eq!(stale.kind(), io::ErrorKind::WouldBlock);
    assert_eq!(fs::read(&file).unwrap(), bytes);
    assert!(!saved_settings().layout_locked);

    handle.apply_settings_if_current(saved_settings(), None, None, Some(true)).unwrap();
    let confirmed = saved_settings();
    assert!(confirmed.layout_locked);
    assert_eq!(confirmed.auto_hide, vec![Kind::Battery]);
    handle.close().unwrap();
    handle.wait().unwrap();
}

#[test]
fn silent_hourglass_pauses_resumes_and_expires_while_hidden() {
    let _windows = WINDOWS.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    let make_options = || {
        let mut options = WidgetOptions::new(root.to_owned());
        options.display_scope = Some(RECT { left: 100, top: 100, right: 1100, bottom: 900 });
        options.lifecycle_fixture = true;
        options
    };
    let mut options = make_options();
    let _desktop = PrivateDesktop::new(&mut options).unwrap();
    let private = options.desktop;
    // A normal 15-minute hourglass, with a short remaining interval
    // constructed using its real pause model. No OS clock change.
    let mut state = State::open(root).unwrap();
    let now_ms = now();
    let near_end = 5_000;
    state.data.reduced_motion = true;
    state.data.hourglass.set_minutes(15);
    state.data.hourglass.toggle(now_ms - (900_000 - near_end));
    state.data.hourglass.toggle(now_ms);
    state.save().unwrap();
    drop(state);

    let read = || saved(root).expect("hourglass state not persisted").hourglass;
    let click = |handle: &WidgetHandle, x: i32| {
        wait_until(|| visibility(handle, Kind::Hourglass));
        let hwnd = frame(handle, Kind::Hourglass).unwrap().0;
        let mut pid = 0;
        let dpi = unsafe {
            assert_ne!(GetWindowThreadProcessId(hwnd, Some(&mut pid)), 0);
            assert_eq!(pid, std::process::id());
            i32::try_from(GetDpiForWindow(hwnd)).unwrap()
        };
        assert!(dpi > 0);
        let pos = LPARAM((((174 * dpi + 48) / 96) as isize) << 16 | ((x * dpi + 48) / 96) as isize);
        unsafe {
            SendMessageW(hwnd, WM_LBUTTONDOWN, Some(WPARAM(1)), Some(pos));
            SendMessageW(hwnd, WM_LBUTTONUP, Some(WPARAM(0)), Some(pos));
        }
    };

    let handle = start(options).unwrap();
    handle.apply_settings(Some(vec![Kind::Hourglass]), None, None).unwrap();
    assert_eq!(read().remaining_ms(now()), near_end);
    click(&handle, 48);
    assert!(read().running());
    click(&handle, 48);
    let paused = read();
    let remaining = paused.remaining_ms(now());
    assert!(!paused.running() && (1..=near_end).contains(&remaining));
    assert_eq!(paused.completed(), 0);
    handle.close().unwrap();
    handle.wait().unwrap();

    let reopen = || {
        let mut options = make_options();
        options.desktop = private;
        start(options).unwrap()
    };
    let handle = reopen();
    assert_eq!(read().remaining_ms(now()), remaining);
    assert!(!read().running());
    click(&handle, 48);
    assert!(read().running());
    handle.apply_settings(Some(vec![]), None, None).unwrap();
    wait_until(|| !visibility(&handle, Kind::Hourglass));
    assert!(read().running(), "hourglass expired before it was hidden");
    let wait = Instant::now() + Duration::from_secs(9);
    loop {
        let state = read();
        if !state.running() {
            assert_eq!(state.remaining_ms(now()), 0);
            assert_eq!(state.completed(), 1);
            break;
        }
        assert!(Instant::now() < wait, "hidden hourglass did not expire through its timer");
        thread::sleep(Duration::from_millis(35));
    }
    handle.close().unwrap();
    handle.wait().unwrap();

    let handle = reopen();
    assert!(!visibility(&handle, Kind::Hourglass));
    assert_eq!(read().completed(), 1);
    handle.apply_settings(Some(vec![Kind::Hourglass]), None, None).unwrap();
    click(&handle, 196);
    let reset = read();
    assert!(!reset.running());
    assert_eq!(reset.remaining_ms(now()), 900_000);
    assert_eq!(reset.completed(), 1);
    handle.close().unwrap();
    handle.wait().unwrap();
    println!("SILENT_HOURGLASS pause_reopen_resume=true hidden_expiry=true completed_once=true reset=true");
}


#[test]
#[ignore = "Own non-input Windows desktop; generated local photos only, no screen reads"]
fn managed_photo_selection_is_atomic_restarts_and_replaces_only_one_slot() {
    let _window = WINDOWS.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path().join("widgets");
    let selected: Vec<_> = [
        ("蓝色 card.png", 5, 4),
        ("第二张.png", 4, 5),
        ("third.png", 6, 4),
        ("fourth.png", 4, 6),
        ("fifth.png", 7, 4),
        ("sixth.png", 4, 7),
    ].into_iter().map(|(name, w, h)| {
        let file = directory.path().join(name);
        photo(&file, w, h);
        file
    }).collect();
    let invalid = directory.path().join("invalid.png");
    fs::write(&invalid, b"this is not a PNG").unwrap();
    let fixtures = |files: &[PathBuf]| files.iter().map(|p| fs::read(p).unwrap()).collect::<Vec<_>>();
    let originals = fixtures(&selected);

    let mut options = WidgetOptions::new(root.clone());
    options.lifecycle_fixture = true;
    options.display_scope = Some(RECT::default());
    let _desktop = PrivateDesktop::new(&mut options).unwrap();
    let mut next = WidgetOptions::new(root.clone());
    next.lifecycle_fixture = true;
    next.display_scope = options.display_scope;
    next.desktop = options.desktop;
    let handle = start(options).unwrap();
    let change = |handle: &WidgetHandle, operation| {
        handle.change_photos(operation).unwrap().recv_timeout(Duration::from_secs(4)).unwrap()
    };
    assert!(change(&handle, PhotoChange::Add(vec![selected[0].clone(), invalid])).is_err());
    assert!(crate::widget_settings(&root).unwrap().photos.is_empty());
    assert!(change(&handle, PhotoChange::Add(vec![selected[0].clone(); 7])).is_err());
    assert!(crate::widget_settings(&root).unwrap().photos.is_empty());

    assert_eq!(change(&handle, PhotoChange::Add(selected.clone())).unwrap(), None);
    let saved = crate::widget_settings(&root).unwrap();
    assert_eq!(saved.visible, Kind::PHOTOS);
    let paths: Vec<_> = saved.photos.into_iter().map(|(_, path)| path).collect();
    assert_eq!(fixtures(&paths), originals);
    assert!(change(&handle, PhotoChange::Add(vec![selected[0].clone()])).is_err());
    assert_eq!(fixtures(&paths), originals);
    drop(handle);

    let restarted = start(next).unwrap();
    let restored = crate::widget_settings(&root).unwrap();
    assert_eq!(restored.visible, Kind::PHOTOS);
    assert_eq!(restored.photos.into_iter().map(|(_, path)| path).collect::<Vec<_>>(), paths);
    assert_eq!(change(&restarted, PhotoChange::Replace(Kind::Photo, selected[1].clone())).unwrap(), None);
    let mut expected = originals.clone();
    expected[0] = originals[1].clone();
    assert_eq!(fixtures(&paths), expected);
    assert_eq!(fixtures(&selected), originals);
    assert_eq!(change(&restarted, PhotoChange::Remove(Kind::Photo)).unwrap(), None);
    assert_eq!(crate::widget_settings(&root).unwrap().photos.len(), 5);
    assert!(!paths[0].exists());
    assert_eq!(fixtures(&paths[1..]), originals[1..]);
}
