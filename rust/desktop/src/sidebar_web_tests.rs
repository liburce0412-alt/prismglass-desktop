use super::*;
use base64::{Engine, engine::general_purpose::STANDARD};
use webview2_com::{CallDevToolsProtocolMethodCompletedHandler, ExecuteScriptCompletedHandler};
use windows::{
    Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize},
    core::HSTRING,
};

#[test]
fn calendar_uses_the_programmatic_left_sidebar_page_only() {
    assert_eq!(name(false, CALENDAR, false), Some("calendar"));
    assert_eq!(name(true, CALENDAR, false), None);
    assert!(!CardOrder::default().sides[0].contains(&CALENDAR));
    assert_eq!(LEFT[CALENDAR].title, "日历");
}

#[test]
fn sidebar_hit_mask_respects_all_four_corners_on_a_left_monitor() {
    let rect = RECT {
        left: -960,
        top: -42,
        right: -500,
        bottom: 248,
    };
    let hit = |x: i32, y: i32| {
        let p = LPARAM(((y as u16 as isize) << 16) | x as u16 as isize);
        !outside_corner(rect, 35, p)
    };
    for x in [rect.left, rect.right - 1] {
        for y in [rect.top, rect.bottom - 1] {
            assert!(!hit(x, y));
            assert!(hit(x, 80));
            assert!(hit(-730, y));
        }
    }
    assert!(hit(-730, 80));
    assert!(hit(-949, -31));
    assert!(!hit(-951, -33));
    assert!(!hit(-500, 80));
}

