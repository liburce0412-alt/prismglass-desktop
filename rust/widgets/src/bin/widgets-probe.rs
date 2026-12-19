#[cfg(windows)]
fn main() -> std::io::Result<()> {
    use prismglass_widgets::{WidgetKind, WidgetOptions, start};
    use std::{env, io, path::PathBuf};
    const HELP: &str = "widgets-probe --data-dir <isolated-directory> [--personal] [--show <Clock|DigitalClock|Calendar|Focus|Battery|System|Folders|Tools|Music|Photo|Photo2…Photo6|Moon|BreathingOrb|Bonsai|Tide|SunPath|Orrery|Hourglass|YearDots>]";
    let mut data = None;
    let mut kinds = Vec::new();
    let mut personal = false;
    let mut args = env::args_os().skip(1);
    while let Some(arg) = args.next() {
        match arg.to_str() {
            Some("--data-dir") if data.is_none() => data = args.next().map(PathBuf::from),
            Some("--personal") => personal = true,
            Some("--show") => {
                let name = args.next().ok_or_else(|| io::Error::other(HELP))?;
                let kind = WidgetKind::ALL
                    .into_iter()
                    .find(|kind| name == format!("{kind:?}").as_str())
                    .ok_or_else(|| io::Error::other(HELP))?;
                if !kinds.contains(&kind) {
                    kinds.push(kind);
                }
            }
            Some("--help") => {
                println!("{HELP}");
                return Ok(());
            }
            _ => return Err(io::Error::other(HELP)),
        }
    }
    let handle = start(WidgetOptions::new(
        data.ok_or_else(|| io::Error::other(HELP))?,
    ))?;
    handle.show_manager()?;
    if personal {
        handle.show_personal()?;
    }
    for kind in kinds {
        handle.toggle(kind)?;
    }
    handle
        .wait()
        .map_err(|_| io::Error::other("桌面组件宿主异常退出"))
}

#[cfg(not(windows))]
fn main() {
    eprintln!("The desktop widget host requires Windows.");
}
