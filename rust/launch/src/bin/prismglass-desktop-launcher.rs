#![cfg_attr(windows, windows_subsystem = "windows")]
fn main() {
    #[cfg(windows)]
    std::process::exit(prismglass_launch::launch(
        prismglass_launch::Product::Desktop,
    ));
}
