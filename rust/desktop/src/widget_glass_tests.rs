use super::*;
use prismglass_widgets::{
    PersonalPage, SidebarAction, Theme as WidgetTheme, WidgetKind, WidgetOptions,
};
use std::{fs, path::PathBuf};
use windows::Win32::{
    System::{StationsAndDesktops::GetThreadDesktop, Threading::GetCurrentThreadId},
    UI::HiDpi::{
        DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetDpiForWindow, SetThreadDpiAwarenessContext,
    },
};

fn frame_rgb(path: &std::path::Path) -> Result<(usize, usize, Vec<u8>)> {
    let mut reader = png::Decoder::new(std::io::Cursor::new(fs::read(path)?)).read_info()?;
    let mut data = vec![
        0;
        reader
            .output_buffer_size()
            .ok_or("Missing capture dimensions")?
    ];
    let frame = reader.next_frame(&mut data)?;
    assert_eq!(frame.color_type, png::ColorType::Rgb);
    data.truncate(frame.buffer_size());
    Ok((frame.width as usize, frame.height as usize, data))
}

fn glass_change(first: &std::path::Path, second: &std::path::Path) -> Result<f64> {
    let (width, height, before) = frame_rgb(first)?;
    let (w, h, after) = frame_rgb(second)?;
    assert_eq!((width, height), (w, h));
    // Compare a clear strip across the top of each surface. It excludes
    // the lamps and live content (hands, seconds, system counters).
    let mut sum = 0u64;
    let mut total = 0usize;
    for y in 7..14 {
        for x in (width / 4)..(width * 3 / 4) {
            let i = (y * width + x) * 3;
            for c in 0..3 {
                sum += u64::from(before[i + c].abs_diff(after[i + c]));
                total += 1;
            }
        }
    }
    Ok(sum as f64 / total as f64)
}

fn own_window(class: PCWSTR, title: PCWSTR) -> Result<HWND> {
    unsafe {
        let window = FindWindowW(class, title)?;
        let mut pid = 0;
        let tid = GetWindowThreadProcessId(window, Some(&mut pid));
        assert_eq!(pid, std::process::id());
        assert_eq!(
            GetThreadDesktop(tid)?,
            GetThreadDesktop(GetCurrentThreadId())?
        );
        assert!(IsWindowVisible(window).as_bool());
        Ok(window)
    }
}

