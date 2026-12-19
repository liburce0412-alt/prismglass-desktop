//! The workspace renders the project's bundled HTML, CSS and WebGL in WebView2.
//! The host resolves all application IDs and owns persistence and OS actions.
use crate::Result;
use serde_json::Value;
use std::{
    cell::{Cell, RefCell},
    collections::{HashMap, VecDeque},
    path::Path,
    rc::Rc,
};
use webview2_com::{Microsoft::Web::WebView2::Win32::*, *};
use windows::{
    Win32::{
        Foundation::{E_FAIL, HINSTANCE, HWND, LPARAM, LRESULT, RECT, WPARAM},
        Graphics::Gdi::{BLACK_BRUSH, ClientToScreen, GetStockObject, HBRUSH},
        System::LibraryLoader::GetModuleHandleW,
        UI::{HiDpi::GetDpiForWindow, Shell::SHCreateMemStream, WindowsAndMessaging::*},
    },
    core::{HSTRING, Interface, PCWSTR, PWSTR, w},
};

pub(in crate::host) const ORIGIN: &str = "https://prism-workspace.local/";
const WORKSPACE: &str = "workspace.html";
const CLASS: PCWSTR = w!("PrismGlassRustWorkspace");
pub const MESSAGE: u32 = WM_APP + 94;

pub(crate) fn bundled(name: &str) -> Option<&'static [u8]> {
    include!(concat!(env!("OUT_DIR"), "/workspace-assets.rs"))
}

#[cfg(target_env = "gnu")]
pub(crate) struct Loader {
    module: windows::Win32::Foundation::HMODULE,
    _folder: tempfile::TempDir,
}

#[cfg(target_env = "gnu")]
impl Loader {
    pub(crate) fn open() -> Result<Self> {
        use windows::Win32::System::LibraryLoader::*;
        let folder = tempfile::Builder::new()
            .prefix("prism-workspace-")
            .tempdir()?;
        let path = folder.path().join("WebView2Loader.dll");
        std::fs::write(
            &path,
            include_bytes!(concat!(env!("OUT_DIR"), "/WebView2Loader.dll")),
        )?;
        let module = unsafe {
            LoadLibraryExW(
                &HSTRING::from(path.as_os_str()),
                None,
                LOAD_LIBRARY_SEARCH_SYSTEM32,
            )?
        };
        Ok(Self {
            module,
            _folder: folder,
        })
    }

    pub(crate) fn start(
        &self,
        profile: &HSTRING,
        callback: &ICoreWebView2CreateCoreWebView2EnvironmentCompletedHandler,
    ) -> Result<()> {
        use std::ffi::c_void;
        use windows::{
            Win32::System::LibraryLoader::GetProcAddress,
            core::{HRESULT, s},
        };
        type Create =
            unsafe extern "system" fn(PCWSTR, PCWSTR, *mut c_void, *mut c_void) -> HRESULT;
        unsafe {
            let proc = GetProcAddress(self.module, s!("CreateCoreWebView2EnvironmentWithOptions"))
                .ok_or("WebView2 loader entry point unavailable")?;
            let create = std::mem::transmute::<unsafe extern "system" fn() -> isize, Create>(proc);
            create(
                PCWSTR::null(),
                PCWSTR(profile.as_ptr()),
                std::ptr::null_mut(),
                callback.as_raw(),
            )
            .ok()?;
        }
        Ok(())
    }
}

#[cfg(target_env = "gnu")]
impl Drop for Loader {
    fn drop(&mut self) {
        unsafe {
            let _ = windows::Win32::Foundation::FreeLibrary(self.module);
        }
    }
}

pub struct Browser {
    pub hwnd: HWND,
    owner: HWND,
    message: u32,
    page: &'static str,
    gallery: Option<std::path::PathBuf>,
    owns_window: Cell<bool>,
    placing: Cell<bool>,
    controller: RefCell<Option<ICoreWebView2Controller>>,
    dpi: Cell<u32>,
    pub resources: RefCell<HashMap<String, Vec<u8>>>,
    pub messages: RefCell<VecDeque<String>>,
    pub ready: Cell<bool>,
    pub painted: Cell<bool>,
    #[cfg(target_env = "gnu")]
    loader: Loader,
}

