use super::*;
use crate::graphics::{GlassFrame, GlassRegion, GlassScene, Graphics, OpticalMaterial};
use std::{path::PathBuf, rc::Rc};
use windows::Win32::{
    Foundation::LRESULT,
    UI::{
        Controls::{EM_GETFIRSTVISIBLELINE, EM_GETSEL, EM_SCROLLCARET},
        HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetThreadDpiAwarenessContext},
        Input::KeyboardAndMouse::{SetActiveWindow, VK_NEXT},
        Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass},
    },
};

const REVIEW: u32 = WM_APP + 0x3fa;
thread_local! {
    static DIALOG: Cell<Option<&'static str>>=const{ Cell::new(None) };
    static CAPTURE: RefCell<Option<Result<()>>>=const{RefCell::new(None)};
    static GPU_SOURCE: RefCell<Option<(RECT, Vec<u8>)>> = const { RefCell::new(None) };
    static COPIED_RANGE: Cell<Option<(u32, u32)>> = const { Cell::new(None) };
}

// The same D3D scene feeds both modeless tools and the nested DialogBox loop.
// Use a tiled two-axis colour pattern so a flat fallback or a stale source
// rectangle cannot pass by matching the colour of a single background pixel.
fn gpu_fixture(graphics: Rc<Graphics>, theme: Theme, scale: f32) -> Result<impl Drop> {
    let colors = [
        [208u8, 146, 87, 255],
        [235, 181, 210, 255],
        [180, 203, 90, 255],
    ];
    let wallpaper = graphics.upload_wallpaper(crate::wallpaper::Wallpaper {
        width: 32,
        height: 20,
        pixels: (0..32 * 20)
            .flat_map(|i| colors[(i % 32 + i / 32) % colors.len()])
            .collect(),
        transform: [1., 1., 0., 0.],
        border: [0.; 3],
        tile: true,
        origin: "native glass fixture",
    })?;
    let reference = graphics.reference_wallpaper(theme)?;
    let material = OpticalMaterial::default();
    Ok(dialog_backdrops(move |rect| {
        let (w, h) = (rect.right - rect.left, rect.bottom - rect.top);
        if w <= 0 || h <= 0 {
            return None;
        }
        let scene = GlassScene::new(Some(&wallpaper), &reference, [0., 0., 2560., 1600.]);
        let origin = [rect.left as f32, rect.top as f32];
        let frame = GlassFrame::new(scene, origin, scale, theme, &material);
        let region = GlassRegion::client_area(w as u32, h as u32, scale)
            .with_rim_strength(0.45)
            .with_theme_ink()
            .over_scene();
        let bgra = graphics
            .glass_bgra(w as u32, h as u32, &frame, &[region])
            .ok()?;
        let image = paint::GlassBackdrop::new(w, h, &bgra)?;
        GPU_SOURCE.set(Some((rect, bgra)));
        Some(image)
    }))
}

fn check_gpu_pixels(hwnd: HWND, name: &str, rgb: &[u8], buttons: &[RECT]) -> Result<()> {
    let (rect, bgra) = GPU_SOURCE
        .take()
        .ok_or("The GPU renderer was never called")?;
    if area(hwnd) != Some(rect) {
        return Err(format!("{name}: stale glass origin or client dimensions").into());
    }
    let (w, h) = (
        (rect.right - rect.left) as usize,
        (rect.bottom - rect.top) as usize,
    );
    if w < 64 || h < 64 || rgb.len() != w * h * 3 || bgra.len() != w * h * 4 {
        return Err(format!("{name}: unexpected glass capture size").into());
    }
    let check = |x: usize, y: usize| -> Result<u8> {
        if x >= w || y >= h {
            return Err(format!("{name}: invalid glass probe at ({x}, {y})").into());
        }
        let i = y * w + x;
        let p = &bgra[i * 4..i * 4 + 4];
        if p[3] != 255 || rgb[i * 3..i * 3 + 3] != [p[2], p[1], p[0]] {
            return Err(format!("{name}: native glass differs from D3D at ({x}, {y})").into());
        }
        Ok(p[2])
    };
    // These gutters are clear of both the controls and the rounded edit padding.
    let mut samples = 0;
    let mut min = u8::MAX;
    let mut max = 0;
    for y in h / 3..7 * h / 8 {
        for x in [w / 64, w - 1 - w / 64] {
            let red = check(x, y)?;
            min = min.min(red);
            max = max.max(red);
            samples += 1;
        }
    }
    if max - min < 3 {
        return Err(format!("{name}: glass lost the fixture's colour variation").into());
    }
    // Button faces are inset from their child DC. Each corner must sample
    // the same screen coordinate as the parent, even during WM_PRINT.
    if buttons.is_empty() {
        return Err(format!("{name}: no button corners to compare").into());
    }
    for button in buttons {
        for x in [button.left, button.right - 1] {
            for y in [button.top, button.bottom - 1] {
                check((x - rect.left) as usize, (y - rect.top) as usize)?;
            }
        }
    }
    println!(
        "gpu-{name}: {samples} gutter pixels, {} button corners, red range {min}..{max}",
        buttons.len() * 4
    );
    Ok(())
}

