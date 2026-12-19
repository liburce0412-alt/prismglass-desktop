/// A verified wallpaper player can paint its own image without opening a Windows
/// Graphics Capture session. Do not promote a clean Explorer window to a capture
/// source without the explicit live-background preference.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SnapshotMethod {
    PlayerBitmap,
    ShellCapture,
}

pub(crate) fn snapshot_method(
    allow_capture: bool,
    clean_shell: bool,
    printable_leaf: bool,
) -> Option<SnapshotMethod> {
    if allow_capture && clean_shell {
        Some(SnapshotMethod::ShellCapture)
    } else {
        printable_leaf.then_some(SnapshotMethod::PlayerBitmap)
    }
}

#[cfg(test)]
mod tests {
    use super::{SnapshotMethod::*, snapshot_method};

    #[test]
    fn wallpaper_only_never_selects_windows_graphics_capture() {
        for clean in [false, true] {
            assert_eq!(snapshot_method(false, clean, false), None);
            assert_eq!(snapshot_method(false, clean, true), Some(PlayerBitmap));
        }
    }

    #[test]
    fn opting_in_still_requires_a_verified_clean_shell_or_player() {
        for printable in [false, true] {
            assert_eq!(snapshot_method(true, true, printable), Some(ShellCapture));
        }
        assert_eq!(snapshot_method(true, false, true), Some(PlayerBitmap));
        assert_eq!(snapshot_method(true, false, false), None);
    }
}
