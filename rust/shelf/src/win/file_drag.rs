use std::{
    cell::RefCell,
    io,
    marker::PhantomData,
    os::windows::ffi::OsStringExt,
    path::{Path, PathBuf},
    rc::Rc,
};

use windows::{
    Win32::{
        Foundation::{HWND, POINTL},
        System::{
            Com::{
                DVASPECT_CONTENT, FORMATETC, IDataObject, STGMEDIUM, STGMEDIUM_0, TYMED_HGLOBAL,
            },
            Memory::{
                GMEM_MOVEABLE, GMEM_ZEROINIT, GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock,
            },
            Ole::{
                CF_HDROP, CF_UNICODETEXT, DROPEFFECT, DROPEFFECT_COPY, DROPEFFECT_NONE,
                IDropTarget, IDropTarget_Impl, OleInitialize, OleUninitialize, RegisterDragDrop,
                ReleaseStgMedium, RevokeDragDrop,
            },
            SystemServices::MODIFIERKEYS_FLAGS,
        },
        UI::Shell::{DragQueryFileW, HDROP, SHCreateDataObject},
    },
    core::{Ref, implement},
};

use super::{gdi::other, shell};

pub struct Apartment(PhantomData<Rc<()>>);

impl Apartment {
    pub fn enter() -> io::Result<Self> {
        unsafe { OleInitialize(None) }.map_err(other)?;
        Ok(Self(PhantomData))
    }
}

impl Drop for Apartment {
    fn drop(&mut self) {
        unsafe {
            OleUninitialize();
        }
    }
}

pub fn copy(path: &Path) -> io::Result<bool> {
    shell::drag_copy(path)
}

fn format(id: u16) -> FORMATETC {
    FORMATETC {
        cfFormat: id,
        dwAspect: DVASPECT_CONTENT.0,
        lindex: -1,
        tymed: TYMED_HGLOBAL.0 as u32,
        ..Default::default()
    }
}

fn single_file(object: &IDataObject) -> Option<PathBuf> {
    let mut medium = unsafe { object.GetData(&format(CF_HDROP.0)) }.ok()?;
    let path = (|| unsafe {
        if medium.tymed != TYMED_HGLOBAL.0 as u32 {
            return None;
        }
        let drop = HDROP(medium.u.hGlobal.0);
        if DragQueryFileW(drop, u32::MAX, None) != 1 {
            return None;
        }
        let length = DragQueryFileW(drop, 0, None) as usize;
        if !(1..=32_767).contains(&length) {
            return None;
        }
        let mut text = vec![0u16; length + 1];
        (DragQueryFileW(drop, 0, Some(&mut text)) as usize == length)
            .then(|| PathBuf::from(std::ffi::OsString::from_wide(&text[..length])))
    })();
    unsafe {
        ReleaseStgMedium(&mut medium);
    }
    path
}

