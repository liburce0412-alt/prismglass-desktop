#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod dock;
mod startup;
#[cfg(any(windows, test))]
mod backdrop_policy;
#[cfg(any(windows, test))]
mod backdrop_layout;
#[cfg(any(windows, test))]
mod backdrop_refresh;
#[cfg(any(windows, test))]
mod appearance_file;
#[cfg(any(windows, test))]
mod settings_file;
#[cfg(any(windows, test))]
mod settings_revision;
#[cfg(any(windows, test))]
mod monitor_preferences;
#[cfg(any(windows, test))]
mod recognition_job;
#[cfg(any(windows, test))]
mod launcher_hotkey;

#[cfg(windows)]
mod addons;
#[cfg(windows)]
mod appearance;
#[cfg(windows)]
mod app_center;
#[cfg(windows)]
mod apps;
#[cfg(windows)]
mod backlight;
#[cfg(any(windows, test))]
mod calculator;
#[cfg(any(windows, test))]
mod catalog_selection;
#[cfg(any(windows, test))]
mod catalog_store;
#[cfg(windows)]
mod desktop;
#[cfg(windows)]
mod desktop_icons;
#[cfg(windows)]
mod display_settings;
#[cfg(windows)]
mod dock_settings_ui;
#[cfg(windows)]
mod dock_preview;
#[cfg(any(windows, test))]
mod frame_pacing;
#[cfg(any(windows, test))]
mod stage_area;
#[cfg(windows)]
mod graphics;
#[cfg(windows)]
mod host;
#[cfg(windows)]
mod island;
#[cfg(windows)]
mod status_bar;
#[cfg(windows)]
mod island_media;
#[cfg(windows)]
mod lyrics;
#[cfg(windows)]
mod local_tools;
#[cfg(windows)]
mod preferences;
#[cfg(windows)]
mod presentation_trace;
#[cfg(windows)]
mod probe;
#[cfg(windows)]
mod review;
#[cfg(windows)]
mod stage;
#[cfg(any(windows, test))]
mod stage_policy;
#[cfg(windows)]
mod stage_preview;
#[cfg(any(windows, test))]
mod preview_verification;
#[cfg(windows)]
mod stage_ui;
#[cfg(windows)]
mod tray;
#[cfg(windows)]
mod updates;
#[cfg(windows)]
mod wallpaper;
#[cfg(windows)]
mod weather;
#[cfg(windows)]
mod window;
#[cfg(windows)]
mod window_recovery;

#[cfg(any(windows, test))]
type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

