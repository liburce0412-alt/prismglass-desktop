use super::*;
use std::{cell::Cell, fs::File, path::PathBuf};
use windows::{
    core::BOOL,
    Win32::UI::HiDpi::{
        GetDpiForMonitor, SetThreadDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
        MDT_EFFECTIVE_DPI,
    },
};

#[derive(Default)]
struct Trace {
    dpi_changes: Cell<u32>,
    dpi_message: Cell<(u32, u32, u32)>,
    command: Cell<u32>,
    wheel: Cell<(u32, usize, isize)>,
}

// Observe actual non-client dispatch, but intercept the start of the system's
// modal mouse loop on this unswitched desktop. Never reposition a real cursor.
unsafe extern "system" fn observe(
    hwnd: HWND,
    msg: u32,
    wp: WPARAM,
    lp: LPARAM,
    _: usize,
    data: usize,
) -> LRESULT {
    let trace = &*(data as *const Trace);
    if matches!(msg, WM_MOUSEWHEEL | WM_MOUSEHWHEEL) {
        trace.wheel.set((msg, wp.0, lp.0));
        return LRESULT(17);
    }
    if msg == WM_PRINTCLIENT {
        let mut r = RECT::default();
        let _ = GetClientRect(hwnd, &mut r);
        let dc = HDC(wp.0 as _);
        let rgb = background(hwnd);
        let previous = SetDCBrushColor(
            dc,
            windows::Win32::Foundation::COLORREF(rgb.swap_bytes() >> 8),
        );
        FillRect(dc, &r, HBRUSH(GetStockObject(DC_BRUSH).0));
        SetDCBrushColor(dc, previous);
        return LRESULT(0);
    }
    if msg == WM_SYSCOMMAND && matches!(wp.0 as u32 & 0xfff0, SC_SIZE | SC_MOVE) {
        trace.command.set(wp.0 as u32);
        return LRESULT(0);
    }
    if msg == WM_DPICHANGED && lp.0 != 0 {
        trace.dpi_changes.set(trace.dpi_changes.get() + 1);
        trace.dpi_message.set((
            wp.0 as u32 & 0xffff,
            wp.0 as u32 >> 16,
            GetDpiForWindow(hwnd),
        ));
        let r = *(lp.0 as *const RECT);
        let _ = SetWindowPos(
            hwnd,
            None,
            r.left,
            r.top,
            r.right - r.left,
            r.bottom - r.top,
            SWP_NOACTIVATE | SWP_NOZORDER,
        );
        return LRESULT(0);
    }
    DefSubclassProc(hwnd, msg, wp, lp)
}

unsafe extern "system" fn collect(
    monitor: HMONITOR,
    _: HDC,
    rect: *mut RECT,
    data: LPARAM,
) -> BOOL {
    let mut x = 0;
    let mut y = 0;
    if GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut x, &mut y).is_ok() {
        (*(data.0 as *mut Vec<(u32, RECT)>)).push((x, *rect));
    }
    BOOL(1)
}

const CLIENT: u32 = 0xff7c3e9d;

fn background(hwnd: HWND) -> u32 {
    if frame(hwnd).is_some_and(|frame| frame.dark.load(Relaxed)) {
        0x29354a
    } else {
        0xe5effa
    }
}

unsafe fn printed(hwnd: HWND, layout: Layout, flags: i32) -> Result<Vec<u32>> {
    let width = layout.width;
    let height = layout.height;
    let info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: width,
            biHeight: -height,
            biBitCount: 32,
            biPlanes: 1,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut bytes = std::ptr::null_mut();
    let bitmap = CreateDIBSection(None, &info, DIB_RGB_COLORS, &mut bytes, None, 0)?;
    let dc = CreateCompatibleDC(None);
    let previous = SelectObject(dc, bitmap.into());
    let surface = std::slice::from_raw_parts_mut(bytes as *mut u32, (width * height) as usize);
    surface.fill(CLIENT);
    SendMessageW(
        hwnd,
        WM_PRINT,
        Some(WPARAM(dc.0 as usize)),
        Some(LPARAM(flags as isize)),
    );
    GdiFlush().ok()?;
    let pixels = surface.to_vec();
    SelectObject(dc, previous);
    let _ = DeleteObject(bitmap.into());
    let _ = DeleteDC(dc);
    Ok(pixels)
}