impl Browser {
    pub fn create(owner: HWND, root: &Path) -> Result<Rc<Self>> {
        unsafe {
            let instance = HINSTANCE(GetModuleHandleW(None)?.0);
            if GetClassInfoW(Some(instance), CLASS, &mut WNDCLASSW::default()).is_err()
                && RegisterClassW(&WNDCLASSW {
                    lpfnWndProc: Some(window_proc),
                    hInstance: instance,
                    lpszClassName: CLASS,
                    hCursor: LoadCursorW(None, IDC_ARROW)?,
                    hbrBackground: HBRUSH(GetStockObject(BLACK_BRUSH).0),
                    ..Default::default()
                }) == 0
            {
                return Err(windows::core::Error::from_win32().into());
            }
            let hwnd = CreateWindowExW(
                WS_EX_APPWINDOW | WS_EX_LAYERED | WS_EX_TRANSPARENT,
                CLASS,
                w!("PrismGlass · 应用与设置"),
                WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN,
                0,
                0,
                1000,
                720,
                Some(owner),
                None,
                Some(instance),
                None,
            )?;
            let state = match Self::start(hwnd, owner, MESSAGE, root, WORKSPACE) {
                Ok(state) => state,
                Err(error) => {
                    let _ = DestroyWindow(hwnd);
                    return Err(error);
                }
            };
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, Rc::as_ptr(&state) as isize);
            SetLayeredWindowAttributes(
                hwnd,
                windows::Win32::Foundation::COLORREF(0),
                0,
                LWA_ALPHA,
            )?;
            prismglass_display::chrome::attach_web(hwnd)?;
            Ok(state)
        }
    }

    /// A borrowed host keeps its window procedure and owns its HWND. The
    /// controller must be closed before the host tears the window down.
    pub(crate) fn attach(
        hwnd: HWND,
        event_owner: HWND,
        message: u32,
        root: &Path,
        page: &'static str,
    ) -> Result<Rc<Self>> {
        if !matches!(page, "index.html" | "sidedock.html" | "shelf.html") {
            return Err("未知的桌面组件页面".into());
        }
        Self::start(hwnd, event_owner, message, root, page)
    }

    fn start(
        hwnd: HWND,
        owner: HWND,
        message: u32,
        root: &Path,
        page: &'static str,
    ) -> Result<Rc<Self>> {
        let profile = HSTRING::from(root.join("workspace-runtime").as_os_str());
        let state = Rc::new(Self {
            hwnd,
            owner,
            page,
            message,
            owns_window: Cell::new(false),
            placing: Cell::new(false),
            gallery: (page == "sidedock.html").then(|| root.join("collection")),
            controller: RefCell::default(),
            resources: RefCell::default(),
            dpi: Cell::new(0),
            messages: RefCell::default(),
            ready: Cell::new(false),
            painted: Cell::new(false),
            #[cfg(target_env = "gnu")]
            loader: Loader::open()?,
        });
        // Ownership passes to Browser only after synchronous initialisation.
        {
            let weak = Rc::downgrade(&state);
            let complete =
                CreateCoreWebView2EnvironmentCompletedHandler::create(Box::new(move |hr, env| {
                    let Some(state) = weak.upgrade() else {
                        return Ok(());
                    };
                    let result = hr
                        .and_then(|_| env.ok_or_else(|| E_FAIL.into()))
                        .and_then(|env| state.create_controller(env));
                    if let Err(error) = result {
                        state.notify(format!("error:{error}"));
                    }
                    Ok(())
                }));
            #[cfg(target_env = "gnu")]
            state.loader.start(&profile, &complete)?;
            #[cfg(not(target_env = "gnu"))]
            unsafe {
                CreateCoreWebView2EnvironmentWithOptions(
                    PCWSTR::null(),
                    &profile,
                    None,
                    &complete,
                )?;
            }
        }
        if page == WORKSPACE {
            state.owns_window.set(true);
        }
        Ok(state)
    }

    fn create_controller(
        self: &Rc<Self>,
        env: ICoreWebView2Environment,
    ) -> windows::core::Result<()> {
        let weak = Rc::downgrade(self);
        let factory = env.clone();
        let complete = CreateCoreWebView2ControllerCompletedHandler::create(Box::new(
            move |hr, controller| {
                let Some(state) = weak.upgrade() else {
                    return Ok(());
                };
                let result = hr
                    .and_then(|_| controller.ok_or_else(|| E_FAIL.into()))
                    .and_then(|controller| state.connect(factory, controller));
                if let Err(error) = result {
                    state.notify(format!("error:{error}"));
                }
                Ok(())
            },
        ));
        unsafe { env.CreateCoreWebView2Controller(self.hwnd, &complete) }
    }

    fn connect(
        self: &Rc<Self>,
        env: ICoreWebView2Environment,
        controller: ICoreWebView2Controller,
    ) -> windows::core::Result<()> {
        unsafe {
            let view = controller.CoreWebView2()?;
            let settings = view.Settings()?;
            settings.SetAreDevToolsEnabled(false)?;
            settings.SetAreDefaultContextMenusEnabled(false)?;
            settings.SetIsZoomControlEnabled(false)?;
            settings.SetIsStatusBarEnabled(false)?;
            if self.page != WORKSPACE {
                controller
                    .cast::<ICoreWebView2Controller2>()?
                    .SetDefaultBackgroundColor(COREWEBVIEW2_COLOR::default())?;
            }
            if let Ok(options) = settings.cast::<ICoreWebView2Settings9>() {
                options.SetIsNonClientRegionSupportEnabled(true)?;
            }
            // The approved WorkspacePlacement uses physical pixels, even on
            // mixed-DPI screens. Keep the browser and the wallpaper in that space.
            let scale = controller.cast::<ICoreWebView2Controller3>()?;
            scale.SetShouldDetectMonitorScaleChanges(false)?;
            let mut token = 0;
            view.AddWebResourceRequestedFilter(w!("*"), COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL)?;
            let weak = Rc::downgrade(self);
            view.add_WebResourceRequested(&WebResourceRequestedEventHandler::create(Box::new(move |_, args| {
                let (Some(this), Some(args)) = (weak.upgrade(), args) else { return Ok(()) };
                let mut uri = PWSTR::null();
                args.Request()?.Uri(&mut uri)?;
                let url = CoTaskMemPWSTR::from(uri).to_string();
                let name = url.strip_prefix(ORIGIN).unwrap_or("").split('?').next().unwrap_or("");
                let runtime = this.resources.borrow();
                let photo=this.gallery.as_deref().and_then(|path|crate::host::sidebars::photo_resource(path,name));
                let data = runtime.get(name).map(Vec::as_slice).or_else(|| bundled(name)).or(photo.as_deref());
                let content_type = match name.rsplit('.').next() {
                    Some("html") => "text/html; charset=utf-8",
                    Some("js") => "text/javascript; charset=utf-8",
                    Some("css") => "text/css; charset=utf-8",
                    Some("png") => "image/png",
                    Some("jpg"|"jpeg") => "image/jpeg",
                    Some("webp") => "image/webp",
                    Some("svg") => "image/svg+xml",
                    _ => "application/octet-stream",
                };
                let headers = HSTRING::from(format!(
                    "Content-Type: {content_type}\r\nCache-Control: no-store\r\nX-Content-Type-Options: nosniff\r\nContent-Security-Policy: default-src 'self'; img-src 'self' data: blob:; style-src 'self' 'unsafe-inline'; connect-src 'none'; object-src 'none'; base-uri 'none'; form-action 'none'\r\n"
                ));
                let stream = SHCreateMemStream(Some(data.unwrap_or(b"Not found"))).ok_or(E_FAIL)?;
                let (code, reason) = if data.is_some() { (200, w!("OK")) }
                    else if name=="favicon.ico" {(204,w!("No Content"))} else { (404, w!("Not Found")) };
                let response = env.CreateWebResourceResponse(&stream, code, reason, &headers)?;
                args.SetResponse(&response)
            })), &mut token)?;
            let expected = format!("{ORIGIN}{}", self.page);
            view.add_NavigationStarting(
                &NavigationStartingEventHandler::create(Box::new(move |_, args| {
                    if let Some(args) = args {
                        let mut uri = PWSTR::null();
                        args.Uri(&mut uri)?;
                        args.SetCancel(CoTaskMemPWSTR::from(uri).to_string() != expected)?;
                    }
                    Ok(())
                })),
                &mut token,
            )?;
            view.add_NewWindowRequested(
                &NewWindowRequestedEventHandler::create(Box::new(|_, args| {
                    if let Some(args) = args {
                        args.SetHandled(true)?;
                    }
                    Ok(())
                })),
                &mut token,
            )?;
            let weak = Rc::downgrade(self);
            view.add_WebMessageReceived(
                &WebMessageReceivedEventHandler::create(Box::new(move |_, args| {
                    let (Some(this), Some(args)) = (weak.upgrade(), args) else {
                        return Ok(());
                    };
                    let mut uri = PWSTR::null();
                    args.Source(&mut uri)?;
                    if CoTaskMemPWSTR::from(uri).to_string().strip_prefix(ORIGIN) == Some(this.page)
                    {
                        let mut text = PWSTR::null();
                        args.TryGetWebMessageAsString(&mut text)?;
                        let text = CoTaskMemPWSTR::from(text).to_string();
                        if text.len() <= 1_048_576 {
                            this.notify(text);
                        }
                    }
                    Ok(())
                })),
                &mut token,
            )?;
            let weak = Rc::downgrade(self);
            view.add_ProcessFailed(
                &ProcessFailedEventHandler::create(Box::new(move |_, args| {
                    if let (Some(state), Some(args)) = (weak.upgrade(), args) {
                        let mut kind = COREWEBVIEW2_PROCESS_FAILED_KIND::default();
                        args.ProcessFailedKind(&mut kind)?;
                        if kind == COREWEBVIEW2_PROCESS_FAILED_KIND_BROWSER_PROCESS_EXITED
                            || kind == COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_EXITED
                        {
                            state.notify("error:WebView2 进程已退出".into());
                        }
                    }
                    Ok(())
                })),
                &mut token,
            )?;
            *self.controller.borrow_mut() = Some(controller);
            self.resize()?;
            if self.page == WORKSPACE {
                let mut resources = self.resources.borrow_mut();
                let html = std::str::from_utf8(bundled(WORKSPACE).unwrap())
                    .unwrap()
                    .replace(r#"<link rel="stylesheet" href="workspace.css">"#, "")
                    .replace(
                        "</head>",
                        r#"<link rel="stylesheet" href="desktop-shell.css"></head>"#,
                    );
                resources.insert(WORKSPACE.into(), html.into_bytes());
                // Embed the same material roles before each document's local
                // layout styles. The editor lives in its own browsing context.
                for (name, css) in [
                    (
                        "desktop-shell.css",
                        include_bytes!("desktop-shell.css").as_slice(),
                    ),
                    (
                        "desktop-editor.css",
                        include_bytes!("desktop-editor.css").as_slice(),
                    ),
                ] {
                    resources.insert(
                        name.into(),
                        [
                            include_bytes!("../material.css").as_slice(),
                            b"\n",
                            include_bytes!("desktop-controls.css").as_slice(),
                            b"\n",
                            css,
                        ]
                        .concat(),
                    );
                }
                let editor = std::str::from_utf8(bundled("glass-editor.html").unwrap())
                    .unwrap()
                    .replace(
                        "</head>",
                        r#"<link rel="stylesheet" href="desktop-editor.css"></head>"#,
                    );
                resources.insert("glass-editor.html".into(), editor.into_bytes());
                resources.insert(
                    "brand.png".into(),
                    include_bytes!("../../../../assets/Brand/prismglass-icon-refined-256.png")
                        .to_vec(),
                );
                resources.insert("flight.svg".into(), include_bytes!("flight.svg").to_vec());
                resources.insert(
                    "workspace.js".into(),
                    [
                        include_bytes!("desktop-shell.js").as_slice(),
                        b"\n",
                        include_bytes!("extension.js").as_slice(),
                        b"\n",
                        bundled("workspace.js").unwrap(),
                    ]
                    .concat(),
                );
            }
            view.Navigate(&HSTRING::from(format!("{ORIGIN}{}", self.page)))
        }
    }

    fn notify(&self, text: String) {
        let mut queue = self.messages.borrow_mut();
        if queue.is_empty() {
            unsafe {
                let _ = PostMessageW(Some(self.owner), self.message, WPARAM(0), LPARAM(0));
            }
        }
        queue.push_back(text);
    }

    pub fn send(&self, value: Value) -> Result<()> {
        if let Some(controller) = self.controller.borrow().as_ref() {
            unsafe {
                controller
                    .CoreWebView2()?
                    .PostWebMessageAsJson(&HSTRING::from(value.to_string()))?;
            }
        }
        Ok(())
    }

    pub(crate) fn shared_view(&self) -> Result<ICoreWebView2_17> {
        let controller = self.controller.borrow();
        Ok(unsafe {
            controller
                .as_ref()
                .ok_or("WebView2 尚未初始化")?
                .CoreWebView2()?
        }
        .cast()?)
    }

    pub fn bounds(&self) -> RECT {
        let mut rect = RECT::default();
        let mut pt = Default::default();
        unsafe {
            let _ = GetClientRect(self.hwnd, &mut rect);
            let _ = ClientToScreen(self.hwnd, &mut pt);
        }
        RECT {
            left: pt.x,
            top: pt.y,
            right: pt.x + rect.right,
            bottom: pt.y + rect.bottom,
        }
    }

    pub(crate) fn visible(&self, value: bool) -> windows::core::Result<()> {
        if let Some(controller) = self.controller.borrow().as_ref() {
            unsafe {
                controller.SetIsVisible(value)?;
            }
        }
        Ok(())
    }

    /// Explicit placement is already in the destination monitor's pixels.
    /// SetWindowPos may synchronously send WM_DPICHANGED during this call.
    pub(super) fn place(&self, x: i32, y: i32, w: i32, h: i32) -> windows::core::Result<()> {
        self.placing.set(true);
        let moved = unsafe { SetWindowPos(self.hwnd, Some(HWND_TOP), x, y, w, h, SWP_NOACTIVATE) };
        self.placing.set(false);
        moved?;
        self.resize()
    }

    pub(crate) fn resize(&self) -> windows::core::Result<()> {
        if let Some(controller) = self.controller.borrow().as_ref() {
            let mut rect = RECT::default();
            unsafe {
                // Sidebars and Dock use the original physical coordinate system.
                // The resizable workbench uses logical px with a full DPI canvas.
                let dpi = GetDpiForWindow(self.hwnd).max(96);
                if self.dpi.get() != dpi {
                    let scale = f64::from(dpi) / 96.;
                    controller
                        .cast::<ICoreWebView2Controller3>()?
                        .SetRasterizationScale(scale)?;
                    controller.SetZoomFactor(if self.page == WORKSPACE {
                        1.
                    } else {
                        1. / scale
                    })?;
                    self.dpi.set(dpi);
                }
                GetClientRect(self.hwnd, &mut rect)?;
                if rect.right > 0 && rect.bottom > 0 {
                    controller.SetBounds(rect)?;
                    controller.NotifyParentWindowPositionChanged()?;
                }
            }
        }
        Ok(())
    }

    // Chromium suspends requestAnimationFrame while an ancestor is hidden.
    // Give the renderer a visible, fully transparent, click-through window
    // until it has actually submitted its first glass frame.
    pub fn prime(&self) {
        unsafe {
            let _ = ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
            if let Some(controller) = self.controller.borrow().as_ref() {
                let _ = controller.SetIsVisible(true);
            }
        }
    }

    pub fn reveal(&self) {
        unsafe {
            let style = WINDOW_EX_STYLE(GetWindowLongPtrW(self.hwnd, GWL_EXSTYLE) as u32);
            if style.contains(WS_EX_LAYERED) {
                let _ = SetLayeredWindowAttributes(
                    self.hwnd,
                    windows::Win32::Foundation::COLORREF(0),
                    255,
                    LWA_ALPHA,
                );
                let native = style & !(WS_EX_LAYERED | WS_EX_TRANSPARENT);
                SetWindowLongPtrW(self.hwnd, GWL_EXSTYLE, native.0 as isize);
                let _ = SetWindowPos(
                    self.hwnd,
                    None,
                    0,
                    0,
                    0,
                    0,
                    SWP_FRAMECHANGED | SWP_NOSIZE | SWP_NOMOVE | SWP_NOACTIVATE | SWP_NOZORDER,
                );
            }
            let _ = ShowWindow(
                self.hwnd,
                if IsIconic(self.hwnd).as_bool() {
                    SW_RESTORE
                } else {
                    SW_SHOW
                },
            );
            let _ = SetForegroundWindow(self.hwnd);
            if let Some(controller) = self.controller.borrow().as_ref() {
                let _ = controller.SetIsVisible(true);
                let _ = controller.MoveFocus(COREWEBVIEW2_MOVE_FOCUS_REASON_PROGRAMMATIC);
            }
        }
    }

    pub fn hide(&self) {
        unsafe {
            let _ = ShowWindow(self.hwnd, SW_HIDE);
            if let Some(controller) = self.controller.borrow().as_ref() {
                let _ = controller.SetIsVisible(false);
            }
        }
    }
}

