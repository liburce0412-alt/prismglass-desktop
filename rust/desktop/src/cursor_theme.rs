use std::{
    fs,
    io::{self, Write},
    os::windows::ffi::OsStrExt,
    path::{Path, PathBuf},
};

use windows::{
    Win32::{
        Foundation::{CloseHandle, HANDLE, WAIT_ABANDONED, WAIT_OBJECT_0, WAIT_TIMEOUT},
        System::Threading::{CreateMutexW, ReleaseMutex, WaitForSingleObject},
        UI::WindowsAndMessaging::*,
    },
    core::{PCWSTR, w},
};

use crate::Result;

const MARKER: &str = "cursor-theme.active";
const SIGNATURE: &[u8] = b"PrismGlass Rust pointer theme v1\n";
const LICENSE: &[u8] = include_bytes!("../../../assets/Cursors/LICENSE.md");

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PointerTheme {
    #[default]
    Windows,
    RoundedDark,
    RoundedLight,
    MacOs,
}

macro_rules! asset {
    ($file:literal) => {
        (
            $file,
            include_bytes!(concat!("../../../assets/Cursors/", $file)),
        )
    };
}

const ROLES: &[(SYSTEM_CURSOR_ID, (&str, &[u8]))] = &[
    (OCR_IBEAM, asset!("Text.cur")),
    (OCR_WAIT, asset!("Busy.ani")),
    (OCR_CROSS, asset!("Precision.cur")),
    (OCR_UP, asset!("Alternate.cur")),
    (OCR_SIZENWSE, asset!("Diagonal Resize 1.cur")),
    (OCR_SIZENESW, asset!("Diagonal Resize 2.cur")),
    (OCR_SIZEWE, asset!("Horizontal Resize.cur")),
    (OCR_SIZENS, asset!("Vertical Resize.cur")),
    (OCR_SIZEALL, asset!("Move.cur")),
    (OCR_NO, asset!("Unavailable.cur")),
    (OCR_HAND, asset!("Link.cur")),
    (OCR_APPSTARTING, asset!("Working.ani")),
    (OCR_HELP, asset!("Help.cur")),
    (SYSTEM_CURSOR_ID(32671), asset!("Pin.cur")),
    (SYSTEM_CURSOR_ID(32672), asset!("Person.cur")),
];

struct Cursor(HCURSOR);

impl Cursor {
    fn install(&mut self, role: SYSTEM_CURSOR_ID) -> Result<()> {
        unsafe { SetSystemCursor(self.0, role) }?;
        self.0 = HCURSOR::default();
        Ok(())
    }
}

impl Drop for Cursor {
    fn drop(&mut self) {
        if !self.0.is_invalid() {
            unsafe {
                let _ = DestroyCursor(self.0);
            }
        }
    }
}

struct Loaded {
    cursors: Vec<(SYSTEM_CURSOR_ID, Cursor)>,
    _files: tempfile::TempDir,
}

impl Loaded {
    fn new(theme: PointerTheme, scale: u16) -> Result<Self> {
        if !(75..=200).contains(&scale) {
            return Err("指针大小应在 75% 到 200% 之间".into());
        }
        let arrow: (&str, &[u8]) = match theme {
            PointerTheme::RoundedDark => asset!("PrismArrow.cur"),
            PointerTheme::RoundedLight => asset!("PrismArrowLight.cur"),
            PointerTheme::MacOs => asset!("Normal.cur"),
            PointerTheme::Windows => return Err("Windows 原样无需替换指针素材".into()),
        };
        let dimension = |index| {
            ((unsafe { GetSystemMetrics(index) }.max(16) * i32::from(scale) + 50) / 100).max(16)
        };
        let size = (dimension(SM_CXCURSOR), dimension(SM_CYCURSOR));
        let files = tempfile::Builder::new()
            .prefix("PrismGlassCursorAssets-")
            .tempdir()?;
        fs::write(files.path().join("LICENSE.md"), LICENSE)?;
        let cursors = std::iter::once((OCR_NORMAL, arrow))
            .chain(ROLES.iter().copied())
            .map(|(role, (name, bytes))| -> Result<_> {
                let file = files.path().join(name);
                fs::write(&file, bytes)?;
                let path = file
                    .as_os_str()
                    .encode_wide()
                    .chain(Some(0))
                    .collect::<Vec<_>>();
                let cursor = unsafe {
                    LoadImageW(
                        None,
                        PCWSTR(path.as_ptr()),
                        IMAGE_CURSOR,
                        size.0,
                        size.1,
                        LR_LOADFROMFILE,
                    )
                }?;
                Ok((role, Cursor(HCURSOR(cursor.0))))
            })
            .collect::<Result<Vec<_>>>()?;
        Ok(Self {
            cursors,
            _files: files,
        })
    }

    fn install(&mut self) -> Result<()> {
        for (role, cursor) in &mut self.cursors {
            cursor.install(*role).map_err(|error| {
                io::Error::other(format!("无法应用指针角色 {} · {error}", role.0))
            })?;
        }
        Ok(())
    }
}

