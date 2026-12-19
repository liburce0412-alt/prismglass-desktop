use std::{
    cell::RefCell,
    marker::PhantomData,
    path::{Path, PathBuf},
    rc::Rc,
};

use prismglass_shelf::file_drag::{self, Format, Payload};
use windows::Win32::{
    Foundation::{HWND, POINTL, RECT},
    UI::WindowsAndMessaging::{GetWindowRect, IsWindowVisible, WM_APP},
};

use crate::{Result, dock::Rect};

pub const BEGIN: u32 = WM_APP + 184;

pub struct Drop {
    pub dock: HWND,
    pub position: [f64; 2],
    pub shortcut: PathBuf,
}

struct Session {
    source: Payload,
    destination: Option<(HWND, [f64; 2])>,
}

thread_local! {
    static SESSION: RefCell<Option<Session>> = const { RefCell::new(None) };
}

// One native drag or WebView drag per Dock STA. A lease must be consumed or
// dropped on the thread that owns both the workspace and the drop targets.
struct Lease(PhantomData<Rc<()>>);

impl Lease {
    fn start(source: Payload) -> Result<Self> {
        SESSION.with_borrow_mut(|state| {
            if state.is_some() {
                return Err("已有应用正在拖放。".into());
            }
            *state = Some(Session {
                source,
                destination: None,
            });
            Ok(Self(PhantomData))
        })
    }

    fn destination(&self, shortcut: PathBuf) -> Option<Drop> {
        SESSION.with_borrow_mut(|state| {
            let session = state.as_mut()?;
            let (dock, position) = session.destination.take()?;
            Some(Drop {
                dock,
                position,
                shortcut,
            })
        })
    }
}

/// The bundled app center generates a fresh UUID for every drag. A text
/// payload carries no file authority. Only the Rust catalog supplies a path.
pub struct WebDrag(Lease);

impl WebDrag {
    pub fn start(token: &str) -> Result<Self> {
        let uuid = token.as_bytes();
        if uuid.len() != 36
            || uuid[14] != b'4'
            || !matches!(uuid[19], b'8' | b'9' | b'a' | b'b')
            || !uuid.iter().enumerate().all(|(index, byte)| match index {
                8 | 13 | 18 | 23 => *byte == b'-',
                _ => byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase(),
            })
        {
            return Err("无效的应用拖动标识。".into());
        }
        Lease::start(Payload::WebToken(token.to_owned())).map(Self)
    }

    pub fn accepted(&self, token: &str) -> bool {
        SESSION.with_borrow(|state| {
            state.as_ref().is_some_and(|session| {
                session.destination.is_some()
                    && matches!(&session.source, Payload::WebToken(expected) if expected == token)
            })
        })
    }

    pub fn finish(self, token: &str, shortcut: PathBuf) -> Option<Drop> {
        if !self.accepted(token) {
            return None;
        }
        self.0.destination(shortcut)
    }
}

impl std::ops::Drop for Lease {
    fn drop(&mut self) {
        SESSION.with_borrow_mut(|state| {
            state.take();
        });
    }
}

