use std::{
    ffi::OsString,
    io,
    os::windows::ffi::{OsStrExt, OsStringExt},
    path::{Path, PathBuf},
};

use windows::{
    Win32::{
        Foundation::{
            DRAGDROP_S_CANCEL, DRAGDROP_S_DROP, DRAGDROP_S_USEDEFAULTCURSORS, GlobalFree, HANDLE,
            HWND,
        },
        Graphics::Gdi::{BI_RGB, BITMAPINFOHEADER, HBITMAP},
        System::{
            Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, IDataObject},
            DataExchange::{
                CloseClipboard, EmptyClipboard, GetClipboardData, IsClipboardFormatAvailable,
                OpenClipboard, SetClipboardData,
            },
            Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock},
            Ole::{
                CF_BITMAP, CF_DIB, DROPEFFECT, DROPEFFECT_COPY, DoDragDrop, IDropSource,
                IDropSource_Impl,
            },
            SystemServices::{MK_LBUTTON, MODIFIERKEYS_FLAGS},
        },
        UI::{
            Controls::Dialogs::{
                GetOpenFileNameW, OFN_FILEMUSTEXIST, OFN_NOCHANGEDIR, OFN_PATHMUSTEXIST,
                OPENFILENAMEW,
            },
            Shell::{
                BHID_DataObject, DragFinish, DragQueryFileW, FOF_NOCONFIRMATION, FOF_NOERRORUI,
                FOF_NORECURSION, FOFX_ADDUNDORECORD, FOFX_RECYCLEONDELETE, FileOperation, HDROP,
                IFileOperation, IShellItem, SHCreateItemFromParsingName, ShellExecuteW,
            },
            WindowsAndMessaging::SW_SHOWNORMAL,
        },
    },
    core::{BOOL, HRESULT, PCWSTR, PWSTR, implement, w},
};

use super::gdi::{self, other};
use crate::Image;

pub(super) fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

fn path_wide(path: &Path) -> Vec<u16> {
    let value = path.as_os_str().encode_wide().collect::<Vec<_>>();
    // The Shell accepts ordinary local drive paths. Canonicalized paths used by Rust may include a verbatim prefix.
    let value = if value.get(5) == Some(&(b':' as u16)) && value.starts_with(&[92, 92, 63, 92]) {
        &value[4..]
    } else {
        &value
    };
    value.iter().copied().chain([0]).collect()
}

pub(super) fn open(hwnd: HWND, path: &Path) -> io::Result<()> {
    let file = path_wide(path);
    launch(hwnd, PCWSTR(file.as_ptr()))
}

pub(super) fn snipping_tool(hwnd: HWND) -> io::Result<()> {
    launch(hwnd, w!("ms-screenclip:"))
}

fn launch(hwnd: HWND, target: PCWSTR) -> io::Result<()> {
    let result = unsafe {
        ShellExecuteW(
            Some(hwnd),
            w!("open"),
            target,
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        )
    };
    if result.0 as isize > 32 {
        Ok(())
    } else {
        Err(io::Error::other("Windows 无法打开该文件或截图工具"))
    }
}

pub(super) fn pick_file(hwnd: HWND) -> Option<PathBuf> {
    let mut name = vec![0u16; 32768];
    let mut file = OPENFILENAMEW {
        lStructSize: std::mem::size_of::<OPENFILENAMEW>() as u32,
        hwndOwner: hwnd,
        lpstrFilter: w!("PNG 图片\0*.png\0"),
        lpstrFile: PWSTR(name.as_mut_ptr()),
        nMaxFile: name.len() as u32,
        lpstrTitle: w!("打开截图"),
        Flags: OFN_FILEMUSTEXIST | OFN_PATHMUSTEXIST | OFN_NOCHANGEDIR,
        ..Default::default()
    };
    if !unsafe { GetOpenFileNameW(&mut file) }.as_bool() {
        return None;
    }
    let end = name.iter().position(|value| *value == 0)?;
    Some(PathBuf::from(OsString::from_wide(&name[..end])))
}

pub(super) fn dropped_path(drop: HDROP) -> Option<PathBuf> {
    unsafe {
        let size = DragQueryFileW(drop, 0, None) as usize;
        let path = if size == 0 || size > 32768 {
            None
        } else {
            let mut info = vec![0u16; size + 1];
            (DragQueryFileW(drop, 0, Some(&mut info)) as usize == size)
                .then(|| PathBuf::from(OsString::from_wide(&info[..size])))
        };
        DragFinish(drop);
        path
    }
}

fn item(path: &Path) -> io::Result<IShellItem> {
    let path = path_wide(path);
    unsafe { SHCreateItemFromParsingName(PCWSTR(path.as_ptr()), None) }.map_err(other)
}

