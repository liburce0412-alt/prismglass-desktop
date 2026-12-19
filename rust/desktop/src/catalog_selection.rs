//! File-picker policy shared by both native and web application center entry points.
use std::{
    borrow::Cow,
    path::{Component, Path, PathBuf},
};

pub(crate) fn identity_path(path: &Path) -> Cow<'_, Path> {
    resolve_identity_path(path, |path| path.canonicalize().ok())
}

fn resolve_identity_path(
    path: &Path,
    mut canonicalize: impl FnMut(&Path) -> Option<PathBuf>,
) -> Cow<'_, Path> {
    if !path.is_absolute() {
        return Cow::Borrowed(path);
    }
    if let Some(full) = canonicalize(path) {
        return Cow::Owned(full);
    }
    // A disappeared import must keep its old identity when its path used a
    // short directory name or a junction. Resolve the existing prefix even
    // when Windows cannot open the whole path anymore.
    for ancestor in path.ancestors().skip(1) {
        let Ok(suffix) = path.strip_prefix(ancestor) else {
            break;
        };
        if !suffix
            .components()
            .all(|part| matches!(part, Component::Normal(_)))
        {
            break;
        }
        if let Some(prefix) = canonicalize(ancestor) {
            return Cow::Owned(prefix.join(suffix));
        }
    }
    Cow::Borrowed(path)
}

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
    fn missing_import_resolves_the_same_alias_prefix_as_the_live_file() {
        let root = tempfile::tempdir().unwrap();
        let alias = root.path().join("RUNNER~1");
        let canonical = root.path().join("runneradmin");
        let suffix = Path::new("nested").join("作品.v2");
        let input = alias.join(&suffix);
        let original = canonical.join(suffix);
        let resolve = |path: &Path, live| {
            if live && path == input {
                Some(original.clone())
            } else if path == alias {
                Some(canonical.clone())
            } else {
                None
            }
        };
        let before = resolve_identity_path(&input, |p| resolve(p, true));
        let after = resolve_identity_path(&input, |p| resolve(p, false));
        assert_eq!(before, original);
        assert_eq!(after, before, "a vanished import changed identity prefix");
        assert_eq!(resolve_identity_path(&input, |_| None), input);
        let shell = Path::new(r"shell:AppsFolder\Fixture!App");
        assert_eq!(
            resolve_identity_path(shell, |_| panic!("not a file path")),
            shell
        );
    }

    #[cfg(unix)]
    #[test]
    fn removed_file_or_folder_behind_a_live_symlink_keeps_the_real_identity_path() {
        use std::{fs, os::unix::fs::symlink};
        let root = tempfile::tempdir().unwrap();
        let real = root.path().join("real");
        let alias = root.path().join("alias");
        fs::create_dir_all(real.join("empty.v2")).unwrap();
        fs::write(real.join("empty.v2/selected.txt"), b"fixture").unwrap();
        symlink(&real, &alias).unwrap();
        let folder = alias.join("empty.v2");
        let file = folder.join("selected.txt");
        let original_file = identity_path(&file).into_owned();
        let original_folder = identity_path(&folder).into_owned();
        assert_ne!(original_file, file);

        fs::remove_file(&file).unwrap();
        assert!(!selection_exists(&file));
        assert_eq!(identity_path(&file), original_file);
        fs::remove_dir(&folder).unwrap();
        assert!(!selection_exists(&folder));
        assert_eq!(identity_path(&folder), original_folder);
        assert_eq!(identity_path(&file), original_file);
    }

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