struct Ownership(HANDLE);

impl Ownership {
    fn claim() -> Result<Self> {
        unsafe {
            let lock = CreateMutexW(None, false, w!("Local\\PrismGlassRustPointerTheme"))?;
            let held = WaitForSingleObject(lock, 0);
            if held == WAIT_OBJECT_0 || held == WAIT_ABANDONED {
                return Ok(Self(lock));
            }
            let error = io::Error::last_os_error();
            let _ = CloseHandle(lock);
            if held == WAIT_TIMEOUT {
                Err("另一个 PrismGlass 桌面正在管理此 Windows 会话的指针".into())
            } else {
                Err(error.into())
            }
        }
    }
}

impl Drop for Ownership {
    fn drop(&mut self) {
        unsafe {
            let _ = ReleaseMutex(self.0);
            let _ = CloseHandle(self.0);
        }
    }
}

struct Active {
    root: PathBuf,
    _lock: Ownership,
}

fn own_marker(marker: &Path) -> Result<bool> {
    match fs::metadata(marker) {
        Ok(metadata)
            if metadata.len() == SIGNATURE.len() as u64 && fs::read(marker)? == SIGNATURE =>
        {
            Ok(true)
        }
        Ok(_) => Err("指针恢复标记不属于此 Rust 桌面".into()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error.into()),
    }
}

#[derive(Default)]
pub(super) struct PointerSession {
    active: Option<Active>,
}

impl PointerSession {
    fn track(&mut self, root: &Path) -> Result<()> {
        if let Some(active) = &self.active {
            if root != active.root {
                return Err("指针归属的桌面数据目录已变化".into());
            }
            return Ok(());
        }
        let lock = Ownership::claim()?;
        let marker = root.join(MARKER);
        if !own_marker(&marker)? {
            let mut pending = tempfile::NamedTempFile::new_in(root)?;
            pending.write_all(SIGNATURE)?;
            pending.as_file().sync_all()?;
            pending
                .persist_noclobber(&marker)
                .map_err(|error| error.error)?;
        }
        self.active = Some(Active {
            root: root.to_owned(),
            _lock: lock,
        });
        Ok(())
    }

    pub(super) fn set(&mut self, root: &Path, theme: PointerTheme, scale: u16) -> Result<()> {
        if theme == PointerTheme::Windows {
            return self.recover(root);
        }
        // Stage every handle first. Cursor changes may be visible to all windows in the session.
        let mut theme = Loaded::new(theme, scale)?;
        self.track(root)?;
        if let Err(apply) = theme.install() {
            self.restore().map_err(|restore| {
                io::Error::other(format!("{apply}；恢复 Windows 指针失败 · {restore}"))
            })?;
            return Err(apply);
        }
        Ok(())
    }

    pub(super) fn recover(&mut self, root: &Path) -> Result<()> {
        if self.active.is_none() && !own_marker(&root.join(MARKER))? {
            return Ok(());
        }
        self.track(root)?;
        self.restore()
    }

    fn restore(&mut self) -> Result<()> {
        if let Some(active) = &self.active {
            unsafe {
                SystemParametersInfoW(
                    SPI_SETCURSORS,
                    0,
                    None,
                    SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
                )
            }?;
            match fs::remove_file(active.root.join(MARKER)) {
                Ok(()) => {}
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                Err(error) => return Err(error.into()),
            }
            self.active = None;
        }
        Ok(())
    }
}

impl Drop for PointerSession {
    fn drop(&mut self) {
        if let Err(error) = self.restore() {
            eprintln!("无法恢复 Windows 指针，保留活动标记 · {error}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn licensed_assets_load_all_pointer_roles_including_animations_without_applying() -> Result<()>
    {
        for theme in [
            PointerTheme::RoundedDark,
            PointerTheme::RoundedLight,
            PointerTheme::MacOs,
        ] {
            for scale in [75, 100, 150, 200] {
                let loaded = Loaded::new(theme, scale)?;
                assert_eq!(loaded.cursors.len(), 16);
                assert!(
                    loaded
                        .cursors
                        .iter()
                        .all(|(_, cursor)| !cursor.0.is_invalid())
                );
            }
        }
        assert!(Loaded::new(PointerTheme::RoundedDark, 201).is_err());
        Ok(())
    }

    #[test]
    fn windows_default_without_owned_marker_leaves_the_system_alone() -> Result<()> {
        let data = tempfile::tempdir()?;
        let mut session = PointerSession::default();
        session.set(data.path(), PointerTheme::Windows, 100)?;
        assert!(session.active.is_none());
        fs::write(data.path().join(MARKER), b"another application's marker")?;
        assert!(session.recover(data.path()).is_err());
        assert!(session.active.is_none());
        assert_eq!(
            fs::read(data.path().join(MARKER))?,
            b"another application's marker"
        );
        Ok(())
    }
}
