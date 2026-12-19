#[cfg(windows)]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    receiver::run()
}

#[cfg(not(windows))]
fn main() {
    eprintln!("The native drag receiver requires Windows.");
}

#[cfg(windows)]
mod receiver {
    use std::{
        cell::Cell,
        env, fs,
        io::Write,
        os::windows::ffi::OsStringExt,
        path::{Path, PathBuf},
        sync::Mutex,
    };

    use serde_json::json;
    use windows::{
        Win32::{
            Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, POINTL, WPARAM},
            Graphics::Gdi::{COLOR_WINDOW, GetSysColorBrush},
            System::{
                Com::{DVASPECT_CONTENT, FORMATETC, IDataObject, TYMED_HGLOBAL},
                LibraryLoader::GetModuleHandleW,
                Ole::{
                    CF_HDROP, DROPEFFECT, DROPEFFECT_COPY, DROPEFFECT_NONE, IDropTarget,
                    IDropTarget_Impl, OleInitialize, OleUninitialize, RegisterDragDrop,
                    ReleaseStgMedium, RevokeDragDrop,
                },
                SystemServices::MODIFIERKEYS_FLAGS,
            },
            UI::{
                HiDpi::{
                    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetDpiForWindow,
                    SetThreadDpiAwarenessContext,
                },
                Shell::{DragQueryFileW, HDROP},
                WindowsAndMessaging::*,
            },
        },
        core::{Ref, implement, w},
    };

    #[implement(IDropTarget)]
    struct Receiver {
        expected: PathBuf,
        matches: Cell<bool>,
        log: Mutex<fs::File>,
    }

    fn path(object: Ref<'_, IDataObject>) -> Option<PathBuf> {
        let data = object.as_ref()?;
        let request = FORMATETC {
            cfFormat: CF_HDROP.0,
            dwAspect: DVASPECT_CONTENT.0 as u32,
            lindex: -1,
            tymed: TYMED_HGLOBAL.0 as u32,
            ..Default::default()
        };
        let mut medium = unsafe { data.GetData(&request) }.ok()?;
        let result = (|| unsafe {
            if medium.tymed != TYMED_HGLOBAL.0 as u32 {
                return None;
            }
            let drop = HDROP(medium.u.hGlobal.0);
            if DragQueryFileW(drop, u32::MAX, None) != 1 {
                return None;
            }
            let len = DragQueryFileW(drop, 0, None) as usize;
            if !(1..=32_767).contains(&len) {
                return None;
            }
            let mut wide = vec![0; len + 1];
            if DragQueryFileW(drop, 0, Some(&mut wide)) as usize != len {
                return None;
            }
            Some(PathBuf::from(std::ffi::OsString::from_wide(&wide[..len])))
        })();
        unsafe { ReleaseStgMedium(&mut medium) };
        result
    }

    fn effect(request: *mut DROPEFFECT, accepted: bool) -> bool {
        let Some(value) = (unsafe { request.as_mut() }) else {
            return false;
        };
        let copy = accepted && value.0 & DROPEFFECT_COPY.0 != 0;
        *value = if copy {
            DROPEFFECT_COPY
        } else {
            DROPEFFECT_NONE
        };
        copy
    }

    impl Receiver {
        fn record(&self, value: serde_json::Value) {
            if let Ok(mut log) = self.log.lock() {
                let _ = writeln!(log, "{value}");
                let _ = log.flush();
            }
        }
    }

    impl IDropTarget_Impl for Receiver_Impl {
        fn DragEnter(
            &self,
            object: Ref<'_, IDataObject>,
            _: MODIFIERKEYS_FLAGS,
            point: &POINTL,
            requested: *mut DROPEFFECT,
        ) -> windows::core::Result<()> {
            let matched = path(object).is_some_and(|path| path == self.expected);
            self.matches.set(matched);
            let accepted = effect(requested, matched);
            self.record(json!({"event":"enter", "accepted":accepted, "x":point.x, "y":point.y}));
            Ok(())
        }

        fn DragOver(
            &self,
            _: MODIFIERKEYS_FLAGS,
            _: &POINTL,
            requested: *mut DROPEFFECT,
        ) -> windows::core::Result<()> {
            effect(requested, self.matches.get());
            Ok(())
        }

        fn DragLeave(&self) -> windows::core::Result<()> {
            self.matches.set(false);
            self.record(json!({"event":"leave"}));
            Ok(())
        }

        fn Drop(
            &self,
            object: Ref<'_, IDataObject>,
            _: MODIFIERKEYS_FLAGS,
            point: &POINTL,
            requested: *mut DROPEFFECT,
        ) -> windows::core::Result<()> {
            self.matches.set(false);
            let item = path(object).filter(|path| *path == self.expected);
            let accepted = effect(requested, item.is_some());
            self.record(
                json!({"event":"drop", "accepted":accepted, "x":point.x, "y":point.y, "path":item}),
            );
            Ok(())
        }
    }

    unsafe extern "system" fn procedure(
        hwnd: HWND,
        message: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        match message {
            WM_CLOSE => {
                let _ = unsafe { RevokeDragDrop(hwnd) };
                let _ = unsafe { DestroyWindow(hwnd) };
                LRESULT(0)
            }
            WM_DESTROY => {
                unsafe { PostQuitMessage(0) };
                LRESULT(0)
            }
            _ => unsafe { DefWindowProcW(hwnd, message, wparam, lparam) },
        }
    }

    pub(super) fn run() -> Result<(), Box<dyn std::error::Error>> {
        let args: Vec<_> = env::args_os().skip(1).collect();
        let [log, expected, x, y] = args.as_slice() else {
            return Err(
                "用法：shelf-drop-receiver <新 NDJSON 文件> <生成 PNG 路径> <x> <y>".into(),
            );
        };
        let expected = PathBuf::from(expected);
        if !expected.is_absolute()
            || expected.extension().and_then(|value| value.to_str()) != Some("png")
            || !expected.is_file()
            || !Path::new(log).is_absolute()
        {
            return Err("请指定隔离目录下的绝对路径与生成的 PNG 文件".into());
        }
        let x = x.to_string_lossy().parse::<i32>()?;
        let y = y.to_string_lossy().parse::<i32>()?;
        let mut log = fs::File::options().write(true).create_new(true).open(log)?;
        unsafe {
            OleInitialize(None)?;
            let _ = SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
            let instance = HINSTANCE(GetModuleHandleW(None)?.0);
            let class = WNDCLASSW {
                hInstance: instance,
                lpfnWndProc: Some(procedure),
                hCursor: LoadCursorW(None, IDC_ARROW)?,
                lpszClassName: w!("PrismGlassIndependentDropReceiver"),
                hbrBackground: GetSysColorBrush(COLOR_WINDOW),
                ..Default::default()
            };
            if RegisterClassW(&class) == 0 {
                return Err(std::io::Error::last_os_error().into());
            }
            let hwnd = CreateWindowExW(
                WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
                class.lpszClassName,
                w!("PrismGlass 独立拖放验收"),
                WS_OVERLAPPEDWINDOW,
                x,
                y,
                350,
                270,
                None,
                None,
                Some(instance),
                None,
            )?;
            CreateWindowExW(
                WINDOW_EX_STYLE(0),
                w!("STATIC"),
                w!("接收本轮生成的 PNG"),
                WS_CHILD | WS_VISIBLE,
                19,
                23,
                280,
                34,
                Some(hwnd),
                None,
                Some(instance),
                None,
            )?;
            let target: IDropTarget = Receiver {
                expected,
                matches: Cell::new(false),
                log: Mutex::new(log.try_clone()?),
            }
            .into();
            RegisterDragDrop(hwnd, &target)?;
            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            writeln!(
                log,
                "{}",
                json!({"event":"ready", "hwnd":hwnd.0 as isize, "dpi":GetDpiForWindow(hwnd), "pid":std::process::id()})
            )?;
            log.flush()?;
            let mut msg = MSG::default();
            while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            drop(target);
            OleUninitialize();
        }
        Ok(())
    }
}