// Stop WM_COPY at the test Edit. Validate the exact selection without
// replacing any clipboard contents shared with the input desktop.
unsafe extern "system" fn inspect_copy(
    hwnd: HWND,
    msg: u32,
    wp: WPARAM,
    lp: LPARAM,
    _: usize,
    _: usize,
) -> LRESULT {
    unsafe {
        if msg == WM_COPY {
            let (mut start, mut end) = (0u32, 0u32);
            SendMessageW(
                hwnd,
                EM_GETSEL,
                Some(WPARAM((&raw mut start) as usize)),
                Some(LPARAM((&raw mut end) as isize)),
            );
            COPIED_RANGE.set(Some((start, end)));
            return LRESULT(0);
        }
        DefSubclassProc(hwnd, msg, wp, lp)
    }
}

fn check_report(hwnd: HWND, long: bool) -> Result<()> {
    unsafe {
        let field = GetDlgItem(Some(hwnd), REPORT_TEXT)?;
        let style = GetWindowLongPtrW(field, GWL_STYLE) as u32;
        if style & ES_READONLY as u32 == 0 || (style & WS_VSCROLL.0 != 0) != long {
            return Err(format!("Incorrect read-only OCR style {style:#x}, long={long}").into());
        }
        let len = GetWindowTextLengthW(field) as u32;
        if long {
            let reset = || {
                SendMessageW(field, EM_SETSEL, Some(WPARAM(0)), Some(LPARAM(0)));
                SendMessageW(field, EM_SCROLLCARET, None, None);
                SendMessageW(field, WM_VSCROLL, Some(WPARAM(SB_TOP.0 as usize)), None);
            };
            let first = || SendMessageW(field, EM_GETFIRSTVISIBLELINE, None, None).0;
            reset();
            let key = Some(WPARAM(VK_NEXT.0 as usize));
            SendMessageW(field, WM_KEYDOWN, key, Some(LPARAM(1)));
            SendMessageW(field, WM_KEYUP, key, Some(LPARAM(0xc0000001u32 as isize)));
            if first() <= 0 {
                return Err("OCR Page Down did not scroll".into());
            }
            reset();
            let mut lines = 0u32;
            SystemParametersInfoW(
                SPI_GETWHEELSCROLLLINES,
                0,
                Some((&raw mut lines).cast()),
                SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
            )?;
            if lines != 0 {
                let delta = WPARAM(((0x10000 - WHEEL_DELTA) as usize) << 16);
                SendMessageW(field, WM_MOUSEWHEEL, Some(delta), None);
            } else {
                SendMessageW(
                    field,
                    WM_VSCROLL,
                    Some(WPARAM(SB_PAGEDOWN.0 as usize)),
                    None,
                );
            }
            if first() <= 0 {
                return Err("OCR mouse scrolling did not advance".into());
            }
        }
        SendMessageW(field, EM_SETSEL, Some(WPARAM(1)), Some(LPARAM(2)));
        COPIED_RANGE.set(None);
        SetWindowSubclass(field, Some(inspect_copy), 1, 0).ok()?;
        SendMessageW(hwnd, WM_COMMAND, Some(WPARAM(IDOK.0 as usize)), None);
        RemoveWindowSubclass(field, Some(inspect_copy), 1).ok()?;
        if len < 3 || COPIED_RANGE.take() != Some((0, len)) {
            return Err("OCR Copy All did not cover the entire native text".into());
        }
        println!("OCR: {len} UTF-16 units, vertical scrollbar={long}, Copy All selection verified");
    }
    Ok(())
}