impl Drop for Browser {
    fn drop(&mut self) {
        unsafe {
            if self.owns_window.get() {
                SetWindowLongPtrW(self.hwnd, GWLP_USERDATA, 0);
            }
            if let Some(controller) = self.controller.take() {
                let _ = controller.Close();
            }
            if self.owns_window.get() {
                let _ = DestroyWindow(self.hwnd);
            }
        }
    }
}

#[test]
#[ignore = "moves a private workspace HWND between connected displays on an isolated desktop"]
fn explicit_placement_scales_once_between_displays() -> Result<()> {
    use windows::Win32::{
        Graphics::Gdi::{MONITOR_DEFAULTTONEAREST, MonitorFromRect},
        UI::HiDpi::{
            DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetDpiForMonitor, MDT_EFFECTIVE_DPI,
            SetThreadDpiAwarenessContext,
        },
    };
    let _desktop = crate::addons::IsolatedDesktop::open()?;
    let before =
        unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    {
        let _com = crate::wallpaper::Apartment::new()?;
        let root = tempfile::tempdir()?;
        let browser = Browser::create(HWND::default(), root.path())?;
        let screens = crate::host::displays()?;
        for screen in screens.iter().chain(screens.iter().rev()) {
            let area = screen.work;
            let (mut dpi, mut vertical) = (0, 0);
            unsafe {
                GetDpiForMonitor(
                    MonitorFromRect(&area, MONITOR_DEFAULTTONEAREST),
                    MDT_EFFECTIVE_DPI,
                    &mut dpi,
                    &mut vertical,
                )?;
            }
            let px = |n| (n * dpi as i32 + 48) / 96;
            let w = px(1000).min(area.right - area.left);
            let h = px(720).min(area.bottom - area.top);
            let x = area.left + (area.right - area.left - w) / 2;
            let y = area.top + (area.bottom - area.top - h) / 2;
            browser.place(x, y, w, h)?;
            let actual = browser.bounds();
            println!("Workspace @ {dpi} DPI: {actual:?}");
            assert_eq!(unsafe { GetDpiForWindow(browser.hwnd) }, dpi);
            assert_eq!(
                (actual.left, actual.top, actual.right, actual.bottom),
                (x, y, x + w, y + h)
            );
            unsafe {
                let _ = ShowWindow(browser.hwnd, SW_MAXIMIZE);
                let zoomed = browser.bounds();
                println!("Maximized: {zoomed:?}; work area: {area:?}");
                let _ = ShowWindow(browser.hwnd, SW_RESTORE);
                assert_eq!(zoomed, area);
                assert_eq!(browser.bounds(), actual);
            }
        }
    }
    unsafe { SetThreadDpiAwarenessContext(before) };
    Ok(())
}