#[cfg(windows)]
fn launch() -> Result<()> {
    use startup::Theme;
    let mut args = std::env::args_os().skip(1).peekable();
    if args.next_if(|arg| arg == "--window-recovery").is_some() {
        return window_recovery::watch(args);
    }
    if args.next_if(|arg| arg == "--verify-recovery-owner").is_some() {
        return window_recovery::verify_owner(args);
    }
    let mut theme = None;
    let mut reduced = false;
    let mut verify = false;
    let mut data_root = None;
    let mut fixture_wallpaper = false;
    let mut internal_only = false;
    let mut preview = false;
    let mut verify_host = host::Verification::None;
    let mut shortcut_probe = None;
    while let Some(arg) = args.next() {
        match arg.to_str() {
            Some("--sky") => theme = Some(Theme::Sky),
            Some("--astro") => theme = Some(Theme::Astro),
            Some("--reduced-motion") => reduced = true,
            Some("--verify-window") => {
                verify = true;
                preview = true;
            }
            Some("--preview") => preview = true,
            Some("--verify-host") => verify_host = host::Verification::Isolated,
            Some("--verify-shortcut") => {
                shortcut_probe = Some(std::path::PathBuf::from(
                    args.next().ok_or("--verify-shortcut requires a path")?,
                ));
            }
            Some("--verify-monitors") => {
                let count = args
                    .next()
                    .ok_or("--verify-monitors requires a display count")?;
                let count: usize = count.to_str().ok_or("Invalid display count")?.parse()?;
                if count == 0 {
                    return Err("Expected display count must be positive".into());
                }
                verify_host = host::Verification::Physical(count);
            }
            Some("--fixture-wallpaper") => fixture_wallpaper = true,
            Some("--monitor") => {
                if args.next().as_deref() != Some(std::ffi::OsStr::new("internal")) {
                    return Err("--monitor requires internal".into());
                }
                internal_only = true;
            }
            Some("--data-dir") => {
                let path =
                    std::path::PathBuf::from(args.next().ok_or("--data-dir requires a path")?);
                if !path.is_absolute() {
                    return Err("--data-dir requires an absolute path".into());
                }
                data_root = Some(path);
            }
            Some("--version") => {
                cli_console();
                println!("prismglass-desktop {}", env!("CARGO_PKG_VERSION"));
                return Ok(());
            }
            Some("--build-info") => {
                cli_console();
                println!(
                    "{}",
                    serde_json::json!({
                        "product": "prismglass-desktop",
                        "version": env!("CARGO_PKG_VERSION"),
                        "build": option_env!("PRISMGLASS_BUILD_ID").unwrap_or("development")
                    })
                );
                return Ok(());
            }
            Some("--render-review") => {
                cli_console();
                let folder = args
                    .next()
                    .ok_or("--render-review requires an output folder")?;
                if args.next().is_some() {
                    return Err("Unexpected review argument".into());
                }
                return review::export(std::path::Path::new(&folder));
            }
            Some("--help" | "-h") => {
                cli_console();
                println!(
                    "PrismGlass 桌面 Rust 预览\n\
                    --sky / --astro  开场主题\n\
                    --preview  打开原生窗口预览\n\
                    --reduced-motion  降低动效\n\
                    --render-review <目录>  导出开场静帧和短片\n\
                    --data-dir <绝对目录>  指定独立预览设置目录\n\
                    --monitor internal  仅在内置显示器运行桌面宿主\n\
                    --fixture-wallpaper  使用审阅用测试壁纸\n\
                    预览窗口按空格重播，按 T 切换主题，按 M 打开 Dock 菜单，按 Esc 退出。"
                );
                return Ok(());
            }
            _ => return Err(format!("Unknown desktop argument: {}", arg.to_string_lossy()).into()),
        }
    }
    if verify || verify_host != host::Verification::None {
        cli_console();
    }
    if verify && (!fixture_wallpaper || data_root.is_none()) {
        return Err("preview-verify phase=setup code=missing-isolated-fixture".into());
    }
    if verify_host != host::Verification::None && (preview || data_root.is_none()) {
        return Err("Host verification requires an explicit isolated data directory".into());
    }
    if internal_only && preview {
        return Err("--monitor internal 适用于真实桌面宿主".into());
    }
    if shortcut_probe.is_some() && verify_host != host::Verification::Isolated {
        return Err("Shortcut verification requires the isolated native test desktop".into());
    }
    let data_root = match data_root {
        Some(root) => root,
        None => std::path::PathBuf::from(
            std::env::var_os("LOCALAPPDATA").ok_or("LOCALAPPDATA is unavailable")?,
        )
        .join(if preview {
            "PrismGlassDesktopPreview"
        } else {
            "PrismGlassDesktop"
        }),
    };
    if preview {
        window::run(theme.unwrap_or(Theme::Sky), reduced, verify, data_root, fixture_wallpaper)
    } else {
        host::run(
            theme,
            reduced,
            data_root,
            fixture_wallpaper,
            verify_host,
            shortcut_probe,
            internal_only,
        )
    }
}

#[cfg(windows)]
fn cli_console() {
    use windows::Win32::System::Console::{ATTACH_PARENT_PROCESS, AttachConsole};
    unsafe {
        let _ = AttachConsole(ATTACH_PARENT_PROCESS);
    }
}

#[cfg(windows)]
fn main() -> std::process::ExitCode {
    // Establish the default before OLE, WebView2 or a shell call can create
    // the first HWND. Otherwise newly created layers can inherit the primary
    // screen's DPI after a callback, including on a mixed-DPI secondary panel.
    unsafe {
        use windows::Win32::UI::HiDpi::{
            DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext,
        };
        // Windows also returns access denied if a manifest set the default.
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
    match launch() {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("PrismGlass: {error}");
            if !cfg!(debug_assertions)
                && !std::env::args_os().skip(1).any(|arg| {
                    arg.to_str()
                        .is_some_and(|arg| arg.starts_with("--verify") || arg == "--render-review" || arg == "--window-recovery")
                })
            {
                use windows::Win32::UI::WindowsAndMessaging::{MB_ICONERROR, MB_OK, MessageBoxW};
                use windows::core::{PCWSTR, w};
                let message: Vec<_> = format!("PrismGlass 无法继续运行。\n{error}")
                    .encode_utf16()
                    .chain([0])
                    .collect();
                unsafe {
                    MessageBoxW(
                        None,
                        PCWSTR(message.as_ptr()),
                        w!("PrismGlass"),
                        MB_OK | MB_ICONERROR,
                    );
                }
            }
            std::process::ExitCode::FAILURE
        }
    }
}

#[cfg(not(windows))]
fn main() {
    eprintln!("PrismGlass Desktop requires Windows.");
}