pub(super) fn recycle(hwnd: HWND, path: &Path) -> io::Result<()> {
    use std::os::windows::fs::MetadataExt;
    let meta = std::fs::symlink_metadata(path)?;
    if !meta.is_file() || meta.file_attributes() & 0x400 != 0 {
        return Err(io::Error::other("只回收普通截图文件"));
    }
    let image = item(path)?;
    unsafe {
        let operation: IFileOperation =
            CoCreateInstance(&FileOperation, None, CLSCTX_INPROC_SERVER).map_err(other)?;
        operation.SetOwnerWindow(hwnd).map_err(other)?;
        operation
            .SetOperationFlags(
                FOFX_RECYCLEONDELETE
                    | FOFX_ADDUNDORECORD
                    | FOF_NORECURSION
                    | FOF_NOCONFIRMATION
                    | FOF_NOERRORUI,
            )
            .map_err(other)?;
        operation.DeleteItem(&image, None).map_err(other)?;
        operation.PerformOperations().map_err(other)?;
        if operation
            .GetAnyOperationsAborted()
            .map_err(other)?
            .as_bool()
            || path.try_exists()?
        {
            return Err(io::Error::other("Windows 未将图片移入回收站"));
        }
    }
    Ok(())
}

#[implement(IDropSource)]
struct CopyFromShelf;

impl IDropSource_Impl for CopyFromShelf_Impl {
    fn QueryContinueDrag(&self, escape: BOOL, key_state: MODIFIERKEYS_FLAGS) -> HRESULT {
        if escape.as_bool() {
            DRAGDROP_S_CANCEL
        } else if key_state.0 & MK_LBUTTON.0 == 0 {
            DRAGDROP_S_DROP
        } else {
            HRESULT(0)
        }
    }

    fn GiveFeedback(&self, _effect: DROPEFFECT) -> HRESULT {
        DRAGDROP_S_USEDEFAULTCURSORS
    }
}

pub(super) fn drag_copy(path: &Path) -> io::Result<bool> {
    let object = file_data(path)?;
    let source: IDropSource = CopyFromShelf.into();
    let mut effect = DROPEFFECT::default();
    let result = unsafe { DoDragDrop(&object, &source, DROPEFFECT_COPY, &mut effect) };
    result.ok().map_err(other)?;
    Ok(result == DRAGDROP_S_DROP && effect == DROPEFFECT_COPY)
}

pub(super) fn file_data(path: &Path) -> io::Result<IDataObject> {
    unsafe { item(path)?.BindToHandler(None, &BHID_DataObject) }.map_err(other)
}

struct Clipboard;
impl Clipboard {
    fn open(hwnd: HWND) -> io::Result<Self> {
        unsafe { OpenClipboard(Some(hwnd)) }.map_err(other)?;
        Ok(Self)
    }
}
impl Drop for Clipboard {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseClipboard();
        }
    }
}

pub(super) fn paste(hwnd: HWND) -> io::Result<Option<Image>> {
    let _clipboard = Clipboard::open(hwnd)?;
    if unsafe { IsClipboardFormatAvailable(CF_BITMAP.0 as u32) }.is_err() {
        return Ok(None);
    }
    let bitmap = unsafe { GetClipboardData(CF_BITMAP.0 as u32) }.map_err(other)?;
    gdi::clipboard_bitmap(HBITMAP(bitmap.0)).map(Some)
}

pub(super) fn copy(hwnd: HWND, image: &Image) -> io::Result<()> {
    let (width, height) = image.dimensions();
    let info = BITMAPINFOHEADER {
        biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
        biWidth: width as i32,
        biHeight: -(height as i32),
        biPlanes: 1,
        biBitCount: 32,
        biCompression: BI_RGB.0,
        ..Default::default()
    };
    let _clipboard = Clipboard::open(hwnd)?;
    // SAFETY: the allocated movable global memory contains the DIB header followed by exactly width * height BGRA bytes.
    unsafe {
        let mem =
            GlobalAlloc(GMEM_MOVEABLE, info.biSize as usize + image.rgba().len()).map_err(other)?;
        let bytes = GlobalLock(mem).cast::<u8>();
        if bytes.is_null() {
            let _ = GlobalFree(Some(mem));
            return Err(io::Error::last_os_error());
        }
        bytes.cast::<BITMAPINFOHEADER>().write(info);
        let dest =
            std::slice::from_raw_parts_mut(bytes.add(info.biSize as usize), image.rgba().len());
        for (to, from) in dest.chunks_exact_mut(4).zip(image.rgba().chunks_exact(4)) {
            to.copy_from_slice(&[from[2], from[1], from[0], 0]);
        }
        let _ = GlobalUnlock(mem);
        if let Err(error) =
            EmptyClipboard().and_then(|_| SetClipboardData(CF_DIB.0 as u32, Some(HANDLE(mem.0))))
        {
            let _ = GlobalFree(Some(mem));
            return Err(other(error));
        }
    }
    Ok(())
}