#[test]
#[ignore = "D3D compositor and isolated, non-input desktop required"]
fn isolated_widget_gpu_backdrops() -> Result<()> {
    let out =
        PathBuf::from(std::env::var_os("PRISMGLASS_WIDGET_PROOF_DIR").ok_or("No proof directory")?)
            .join("glass");
    fs::create_dir_all(&out)?;
    let data = tempfile::tempdir()?;
    let _desk = crate::addons::IsolatedDesktop::open()?;
    let previous =
        unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    let _apartment = crate::wallpaper::Apartment::new()?;
    let graphics = Graphics::new()?;
    let material = OpticalMaterial::default();
    let sink = unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            w!("STATIC"),
            w!("PrismGlassWidgetRenderer"),
            WINDOW_STYLE::default(),
            0,
            0,
            0,
            0,
            Some(HWND_MESSAGE),
            None,
            None,
            None,
        )?
    };
    let mut options = WidgetOptions::new(data.path().to_owned());
    options.renderer = Some(sink.0 as isize);
    options.open_rail = Some(Box::new(|_, _| {}));
    options.display_scope = Some(RECT {
        left: 0,
        top: 0,
        right: 2560,
        bottom: 1552,
    });
    let handle = prismglass_widgets::start(options)?;
    handle.set_reduced_motion(true)?;
    handle.apply_settings(
        Some(vec![
            WidgetKind::Clock,
            WidgetKind::Calendar,
            WidgetKind::System,
        ]),
        Some(vec![]),
        Some(false),
    )?;
    handle.sidebar_action(SidebarAction::SaveNote {
        previous: String::new(),
        text: "记录今天的灵感\n整理参考图，完成桌面设计。".into(),
    })?;
    handle.sidebar_action(SidebarAction::AddTask("整理参考图".into()))?;
    handle.sidebar_action(SidebarAction::AddTask("确认明天的安排".into()))?;
    handle.sidebar_action(SidebarAction::AddLink {
        title: "PrismGlass".into(),
        url: "https://example.org/".into(),
    })?;
    handle.sidebar_action(SidebarAction::SaveDate {
        title: "出发".into(),
        date: "2027-06-01".into(),
    })?;
    handle.show_manager()?;
    handle.open_personal(PersonalPage::Notes)?;
    handle.apply_settings(None, None, None)?;
    let manager = own_window(w!("PrismGlassNativeWidget"), w!("PrismGlass 桌面组件"))?;
    let personal = own_window(w!("PrismGlassPersonalTools"), w!("PrismGlass 个人工具"))?;
    let cards = [
        (
            "clock",
            own_window(w!("PrismGlassNativeWidget"), w!("PrismGlass 时钟"))?,
        ),
        (
            "calendar",
            own_window(w!("PrismGlassNativeWidget"), w!("PrismGlass 日历"))?,
        ),
        (
            "system",
            own_window(w!("PrismGlassNativeWidget"), w!("PrismGlass 系统性能"))?,
        ),
    ];
    let dpi = unsafe { GetDpiForWindow(manager) };
    let start = Instant::now();
    let mut summary = vec!["surface,theme,dpi,strip_mean_abs_rgb_delta".to_owned()];
    for (index, (theme, skin)) in [
        (Theme::Sky, WidgetTheme::Sky),
        (Theme::Astro, WidgetTheme::Astro),
    ]
    .into_iter()
    .enumerate()
    {
        handle.set_theme(skin)?;
        handle.apply_settings(None, None, None)?;
        let dark = theme == Theme::Astro;
        let mut generation = index as u64 * 2;
        for background in [theme, if dark { Theme::Sky } else { Theme::Astro }] {
            generation += 1;
            let texture = graphics.reference_wallpaper(background)?;
            let scene = GlassScene::new(None, &texture, [0., 0., 2560., 1600.]);
            let mut sampled = 0;
            let time = start + Duration::from_millis(generation * 100);
            let pending = handle.refresh_backdrops(
                time,
                dark,
                |_| Some(generation),
                |bounds, radius, readability| {
                    let frame = GlassFrame::new(
                        scene,
                        [bounds.left as f32, bounds.top as f32],
                        dpi as f32 / 96.,
                        theme,
                        &material,
                    );
                    let pixels =
                        Screen::render_panel(&graphics, bounds, frame, radius, readability);
                    sampled += usize::from(pixels.is_some());
                    pixels
                },
            );
            assert!(pending.is_none());
            assert_eq!(sampled, cards.len() + 2);
            handle.apply_settings(None, None, None)?;
            assert!(
                handle
                    .refresh_backdrops(
                        time,
                        dark,
                        |_| Some(generation),
                        |_, _, _| panic!("stationary panel sampled twice")
                    )
                    .is_none()
            );
            let changed = theme != background;
            for (name, hwnd) in [("manager", manager), ("notes", personal)]
                .into_iter()
                .chain(cards)
            {
                let first = out.join(format!("{name}-{theme:?}.png"));
                let second = out.join(format!("{name}-{theme:?}-changed.png"));
                crate::app_center::paint::capture_children(
                    hwnd,
                    if changed { &second } else { &first },
                )?;
                if changed {
                    let diff = glass_change(&first, &second)?;
                    assert!(diff > 1.0, "stale {name} surface: {diff}");
                    summary.push(format!("{name},{theme:?},{dpi},{diff:.2}"));
                }
            }
            if !changed {
                for (name, page) in [
                    ("tasks", PersonalPage::Tasks),
                    ("countdown", PersonalPage::Countdown),
                    ("links", PersonalPage::Links),
                    ("garden", PersonalPage::Garden),
                ] {
                    handle.open_personal(page)?;
                    handle.apply_settings(None, None, None)?;
                    crate::app_center::paint::capture_children(
                        personal,
                        &out.join(format!("{name}-{theme:?}.png")),
                    )?;
                }
                handle.open_personal(PersonalPage::Notes)?;
                handle.apply_settings(None, None, None)?;
            }
            println!("{theme:?} on {background:?}: {sampled} compositor frames at {dpi} DPI");
        }
    }
    fs::write(out.join("sample-changes.csv"), summary.join("\n"))?;
    unsafe {
        SendMessageW(personal, WM_CLOSE, None, None);
        SendMessageW(manager, WM_CLOSE, None, None);
    }
    // A host-level test cannot inject the test crate's synthetic media
    // session. Leave the real system media session untouched.
    let gallery = out.join("cards");
    fs::create_dir_all(&gallery)?;
    let kinds: Vec<_> = WidgetKind::ALL
        .into_iter()
        .filter(|&kind| kind != WidgetKind::Music)
        .collect();
    for slot in WidgetKind::PHOTOS.into_iter().skip(1) {
        let path = out
            .parent()
            .unwrap()
            .join("fixture-photos")
            .join(format!("{slot:?}.png"));
        if path.is_file() {
            handle.import_photo(slot, path)?;
        }
    }
    handle.set_weather(Some(prismglass_widgets::WeatherTile {
        city: "南昌".into(),
        sky: prismglass_widgets::WeatherSky::Cloud,
        condition: "多云".into(),
        status: "固定样例",
        source: String::new(),
        sample_local: None,
        temperature: Some(15.),
        high: Some(17.),
        low: Some(9.),
        humidity: Some(63.),
        night: Some(false),
        expires_ms: None,
        ready: true,
        expired: false,
    }))?;
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)?
        .as_millis() as i64;
    let local_day = ((now + 28_800_000) / 86_400_000) * 86_400_000 - 28_800_000;
    handle.set_daylight(Some(prismglass_widgets::Daylight {
        city: "南昌".into(),
        sunrise_ms: local_day + 22_200_000,
        sunset_ms: local_day + 63_600_000,
        utc_offset_seconds: 28_800,
        expires_ms: local_day + 86_400_000,
    }))?;
    handle.apply_settings(Some(kinds.clone()), Some(vec![]), Some(false))?;
    for (theme, skin, generation) in [
        (Theme::Sky, WidgetTheme::Sky, 5),
        (Theme::Astro, WidgetTheme::Astro, 6),
    ] {
        handle.set_theme(skin)?;
        handle.apply_settings(None, None, None)?;
        let texture = graphics.reference_wallpaper(theme)?;
        let scene = GlassScene::new(None, &texture, [0., 0., 2560., 1600.]);
        let mut sampled = 0usize;
        let next = handle.refresh_backdrops(
            start + Duration::from_millis(generation * 100),
            theme == Theme::Astro,
            |_| Some(generation),
            |bounds, radius, readability| {
                assert!(radius > 0., "hidden tools must not be sampled");
                let frame = GlassFrame::new(
                    scene,
                    [bounds.left as f32, bounds.top as f32],
                    dpi as f32 / 96.,
                    theme,
                    &material,
                );
                let pixels = Screen::render_panel(&graphics, bounds, frame, radius, readability);
                sampled += usize::from(pixels.is_some());
                pixels
            },
        );
        assert!(next.is_none());
        assert_eq!(sampled, kinds.len());
        handle.apply_settings(None, None, None)?;
        for kind in &kinds {
            let title: Vec<_> = format!("PrismGlass {}", kind.title())
                .encode_utf16()
                .chain(Some(0))
                .collect();
            let hwnd = own_window(w!("PrismGlassNativeWidget"), PCWSTR(title.as_ptr()))?;
            let path = gallery.join(format!("{kind:?}-{theme:?}.png"));
            crate::app_center::paint::capture(hwnd, &path)?;
            let (_, _, pixels) = frame_rgb(&path)?;
            assert!(
                pixels.chunks_exact(3).any(|p| p[0] > 90 && p[1] > 90),
                "empty {kind:?}"
            );
        }
        println!("{theme:?}: {sampled} card textures with manager and personal tools hidden");
    }
    handle.close()?;
    handle.wait().map_err(|_| "Widget thread panicked")?;
    unsafe {
        DestroyWindow(sink)?;
        SetThreadDpiAwarenessContext(previous);
    }
    Ok(())
}