unsafe fn capture(hwnd: HWND, layout: Layout, name: &str) -> Result<Vec<u32>> {
    let (width, height) = (layout.width, layout.height);
    let pixels = printed(hwnd, layout, PRF_NONCLIENT | PRF_CLIENT | PRF_ERASEBKGND)?;
    if let Some(dir) = std::env::var_os("PRISMGLASS_FRAME_CAPTURES") {
        let path = PathBuf::from(dir).join(format!("{}dpi-{name}.png", layout.dpi));
        let mut png =
            png::Encoder::new(File::create_new(path).unwrap(), width as u32, height as u32);
        png.set_color(png::ColorType::Rgb);
        png.set_depth(png::BitDepth::Eight);
        let mut writer = png.write_header().unwrap();
        let rgb: Vec<u8> = pixels
            .iter()
            .flat_map(|c| [(*c >> 16) as u8, (*c >> 8) as u8, *c as u8])
            .collect();
        writer.write_image_data(&rgb).unwrap();
    }
    let base = background(hwnd);
    let group = layout.lamps();
    for (index, &pixel) in pixels.iter().enumerate() {
        let x = index as i32 % width;
        let y = index as i32 / width;
        if y >= group.bottom || !(group.left..group.right).contains(&x) {
            assert_eq!(
                pixel & 0xffffff,
                base,
                "{name}: inline paint leaked at ({x},{y})"
            );
        }
    }
    Ok(pixels)
}

unsafe fn check_client(hwnd: HWND, bounds: RECT) -> Result<()> {
    const SS_WHITERECT: u32 = 6;
    let layout = Layout::new(hwnd, bounds);
    let child = CreateWindowExW(
        WINDOW_EX_STYLE(0),
        w!("STATIC"),
        w!(""),
        WS_VISIBLE | WS_CHILD | WINDOW_STYLE(SS_WHITERECT),
        172,
        17,
        61,
        20,
        Some(hwnd),
        None,
        None,
        None,
    )?;
    drain();
    let pixels = printed(
        hwnd,
        layout,
        PRF_CLIENT | PRF_NONCLIENT | PRF_CHILDREN | PRF_ERASEBKGND,
    )?;
    let base = background(hwnd);
    let at = |x, y| pixels[(y * layout.width + x) as usize] & 0xffffff;
    let first_white = pixels
        .iter()
        .enumerate()
        .find(|(_, p)| **p & 0xffffff == 0xffffff)
        .map(|(i, _)| (i as i32 % layout.width, i as i32 / layout.width));
    assert_eq!(first_white, Some((172, 17)));
    assert_eq!(at(0, 0), base);
    assert_eq!(at(171, 17), base);
    assert_eq!(at(172, 17), 0xffffff);
    assert_eq!(at(232, 36), 0xffffff);
    assert_eq!(at(233, 37), base);
    assert_eq!(at(layout.width - 1, layout.height - 1), base);
    assert_eq!(
        SendMessageW(
            hwnd,
            WM_NCHITTEST,
            None,
            Some(coord(POINT {
                x: bounds.left + 190,
                y: bounds.top + 20
            }))
        )
        .0,
        HTCLIENT as isize
    );
    let hit = |x, y| {
        SendMessageW(
            hwnd,
            WM_NCHITTEST,
            None,
            Some(coord(POINT {
                x: bounds.left + x,
                y: bounds.top + y,
            })),
        )
        .0 as u32
    };
    let row = layout.px(54);
    assert_eq!(hit(140, row), HTCLIENT);
    set_drag_height(hwnd, 96);
    MoveWindow(child, 172, row - 8, 61, 20, false)?;
    assert_eq!(hit(140, row), HTCAPTION);
    assert_eq!(hit(175, row), HTCLIENT);
    assert_eq!(hit(0, row), HTLEFT);
    assert_eq!(hit(140, layout.px(100)), HTCLIENT);
    set_drag_height(hwnd, HEADER);
    assert_eq!(hit(140, row), HTCLIENT);
    DestroyWindow(child)
}