fn same_path(one: &Path, two: &Path) -> bool {
    one.to_string_lossy()
        .trim_start_matches(r"\\?\")
        .eq_ignore_ascii_case(two.to_string_lossy().trim_start_matches(r"\\?\"))
}

fn relative_position(hwnd: HWND, point: POINTL) -> Option<[f64; 2]> {
    let mut bounds = RECT::default();
    ((unsafe { IsWindowVisible(hwnd).as_bool() && GetWindowRect(hwnd, &mut bounds).is_ok() })
        && (bounds.left..bounds.right).contains(&point.x)
        && (bounds.top..bounds.bottom).contains(&point.y))
    .then(|| {
        [
            f64::from(point.x - bounds.left) / f64::from(bounds.right - bounds.left),
            f64::from(point.y - bounds.top) / f64::from(bounds.bottom - bounds.top),
        ]
    })
}

pub fn attach(dock: HWND) -> std::io::Result<file_drag::Target> {
    file_drag::Target::register_session(
        dock,
        || {
            SESSION.with_borrow(|state| {
                state.as_ref().map(|session| match &session.source {
                    Payload::File(_) => Format::File,
                    Payload::WebToken(_) => Format::WebToken,
                })
            })
        },
        move |payload, point, commit| {
            let Some(position) = relative_position(dock, point) else {
                return false;
            };
            SESSION.with_borrow_mut(|state| {
                let Some(session) = state.as_mut().filter(|session| {
                    session.destination.is_none()
                        && match (&session.source, payload) {
                            (Payload::File(shortcut), Payload::File(path)) => {
                                same_path(shortcut, path)
                            }
                            (Payload::WebToken(expected), Payload::WebToken(token)) => {
                                expected == token
                            }
                            _ => false,
                        }
                }) else {
                    return false;
                };
                if commit {
                    session.destination = Some((dock, position));
                }
                true
            })
        },
    )
}

pub fn drag(path: PathBuf) -> Result<Option<Drop>> {
    let _apartment = file_drag::Apartment::enter()?;
    let lease = Lease::start(Payload::File(path.clone()))?;
    if file_drag::copy(&path)? {
        return Ok(lease.destination(path));
    }
    Ok(None)
}

pub fn verify(
    target: &file_drag::Target,
    shortcut: PathBuf,
    layout: Rect,
    ui: [f64; 2],
) -> Result<Drop> {
    crate::host::require_isolated_desktop()?;
    verify_target(target, shortcut, layout, ui)
}

fn verify_target(
    target: &file_drag::Target,
    shortcut: PathBuf,
    layout: Rect,
    ui: [f64; 2],
) -> Result<Drop> {
    let mut bounds = RECT::default();
    unsafe {
        GetWindowRect(target.window(), &mut bounds)?;
    }
    let point = POINTL {
        x: (f64::from(bounds.left)
            + f64::from(bounds.right - bounds.left) * (ui[0] - layout.left) / layout.width())
        .round() as i32,
        y: (f64::from(bounds.top)
            + f64::from(bounds.bottom - bounds.top) * (ui[1] - layout.top) / layout.height())
        .round() as i32,
    };
    if relative_position(target.window(), point).is_none() {
        return Err(format!(
            "The mapped OLE point ({}, {}) is outside the live Dock HWND {bounds:?}.",
            point.x, point.y
        )
        .into());
    }
    println!(
        "Dock OLE coordinate mapping · native ({}, {}) in {bounds:?} · layout ({:.1}, {:.1})",
        point.x, point.y, ui[0], ui[1]
    );
    if target.verify_payload(&shortcut, point)? {
        return Err("The Dock accepted an unowned OLE drop.".into());
    }
    let token = "14f626a1-c2e3-4984-997b-fb0471a39104";
    let other = "14f626a1-c2e3-4984-997b-fb0471a39105";
    let outside = POINTL {
        x: bounds.right,
        y: point.y,
    };
    if target.verify_web_token(token, point, true)? {
        return Err("Dock accepted a web payload without a drag session.".into());
    }
    let canceled = WebDrag::start(token)?;
    if target.verify_web_token(other, point, true)?
        || target.verify_web_token(token, outside, true)?
        || target.verify_payload(&shortcut, point)?
        || !target.verify_web_token(token, point, false)?
        || canceled.finish(token, shortcut.clone()).is_some()
    {
        return Err("Dock did not distinguish a cancelled web drag from a drop.".into());
    }
    let web = WebDrag::start(other)?;
    if !target.verify_web_token(other, point, true)?
        || target.verify_web_token(other, point, true)?
        || web.accepted(token)
    {
        return Err("Dock did not enforce the one-use drag token.".into());
    }
    let received = web
        .finish(other, shortcut.clone())
        .ok_or("Dock lost a completed web drag.")?;
    if received.dock != target.window()
        || received.shortcut != shortcut
        || Some(received.position) != relative_position(target.window(), point)
    {
        return Err("Dock recorded the wrong web drag destination.".into());
    }
    println!(
        "Dock OLE web token · actual drop position verified · leave, stale token, outside point and replay rejected"
    );
    let lease = Lease::start(Payload::File(shortcut.clone()))?;
    if target.verify_web_token(token, point, true)? || !target.verify_payload(&shortcut, point)? {
        return Err("The registered Dock target declined its application shortcut.".into());
    }
    lease
        .destination(shortcut)
        .ok_or_else(|| "The Dock target did not record its live HWND and drop position.".into())
}

#[test]
fn isolated_dock_receives_only_current_web_drag_or_owned_native_file() -> Result<()> {
    use windows::{Win32::UI::WindowsAndMessaging::*, core::w};
    let _desktop = crate::addons::IsolatedDesktop::open()?;
    let _ole = file_drag::Apartment::enter()?;
    let dir = tempfile::tempdir()?;
    let shortcut = dir.path().join("应用入口.txt");
    std::fs::write(&shortcut, "应用拖动测试")?;
    assert!(WebDrag::start(shortcut.to_string_lossy().as_ref()).is_err());
    let hwnd = unsafe {
        CreateWindowExW(
            WS_EX_TOOLWINDOW,
            w!("STATIC"),
            w!("应用拖动测试"),
            WS_POPUP | WS_VISIBLE,
            80,
            120,
            320,
            84,
            None,
            None,
            None,
            None,
        )?
    };
    let target = attach(hwnd)?;
    let layout = Rect {
        left: 0.,
        top: 0.,
        right: 320.,
        bottom: 84.,
    };
    let result = verify_target(&target, shortcut.clone(), layout, [80., 42.]);
    drop(target);
    unsafe { DestroyWindow(hwnd)? };
    let delivered = result?;
    assert_eq!(delivered.dock, hwnd);
    assert_eq!(delivered.position, [0.25, 0.5]);
    assert_eq!(delivered.shortcut, shortcut);
    Ok(())
}