pub(super) fn route(hwnd: HWND, msg: u32) -> Option<isize> {
    let name = DIALOG.get()?;
    if msg == WM_INITDIALOG {
        unsafe {
            let _ = PostMessageW(Some(hwnd), REVIEW, WPARAM(0), LPARAM(0));
        }
    }
    if msg != REVIEW {
        return None;
    }
    unsafe {
        let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
    }
    let result = record(hwnd, name).and_then(|_| {
        if name.ends_with("-text") || name.ends_with("-text-long") {
            check_report(hwnd, name.ends_with("-long"))?;
        }
        Ok(())
    });
    CAPTURE.set(Some(result));
    DIALOG.set(None);
    unsafe {
        let _ = PostMessageW(
            Some(hwnd),
            WM_COMMAND,
            WPARAM(IDCANCEL.0 as usize),
            LPARAM(0),
        );
    }
    Some(1)
}

fn dialog_test(name: &'static str, open: impl FnOnce() -> Result<()>) -> Result<()> {
    DIALOG.set(Some(name));
    open()?;
    CAPTURE.take().ok_or("Missing modal capture")?
}

pub(crate) fn record(hwnd: HWND, name: &str) -> Result<()> {
    unsafe {
        let _ = SetActiveWindow(hwnd);
        SendMessageW(hwnd, WM_NCACTIVATE, Some(WPARAM(1)), None);
        let mut window = RECT::default();
        GetWindowRect(hwnd, &mut window)?;
        let mut client = RECT::default();
        GetClientRect(hwnd, &mut client)?;
        if window.right - window.left != client.right || window.bottom - window.top != client.bottom
        {
            return Err(format!("{name}: native frame present").into());
        }
        let (left, right) = chrome::header_insets(hwnd);
        let edge = (44 * GetDpiForWindow(hwnd) as i32 + 48) / 96;
        if left + right <= 0 {
            return Err("Missing embedded window controls".into());
        }
        let gpu = DIALOG_PAINT.with_borrow(Option::is_some);
        let mut buttons = vec![];
        let mut count = 0;
        let mut child = GetWindow(hwnd, GW_CHILD);
        while let Ok(control) = child {
            if IsWindowVisible(control).as_bool() {
                let mut r = RECT::default();
                GetWindowRect(control, &mut r)?;
                if r.left < window.left
                    || r.top < window.top
                    || r.right > window.right
                    || r.bottom > window.bottom
                {
                    return Err(
                        format!("{name} child exceeds client area: {r:?} / {window:?}").into(),
                    );
                }
                let id = GetDlgCtrlID(control);
                let mut class = [0u16; 16];
                if gpu
                    && GetClassNameW(control, &mut class) == 6
                    && String::from_utf16_lossy(&class[..6]).eq_ignore_ascii_case("Button")
                {
                    buttons.push(r);
                }
                if r.top < window.top + edge
                    && (r.left < window.left + left || r.right > window.right - right)
                {
                    return Err(format!(
                        "{name} overlaps embedded controls: {id}, {r:?} / {window:?}"
                    )
                    .into());
                }
                count += 1;
            }
            child = GetWindow(control, GW_HWNDNEXT);
        }
        if count == 0 {
            return Err("No visible controls".into());
        }
        println!(
            "{name}: {}×{} px, {count} controls, reserved left={left} right={right}",
            client.right, client.bottom
        );
        let out = std::env::var_os("PRISMGLASS_NATIVE_PROOF")
            .filter(|path| !path.is_empty())
            .map(PathBuf::from);
        let temp = (gpu && out.is_none()).then(tempfile::tempdir).transpose()?;
        if let Some(out) = out.as_deref().or_else(|| temp.as_ref().map(|d| d.path())) {
            std::fs::create_dir_all(out)?;
            let prefix = if gpu { "gpu-" } else { "" };
            let path = out.join(format!("{prefix}{name}.png"));
            paint::capture_children(hwnd, &path)?;
            let mut reader =
                png::Decoder::new(std::io::Cursor::new(std::fs::read(&path)?)).read_info()?;
            let mut data = vec![
                0;
                reader
                    .output_buffer_size()
                    .ok_or("Unknown capture dimensions")?
            ];
            let frame = reader.next_frame(&mut data)?;
            if gpu {
                check_gpu_pixels(hwnd, name, &data[..frame.buffer_size()], &buttons)?;
            }
            if data[..frame.buffer_size()]
                .chunks_exact(3)
                .filter(|v| **v == [0, 0, 0])
                .count()
                > frame.buffer_size() / 12
            {
                return Err(format!("{name}: empty client or missing children").into());
            }
        }
    }
    Ok(())
}