unsafe fn check_scroll(hwnd: HWND, bounds: RECT, trace: &Trace) {
    let at = POINT {
        x: bounds.left + 155,
        y: bounds.top + 18,
    };
    for (msg, delta) in [
        (WM_MOUSEWHEEL, 120i16),
        (WM_MOUSEWHEEL, -60),
        (WM_MOUSEHWHEEL, -120),
        (WM_MOUSEHWHEEL, 30),
    ] {
        let wp = WPARAM(((delta as u16 as usize) << 16) | 4);
        let lp = coord(at);
        assert_eq!(SendMessageW(hwnd, msg, Some(wp), Some(lp)).0, 17);
        assert_eq!(trace.wheel.get(), (msg, wp.0, lp.0));
        assert_ne!(GetCapture(), hwnd);
    }
}

pub(super) unsafe fn check_outline(hwnd: HWND, rounded: bool) -> Result<()> {
    let mut r = RECT::default();
    GetWindowRect(hwnd, &mut r)?;
    let layout = Layout::new(hwnd, r);
    let (w, h) = (layout.width, layout.height);
    let region = CreateRectRgn(0, 0, 0, 0);
    assert!(!region.is_invalid());
    let state = GetWindowRgn(hwnd, region);
    let mut dwm_corner = DWMWCP_DEFAULT;
    if DwmGetWindowAttribute(
        hwnd,
        DWMWA_WINDOW_CORNER_PREFERENCE,
        std::ptr::from_mut(&mut dwm_corner).cast(),
        size_of_val(&dwm_corner) as u32,
    )
    .is_ok()
    {
        assert_eq!(
            dwm_corner, DWMWCP_DONOTROUND,
            "only one silhouette can own the corners"
        );
    }
    if !rounded {
        assert_eq!(
            state.0, 0,
            "maximized and capture windows must have no clip"
        );
    } else {
        let radius = layout.px(20);
        assert_eq!(state, COMPLEXREGION);
        for y in 0..=radius {
            let inset = (0..=radius)
                .find(|x| PtInRegion(region, *x, y).as_bool())
                .unwrap();
            for x in 0..=radius {
                for (px, py) in [
                    (x, y),
                    (w - 1 - x, y),
                    (x, h - 1 - y),
                    (w - 1 - x, h - 1 - y),
                ] {
                    assert_eq!(PtInRegion(region, px, py).as_bool(), x >= inset);
                }
            }
            // Independently classify the first visible center and its
            // neighbor against the continuous fourth-power reference.
            let inside = |x: i32| {
                let dx = (f64::from(radius - x) - 0.5).max(0.);
                let dy = (f64::from(radius - y) - 0.5).max(0.);
                dx.powi(4) + dy.powi(4) <= f64::from(radius).powi(4)
            };
            assert!(inside(inset) && (inset == 0 || !inside(inset - 1)));
        }
        let grip = layout.px(8);
        assert!(PtInRegion(region, grip, grip).as_bool());
        assert!(!PtInRegion(region, 0, 0).as_bool());
        for (x, y) in [(0, 0), (w - 1, 0), (0, h - 1), (w - 1, h - 1)] {
            let point = coord(POINT {
                x: r.left + x,
                y: r.top + y,
            });
            assert_eq!(
                SendMessageW(hwnd, WM_NCHITTEST, None, Some(point)).0,
                HTNOWHERE as isize
            );
        }
    }
    DeleteObject(region.into()).ok()
}