fn pump() {
    unsafe {
        let mut msg = MSG::default();
        while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    thread::sleep(Duration::from_millis(8));
}

fn wait_result(rx: mpsc::Receiver<windows::core::Result<String>>) -> Result<Value> {
    let until = Instant::now() + Duration::from_secs(6);
    while Instant::now() < until {
        pump();
        if let Ok(value) = rx.try_recv() {
            return Ok(serde_json::from_str(&value?)?);
        }
    }
    Err("WebView2 action timed out".into())
}

fn evaluate(page: &Page, script: &str) -> Result<Value> {
    let (tx, rx) = mpsc::channel();
    let h = ExecuteScriptCompletedHandler::create(Box::new(move |hr, result| {
        let _ = tx.send(hr.map(|_| result));
        Ok(())
    }));
    unsafe {
        page.view
            .shared_view()?
            .ExecuteScript(&HSTRING::from(script), &h)?;
    }
    wait_result(rx)
}

fn capture(page: &Page, file: &Path, dpi: u32) -> Result<()> {
    let (tx, rx) = mpsc::channel();
    let h = CallDevToolsProtocolMethodCompletedHandler::create(Box::new(move |hr, result| {
        let _ = tx.send(hr.map(|_| result));
        Ok(())
    }));
    let scale = 96. / dpi as f64;
    let bounds = page.bounds;
    let params = json!({"format":"png","fromSurface":true,"captureBeyondViewport":false,"clip":{"x":0,"y":0,
        "width":(bounds.right-bounds.left) as f64*scale,"height":(bounds.bottom-bounds.top) as f64*scale,"scale":1}});
    unsafe {
        page.view.shared_view()?.CallDevToolsProtocolMethod(
            w!("Page.captureScreenshot"),
            &HSTRING::from(params.to_string()),
            &h,
        )?;
    }
    let result = wait_result(rx)?;
    let png = STANDARD.decode(result["data"].as_str().ok_or("Missing PNG")?)?;
    let decoded = png::Decoder::new(std::io::Cursor::new(&png)).read_info()?;
    let size = decoded.info().size();
    assert!(
        (size.0 as i32 - (bounds.right - bounds.left)).abs() <= 2,
        "{size:?} / {bounds:?}"
    );
    assert!((size.1 as i32 - (bounds.bottom - bounds.top)).abs() <= 2);
    assert!(png.len() > 4000, "empty frame {}", file.display());
    std::fs::write(file, png)?;
    Ok(())
}

fn read_events(page: &mut Page, height: &mut f64) -> Result<Vec<String>> {
    let mut other = vec![];
    for line in page.view.messages.take() {
        if line == "ready" {
            page.view.ready.set(true);
        } else if line.starts_with("error:") {
            return Err(line.into());
        } else if let Some(raw) = line
            .strip_prefix("content:")
            .or_else(|| line.strip_prefix("resize:"))
        {
            let msg: Value = serde_json::from_str(raw)?;
            if page.requested == msg["mode"].as_str() {
                if line.starts_with("content:") {
                    page.content = page.requested;
                    // Stay in the alpha-zero, click-through priming state during
                    // capture. WebView2 requires the process desktop to create
                    // its controller, and we must never reveal a test window.
                    assert!(page.priming);
                }
                if let Some(v) = msg["height"].as_f64() {
                    *height = v;
                }
            }
        } else {
            other.push(line);
        }
    }
    Ok(other)
}

fn pages(
    root: &Path,
    out: Option<&Path>,
    fixture: &Value,
    right: bool,
    theme: Theme,
) -> Result<()> {
    let screen = &fixture["screen"];
    let x = screen[0].as_i64().unwrap() as i32 + 72;
    let y = screen[1].as_i64().unwrap() as i32 + 140;
    let scale = ((screen[3].as_f64().unwrap() - 240.) / 680.)
        .min((screen[2].as_f64().unwrap() - 48.) / 852.)
        .clamp(0.5, 1.25);
    let owner = Native(unsafe {
        CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            w!("Static"),
            w!("Sidebar review"),
            WS_POPUP,
            x,
            y,
            120,
            640,
            None,
            None,
            None,
            None,
        )?
    });
    let mut page = Page::new(owner.0, root, right)?;
    let dpi = unsafe { GetDpiForWindow(owner.0) };
    if let Some(expected) = fixture["dpi"].as_u64() {
        assert_eq!(dpi as u64, expected);
    }
    let mut data = SidebarData {
        network_payload: json!({"connected":true,"name":"Wi-Fi","wifi":true,"speed":300,"receive":300,"transmit":300,"signal":80}),
        cpu: fixture["cpu"].as_u64().map(|v| v as u32),
        ram: fixture["ram"].as_u64().map(|v| v as u32),
        charge: fixture["power"]
            .as_u64()
            .map_or_else(String::new, |v| format!("电量 {v}%")),
        battery: if fixture["plugged"] == true {
            "已接通电源".into()
        } else {
            String::new()
        },
        config: json!({}),
        text_scale: 100,
        ..Default::default()
    };
    data.poll_personal(root, Instant::now());
    data.update_time();
    let mut captures = vec![];
    let prefix = fixture["prefix"].as_str().unwrap_or("smoke");
    let names = &[
        ("network", "network"),
        ("battery", "battery"),
        ("weather", "weather"),
        ("music", "music"),
        ("focus", "focus"),
        ("folders", "folders"),
        ("tools", "tools"),
        ("performance", "system"),
        ("garden", "life"),
        ("life-garden", "life"),
        ("life-gallery", "life"),
        ("life-quote", "life"),
        ("both", "both"),
    ][..];
    let shelf = &[
        ("quota", "quota"),
        ("notes", "notes"),
        ("tasks", "tasks"),
        ("countdown", "countdown"),
        ("links", "links"),
        ("manage", "manage"),
    ][..];
    for &(id, mode) in if right { shelf } else { names } {
        let label = if id.starts_with("life-") {
            id.to_string()
        } else {
            format!("{}-{id}", if right { "right" } else { "left" })
        };
        let mut height = if right { 612. } else { 620. };
        let width = if right {
            400.
        } else if mode == "both" {
            736.
        } else {
            368.
        };
        let start = Instant::now();
        let mut stable = None;
        let mut setup = false;
        let mut events = vec![];
        let mut record = Value::Null;
        while start.elapsed() < Duration::from_secs(10) {
            pump();
            events.extend(read_events(&mut page, &mut height)?);
            let rect = area(x as f64, y as f64, width * scale, height * scale);
            page.update(
                right,
                mode,
                rect,
                scale,
                theme,
                true,
                &data,
                root,
                Instant::now(),
            )?;
            if page.content != Some(mode) {
                continue;
            }
            if !setup {
                assert_eq!(
                    evaluate(&page, include_str!("../tests/InstalledSurfaces.js"))?,
                    true
                );
                if id.starts_with("life-") {
                    assert_eq!(
                        evaluate(&page, &format!("surfaceProbe.life('{id}')"))?,
                        true
                    );
                }
                setup = true;
            }
            if stable.get_or_insert_with(Instant::now).elapsed() < Duration::from_millis(270) {
                continue;
            }
            record = evaluate(&page, &format!("surfaceProbe.measure('{label}',0,0)"))?;
            if record["controls"].as_array().is_some_and(|v| !v.is_empty()) {
                break;
            }
        }
        if record.is_null() || record["controls"].as_array().is_none_or(Vec::is_empty) {
            let info=evaluate(&page,"[document.title,document.body.innerText.slice(0,220),window.devicePixelRatio,document.readyState,document.body.dataset]").ok();
            return Err(format!(
                "{label} did not render: view={} shown={} events={:?} body={info:?}",
                page.view.ready.get(),
                page.shown,
                events.get(..events.len().min(14))
            )
            .into());
        }
        assert_eq!(record["dpr"], 1);
        assert_eq!(record["panel"][0].as_f64(), Some(0.0));
        assert_eq!(record["panel"][1].as_f64(), Some(0.0));
        assert!((record["panel"][2].as_f64().unwrap() - width * scale).abs() < 1.0);
        if let Some(out) = out {
            capture(&page, &out.join(format!("{prefix}-{label}.png")), dpi)?;
        }
        println!(
            "{prefix} {label}: {} controls, {}",
            record["controls"].as_array().unwrap().len(),
            record["panel"]
        );
        captures.push(record);
        if id == "garden" {
            assert_eq!(
                evaluate(
                    &page,
                    "!!document.querySelector('.lunar-sphere[data-ready=true]')"
                )?,
                true,
                "moon texture did not render"
            );
        }
        let detail = match id {
            "music" => &["left-lyrics", "left-style", "left-motion"][..],
            "life-garden" => &["life-gardentools"][..],
            "manage" => &[
                "right-trail",
                "right-rightcards",
                "right-leftcards",
                "right-files",
            ][..],
            _ => &[][..],
        };
        for &nested in detail {
            assert_eq!(
                evaluate(&page, &format!("surfaceProbe.detail('{nested}')"))?,
                true,
                "{nested}"
            );
            if nested == "right-files" {
                for _ in 0..6 {
                    pump();
                    events.extend(read_events(&mut page, &mut height)?);
                }
                assert!(events.iter().any(|line| {
                    serde_json::from_str::<Value>(line)
                        .ok()
                        .is_some_and(|v| v["action"] == "home")
                }));
                let entries = ["桌面", "文档", "下载", "C 盘", "D 盘"]
                    .map(|name| json!({"name":name,"path":name,"directory":true}));
                page.view.send(json!({"type":"page","path":"","append":false,"canBack":false,"more":false,"entries":entries}))?;
            }
            for _ in 0..18 {
                pump();
                events.extend(read_events(&mut page, &mut height)?);
            }
            let record = evaluate(&page, &format!("surfaceProbe.measure('{nested}',0,0)"))?;
            if let Some(out) = out {
                capture(&page, &out.join(format!("{prefix}-{nested}.png")), dpi)?;
            }
            println!(
                "{prefix} {nested}: {} controls, {}",
                record["controls"].as_array().unwrap().len(),
                record["panel"]
            );
            captures.push(record);
        }
        if mode == "notes" {
            evaluate(&page, "document.querySelector('#note-save').click()")?;
            for _ in 0..18 {
                pump();
                events.extend(read_events(&mut page, &mut height)?);
            }
            assert!(events.iter().any(|e| e.contains("note-save")));
        }
        if mode == "folders" {
            assert_eq!(
                evaluate(
                    &page,
                    r#"(() => {
                        const panel = document.querySelector('#detail');
                        const buttons = panel.querySelectorAll('[data-widget-page=folders] button');
                        return getComputedStyle(panel).backgroundColor === 'rgba(0, 0, 0, 0)'
                            && panel.offsetHeight === 232
                            && buttons.length === 4
                            && [...buttons].every(b => b.offsetHeight === 70 && b.scrollWidth <= b.clientWidth);
                    })()"#,
                )?,
                true,
                "folder page should be compact, transparent and free of horizontal clipping"
            );
        }
        if mode == "weather" {
            assert_eq!(
                evaluate(
                    &page,
                    r#"(() => {
                        const weather = document.querySelector('[data-widget-page=weather]');
                        const city = getComputedStyle(document.querySelector('#weather-city'));
                        return weather.dataset.state === 'unavailable'
                            && city.color === getComputedStyle(document.querySelector('#widget-title')).color
                            && !document.querySelector('#weather-temp').getClientRects().length
                            && document.querySelector('#detail').offsetHeight === 304;
                    })()"#,
                )?,
                true,
                "an unavailable forecast needs a readable compact city prompt"
            );
            evaluate(
                &page,
                "document.querySelector('[data-action=weather-settings]').click()",
            )?;
            for _ in 0..18 {
                pump();
                events.extend(read_events(&mut page, &mut height)?);
            }
            assert!(events.iter().any(|e| e == "action:weather-settings"));
            // A forecast can arrive after WebView2 has already displayed
            // the compact empty state. Exercise the real message handler.
            for (stale, state) in [(false, "ready"), (true, "stale")] {
                page.view.send(json!({
                    "type":"widgets",
                    "sourceStatus":{"weather":{"available":true}},
                    "weather":{"ready":true,"stale":stale,"source":"微软天气",
                        "location":"新疆维吾尔自治区 · 克孜勒苏柯尔克孜自治州",
                        "temp":-12,"high":-8,"low":-16,"feelsLike":-18,"code":71,"isDay":true,
                        "updatedAt":1797681600000_i64,"utcOffsetSeconds":28800},
                    "music":{"title":"等待播放","artist":"","cover":""},
                    "focus":{"available":false,"remaining":0,"total":1500,"deadline":0}
                }))?;
                for _ in 0..24 {
                    pump();
                    events.extend(read_events(&mut page, &mut height)?);
                }
                let rect = area(x as f64, y as f64, width * scale, height * scale);
                page.place(rect, right, scale)?;
                let check = evaluate(
                    &page,
                    r#"(() => {
                        const weather = document.querySelector('[data-widget-page=weather]');
                        const temperature = document.querySelector('#weather-temp');
                        const city = document.querySelector('#weather-city').getBoundingClientRect();
                        const scene = weather.querySelector('.weather-environment').getBoundingClientRect();
                        return [weather.dataset.state, temperature.innerText.trim(),
                            city.top >= scene.top && city.right <= scene.right &&
                            temperature.getBoundingClientRect().bottom <= scene.bottom,
                            weather.scrollWidth <= weather.clientWidth + 1,
                            document.querySelector('#detail').offsetHeight > 304];
                    })()"#,
                )?;
                assert_eq!(check, json!([state, "-12°", true, true, true]));
                if let Some(out) = out {
                    capture(
                        &page,
                        &out.join(format!("{prefix}-weather-{state}.png")),
                        dpi,
                    )?;
                }
            }
        }
    }
    page.close(right);
    assert!(!page.shown);
    assert!(!unsafe { IsWindowVisible(page.popup.0) }.as_bool());
    if let Some(out) = out {
        let report =
            json!({"theme":fixture["theme"],"dpi":dpi,"screen":screen,"captures":captures});
        std::fs::write(
            out.join(format!(
                "{prefix}-{}-measurements.json",
                if right { "right" } else { "left" }
            )),
            serde_json::to_vec_pretty(&report)?,
        )?;
    }
    Ok(())
}