#[test]
#[ignore = "Exercises native dialogs and stage on a non-input desktop, never changes hardware"]
fn inline_toolbars_keep_controls_inside_their_client_area() -> Result<()> {
    check_native_tools(false)
}

#[test]
#[ignore = "Verifies D3D and GDI composition on a non-input desktop without hardware writes"]
fn native_dialogs_and_tools_composite_gpu_glass() -> Result<()> {
    check_native_tools(true)
}

fn record_tool(hwnd: HWND, name: &str) -> Result<()> {
    if let Some(render) = DIALOG_PAINT.with_borrow(Clone::clone) {
        let rect = area(hwnd).ok_or("The native tool is not visible")?;
        sample(hwnd, rect, 1, Instant::now(), || render(rect));
    }
    record(hwnd, name)
}

fn check_native_tools(gpu: bool) -> Result<()> {
    let _desk = crate::addons::IsolatedDesktop::open()?;
    let previous =
        unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    let _apartment = crate::wallpaper::Apartment::new()?;
    let graphics = Rc::new(crate::graphics::Graphics::new()?);
    let stage = crate::stage_ui::StageWindow::new(
        HWND::default(),
        1.,
        true,
        graphics.clone(),
        crate::window_recovery::Recovery::default(),
        None,
    )?;
    let work = crate::dock::Rect {
        left: 10.,
        top: 10.,
        right: 2520.,
        bottom: 1510.,
    };
    let backlight = crate::backlight::BacklightWindow::new(HWND::default())?;
    for (theme, label, right) in [(Theme::Sky, "sky", false), (Theme::Astro, "astro", true)] {
        set_theme(theme);
        chrome::set_right(right);
        let dpi = unsafe { GetDpiForWindow(stage.hwnd) }.max(96);
        let _renderer = gpu
            .then(|| gpu_fixture(graphics.clone(), theme, dpi as f32 / 96.))
            .transpose()?;
        if gpu != DIALOG_PAINT.with_borrow(Option::is_some) {
            return Err("Unexpected native dialog renderer scope".into());
        }
        backlight.review_loading()?;
        record_tool(backlight.hwnd, &format!("{label}-backlight"))?;
        stage.refresh_theme();
        stage.show(work, 16., f64::from(dpi) / 96., Duration::from_millis(16))?;
        record_tool(stage.hwnd, &format!("{label}-stage"))?;
        dialog_test(if right { "astro-margin" } else { "sky-margin" }, || {
            if edit_margin(stage.hwnd, 12)?.is_some() {
                return Err("Unexpected margin write".into());
            }
            Ok(())
        })?;
        dialog_test(if right { "astro-glass" } else { "sky-glass" }, || {
            let values = [
                ("另存预设名称（选填）", String::new()),
                ("强度（%）", "100".into()),
                ("折射率", "1.20".into()),
                ("高光", "0.28".into()),
            ];
            if edit_fields(stage.hwnd, "调整玻璃材质", &values)?.is_some() {
                return Err("Unexpected style write".into());
            }
            Ok(())
        })?;
        dialog_test(if right { "astro-text" } else { "sky-text" }, || {
            show_text(stage.hwnd, "本机 NPU · 识别结果", "PrismGlass\n文本示例")
        })?;
        // A single long paragraph must be measured after wrapping.
        dialog_test(
            if right {
                "astro-text-long"
            } else {
                "sky-text-long"
            },
            || {
                show_text(
                    stage.hwnd,
                    "本机 NPU · 识别结果",
                    &"识别到的多行文字示例。".repeat(128),
                )
            },
        )?;
    }
    chrome::set_right(false);
    unsafe {
        SetThreadDpiAwarenessContext(previous);
    }
    Ok(())
}