unsafe fn check_edges(hwnd: HWND, r: RECT, trace: &Trace) {
    let x = (r.left + r.right) / 2;
    let y = (r.top + r.bottom) / 2;
    let grip = Layout::new(hwnd, r).px(8);
    for (pos, ht, command) in [
        ((r.left, y), HTLEFT, SC_SIZE + WMSZ_LEFT),
        ((r.right - 1, y), HTRIGHT, SC_SIZE + WMSZ_RIGHT),
        ((x, r.top), HTTOP, SC_SIZE + WMSZ_TOP),
        ((x, r.bottom - 1), HTBOTTOM, SC_SIZE + WMSZ_BOTTOM),
        (
            (r.left + grip, r.top + grip),
            HTTOPLEFT,
            SC_SIZE + WMSZ_TOPLEFT,
        ),
        (
            (r.right - 1 - grip, r.top + grip),
            HTTOPRIGHT,
            SC_SIZE + WMSZ_TOPRIGHT,
        ),
        (
            (r.left + grip, r.bottom - 1 - grip),
            HTBOTTOMLEFT,
            SC_SIZE + WMSZ_BOTTOMLEFT,
        ),
        (
            (r.right - 1 - grip, r.bottom - 1 - grip),
            HTBOTTOMRIGHT,
            SC_SIZE + WMSZ_BOTTOMRIGHT,
        ),
        ((x, r.top + 16), HTCAPTION, SC_MOVE + HTCAPTION),
    ] {
        let lp = Some(coord(POINT { x: pos.0, y: pos.1 }));
        let hit = SendMessageW(hwnd, WM_NCHITTEST, None, lp);
        assert_eq!(hit.0 as u32, ht);
        trace.command.set(0);
        SendMessageW(hwnd, WM_NCLBUTTONDOWN, Some(WPARAM(ht as usize)), lp);
        assert_eq!(
            trace.command.get(),
            command,
            "HT {ht} sent wrong system command"
        );
    }
}

unsafe fn compare_states(hwnd: HWND, r: RECT) -> Result<()> {
    let layout = Layout::new(hwnd, r);
    let center = layout.raster_center(0);
    let point = Some(coord(POINT {
        x: r.left + center.x,
        y: r.top + center.y,
    }));
    let at = (center.y * layout.width + center.x) as usize;
    let button = Some(WPARAM(HTCLOSE as usize));
    let _ = SetActiveWindow(hwnd);
    SendMessageW(hwnd, WM_NCACTIVATE, Some(WPARAM(1)), None);
    assert_eq!(header_insets(hwnd), (layout.px(82), 0));
    let regular = capture(hwnd, layout, "light-active")?;
    assert!(((regular[at] >> 16) & 255) > 230);
    SendMessageW(hwnd, WM_NCACTIVATE, None, None);
    let inactive = capture(hwnd, layout, "inactive")?;
    assert_ne!(regular[at], inactive[at]);
    SendMessageW(hwnd, WM_NCMOUSEMOVE, button, point);
    let hover = capture(hwnd, layout, "inactive-hover")?;
    assert!(!frame(hwnd).unwrap().input.lock().unwrap().active);
    assert_eq!(hover[at] & 0xffffff, 0x950907);
    let yellow = layout.raster_center(1);
    assert_eq!(
        hover[(yellow.y * layout.width + yellow.x) as usize] & 0xffffff,
        0xa73d00
    );
    SendMessageW(hwnd, WM_NCLBUTTONDOWN, button, point);
    assert_eq!(GetCapture(), hwnd);
    let pressed = capture(hwnd, layout, "pressed")?;
    let edge = at + (layout.px(DIAMETER) / 2 + layout.px(DIAMETER) % 2) as usize;
    assert_ne!(pressed[edge], hover[edge]);
    // Changing the preference mid-press must release capture and disarm the close.
    set_right(true);
    set_dark(hwnd, true);
    drain();
    assert_ne!(GetCapture(), hwnd);
    let right = Layout::new(hwnd, r);
    assert_eq!(header_insets(hwnd), (0, layout.px(82)));
    let mirrored = capture(hwnd, right, "dark-right")?;
    let other = right.raster_center(0);
    assert!(((mirrored[(other.y * right.width + other.x) as usize] >> 16) & 255) > 230);
    assert_eq!(mirrored[at], mirrored[at + layout.px(23) as usize]);
    let mirrored_point = Some(coord(POINT {
        x: r.left + other.x,
        y: r.top + other.y,
    }));
    SendMessageW(hwnd, WM_NCMOUSEMOVE, button, mirrored_point);
    capture(hwnd, right, "dark-right-hover")?;
    set_right(false);
    drain();
    let deep = capture(hwnd, layout, "dark-active")?;
    assert_eq!(
        deep[at],
        mirrored[(other.y * right.width + other.x) as usize]
    );
    SendMessageW(hwnd, WM_NCACTIVATE, None, None);
    capture(hwnd, layout, "dark-inactive")?;
    SendMessageW(hwnd, WM_NCACTIVATE, Some(WPARAM(1)), None);
    set_dark(hwnd, false);
    drain();
    Ok(())
}

