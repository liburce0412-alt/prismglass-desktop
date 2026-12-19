//! File-picker policy shared by both native and web application center entry points.
use std::path::Path;

pub(crate) fn item_title(path: &Path, is_directory: bool) -> Option<String> {
    // The catalog keeps the basename of directories (including any dots).
    // Files retain the release's extension-free display name.
    let name = if is_directory {
        path.file_name()
    } else {
        path.file_stem()
    }?;
    Some(name.to_string_lossy().into_owned())
}

pub(crate) fn selection_exists(path: &Path) -> bool {
    path.metadata()
        .is_ok_and(|meta| meta.is_file() || meta.is_dir())
}

pub(crate) fn validate_repair<'a>(
    old: &str,
    new: &str,
    mut indexed_ids: impl Iterator<Item = &'a str>,
) -> Result<(), &'static str> {
    if new != old && indexed_ids.any(|id| id == new) {
        return Err("所选目标已在应用库中");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn selected_file_and_dotted_directory_keep_distinct_names_and_missing_paths_fail() {
        let root = tempfile::tempdir().unwrap();
        let folder = root.path().join("项目.v2");
        let file = root.path().join("参考.v2.txt");
        std::fs::create_dir(&folder).unwrap();
        std::fs::write(&file, b"only generated fixture data").unwrap();
        assert_eq!(item_title(&folder, true).as_deref(), Some("项目.v2"));
        assert_eq!(item_title(&file, false).as_deref(), Some("参考.v2"));
        assert!(selection_exists(&file) && selection_exists(&folder));
        std::fs::remove_file(&file).unwrap();
        assert!(!selection_exists(&file));
    }

    #[test]
    fn repair_conflict_is_rejected_but_same_and_unclaimed_targets_are_valid() {
        let live = ["old", "already-listed"];
        assert!(validate_repair("old", "already-listed", live.into_iter()).is_err());
        assert!(validate_repair("old", "old", live.into_iter()).is_ok());
        assert!(validate_repair("old", "new", live.into_iter()).is_ok());
    }
}