// CF_UNICODETEXT is never interpreted as a file. The workspace sends a short
// one-use identifier. The application list owns the actual shortcut path.
fn web_token(object: &IDataObject) -> Option<String> {
    let mut medium = unsafe { object.GetData(&format(CF_UNICODETEXT.0)) }.ok()?;
    let value = (|| unsafe {
        if medium.tymed != TYMED_HGLOBAL.0 as u32 {
            return None;
        }
        let handle = medium.u.hGlobal;
        let bytes = GlobalSize(handle);
        if !(4..=512).contains(&bytes) || bytes % 2 != 0 {
            return None;
        }
        let data = GlobalLock(handle).cast::<u16>();
        if data.is_null() {
            return None;
        }
        let string = std::slice::from_raw_parts(data, bytes / 2);
        let token = string
            .iter()
            .position(|&unit| unit == 0)
            .filter(|&len| len > 0 && string[len..].iter().all(|&unit| unit == 0))
            .and_then(|len| String::from_utf16(&string[..len]).ok());
        let _ = GlobalUnlock(handle);
        token
    })();
    unsafe { ReleaseStgMedium(&mut medium) };
    value
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    File,
    WebToken,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Payload {
    File(PathBuf),
    WebToken(String),
}

impl Format {
    fn read(self, object: &IDataObject) -> Option<Payload> {
        match self {
            Self::File => single_file(object).map(Payload::File),
            Self::WebToken => web_token(object).map(Payload::WebToken),
        }
    }
}

fn copy_offered(request: *mut DROPEFFECT) -> bool {
    unsafe { request.as_ref() }.is_some_and(|value| value.0 & DROPEFFECT_COPY.0 != 0)
}

fn update_effect(request: *mut DROPEFFECT, accepted: bool) {
    if let Some(value) = unsafe { request.as_mut() } {
        *value = if accepted {
            DROPEFFECT_COPY
        } else {
            DROPEFFECT_NONE
        };
    }
}

type Accept = dyn Fn(&Payload, POINTL, bool) -> bool;

#[implement(IDropTarget)]
struct Receiver {
    active: Box<dyn Fn() -> Option<Format>>,
    accept: Box<Accept>,
    during: RefCell<Option<Payload>>,
}

impl IDropTarget_Impl for Receiver_Impl {
    fn DragEnter(
        &self,
        object: Ref<'_, IDataObject>,
        _: MODIFIERKEYS_FLAGS,
        point: &POINTL,
        request: *mut DROPEFFECT,
    ) -> windows::core::Result<()> {
        self.during.borrow_mut().take();
        let payload = (self.active)()
            .filter(|_| copy_offered(request))
            .and_then(|format| format.read(object.as_ref()?))
            .filter(|payload| (self.accept)(payload, *point, false));
        let accepted = payload.is_some();
        *self.during.borrow_mut() = payload;
        update_effect(request, accepted);
        Ok(())
    }

    fn DragOver(
        &self,
        _: MODIFIERKEYS_FLAGS,
        point: &POINTL,
        request: *mut DROPEFFECT,
    ) -> windows::core::Result<()> {
        let accepted = (self.active)().is_some()
            && copy_offered(request)
            && self
                .during
                .borrow()
                .as_ref()
                .is_some_and(|payload| (self.accept)(payload, *point, false));
        update_effect(request, accepted);
        Ok(())
    }

    fn DragLeave(&self) -> windows::core::Result<()> {
        self.during.borrow_mut().take();
        Ok(())
    }

    fn Drop(
        &self,
        object: Ref<'_, IDataObject>,
        _: MODIFIERKEYS_FLAGS,
        point: &POINTL,
        request: *mut DROPEFFECT,
    ) -> windows::core::Result<()> {
        let entered = self.during.borrow_mut().take();
        let accepted = (self.active)()
            .filter(|_| copy_offered(request) && entered.is_some())
            .and_then(|format| format.read(object.as_ref()?))
            .filter(|payload| Some(payload) == entered.as_ref())
            .is_some_and(|payload| (self.accept)(&payload, *point, true));
        update_effect(request, accepted);
        Ok(())
    }
}

pub struct Target {
    hwnd: HWND,
    receiver: IDropTarget,
}

impl Target {
    pub fn register(
        hwnd: HWND,
        active: impl Fn() -> bool + 'static,
        accept: impl Fn(&Path, POINTL, bool) -> bool + 'static,
    ) -> io::Result<Self> {
        Self::register_session(
            hwnd,
            move || active().then_some(Format::File),
            move |payload, point, commit| matches!(payload, Payload::File(path) if accept(path, point, commit)),
        )
    }

    pub fn register_session(
        hwnd: HWND,
        active: impl Fn() -> Option<Format> + 'static,
        accept: impl Fn(&Payload, POINTL, bool) -> bool + 'static,
    ) -> io::Result<Self> {
        let receiver = Receiver {
            active: Box::new(active),
            accept: Box::new(accept),
            during: RefCell::new(None),
        }
        .into();
        unsafe { RegisterDragDrop(hwnd, &receiver) }.map_err(other)?;
        Ok(Self { hwnd, receiver })
    }

    pub fn verify_payload(&self, path: &Path, point: POINTL) -> io::Result<bool> {
        let object = shell::file_data(path)?;
        let actual = single_file(&object).ok_or_else(|| {
            io::Error::other(
                "The Shell did not expose one CF_HDROP file for its shortcut data object.",
            )
        })?;
        let canonical = |value: &Path| {
            value
                .to_string_lossy()
                .trim_start_matches(r"\\?\")
                .to_lowercase()
        };
        if canonical(&actual) != canonical(path) {
            return Err(io::Error::other(format!(
                "The Shell CF_HDROP produced a different file: {:?}",
                actual.file_name()
            )));
        }
        self.verify_object(&object, point, true)
    }

    /// Exercises the registered OLE target on a fixture without changing the
    /// Windows clipboard or injecting input.
    pub fn verify_web_token(&self, token: &str, point: POINTL, commit: bool) -> io::Result<bool> {
        let object: IDataObject = unsafe { SHCreateDataObject(None, None, None) }.map_err(other)?;
        let data = shell::wide(token);
        let bytes = std::mem::size_of_val(data.as_slice());
        unsafe {
            let handle = GlobalAlloc(GMEM_MOVEABLE | GMEM_ZEROINIT, bytes).map_err(other)?;
            let mut medium = STGMEDIUM {
                tymed: TYMED_HGLOBAL.0 as u32,
                u: STGMEDIUM_0 { hGlobal: handle },
                ..Default::default()
            };
            let address = GlobalLock(handle).cast::<u16>();
            if address.is_null() {
                let error = io::Error::last_os_error();
                ReleaseStgMedium(&mut medium);
                return Err(error);
            }
            address.copy_from_nonoverlapping(data.as_ptr(), data.len());
            let _ = GlobalUnlock(handle);
            if let Err(error) = object.SetData(&format(CF_UNICODETEXT.0), &medium, true) {
                ReleaseStgMedium(&mut medium);
                return Err(other(error));
            }
        }
        self.verify_object(&object, point, commit)
    }

    fn verify_object(&self, object: &IDataObject, point: POINTL, commit: bool) -> io::Result<bool> {
        unsafe {
            let mut effect = DROPEFFECT_COPY;
            self.receiver
                .DragEnter(object, MODIFIERKEYS_FLAGS(0), point, &mut effect)
                .map_err(other)?;
            if effect != DROPEFFECT_COPY {
                self.receiver.DragLeave().map_err(other)?;
                return Ok(false);
            }
            self.receiver
                .DragOver(MODIFIERKEYS_FLAGS(0), point, &mut effect)
                .map_err(other)?;
            if !commit || effect != DROPEFFECT_COPY {
                self.receiver.DragLeave().map_err(other)?;
                return Ok(effect == DROPEFFECT_COPY);
            }
            self.receiver
                .Drop(object, MODIFIERKEYS_FLAGS(0), point, &mut effect)
                .map_err(other)?;
            Ok(effect == DROPEFFECT_COPY)
        }
    }

    pub fn window(&self) -> HWND {
        self.hwnd
    }
}

impl Drop for Target {
    fn drop(&mut self) {
        unsafe {
            let _ = RevokeDragDrop(self.hwnd);
        }
    }
}