#[test]
#[ignore = "Captures an invisible WebView2 renderer in an isolated temporary profile"]
fn original_controls_render_and_send_commands_on_the_embedded_host() -> Result<()> {
    let before =
        unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
    }
    let root = tempfile::tempdir()?;
    let out = std::env::var_os("PRISMGLASS_SIDEBAR_WEB_PROOF")
        .filter(|path| !path.is_empty())
        .map(PathBuf::from);
    let mut fixtures = vec![];
    if let Some(out) = out.as_deref() {
        std::fs::create_dir_all(out)?;
        let input = out
            .parent()
            .ok_or("Missing surface review directory")?
            .join("rails");
        for item in std::fs::read_dir(input)? {
            let item = item?;
            if item.file_name().to_string_lossy().ends_with("-layout.json") {
                fixtures.push(serde_json::from_slice(&std::fs::read(item.path())?)?);
            }
        }
    } else {
        fixtures.push(json!({"screen":[0,0,1920,1080],"theme":"Sky"}));
    }
    assert!(!fixtures.is_empty());
    let r = (|| -> Result<()> {
        for fixture in fixtures {
            let theme = if fixture["theme"] == "Sky" {
                Theme::Sky
            } else {
                Theme::Astro
            };
            for right in [false, true] {
                pages(root.path(), out.as_deref(), &fixture, right, theme)?;
            }
        }
        Ok(())
    })();
    for _ in 0..90 {
        pump();
    }
    unsafe {
        CoUninitialize();
        SetThreadDpiAwarenessContext(before);
    }
    // The last WebView2 controller closes asynchronously. Its browser process can
    // still hold Profile and GPUCache files after the UI thread drains its queue.
    let until = Instant::now() + Duration::from_secs(8);
    loop {
        match std::fs::remove_dir_all(root.path()) {
            Ok(()) => break,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => break,
            Err(err)
                if matches!(err.raw_os_error(), Some(5 | 32 | 145)) && Instant::now() < until =>
            {
                thread::sleep(Duration::from_millis(150));
            }
            Err(err) => return Err(err.into()),
        }
    }
    r
}