unsafe extern "system" fn window_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        let state = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const Browser;
        if let Some(browser) = state.as_ref() {
            match msg {
                WM_CLOSE => {
                    browser.notify(r#"{"action":"close"}"#.into());
                    return LRESULT(0);
                }
                WM_GETMINMAXINFO => {
                    let info = &mut *(lp.0 as *mut MINMAXINFO);
                    let dpi = GetDpiForWindow(hwnd).max(96) as i32;
                    info.ptMinTrackSize.x = 560 * dpi / 96;
                    info.ptMinTrackSize.y = 420 * dpi / 96;
                    return LRESULT(0);
                }
                WM_SIZE | WM_MOVE => {
                    let _ = browser.resize();
                }
                WM_ACTIVATE => browser.notify(
                    (if wp.0 & 0xffff == WA_INACTIVE as usize {
                        "deactivate"
                    } else {
                        "activate"
                    })
                    .into(),
                ),
                WM_DPICHANGED => {
                    if browser.placing.get() {
                        return LRESULT(0);
                    }
                    let r = &*(lp.0 as *const RECT);
                    let _ = SetWindowPos(
                        hwnd,
                        None,
                        r.left,
                        r.top,
                        r.right - r.left,
                        r.bottom - r.top,
                        SWP_NOZORDER | SWP_NOACTIVATE,
                    );
                    return LRESULT(0);
                }
                _ => {}
            }
        }
        DefWindowProcW(hwnd, msg, wp, lp)
    }
}