#[test]
#[ignore = "captures only test window frames and follows physically connected monitor DPIs"]
fn hardware_dpi_and_window_frames() -> Result<()> {
    let _desktop = Desktop::isolated()?;
    unsafe {
        let previous = SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let mut monitors: Vec<(u32, RECT)> = Vec::new();
        EnumDisplayMonitors(
            None,
            None,
            Some(collect),
            LPARAM(std::ptr::addr_of_mut!(monitors) as isize),
        )
        .ok()?;
        monitors.sort_by_key(|m| m.0);
        monitors.dedup_by_key(|m| m.0);
        assert!(!monitors.is_empty());
        let first = monitors[0].1;
        let trace = Trace::default();
        let title = w!("PrismGlass 天气与桌面组件设置 · 测试中文长标题与省略号 · 窗口按钮始终不被标题文字遮挡 · 应用中心和个人工具");
        let hwnd = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            w!("STATIC"),
            title,
            WS_OVERLAPPEDWINDOW,
            first.left + 80,
            first.top + 80,
            560,
            165,
            None,
            None,
            None,
            None,
        )?;
        assert!(
            SetWindowSubclass(hwnd, Some(observe), 1, std::ptr::addr_of!(trace) as usize).as_bool()
        );
        attach(hwnd, false)?;
        let _ = ShowWindow(hwnd, SW_SHOWNORMAL);
        set_reduced_motion(true);
        drain();
        for &(dpi, screen) in &monitors {
            let old_dpi = GetDpiForWindow(hwnd);
            SetWindowPos(
                hwnd,
                None,
                screen.left + 80,
                screen.top + 80,
                0,
                0,
                SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
            )?;
            drain();
            assert_eq!(GetDpiForWindow(hwnd), dpi);
            if old_dpi != dpi {
                assert_eq!(trace.dpi_message.get(), (dpi, dpi, dpi));
            }
            SetWindowPos(
                hwnd,
                None,
                0,
                0,
                (560 * dpi / 96) as i32,
                (165 * dpi / 96) as i32,
                SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
            )?;
            drain();
            let mut bounds = RECT::default();
            GetWindowRect(hwnd, &mut bounds)?;
            let mut origin = POINT::default();
            ClientToScreen(hwnd, &mut origin).ok()?;
            assert_eq!((origin.x - bounds.left, origin.y - bounds.top), (0, 0));
            check_outline(hwnd, true)?;
            check_edges(hwnd, bounds, &trace);
            compare_states(hwnd, bounds)?;
            check_client(hwnd, bounds)?;
            check_scroll(hwnd, bounds, &trace);
            let title = Some(coord(POINT {
                x: bounds.left + 250,
                y: bounds.top + 16,
            }));
            for expected in [true, false] {
                SendMessageW(
                    hwnd,
                    WM_NCLBUTTONDBLCLK,
                    Some(WPARAM(HTCAPTION as usize)),
                    title,
                );
                drain();
                assert_eq!(IsZoomed(hwnd).as_bool(), expected);
                check_outline(hwnd, !expected)?;
            }
            println!("{} DPI · {}×{} · origin {},{} · edges, caption, focus, hover, press, mirror, double click",dpi,
                bounds.right-bounds.left,bounds.bottom-bounds.top,origin.x-bounds.left,origin.y-bounds.top);
        }
        assert!(trace.dpi_changes.get() as usize >= monitors.len() - 1);
        println!("WM_DPICHANGED events: {}", trace.dpi_changes.get());
        DestroyWindow(hwnd)?;
        set_reduced_motion(false);
        SetThreadDpiAwarenessContext(previous);
    }
    Ok(())
}

