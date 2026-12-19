//! Isolated checks for the two Win32 fallbacks and the DirectComposition preview.
//! No desktop switching, installed application scan or user configuration.
use super::*;
use crate::{
    addons::IsolatedDesktop,
    desktop::{DesktopFrame, DockSettings},
    graphics::{GlassFrame, GlassRegion, GlassScene, Graphics, OpticalMaterial},
    preferences,
    startup::{Stage, Startup},
    wallpaper::Apartment,
};
use prismglass_display::chrome;
use windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetThreadDpiAwarenessContext,
};

fn drain() {
    unsafe {
        let mut msg = MSG::default();
        while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}

fn output(name: &str) -> Option<PathBuf> {
    std::env::var_os("PRISMGLASS_FRAME_CAPTURES")
        .map(|folder| PathBuf::from(folder).join(format!("{name}.png")))
}

fn capture(hwnd: HWND, name: &str) -> Result<()> {
    unsafe {
        let _ = SetActiveWindow(hwnd);
        drain();
        SendMessageW(hwnd, WM_NCACTIVATE, Some(WPARAM(1)), None);
    }
    if let Some(path) = output(name) {
        paint::capture(hwnd, &path)?;
    }
    Ok(())
}

fn check_header(hwnd: HWND, controls: &[HWND]) -> Result<()> {
    let mut window = RECT::default();
    let mut client = RECT::default();
    unsafe {
        GetWindowRect(hwnd, &mut window)?;
        GetClientRect(hwnd, &mut client)?;
    }
    let width = client.right;
    assert_eq!(window.right - window.left, width);
    assert_eq!(window.bottom - window.top, client.bottom);
    let (left, right) = chrome::header_insets(hwnd);
    let mut last = window.left + left;
    for &control in controls {
        unsafe {
            let mut r = RECT::default();
            GetWindowRect(control, &mut r)?;
            assert!(r.left >= last && r.right <= window.right - right);
            assert!(r.top >= window.top && r.right > r.left && r.bottom > r.top);
            last = r.right;
            let center = LPARAM(
                ((r.left + r.right) / 2) as u16 as isize
                    | ((((r.top + r.bottom) / 2) as u16 as isize) << 16),
            );
            assert_eq!(
                SendMessageW(hwnd, WM_NCHITTEST, None, Some(center)).0 as u32,
                HTCLIENT
            );
        }
    }
    Ok(())
}

fn sample_catalog(app: &AppCenter) {
    let directory = PathBuf::from(std::env::var_os("SystemRoot").unwrap()).join("System32");
    let mut view = app.view.borrow_mut();
    for (name, file) in [
        ("记事本", "notepad"),
        ("计算器", "calc"),
        ("控制面板", "control"),
        ("任务管理器", "taskmgr"),
        ("字符映射表", "charmap"),
        ("磁盘清理", "cleanmgr"),
        ("放大镜", "magnify"),
        ("音量合成器", "sndvol"),
        ("屏幕键盘", "osk"),
    ] {
        let path = directory.join(format!("{file}.exe"));
        if !path.is_file() {
            continue;
        }
        let entry = Entry {
            id: format!("fixture-{file}"),
            title: name.to_owned(),
            target: path.clone(),
            path,
            kind: Kind::App,
            available: true,
            initials: String::new(),
            search: String::new(),
        };
        if let Some(icon) = Icon::load(&entry) {
            view.icons.insert(entry.id.clone(), icon);
        }
        view.entries.push(entry);
    }
    view.last_scan = Some(Instant::now());
}

fn preview(controls: HWND, graphics: &Graphics, theme: Theme, name: &str) -> Result<()> {
    let (w, h) = (1000, 720);
    let surface = graphics.compose(controls, w, h)?;
    let frame = graphics.target(w, h)?;
    let staging = graphics.capture_buffer(&frame)?;
    let wallpaper = graphics.reference_wallpaper(theme)?;
    let mut startup = Startup::new(true);
    for stage in [
        Stage::Graphics,
        Stage::Wallpaper,
        Stage::Surfaces,
        Stage::Ready,
    ] {
        startup.advance(stage, 0.);
    }
    let desktop = DesktopFrame::new(
        w,
        h,
        unsafe { GetDpiForWindow(controls) },
        &DockSettings::default(),
        "14:30".into(),
        None,
        0.,
        None,
    );
    graphics.draw(&frame, &wallpaper, None, theme, startup.shot(2.), &desktop)?;
    let mut before = Vec::new();
    graphics.read_pixels(&frame, &staging, &mut before)?;
    graphics.draw_preview_controls(&surface, &frame)?;
    let mut after = Vec::new();
    graphics.read_pixels(&frame, &staging, &mut after)?;
    let image = chrome::lamp_image(controls).unwrap();
    let mut changed = 0;
    for (index, (a, b)) in before
        .chunks_exact(4)
        .zip(after.chunks_exact(4))
        .enumerate()
    {
        if a != b {
            let x = index as i32 % w as i32 - image.left;
            let y = index as i32 / w as i32;
            assert!((0..image.width).contains(&x) && y < image.height);
            assert_ne!(image.pixels[(y * image.width + x) as usize] >> 24, 0);
            changed += 1;
        }
    }
    assert!(changed > 300);
    println!(
        "{} {name}, {changed} changed pixels, all inside the three controls",
        graphics.backend
    );
    graphics.present(&surface, &frame)?;
    graphics.acknowledge(&surface)?;
    if let Some(path) = output(name) {
        let mut png = png::Encoder::new(std::fs::File::create_new(path)?, w, h);
        png.set_color(png::ColorType::Rgb);
        png.set_depth(png::BitDepth::Eight);
        let rgb = after
            .chunks_exact(4)
            .flat_map(|p| [p[2], p[1], p[0]])
            .collect::<Vec<_>>();
        png.write_header()?.write_image_data(&rgb)?;
    }
    Ok(())
}

fn glass(
    graphics: &Graphics,
    theme: Theme,
    dpi: i32,
    width: i32,
    height: i32,
) -> Result<Vec<u8>> {
    let wallpaper = graphics.reference_wallpaper(theme)?;
    let scale = dpi as f32 / 96.;
    let scene = GlassScene::new(None, &wallpaper, [0., 0., 2560., 1600.]);
    let material = OpticalMaterial::default();
    let frame = GlassFrame::new(scene, [80., 80.], scale, theme, &material);
    let region = GlassRegion::client_area(width as u32, height as u32, scale)
        .with_rim_strength(0.45)
        .with_theme_ink()
        .over_scene();
    let pixels = graphics.glass_bgra(width as u32, height as u32, &frame, &[region])?;
    assert!(
        pixels.chunks_exact(4).all(|p| p[3] == 255),
        "unpainted glass margin"
    );
    Ok(pixels)
}

fn check_rows(settings: HWND) -> Result<()> {
    unsafe {
        let list = GetDlgItem(Some(settings), 202)?;
        let height = SendMessageW(list, LB_GETITEMHEIGHT, None, None).0 as i32;
        let mut area = RECT::default();
        GetClientRect(list, &mut area)?;
        assert!(height > 0 && area.bottom >= height);
        assert_eq!(area.bottom % height, 0, "partial settings row");
    }
    Ok(())
}

fn capture_scroll(settings: HWND, name: &str) -> Result<()> {
    unsafe {
        let list = GetDlgItem(Some(settings), 202)?;
        let mut area = RECT::default();
        GetClientRect(list, &mut area)?;
        let rows = area.bottom / SendMessageW(list, LB_GETITEMHEIGHT, None, None).0 as i32;
        let count = SendMessageW(list, LB_GETCOUNT, None, None).0 as i32;
        let mut top = 0;
        let mut segment = 0;
        assert!(rows > 0 && count > 0);
        while top + rows < count {
            segment += 1;
            top = (top + rows).min(count - rows);
            SendMessageW(list, LB_SETTOPINDEX, Some(WPARAM(top as usize)), None);
            drain();
            assert_eq!(
                SendMessageW(list, LB_GETTOPINDEX, None, None).0,
                top as isize
            );
            capture(settings, &format!("{name}-scroll-{segment}"))?;
        }
        SendMessageW(list, LB_SETTOPINDEX, Some(WPARAM(0)), None);
        println!("{name} · {count} rows · {} viewport(s)", segment + 1);
    }
    Ok(())
}

fn navigate(settings: HWND, theme: Theme) -> Result<()> {
    let nav = unsafe { GetDlgItem(Some(settings), 205)? };
    let count = unsafe { SendMessageW(nav, LB_GETCOUNT, None, None).0 as usize };
    let names = [
        "welcome",
        "appearance",
        "weather",
        "components",
        "dock",
        "lyrics",
        "displays",
        "shelf",
        "tools",
        "updates",
    ];
    assert_eq!(count, names.len());
    capture_scroll(settings, &format!("settings-{theme:?}"))?;
    for index in (1..count).chain([0]) {
        unsafe {
            SendMessageW(nav, LB_SETCURSEL, Some(WPARAM(index)), None);
            SendMessageW(
                settings,
                WM_COMMAND,
                Some(WPARAM(205 | ((LBN_SELCHANGE as usize) << 16))),
                Some(LPARAM(nav.0 as isize)),
            );
        }
        drain();
        check_rows(settings)?;
        if index != 0 {
            let name = format!("settings-{}-{theme:?}", names[index]);
            capture(settings, &name)?;
            capture_scroll(settings, &name)?;
        }
    }
    Ok(())
}

fn change_text(settings: HWND, index: usize) -> Result<()> {
    let combo = unsafe { GetDlgItem(Some(settings), 203)? };
    unsafe {
        assert_eq!(
            SendMessageW(combo, CB_SETCURSEL, Some(WPARAM(index)), None).0,
            index as isize
        );
        SendMessageW(
            settings,
            WM_COMMAND,
            Some(WPARAM(203 | ((CBN_SELCHANGE as usize) << 16))),
            Some(LPARAM(combo.0 as isize)),
        );
    }
    drain();
    check_rows(settings)
}

#[test]
#[ignore = "creates actual HWND and D3D surfaces on an unswitched desktop"]
fn native_headers_and_direct_composition() -> Result<()> {
    let _desktop = IsolatedDesktop::open()?;
    let previous =
        unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    let _com = Apartment::new()?;
    let folder = tempfile::tempdir()?;
    let app = AppCenter::new(HWND::default(), folder.path().to_owned())?;
    sample_catalog(&app);
    let prefs = preferences::Preferences::new(HWND::default(), folder.path(), Theme::Sky, true)?;
    let settings = unsafe { FindWindowW(preferences::CLASS, PCWSTR::null())? };
    let controls = unsafe {
        [
            GetDlgItem(Some(settings), 206)?,
            GetDlgItem(Some(settings), 201)?,
        ]
    };
    let graphics = Graphics::new()?;
    // At zero strength the WebGL input must have no color change or shift
    // when padding around an opaque native window is enlarged.
    let scene = graphics.reference_wallpaper(Theme::Sky)?;
    let material = OpticalMaterial::default();
    for scale in [1., 1.5] {
        let mut frame = GlassFrame::new(
            GlassScene::new(None, &scene, [-1920., 0., 1920., 1080.]),
            [-1150., 300.],
            scale,
            Theme::Sky,
            &material,
        );
        frame.strength = 0.;
        let first =
            graphics.glass_bgra(150, 96, &frame, &[GlassRegion::client_area(150, 96, scale)])?;
        let second = graphics.glass_bgra(
            150,
            96,
            &frame,
            &[GlassRegion::rounded([-50., -50., 250., 196.], 0.)],
        )?;
        assert!(first == second && first.chunks_exact(4).all(|p| p[3] == 255));
    }
    let work = rect(80, 80, 1000, 720);
    for theme in [Theme::Sky, Theme::Astro] {
        let right = theme == Theme::Astro;
        chrome::set_right(right);
        drain();
        let preview_window = unsafe {
            CreateWindowExW(
                WS_EX_NOREDIRECTIONBITMAP,
                w!("STATIC"),
                w!("预览"),
                WS_OVERLAPPEDWINDOW,
                80,
                80,
                1000,
                720,
                None,
                None,
                None,
                None,
            )?
        };
        chrome::attach_composed(preview_window, right)?;
        unsafe {
            SetWindowPos(
                preview_window,
                None,
                80,
                80,
                1000,
                720,
                SWP_SHOWWINDOW | SWP_NOZORDER,
            )?;
            SendMessageW(preview_window, WM_NCACTIVATE, Some(WPARAM(1)), None);
        }
        drain();
        preview(
            preview_window,
            &graphics,
            theme,
            &format!("preview-{theme:?}"),
        )?;
        unsafe {
            DestroyWindow(preview_window)?;
        }
        app.show(
            Rect {
                left: 80.,
                top: 80.,
                right: 1080.,
                bottom: 800.,
            },
            "fixture",
            theme,
        )?;
        let dpi = unsafe { GetDpiForWindow(app.window) } as i32;
        let pixels = glass(&graphics, theme, dpi, 1000, 720)?;
        app.set_backdrop(
            work,
            1,
            theme,
            Instant::now(),
            GlassBackdrop::new(1000, 720, &pixels),
        );
        capture(app.window, &format!("catalog-{theme:?}"))?;
        check_header(app.window, &[app.view.borrow().controls.hwnd(SETTINGS)])?;
        // Simulate a sizing loop without another frame from the desktop.
        // Parent, tiles, search and other children must keep the previous lens.
        for (w, h) in [(1128, 768), (900, 660), (1000, 720)] {
            unsafe { SetWindowPos(app.window, None, 80, 80, w, h, SWP_NOZORDER)? };
            drain();
            {
                let view = app.view.borrow();
                assert!(view.backdrop.is_some() && view.backdrop_sample.is_none());
                assert_eq!(view.backdrop.as_ref().unwrap().sample_bounds(view.client(), view.size),
                    rect(0, 0, 1000, 720));
            }
            capture(app.window, &format!("catalog-resize-{theme:?}-{w}"))?;
        }
        app.verify_open_and_close()?;
        prefs.theme(theme);
        prefs.show(work)?;
        unsafe {
            SetWindowPos(settings, None, work.left, work.top, 1000, 720, SWP_NOZORDER)?;
        }
        let dpi = unsafe { GetDpiForWindow(settings) } as i32;
        prefs.set_hero(1000, 720, glass(&graphics, theme, dpi, 1000, 720)?);
        capture(settings, &format!("settings-{theme:?}"))?;
        check_header(settings, &controls)?;
        check_rows(settings)?;
        navigate(settings, theme)?;
        unsafe {
            SetWindowTextW(controls[1], w!("向左"))?;
            let results = GetDlgItem(Some(settings), 202)?;
            assert_eq!(SendMessageW(results, LB_GETCOUNT, None, None).0, 1);
            SetWindowTextW(controls[1], w!(""))?;
        }
        unsafe {
            SetWindowPos(
                settings,
                None,
                work.left,
                work.top,
                380 * dpi / 96,
                480 * dpi / 96,
                SWP_NOZORDER,
            )?;
        }
        let (width, height) = (380 * dpi / 96, 480 * dpi / 96);
        prefs.set_hero(
            width as u32,
            height as u32,
            glass(&graphics, theme, dpi, width, height)?,
        );
        capture(settings, &format!("settings-compact-{theme:?}"))?;
        check_rows(settings)?;
        check_header(settings, &controls)?;
        chrome::set_right(!right);
        drain();
        check_header(settings, &controls)?;
        unsafe {
            let combo = GetDlgItem(Some(settings), 203)?;
            let _ = SetFocus(Some(combo));
            for state in [1usize, 0] {
                SendMessageW(combo, CB_SHOWDROPDOWN, Some(WPARAM(state)), None);
                drain();
                assert_eq!(
                    SendMessageW(combo, CB_GETDROPPEDSTATE, None, None).0 != 0,
                    state != 0
                );
            }
            for (key, index) in [(VK_DOWN, 2), (VK_UP, 1)] {
                SendMessageW(combo, WM_KEYDOWN, Some(WPARAM(key.0 as usize)), None);
                SendMessageW(combo, WM_KEYUP, Some(WPARAM(key.0 as usize)), None);
                drain();
                assert_eq!(SendMessageW(combo, CB_GETCURSEL, None, None).0, index);
            }
        }
        for index in [0, 2, 3, 1] {
            change_text(settings, index)?;
            check_header(settings, &controls)?;
            if index == 3 {
                unsafe {
                    let list = GetDlgItem(Some(settings), 202)?;
                    let h = SendMessageW(list, LB_GETITEMHEIGHT, None, None).0 as i32;
                    let mut area = RECT::default();
                    GetClientRect(list, &mut area)?;
                    assert!(area.bottom >= h * 2);
                }
                capture(settings, &format!("settings-compact-130-{theme:?}"))?;
            }
        }
        unsafe {
            SendMessageW(settings, WM_CLOSE, None, None);
        }
        println!("{theme:?} headers clear at 1000x720 and compact 380x480 DIP, {dpi} DPI");
    }
    chrome::set_right(false);
    drop(prefs);
    drop(app);
    unsafe {
        SetThreadDpiAwarenessContext(previous);
    }
    Ok(())
}
