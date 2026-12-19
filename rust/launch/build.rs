#[path = "../packaging/desktop_icon.rs"]
mod desktop_icon;

fn main() {
    desktop_icon::link("prismglass-desktop-launcher");
}