#[test]
#[ignore = "cycles real owned windows and verifies non-client resources are released"]
fn titles_themes_and_handle_lifetime() -> Result<()> {
    let _desktop = Desktop::isolated()?;
    unsafe {
        let initial = FRAMES.lock().unwrap().len();
        for index in 0..12 {
            let hwnd = CreateWindowExW(
                WINDOW_EX_STYLE(0),
                w!("STATIC"),
                w!("天气"),
                WS_CAPTION | WS_SYSMENU,
                45,
                50,
                446,
                160,
                None,
                None,
                None,
                None,
            )?;
            attach(hwnd, false)?;
            attach(hwnd, false)?;
            let _ = ShowWindow(hwnd, SW_SHOWNORMAL);
            drain();
            let weak = Arc::downgrade(&frame(hwnd).unwrap());
            assert_eq!(FRAMES.lock().unwrap().len(), initial + 1);
            let mut r = RECT::default();
            GetWindowRect(hwnd, &mut r)?;
            let layout = Layout::new(hwnd, r);
            assert!(!layout.supported(HTMAXBUTTON) && !layout.supported(HTMINBUTTON));
            let flags = PRF_CLIENT | PRF_NONCLIENT | PRF_ERASEBKGND;
            let first = printed(hwnd, layout, flags)?;
            SetWindowTextW(hwnd, w!("应用中心 · 个人工具与设置"))?;
            let renamed = printed(hwnd, layout, flags)?;
            let group = layout.lamps();
            // A STATIC client may draw its own text. The frame must never draw
            // an extra title, and the controls must not change with the caption.
            let center = layout.raster_center(0);
            let at = (center.y * layout.width + center.x) as usize;
            assert_eq!(first[at], renamed[at]);
            set_dark(hwnd, true);
            drain();
            let dark = printed(hwnd, layout, flags)?;
            assert_ne!(renamed[at], dark[at]);
            assert!(renamed
                .iter()
                .zip(&dark)
                .enumerate()
                .all(|(i, (a, b))| a == b
                    || (i as i32 % layout.width < group.right
                        && i as i32 / layout.width < group.bottom)));
            set_dark(hwnd, false);
            drain();
            assert!(renamed == printed(hwnd, layout, flags)?);
            let point = coord(POINT {
                x: r.left + center.x,
                y: r.top + center.y,
            });
            SendMessageW(
                hwnd,
                WM_NCLBUTTONDOWN,
                Some(WPARAM(HTCLOSE as usize)),
                Some(point),
            );
            assert_eq!(GetCapture(), hwnd);
            if index % 2 == 0 {
                set_enabled(hwnd, false);
            }
            DestroyWindow(hwnd)?;
            drain();
            assert_ne!(GetCapture(), hwnd);
            assert!(weak.upgrade().is_none() && frame(hwnd).is_none());
            assert_eq!(FRAMES.lock().unwrap().len(), initial);
        }
    }
    Ok(())
}

