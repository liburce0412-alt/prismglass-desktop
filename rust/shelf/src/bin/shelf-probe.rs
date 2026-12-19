#[cfg(windows)]
fn main() -> std::io::Result<()> {
    use std::{env, io, path::PathBuf};
    const USAGE: &str = "shelf-probe --data-dir <isolated-directory> [--open <png>]";
    let mut data = None;
    let mut image = None;
    let mut args = env::args_os().skip(1);
    while let Some(arg) = args.next() {
        match arg.to_str() {
            Some("--data-dir") if data.is_none() => data = args.next().map(PathBuf::from),
            Some("--open") if image.is_none() => image = args.next().map(PathBuf::from),
            Some("--help") => {
                println!("{USAGE}");
                return Ok(());
            }
            _ => return Err(io::Error::other(USAGE)),
        }
    }
    let mut options =
        prismglass_shelf::ShelfOptions::new(data.ok_or_else(|| io::Error::other(USAGE))?);
    options.capture_shortcut = None;
    options.shelf_shortcut = None;
    options.reveal_at_top_edge = false;
    let window = prismglass_shelf::start(options)?;
    window.show()?;
    if let Some(image) = image {
        window.import_png(image)?;
    }
    window
        .wait()
        .map_err(|_| io::Error::other("截图晾绳窗口异常退出"))
}

#[cfg(not(windows))]
fn main() {
    eprintln!("The screenshot shelf requires Windows.");
}