#[test]
#[ignore = "creates web and composition host HWNDs on an unswitched desktop"]
fn web_and_composition_clients_do_not_inherit_a_caption() -> Result<()> {
    let _desktop = Desktop::isolated()?;
    unsafe {
        for web in [true, false] {
            let trace = Trace::default();
            let hwnd = CreateWindowExW(
                WINDOW_EX_STYLE(0),
                w!("STATIC"),
                w!("内嵌控制"),
                WS_OVERLAPPEDWINDOW,
                100,
                80,
                720,
                480,
                None,
                None,
                None,
                None,
            )?;
            assert!(
                SetWindowSubclass(hwnd, Some(observe), 1, std::ptr::addr_of!(trace) as usize)
                    .as_bool()
            );
            if web {
                attach_web(hwnd)?;
            } else {
                attach_composed(hwnd, false)?;
            }
            let _ = ShowWindow(hwnd, SW_SHOWNORMAL);
            drain();
            let mut bounds = RECT::default();
            let mut client = RECT::default();
            GetWindowRect(hwnd, &mut bounds)?;
            GetClientRect(hwnd, &mut client)?;
            let mut origin = POINT::default();
            ClientToScreen(hwnd, &mut origin).ok()?;
            assert_eq!((origin.x, origin.y), (bounds.left, bounds.top));
            assert_eq!(
                (client.right, client.bottom),
                (bounds.right - bounds.left, bounds.bottom - bounds.top)
            );
            let layout = Layout::new(hwnd, client);
            let center = layout.raster_center(0);
            let point = Some(coord(POINT {
                x: bounds.left + center.x,
                y: bounds.top + center.y,
            }));
            let hit = SendMessageW(hwnd, WM_NCHITTEST, None, point);
            assert_eq!(hit.0 as u32, if web { HTCLIENT } else { HTCLOSE });
            check_outline(hwnd, true)?;
            if web {
                assert_eq!(header_insets(hwnd), (0, 0));
                assert!(lamp_image(hwnd).is_none());
                let pixels = printed(hwnd, layout, PRF_CLIENT | PRF_NONCLIENT | PRF_ERASEBKGND)?;
                let base = background(hwnd);
                assert!(pixels.iter().all(|p| *p & 0xffffff == base));
                let edge = Some(coord(POINT {
                    x: bounds.left,
                    y: bounds.top + 90,
                }));
                assert_eq!(
                    SendMessageW(hwnd, WM_NCHITTEST, None, edge).0 as u32,
                    HTLEFT
                );
                let caption = Some(WPARAM(HTCAPTION as usize));
                SendMessageW(hwnd, WM_NCLBUTTONDOWN, caption, point);
                assert_eq!(trace.command.get(), SC_MOVE + HTCAPTION);
                for expected in [true, false] {
                    SendMessageW(hwnd, WM_NCLBUTTONDBLCLK, caption, point);
                    drain();
                    assert_eq!(IsZoomed(hwnd).as_bool(), expected);
                    check_outline(hwnd, !expected)?;
                }
            } else {
                SendMessageW(hwnd, WM_NCACTIVATE, None, None);
                let faded = lamp_image(hwnd).unwrap();
                let at = (center.y * faded.width + center.x) as usize;
                assert_eq!(faded.pixels[at] >> 24, 153); // 60 percent pearl
                SendMessageW(hwnd, WM_NCACTIVATE, Some(WPARAM(1)), None);
                let image = lamp_image(hwnd).unwrap();
                assert_eq!(
                    (image.left, image.width, image.height),
                    (0, layout.px(82), layout.px(32))
                );
                assert!(Arc::ptr_eq(&image, &lamp_image(hwnd).unwrap()));
                assert!(image.pixels.iter().all(|p| {
                    let [b, g, r, a] = p.to_le_bytes();
                    b.max(g).max(r) <= a
                }));
                assert!(image.pixels.iter().any(|p| (1..255).contains(&(p >> 24))));
                assert_eq!(image.pixels[0], 0);
                assert_eq!(image.pixels[at] >> 24, 250); // 98 percent glass
                set_right(true);
                drain();
                let right = lamp_image(hwnd).unwrap();
                assert_eq!(right.left, client.right - image.width);
                set_right(false);
                set_enabled(hwnd, false);
                assert!(lamp_image(hwnd).is_none());
            }
            DestroyWindow(hwnd)?;
            assert!(frame(hwnd).is_none());
        }
    }
    Ok(())
}
