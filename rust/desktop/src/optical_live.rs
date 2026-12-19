use std::{
    collections::BTreeMap,
    fs::File,
    io::Read,
    path::{Path, PathBuf},
    sync::{Mutex, mpsc},
    time::{Duration, Instant},
};

use windows::{
    Graphics::{
        Capture::{Direct3D11CaptureFramePool, GraphicsCaptureItem, GraphicsCaptureSession},
        DirectX::{Direct3D11::IDirect3DDevice, DirectXPixelFormat},
        SizeInt32,
    },
    Win32::{
        Foundation::{CloseHandle, E_POINTER, HWND, LPARAM, RECT},
        Graphics::{
            Direct2D::{
                Common::{D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_PIXEL_FORMAT},
                D2D1_BITMAP_OPTIONS_NONE, D2D1_BITMAP_PROPERTIES1, ID2D1Bitmap1,
            },
            Direct3D11::{
                D3D11_BOX, D3D11_TEXTURE2D_DESC, ID3D11Multithread, ID3D11ShaderResourceView,
                ID3D11Texture2D,
            },
            Dwm::{DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS, DwmGetWindowAttribute},
            Dxgi::{Common::DXGI_FORMAT_B8G8R8A8_UNORM, IDXGISurface},
            Gdi::{
                BITMAPINFO, BITMAPINFOHEADER, CreateCompatibleDC, CreateDIBSection, DIB_RGB_COLORS,
                DeleteDC, DeleteObject, GdiFlush, GetMonitorInfoW, HDC, MONITOR_DEFAULTTONULL,
                MONITORINFOEXW, MonitorFromRect, SelectObject,
            },
        },
        System::{
            Performance::{QueryPerformanceCounter, QueryPerformanceFrequency},
            Threading::{
                OpenProcess, PROCESS_NAME_FORMAT, PROCESS_QUERY_LIMITED_INFORMATION,
                QueryFullProcessImageNameW,
            },
            WinRT::{
                Direct3D11::{CreateDirect3D11DeviceFromDXGIDevice, IDirect3DDxgiInterfaceAccess},
                Graphics::Capture::IGraphicsCaptureItemInterop,
                RO_INIT_SINGLETHREADED, RoInitialize, RoUninitialize,
            },
        },
        UI::WindowsAndMessaging::*,
    },
    core::{BOOL, Interface, PWSTR, factory},
};

use super::Graphics;
use crate::{Result, stage::Identity};

const MAX_PIXELS: i64 = 16_777_216;
const FRAME_FORMAT: DirectXPixelFormat = DirectXPixelFormat::B8G8R8A8UIntNormalized;
pub const CAPTURE_INTERVAL_MS: u32 = 34;

#[derive(Clone)]
pub struct LiveTexture {
    pub(super) view: ID3D11ShaderResourceView,
    pub(super) bounds: RECT,
    pub serial: u64,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SourceKind {
    Wallpaper,
    Foreground,
    Preview,
}

#[derive(Clone, Copy, PartialEq)]
struct Source {
    hwnd: HWND,
    identity: Identity,
    bounds: RECT,
    visible: RECT,
    kind: SourceKind,
}

fn recognized_size(width: i32, height: i32) -> bool {
    (1..=16_384).contains(&width)
        && (1..=16_384).contains(&height)
        && i64::from(width) * i64::from(height) <= MAX_PIXELS
}

fn size_of_rect(rect: RECT) -> [i32; 2] {
    [rect.right - rect.left, rect.bottom - rect.top]
}

pub(crate) fn intersects(a: RECT, b: RECT) -> bool {
    a.left < b.right && a.right > b.left && a.top < b.bottom && a.bottom > b.top
}

fn contains(whole: RECT, sample: RECT) -> bool {
    whole.left <= sample.left
        && whole.right >= sample.right
        && whole.top <= sample.top
        && whole.bottom >= sample.bottom
}

fn class(hwnd: HWND) -> String {
    let mut name = [0u16; 96];
    let length = unsafe { GetClassNameW(hwnd, &mut name) }.max(0) as usize;
    String::from_utf16_lossy(&name[..length])
}

fn excluded(hwnd: HWND) -> bool {
    let mut affinity = 0u32;
    unsafe { GetWindowDisplayAffinity(hwnd, &mut affinity).is_ok() && affinity != WDA_NONE.0 }
}

fn invisible_layer(hwnd: HWND) -> bool {
    unsafe {
        if GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32 & WS_EX_LAYERED.0 == 0 {
            return false;
        }
        let mut alpha = u8::MAX;
        let mut flags = LAYERED_WINDOW_ATTRIBUTES_FLAGS::default();
        GetLayeredWindowAttributes(hwnd, None, Some(&mut alpha), Some(&mut flags)).is_ok()
            && flags.contains(LWA_ALPHA)
            && alpha == 0
    }
}

fn executable(pid: u32) -> Option<String> {
    let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()? };
    let mut buffer = [0u16; 1024];
    let mut length = buffer.len() as u32;
    let result = unsafe {
        let result = QueryFullProcessImageNameW(
            handle,
            PROCESS_NAME_FORMAT(0),
            PWSTR(buffer.as_mut_ptr()),
            &mut length,
        );
        let _ = CloseHandle(handle);
        result
    };
    result
        .ok()
        .map(|_| String::from_utf16_lossy(&buffer[..length as usize]))
}

impl Source {
    fn from_window(hwnd: HWND, kind: SourceKind, allow_fixture: bool) -> Option<Self> {
        if hwnd.is_invalid() {
            return None;
        }
        let mut pid = 0;
        unsafe {
            GetWindowThreadProcessId(hwnd, Some(&mut pid));
            if pid == 0
                || (pid == std::process::id() && !allow_fixture)
                || GetAncestor(hwnd, GA_ROOT) != hwnd
                || !IsWindowVisible(hwnd).as_bool()
                || IsIconic(hwnd).as_bool()
                || excluded(hwnd)
                || invisible_layer(hwnd)
            {
                return None;
            }
            let mut cloaked = 0u32;
            let result =
                DwmGetWindowAttribute(hwnd, DWMWA_CLOAKED, (&mut cloaked as *mut u32).cast(), 4);
            if result.is_ok() && cloaked != 0 {
                return None;
            }
            let mut bounds = RECT::default();
            GetWindowRect(hwnd, &mut bounds).ok()?;
            let mut visible = RECT::default();
            if DwmGetWindowAttribute(
                hwnd,
                DWMWA_EXTENDED_FRAME_BOUNDS,
                (&mut visible as *mut RECT).cast(),
                size_of::<RECT>() as u32,
            )
            .is_err()
            {
                visible = bounds;
            }
            let [width, height] = size_of_rect(visible);
            if width <= 0
                || height <= 0
                || (kind != SourceKind::Wallpaper && !recognized_size(width, height))
            {
                return None;
            }
            Some(Self {
                hwnd,
                identity: Identity::of(hwnd)?,
                bounds,
                visible,
                kind,
            })
        }
    }

    fn foreground(hwnd: HWND) -> Option<Self> {
        Self::application(hwnd, SourceKind::Foreground)
    }

    fn application(hwnd: HWND, kind: SourceKind) -> Option<Self> {
        let name = class(hwnd);
        if matches!(
            name.as_str(),
            "Progman"
                | "WorkerW"
                | "RainmeterMeterWindow"
                | "Shell_TrayWnd"
                | "Shell_SecondaryTrayWnd"
        ) {
            return None;
        }
        let source = Self::from_window(hwnd, kind, false)?;
        let mut pid = 0;
        unsafe {
            GetWindowThreadProcessId(hwnd, Some(&mut pid));
        }
        let process = executable(pid)?;
        let name = Path::new(&process).file_stem()?.to_string_lossy();
        if name.eq_ignore_ascii_case("LiquidDesktop")
            || name.eq_ignore_ascii_case("PrismGlassDesktop")
            || name.eq_ignore_ascii_case("prismglass-desktop")
        {
            return None;
        }
        Some(source)
    }

    fn current(self, allow_fixture: bool) -> bool {
        (self.kind != SourceKind::Foreground
            || allow_fixture
            || unsafe { GetForegroundWindow() } == self.hwnd)
            && Self::from_window(self.hwnd, self.kind, allow_fixture) == Some(self)
    }

    fn sample_bounds(self, size: SizeInt32) -> Option<RECT> {
        let dimensions = [size.Width, size.Height];
        if size_of_rect(self.visible) == dimensions {
            return Some(self.visible);
        }
        if size_of_rect(self.bounds) == dimensions {
            return Some(self.bounds);
        }
        if self.kind == SourceKind::Wallpaper {
            return Some(self.visible);
        }
        let [width, height] = size_of_rect(self.visible);
        ((width - size.Width).abs() <= 12 && (height - size.Height).abs() <= 12)
            .then_some(self.visible)
    }
}

fn is_lively_player(path: &str) -> bool {
    let path = Path::new(path);
    let leaf = path
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .to_ascii_lowercase();
    let Some(folder) = path.parent() else {
        return false;
    };
    let web_player = leaf.starts_with("lively.player.") && leaf.ends_with(".exe");
    if web_player && folder.join("Lively.exe").is_file() {
        return true;
    }
    let Some(plugins) = folder.parent() else {
        return false;
    };
    if !plugins
        .file_name()
        .is_some_and(|name| name.eq_ignore_ascii_case("plugins"))
    {
        return false;
    }
    let mpv = leaf == "mpv.exe"
        && folder
            .file_name()
            .is_some_and(|name| name.eq_ignore_ascii_case("mpv"));
    (web_player || mpv)
        && plugins
            .parent()
            .is_some_and(|root| root.join("Lively.exe").is_file())
}

struct WallpaperChildren {
    area: RECT,
    shell_process: u32,
    safe_root: bool,
    count: usize,
    player: Option<PlayerWindow>,
    ambiguous: bool,
    names: BTreeMap<u32, Option<String>>,
}

#[derive(Clone, Copy, PartialEq)]
struct PlayerWindow {
    handle: usize,
    identity: Identity,
    bounds: RECT,
    printable: bool,
}

#[derive(Clone, Copy, PartialEq)]
struct WallpaperSource {
    root: Source,
    player: PlayerWindow,
    print_player: bool,
}

unsafe extern "system" fn inspect_child(hwnd: HWND, argument: LPARAM) -> BOOL {
    unsafe {
        let state = &mut *(argument.0 as *mut WallpaperChildren);
        state.count += 1;
        if state.count > 256 {
            return false.into();
        }
        let visible = IsWindowVisible(hwnd).as_bool();
        let mut pid = 0;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        let type_name = class(hwnd);
        if excluded(hwnd)
            || pid == std::process::id()
            || visible && matches!(type_name.as_str(), "SysListView32" | "RainmeterMeterWindow")
        {
            state.safe_root = false;
            return true.into();
        }
        let found = state.names.entry(pid).or_insert_with(|| executable(pid));
        let player_process = found.as_deref().is_some_and(is_lively_player);
        // A foreign widget can share Explorer's root with the wallpaper.
        // Only the confirmed player itself may then supply our snapshot.
        if visible && pid != state.shell_process && !player_process {
            state.safe_root = false;
        }
        if let Some(path) = found {
            let name = Path::new(path.as_str())
                .file_stem()
                .unwrap_or_default()
                .to_string_lossy();
            if [
                "LiquidDesktop",
                "Rainmeter",
                "PrismGlassDesktop",
                "prismglass-desktop",
            ]
            .iter()
            .any(|other| name.eq_ignore_ascii_case(other))
            {
                state.safe_root = false;
                return true.into();
            }
            let mut bounds = RECT::default();
            if visible
                && GetWindowRect(hwnd, &mut bounds).is_ok()
                && contains(bounds, state.area)
                && player_process
                && let Some(identity) = Identity::of(hwnd)
            {
                // A web player may own a chain of nested HWNDs. Distinct players on
                // the same monitor make the source ambiguous during wallpaper changes.
                if let Some(first) = state.player {
                    if first.identity.process != identity.process
                        || !IsChild(HWND(first.handle as *mut _), hwnd).as_bool()
                    {
                        state.ambiguous = true;
                    }
                } else {
                    state.player = Some(PlayerWindow {
                        handle: hwnd.0 as usize,
                        identity,
                        bounds,
                        printable: type_name.eq_ignore_ascii_case("mpv")
                            && name.eq_ignore_ascii_case("mpv")
                            && GetWindow(hwnd, GW_CHILD).is_err(),
                    });
                }
            }
        }
        true.into()
    }
}

struct WallpaperSearch {
    area: RECT,
    internal_only: bool,
    visited: usize,
    shell_process: u32,
    source: Option<WallpaperSource>,
}

unsafe extern "system" fn inspect_shell(hwnd: HWND, argument: LPARAM) -> BOOL {
    unsafe {
        let state = &mut *(argument.0 as *mut WallpaperSearch);
        state.visited += 1;
        if state.visited > 512 {
            return false.into();
        }
        if !matches!(class(hwnd).as_str(), "Progman" | "WorkerW") {
            return true.into();
        }
        let Some(source) = Source::from_window(hwnd, SourceKind::Wallpaper, false) else {
            return true.into();
        };
        if source.identity.process != state.shell_process || !contains(source.visible, state.area) {
            return true.into();
        }
        let mut children = WallpaperChildren {
            area: state.area,
            shell_process: state.shell_process,
            safe_root: true,
            count: 0,
            player: None,
            ambiguous: false,
            names: BTreeMap::new(),
        };
        let _ = EnumChildWindows(
            Some(hwnd),
            Some(inspect_child),
            LPARAM(&mut children as *mut WallpaperChildren as isize),
        );
        let Some(player) = children.player else {
            return true.into();
        };
        if children.count > 256 || children.ambiguous {
            return true.into();
        }
        let [width, height] = size_of_rect(source.visible);
        let clean_root = children.safe_root
            && recognized_size(width, height)
            && wallpaper_scope(
                source.bounds,
                source.visible,
                state.area,
                state.internal_only,
            );
        let [width, height] = size_of_rect(player.bounds);
        let direct = player.printable
            && recognized_size(width, height)
            && wallpaper_scope(
                player.bounds,
                player.bounds,
                state.area,
                state.internal_only,
            );
        if !clean_root && !direct {
            return true.into();
        }
        state.source = Some(WallpaperSource {
            root: source,
            player,
            print_player: !clean_root,
        });
        false.into()
    }
}

fn scoped_wallpaper_source(area: RECT, internal_only: bool) -> Option<WallpaperSource> {
    let [width, height] = size_of_rect(area);
    if !recognized_size(width, height) {
        return None;
    }
    let mut shell_process = 0;
    unsafe {
        GetWindowThreadProcessId(GetShellWindow(), Some(&mut shell_process));
    }
    if shell_process == 0 {
        return None;
    }
    let mut search = WallpaperSearch {
        area,
        internal_only,
        visited: 0,
        shell_process,
        source: None,
    };
    unsafe {
        let _ = EnumWindows(
            Some(inspect_shell),
            LPARAM(&mut search as *mut WallpaperSearch as isize),
        );
    }
    search.source
}

#[derive(Clone, PartialEq)]
pub(crate) struct WallpaperIdentity {
    allow_capture: bool,
    source: WallpaperSource,
    selection: Option<String>,
}

// Win32 RECT derives PartialEq only; its four integral coordinates have total equality.
impl Eq for WallpaperIdentity {}

fn selected_wallpaper(layout: &[u8], device: &str) -> Option<String> {
    let rows: Vec<serde_json::Value> =
        serde_json::from_slice(layout.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(layout)).ok()?;
    let mut active = rows
        .iter()
        .filter_map(|row| {
            let screen = row.get("LivelyScreen")?;
            if screen.get("isStale").and_then(|value| value.as_bool()) == Some(true) {
                return None;
            }
            Some((
                screen.get("DeviceName")?.as_str()?,
                row.get("LivelyInfoPath")?.as_str()?,
            ))
        })
        .peekable();
    let first = active.next()?;
    if first.0.eq_ignore_ascii_case(device) || active.peek().is_none() {
        return Some(first.1.to_owned());
    }
    active
        .find(|(name, _)| name.eq_ignore_ascii_case(device))
        .map(|(_, path)| path.to_owned())
}

fn lively_selection(area: RECT) -> Option<String> {
    let mut info = MONITORINFOEXW::default();
    info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
    unsafe {
        let monitor = MonitorFromRect(&area, MONITOR_DEFAULTTONULL);
        if monitor.is_invalid()
            || !GetMonitorInfoW(monitor, &mut info.monitorInfo).as_bool()
            || info.monitorInfo.rcMonitor != area
        {
            return None;
        }
    }
    let len = info
        .szDevice
        .iter()
        .position(|&c| c == 0)
        .unwrap_or(info.szDevice.len());
    let device = String::from_utf16_lossy(&info.szDevice[..len]);
    let path = PathBuf::from(std::env::var_os("LOCALAPPDATA")?)
        .join("Lively Wallpaper")
        .join("WallpaperLayout.json");
    let mut data = Vec::new();
    File::open(path)
        .ok()?
        .take(262_145)
        .read_to_end(&mut data)
        .ok()?;
    if data.len() > 262_144 {
        return None;
    }
    selected_wallpaper(&data, &device)
}

pub(crate) fn wallpaper_snapshot_identity(
    area: RECT,
    internal_only: bool,
    allow_capture: bool,
) -> Option<WallpaperIdentity> {
    let mut source = scoped_wallpaper_source(area, internal_only)?;
    let player = source.player;
    let [width, height] = size_of_rect(player.bounds);
    let method = crate::backdrop_policy::snapshot_method(
        allow_capture,
        !source.print_player,
        player.printable && recognized_size(width, height)
            && wallpaper_scope(player.bounds, player.bounds, area, internal_only),
    )?;
    source.print_player = method == crate::backdrop_policy::SnapshotMethod::PlayerBitmap;
    Some(WallpaperIdentity {
        allow_capture,
        source,
        selection: lively_selection(area),
    })
}

struct WinRuntime;

impl WinRuntime {
    fn enter() -> Result<Self> {
        unsafe {
            RoInitialize(RO_INIT_SINGLETHREADED)?;
        }
        Ok(Self)
    }
}

impl Drop for WinRuntime {
    fn drop(&mut self) {
        unsafe {
            RoUninitialize();
        }
    }
}

struct Capture {
    device: IDirect3DDevice,
    pool: Direct3D11CaptureFramePool,
    session: GraphicsCaptureSession,
    _item: GraphicsCaptureItem,
    source: Source,
    dimensions: SizeInt32,
    texture: Option<(ID3D11Texture2D, LiveTexture)>,
}

impl Capture {
    fn new(graphics: &Graphics, source: Source) -> Result<Self> {
        if !GraphicsCaptureSession::IsSupported()? {
            return Err("Windows Graphics Capture is unavailable".into());
        }
        let interop = factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()?;
        let item: GraphicsCaptureItem = unsafe { interop.CreateForWindow(source.hwnd)? };
        let dimensions = item.Size()?;
        if dimensions.Width <= 0 || dimensions.Height <= 0 {
            return Err("Windows did not expose pixels for the capture source".into());
        }
        if !recognized_size(dimensions.Width, dimensions.Height) {
            return Err("Capture source exceeds the texture budget".into());
        }
        if let Ok(threading) = graphics.context.cast::<ID3D11Multithread>() {
            let _ = unsafe { threading.SetMultithreadProtected(true) };
        }
        let device: IDirect3DDevice =
            unsafe { CreateDirect3D11DeviceFromDXGIDevice(&graphics.dxgi)?.cast()? };
        let pool =
            Direct3D11CaptureFramePool::CreateFreeThreaded(&device, FRAME_FORMAT, 2, dimensions)?;
        let session = pool.CreateCaptureSession(&item)?;
        session.SetIsCursorCaptureEnabled(false)?;
        session.StartCapture()?;
        Ok(Self {
            device,
            pool,
            session,
            _item: item,
            source,
            dimensions,
            texture: None,
        })
    }

    fn latest(
        &mut self,
        graphics: &Graphics,
        serial: &mut u64,
        allow_fixture: bool,
    ) -> Result<Option<LiveTexture>> {
        self.latest_since(graphics, serial, allow_fixture, None)
    }

    fn latest_since(
        &mut self,
        graphics: &Graphics,
        serial: &mut u64,
        allow_fixture: bool,
        after: Option<i64>,
    ) -> Result<Option<LiveTexture>> {
        if !self.source.current(allow_fixture) {
            self.texture = None;
            return Ok(None);
        }
        let frame = match self.pool.TryGetNextFrame() {
            Ok(frame) => frame,
            Err(error) if error.code() == E_POINTER || error.code().is_ok() => {
                // A successful WinRT call can supply a null interface while the frame queue is empty.
                return Ok(self.texture.as_ref().map(|(_, view)| view.clone()));
            }
            Err(error) => return Err(error.into()),
        };
        if let Some(after) = after
            && frame.SystemRelativeTime()?.Duration < after
        {
            frame.Close()?;
            return Ok(None);
        }
        let size = frame.ContentSize()?;
        if !recognized_size(size.Width, size.Height) {
            return Err("Capture frame exceeds the texture budget".into());
        }
        if size != self.dimensions {
            frame.Close()?;
            self.texture = None;
            self.pool.Recreate(&self.device, FRAME_FORMAT, 2, size)?;
            self.dimensions = size;
            return Ok(None);
        }
        let Some(bounds) = self.source.sample_bounds(size) else {
            return Ok(None);
        };
        let source: ID3D11Texture2D = unsafe {
            frame
                .Surface()?
                .cast::<IDirect3DDxgiInterfaceAccess>()?
                .GetInterface()?
        };
        let mut description = D3D11_TEXTURE2D_DESC::default();
        unsafe {
            source.GetDesc(&mut description);
        }
        if description.Width != size.Width as u32
            || description.Height != size.Height as u32
            || description.Format != DXGI_FORMAT_B8G8R8A8_UNORM
            || description.SampleDesc.Count != 1
        {
            return Err("Capture texture does not match the registered source".into());
        }
        if self.texture.is_none() {
            let copy = graphics.texture(description.Width, description.Height, false)?;
            let view = LiveTexture {
                view: graphics.resource(&copy)?,
                bounds,
                serial: *serial,
            };
            self.texture = Some((copy, view));
        }
        let (target, view) = self.texture.as_mut().expect("allocated capture texture");
        unsafe {
            graphics.context.CopyResource(&*target, &source);
        }
        frame.Close()?;
        if !self.source.current(allow_fixture) {
            self.texture = None;
            return Ok(None);
        }
        *serial = serial.wrapping_add(1);
        view.serial = *serial;
        Ok(Some(view.clone()))
    }

    fn wallpaper_texture(
        &self,
        graphics: &Graphics,
        frame: LiveTexture,
        area: RECT,
    ) -> Result<LiveTexture> {
        let source_rect =
            wallpaper_crop(frame.bounds, self.dimensions, area).ok_or("动态壁纸范围已变化")?;
        if frame.bounds == area {
            return Ok(frame);
        }
        let (pixels, _) = self.texture.as_ref().ok_or("动态壁纸图像已释放")?;
        let image = graphics.texture(
            source_rect.right - source_rect.left,
            source_rect.bottom - source_rect.top,
            false,
        )?;
        unsafe {
            graphics.context.CopySubresourceRegion(
                &image,
                0,
                0,
                0,
                0,
                pixels,
                0,
                Some(&source_rect),
            );
        }
        Ok(LiveTexture {
            view: graphics.resource(&image)?,
            bounds: area,
            serial: frame.serial,
        })
    }
}

impl Drop for Capture {
    fn drop(&mut self) {
        let _ = self.session.Close();
        let _ = self.pool.Close();
    }
}

fn qpc_time() -> Result<i64> {
    let (mut counter, mut frequency) = (0, 0);
    unsafe {
        QueryPerformanceCounter(&mut counter)?;
        QueryPerformanceFrequency(&mut frequency)?;
    }
    if frequency <= 0 || counter < 0 {
        return Err("Cannot verify the wallpaper frame timestamp".into());
    }
    Ok((i128::from(counter) * 10_000_000 / i128::from(frequency)).try_into()?)
}

fn wallpaper_scope(bounds: RECT, visible: RECT, area: RECT, internal_only: bool) -> bool {
    contains(visible, area)
        && (!internal_only || (contains(area, visible) && contains(area, bounds)))
}

fn foreground_scope(bounds: RECT, visible: RECT, area: RECT, internal_only: bool) -> bool {
    intersects(area, visible)
        && (!internal_only || (contains(area, visible) && contains(area, bounds)))
}

fn wallpaper_crop(bounds: RECT, size: SizeInt32, area: RECT) -> Option<D3D11_BOX> {
    let [width, height] = size_of_rect(bounds);
    if !contains(bounds, area)
        || width <= 0
        || height <= 0
        || !recognized_size(size.Width, size.Height)
    {
        return None;
    }
    let edge = |offset: i32, extent: i32, pixels: i32| {
        ((i64::from(offset) * i64::from(pixels) + i64::from(extent / 2)) / i64::from(extent)) as u32
    };
    let crop = D3D11_BOX {
        left: edge(area.left - bounds.left, width, size.Width),
        right: edge(area.right - bounds.left, width, size.Width),
        top: edge(area.top - bounds.top, height, size.Height),
        bottom: edge(area.bottom - bounds.top, height, size.Height),
        front: 0,
        back: 1,
    };
    (crop.left < crop.right && crop.top < crop.bottom).then_some(crop)
}

#[link(name = "user32")]
unsafe extern "system" {
    fn PrintWindow(hwnd: HWND, dc: HDC, flags: u32) -> BOOL;
}

impl PlayerWindow {
    fn current_leaf(self, shell: usize) -> bool {
        let hwnd = HWND(self.handle as *mut _);
        let root = HWND(shell as *mut _);
        let mut rect = RECT::default();
        unsafe {
            if !self.printable
                || Identity::of(hwnd) != Some(self.identity)
                || GetAncestor(hwnd, GA_ROOT) != root
                || GetWindow(hwnd, GW_CHILD).is_ok()
                || GetWindowRect(hwnd, &mut rect).is_err()
                || rect != self.bounds
            {
                return false;
            }
            let mut window = hwnd;
            for _ in 0..32 {
                if !IsWindowVisible(window).as_bool()
                    || IsIconic(window).as_bool()
                    || excluded(window)
                {
                    return false;
                }
                if window == root {
                    return true;
                }
                let Ok(parent) = GetParent(window) else {
                    return false;
                };
                window = parent;
            }
        }
        false
    }

    fn pixels(self, shell: usize, area: RECT) -> Result<Vec<u32>> {
        let [width, height] = size_of_rect(self.bounds);
        if !self.current_leaf(shell)
            || !recognized_size(width, height)
            || !contains(self.bounds, area)
        {
            return Err("壁纸播放器已变化".into());
        }
        unsafe {
            let dc = CreateCompatibleDC(None);
            if dc.is_invalid() {
                return Err("无法建立动态壁纸画布".into());
            }
            let result = (|| -> Result<Vec<u32>> {
                let info = BITMAPINFO {
                    bmiHeader: BITMAPINFOHEADER {
                        biSize: size_of::<BITMAPINFOHEADER>() as u32,
                        biWidth: width,
                        biHeight: -height,
                        biPlanes: 1,
                        biBitCount: 32,
                        ..Default::default()
                    },
                    ..Default::default()
                };
                let mut bits = std::ptr::null_mut();
                let bitmap = CreateDIBSection(Some(dc), &info, DIB_RGB_COLORS, &mut bits, None, 0)?;
                let previous = SelectObject(dc, bitmap.into());
                let result = (|| -> Result<Vec<u32>> {
                    let len = width as usize * height as usize;
                    if bits.is_null() || previous.is_invalid() {
                        return Err("动态壁纸画布无效".into());
                    }
                    std::ptr::write_bytes(bits.cast::<u32>(), 0, len);
                    let markers = paint_markers(self.bounds, area);
                    for (index, marker) in markers {
                        bits.cast::<u32>().add(index).write(marker);
                    }
                    // PW_RENDERFULLCONTENT asks the verified leaf player to paint itself.
                    // Explorer, its desktop icons and its sibling windows are never copied.
                    if !PrintWindow(HWND(self.handle as *mut _), dc, 2).as_bool() {
                        return Err("播放器未返回壁纸画面".into());
                    }
                    if !GdiFlush().as_bool() || !self.current_leaf(shell) {
                        return Err("动态壁纸来源已变化".into());
                    }
                    let raw = std::slice::from_raw_parts(bits.cast::<u32>(), len);
                    if markers.iter().any(|&(index, marker)| raw[index] == marker) {
                        return Err("播放器没有绘制完整的目标画面".into());
                    }
                    opaque_monitor_pixels(raw, self.bounds, area)
                })();
                SelectObject(dc, previous);
                let _ = DeleteObject(bitmap.into());
                result
            })();
            let _ = DeleteDC(dc);
            result
        }
    }
}

fn paint_markers(bounds: RECT, area: RECT) -> [(usize, u32); 16] {
    let [width, _] = size_of_rect(bounds);
    let [out_width, out_height] = size_of_rect(area);
    std::array::from_fn(|n| {
        let x = area.left - bounds.left + (out_width - 1) * (n as i32 % 4) / 3;
        let y = area.top - bounds.top + (out_height - 1) * (n as i32 / 4) / 3;
        let index = (y * width + x) as usize;
        (
            index,
            0x7338_51d7 ^ (index as u32).wrapping_mul(0x00c3_a94d) & 0x00ff_ffff,
        )
    })
}

fn opaque_monitor_pixels(raw: &[u32], bounds: RECT, area: RECT) -> Result<Vec<u32>> {
    let [width, height] = size_of_rect(bounds);
    let [out_width, out_height] = size_of_rect(area);
    if !recognized_size(width, height)
        || !recognized_size(out_width, out_height)
        || !contains(bounds, area)
        || raw.len() != width as usize * height as usize
    {
        return Err("动态壁纸未完整覆盖目标显示器".into());
    }
    let left = (area.left - bounds.left) as usize;
    let top = (area.top - bounds.top) as usize;
    let mut result = Vec::with_capacity(out_width as usize * out_height as usize);
    for row in raw
        .chunks_exact(width as usize)
        .skip(top)
        .take(out_height as usize)
    {
        for &pixel in &row[left..left + out_width as usize] {
            result.push(pixel | 0xff00_0000);
        }
    }
    Ok(result)
}

type PlayerPixels = mpsc::Receiver<std::result::Result<Vec<u32>, String>>;
static PRINTING: Mutex<Vec<usize>> = Mutex::new(Vec::new());

struct PrintSlot(usize);
impl Drop for PrintSlot {
    fn drop(&mut self) {
        PRINTING
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .retain(|handle| *handle != self.0);
    }
}

fn start_player_read(source: WallpaperSource, area: RECT) -> Result<Option<PlayerPixels>> {
    let player = source.player;
    let shell = source.root.hwnd.0 as usize;
    let slot = {
        let mut active = PRINTING.lock().unwrap_or_else(|p| p.into_inner());
        // PrintWindow is synchronous inside the source process. A hung player gets
        // at most one worker; other monitors and the render thread remain responsive.
        if active.len() >= 4 || active.contains(&player.handle) {
            return Ok(None);
        }
        active.push(player.handle);
        PrintSlot(player.handle)
    };
    let (send, receive) = mpsc::sync_channel(1);
    std::thread::Builder::new()
        .name("PrismGlass wallpaper player".into())
        .spawn(move || {
            let _slot = slot;
            unsafe {
                windows::Win32::UI::HiDpi::SetThreadDpiAwarenessContext(
                    windows::Win32::UI::HiDpi::DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
                );
            }
            let _ = send.send(
                player
                    .pixels(shell, area)
                    .map_err(|error| error.to_string()),
            );
        })?;
    Ok(Some(receive))
}

enum SnapshotWork {
    Shell {
        capture: Capture,
        _runtime: WinRuntime,
        after: i64,
    },
    Player(Option<PlayerPixels>),
}

/// Startup, source changes and manual refreshes each take one owned frame.
pub struct WallpaperSnapshot {
    work: SnapshotWork,
    identity: WallpaperIdentity,
    area: RECT,
    internal_only: bool,
    expires: Instant,
    serial: u64,
}

impl WallpaperSnapshot {
    pub(crate) fn source_label(&self) -> &'static str {
        match &self.work {
            SnapshotWork::Player(_) => "verified player bitmap",
            SnapshotWork::Shell { .. } => "opt-in clean wallpaper window",
        }
    }

    pub fn start(
        graphics: &Graphics,
        identity: &WallpaperIdentity,
        area: RECT,
        internal_only: bool,
        now: Instant,
    ) -> Result<Option<Self>> {
        if wallpaper_snapshot_identity(area, internal_only, identity.allow_capture).as_ref() != Some(identity) {
            return Ok(None);
        }
        let source = identity.source;
        let work = if source.print_player {
            SnapshotWork::Player(start_player_read(source, area)?)
        } else {
            let runtime = WinRuntime::enter()?;
            let after = qpc_time()?;
            SnapshotWork::Shell {
                capture: Capture::new(graphics, source.root)?,
                _runtime: runtime,
                after,
            }
        };
        Ok(Some(Self {
            work,
            identity: identity.clone(),
            area,
            internal_only,
            expires: now + Duration::from_secs(6),
            serial: 0,
        }))
    }

    pub fn poll(&mut self, graphics: &Graphics, now: Instant) -> Result<Option<LiveTexture>> {
        let source = self.identity.source;
        if now >= self.expires || !source.root.current(false) {
            return Err("动态壁纸不可取样".into());
        }
        let frame = match &mut self.work {
            SnapshotWork::Shell { capture, after, .. } => {
                let Some(frame) =
                    capture.latest_since(graphics, &mut self.serial, false, Some(*after))?
                else {
                    return Ok(None);
                };
                capture.wallpaper_texture(graphics, frame, self.area)?
            }
            SnapshotWork::Player(pending) => {
                if pending.is_none() {
                    *pending = start_player_read(source, self.area)?;
                }
                let Some(read) = pending else { return Ok(None) };
                let pixels = match read.try_recv() {
                    Ok(result) => result?,
                    Err(mpsc::TryRecvError::Empty) => return Ok(None),
                    Err(mpsc::TryRecvError::Disconnected) => {
                        return Err("壁纸播放器取样已中断".into());
                    }
                };
                let [width, height] = size_of_rect(self.area);
                let view = graphics.cached_scene(width as u32, height as u32, |texture| unsafe {
                    graphics.context.UpdateSubresource(
                        texture,
                        0,
                        None,
                        pixels.as_ptr().cast(),
                        width as u32 * 4,
                        0,
                    );
                })?;
                LiveTexture {
                    view,
                    bounds: self.area,
                    serial: 1,
                }
            }
        };
        // Revalidate the shell children when committing the frame. A clean WorkerW can
        // acquire desktop icons or another wallpaper player during capture.
        if wallpaper_snapshot_identity(self.area, self.internal_only, self.identity.allow_capture).as_ref()
            != Some(&self.identity)
        {
            return Err("动态壁纸来源已变化".into());
        }
        Ok(Some(frame))
    }
}

pub struct WindowPreviewCapture {
    capture: Capture,
    _runtime: WinRuntime,
    serial: u64,
    bitmap: Option<(ID3D11Texture2D, ID2D1Bitmap1)>,
}

impl WindowPreviewCapture {
    pub fn revision(&self) -> u64 {
        self.serial
    }

    pub fn open(graphics: &Graphics, hwnd: HWND) -> Result<Self> {
        let source =
            Source::application(hwnd, SourceKind::Preview).ok_or("窗口无法提供透视缩略图")?;
        let runtime = WinRuntime::enter()?;
        let capture = Capture::new(graphics, source)?;
        Ok(Self {
            capture,
            _runtime: runtime,
            serial: 0,
            bitmap: None,
        })
    }

    pub fn frame(&mut self, graphics: &Graphics) -> Result<Option<ID2D1Bitmap1>> {
        let frame = self.capture.latest(graphics, &mut self.serial, false);
        if !matches!(frame, Ok(Some(_))) {
            self.bitmap = None;
            return frame.map(|_| None);
        }
        let (texture, _) = self.capture.texture.as_ref().ok_or("缩略图纹理已丢失")?;
        if let Some((cached, bitmap)) = &self.bitmap {
            if cached == texture {
                return Ok(Some(bitmap.clone()));
            }
        }
        let surface = texture.cast::<IDXGISurface>()?;
        let bitmap = unsafe {
            graphics.d2d.CreateBitmapFromDxgiSurface(
                &surface,
                Some(&D2D1_BITMAP_PROPERTIES1 {
                    pixelFormat: D2D1_PIXEL_FORMAT {
                        format: DXGI_FORMAT_B8G8R8A8_UNORM,
                        alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                    },
                    dpiX: 96.,
                    dpiY: 96.,
                    bitmapOptions: D2D1_BITMAP_OPTIONS_NONE,
                    ..Default::default()
                }),
            )?
        };
        self.bitmap = Some((texture.clone(), bitmap.clone()));
        Ok(Some(bitmap))
    }
}

struct Stream {
    source: Source,
    capture: Option<Capture>,
    retry: Instant,
    error_reported: bool,
}

pub type LiveLayers = (Option<LiveTexture>, Option<LiveTexture>);

#[derive(Default)]
pub struct LiveBackdrop {
    sessions: BTreeMap<usize, Stream>,
    runtime: Option<WinRuntime>,
    scans: Vec<(RECT, Option<WallpaperSource>)>,
    scan_internal_only: bool,
    next_scan: Option<Instant>,
    serial: u64,
}

impl LiveBackdrop {
    pub fn poll(
        &mut self,
        graphics: &Graphics,
        enabled: bool,
        foreground: HWND,
        areas: &[RECT],
        internal_only: bool,
        now: Instant,
    ) -> Vec<LiveLayers> {
        if !enabled || areas.is_empty() {
            *self = Self::default();
            return vec![(None, None); areas.len()];
        }
        if self.runtime.is_none() {
            self.runtime = WinRuntime::enter().ok();
            if self.runtime.is_none() {
                return vec![(None, None); areas.len()];
            }
        }
        let front = Source::foreground(foreground).filter(|source| {
            areas
                .iter()
                .any(|&area| foreground_scope(source.bounds, source.visible, area, internal_only))
        });
        if self.next_scan.is_none_or(|next| now >= next)
            || self.scan_internal_only != internal_only
            || !self.scans.iter().map(|(area, _)| area).eq(areas)
        {
            let scans: Vec<_> = areas
                .iter()
                .map(|area| {
                    (
                        *area,
                        scoped_wallpaper_source(*area, internal_only).filter(|s| !s.print_player),
                    )
                })
                .collect();
            for entry in &self.scans {
                if !scans.contains(entry)
                    && let Some(old) = entry.1
                {
                    self.sessions.remove(&(old.root.hwnd.0 as usize));
                }
            }
            self.scans = scans;
            self.scan_internal_only = internal_only;
            self.next_scan = Some(now + Duration::from_millis(400));
        }
        let mut targets = Vec::with_capacity(4);
        for source in front.into_iter().chain(
            self.scans
                .iter()
                .filter_map(|(_, source)| source.map(|s| s.root)),
        ) {
            if !targets.contains(&source) {
                targets.push(source);
                if targets.len() == 4 {
                    break;
                }
            }
        }
        self.sessions
            .retain(|_, stream| targets.contains(&stream.source));
        let mut output = BTreeMap::new();
        for source in targets {
            let key = source.hwnd.0 as usize;
            let stream = self.sessions.entry(key).or_insert_with(|| Stream {
                source,
                capture: None,
                retry: now,
                error_reported: false,
            });
            let read = (|| -> Result<Option<LiveTexture>> {
                if !source.current(false) {
                    stream.capture = None;
                    return Ok(None);
                }
                if stream.capture.is_none() && now >= stream.retry {
                    stream.capture = Some(Capture::new(graphics, source)?);
                }
                match &mut stream.capture {
                    Some(capture) => capture.latest(graphics, &mut self.serial, false),
                    None => Ok(None),
                }
            })();
            let texture = match read {
                Ok(texture) => {
                    if texture.is_some() {
                        stream.error_reported = false;
                    }
                    texture
                }
                Err(error) => {
                    if !stream.error_reported {
                        eprintln!("Optical capture · using the display wallpaper · {error}");
                    }
                    stream.error_reported = true;
                    stream.capture = None;
                    stream.retry = now + Duration::from_secs(2);
                    None
                }
            };
            output.insert(key, texture);
        }
        self.scans
            .iter()
            .map(|(area, wallpaper)| {
                let dynamic = wallpaper.and_then(|source| {
                    let texture = output.get(&(source.root.hwnd.0 as usize))?.as_ref()?;
                    // A shell may acquire an icon view or replace its player while WGC is open.
                    (scoped_wallpaper_source(*area, internal_only) == Some(source))
                        .then(|| texture.clone())
                });
                let window = front
                    .filter(|source| intersects(*area, source.visible))
                    .and_then(|source| output.get(&(source.hwnd.0 as usize)))
                    .cloned()
                    .flatten();
                (dynamic, window)
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {

    use std::{
        fs,
        path::Path,
        sync::atomic::{AtomicU32, Ordering},
        thread,
    };
    use windows::{
        Win32::{
            Foundation::{COLORREF, HINSTANCE, LRESULT, WPARAM},
            Graphics::Dwm::DwmFlush,
            Graphics::Gdi::{
                BeginPaint, CreateSolidBrush, DeleteObject, EndPaint, EnumDisplayMonitors,
                FillRect, GdiFlush, GetMonitorInfoW, HDC, HMONITOR, InvalidateRect, MONITORINFOEXW,
                PAINTSTRUCT, UpdateWindow,
            },
            System::{
                LibraryLoader::GetModuleHandleW,
                StationsAndDesktops::{
                    CloseDesktop, CreateDesktopW, DESKTOP_CONTROL_FLAGS, GetThreadDesktop, HDESK,
                    SetThreadDesktop,
                },
                Threading::GetCurrentThreadId,
            },
            UI::HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetThreadDpiAwarenessContext},
        },
        core::{PCWSTR, w},
    };

    use super::*;
    use crate::{
        graphics::{GlassFrame, GlassRegion, GlassScene, OpticalMaterial},
        startup::Theme,
    };

    static FIXTURE_COLOR: AtomicU32 = AtomicU32::new(0x005563dc);
    static FIXTURE_PAINTS: AtomicU32 = AtomicU32::new(0);

    #[test]
    fn manual_wallpaper_scope_never_accepts_a_shared_window_in_internal_only_mode() {
        let area = RECT {
            left: 2560,
            top: -164,
            right: 5120,
            bottom: 1436,
        };
        let shared = RECT {
            left: 0,
            top: -164,
            right: 5120,
            bottom: 1440,
        };
        assert!(wallpaper_scope(area, area, area, true));
        assert!(wallpaper_scope(shared, shared, area, false));
        assert!(!wallpaper_scope(shared, shared, area, true));
        assert!(!wallpaper_scope(shared, area, area, true));
        let incomplete = RECT {
            right: 5000,
            ..area
        };
        assert!(!wallpaper_scope(incomplete, incomplete, area, false));
        assert!(foreground_scope(incomplete, incomplete, area, true));
        assert!(foreground_scope(shared, shared, area, false));
        assert!(!foreground_scope(shared, shared, area, true));
    }

    #[test]
    fn wallpaper_crop_uses_physical_monitor_origins_and_capture_scale() {
        let screen = RECT {
            left: -4,
            top: -2,
            right: 4,
            bottom: 2,
        };
        let selected = RECT {
            left: 0,
            top: -1,
            right: 4,
            bottom: 2,
        };
        let scaled = wallpaper_crop(
            screen,
            SizeInt32 {
                Width: 16,
                Height: 8,
            },
            selected,
        )
        .unwrap();
        assert_eq!(
            (scaled.left, scaled.top, scaled.right, scaled.bottom),
            (8, 2, 16, 8)
        );
        let raw: Vec<u32> = (0..32).collect();
        let output = opaque_monitor_pixels(&raw, screen, selected).unwrap();
        assert_eq!(
            output,
            [12, 13, 14, 15, 20, 21, 22, 23, 28, 29, 30, 31].map(|p| 0xff00_0000 | p)
        );
        let markers = paint_markers(screen, selected);
        let mut dark = [0u32; 32];
        for (index, color) in markers {
            dark[index] = color;
        }
        assert!(markers.iter().all(|&(index, color)| dark[index] == color));
        dark.fill(0); // GDI wrote a completely black video frame with no alpha.
        assert!(markers.iter().all(|&(index, color)| dark[index] != color));
        assert_eq!(
            opaque_monitor_pixels(&dark, screen, selected).unwrap(),
            vec![0xff00_0000; 12]
        );
        assert!(opaque_monitor_pixels(&raw[..31], screen, selected).is_err());
    }

    #[test]
    fn wallpaper_selection_tracks_the_assigned_display_and_spanned_layouts() {
        let layout =
            br#"[{"LivelyScreen":{"DeviceName":"display1","isStale":true},"LivelyInfoPath":"old"},
            {"LivelyScreen":{"DeviceName":"display2"},"LivelyInfoPath":"second"},
            {"LivelyScreen":{"DeviceName":"display1"},"LivelyInfoPath":"first"}]"#;
        assert_eq!(
            selected_wallpaper(layout, "DISPLAY1").as_deref(),
            Some("first")
        );
        assert_eq!(
            selected_wallpaper(layout, "display2").as_deref(),
            Some("second")
        );
        assert!(selected_wallpaper(layout, "display3").is_none());
        let spanned = br#"[{"LivelyScreen":{"DeviceName":"one"},"LivelyInfoPath":"both"}]"#;
        assert_eq!(
            selected_wallpaper(spanned, "other").as_deref(),
            Some("both")
        );
        assert!(selected_wallpaper(b"[{", "one").is_none());
    }

    #[test]
    #[ignore = "samples only the currently configured internal-display wallpaper player"]
    fn physical_wallpaper_snapshot_returns_selected_monitor_pixels() -> Result<()> {
        let _ = unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
        let area = internal_monitor()?;
        let identity = wallpaper_snapshot_identity(area, true, true)
            .ok_or("No isolated wallpaper player on the built-in monitor")?;
        let graphics = Graphics::for_display(Graphics::preferred_display_adapter(true))?;
        let now = Instant::now();
        let mut snapshot = WallpaperSnapshot::start(&graphics, &identity, area, true, now)?
            .ok_or("Wallpaper source changed before capture")?;
        let frame = loop {
            if let Some(frame) = snapshot.poll(&graphics, Instant::now())? {
                break frame;
            }
            thread::sleep(Duration::from_millis(10));
        };
        assert_eq!(frame.bounds, area);
        let [width, height] = size_of_rect(area);
        let target = graphics.target(width as u32, height as u32)?;
        unsafe {
            let resource = frame.view.GetResource()?;
            graphics.context.CopySubresourceRegion(&target.texture, 0, 0, 0, 0, &resource, 0, None);
        }
        let mut pixels = Vec::new();
        graphics.read_pixels(&target, &graphics.capture_buffer(&target)?, &mut pixels)?;
        let mut colors = std::collections::BTreeSet::new();
        for y in 0..8 {
            for x in 0..8 {
                let offset =
                    (((2 * y + 1) * height / 16) * width + (2 * x + 1) * width / 16) as usize * 4;
                colors.insert(pixels[offset..offset + 3].to_vec());
            }
        }
        assert!(colors.iter().any(|rgb| rgb.iter().any(|&c| c > 0)));
        println!(
            "Built-in wallpaper: {width}x{height}, {} distinct 8x8 samples, isolated player={}",
            colors.len(),
            identity.source.print_player
        );
        Ok(())
    }

    struct BuiltInLookup {
        name: String,
        monitor: Option<RECT>,
    }

    unsafe extern "system" fn find_internal(
        monitor: HMONITOR,
        _: HDC,
        _: *mut RECT,
        lp: LPARAM,
    ) -> BOOL {
        unsafe {
            let data = &mut *(lp.0 as *mut BuiltInLookup);
            let mut info = MONITORINFOEXW::default();
            info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
            if GetMonitorInfoW(monitor, &mut info.monitorInfo).as_bool() {
                let length = info
                    .szDevice
                    .iter()
                    .position(|unit| *unit == 0)
                    .unwrap_or(info.szDevice.len());
                if String::from_utf16_lossy(&info.szDevice[..length])
                    .eq_ignore_ascii_case(&data.name)
                {
                    data.monitor = Some(info.monitorInfo.rcMonitor);
                    return false.into();
                }
            }
        }
        true.into()
    }

    fn internal_monitor() -> Result<RECT> {
        let targets = prismglass_display::active_targets()?;
        let panels: Vec<_> = targets
            .iter()
            .filter(|target| {
                target.integrated
                    && target.physical
                    && targets
                        .iter()
                        .filter(|other| other.source == target.source)
                        .count()
                        == 1
            })
            .collect();
        let [panel] = panels.as_slice() else {
            return Err("Cannot verify a unique active built-in screen".into());
        };
        let mut lookup = BuiltInLookup {
            name: panel.source.clone(),
            monitor: None,
        };
        unsafe {
            let _ = EnumDisplayMonitors(
                None,
                None,
                Some(find_internal),
                LPARAM(&mut lookup as *mut BuiltInLookup as isize),
            );
        }
        lookup
            .monitor
            .ok_or_else(|| "The internal panel is not present on this interactive desktop".into())
    }

    struct IsolatedDesktop {
        previous: HDESK,
        test: HDESK,
    }

    impl IsolatedDesktop {
        fn create() -> Result<Self> {
            unsafe {
                let previous = GetThreadDesktop(GetCurrentThreadId())?;
                let name: Vec<_> = format!("PrismGlassWgcTest-{}", std::process::id())
                    .encode_utf16()
                    .chain([0])
                    .collect();
                let test = CreateDesktopW(
                    PCWSTR(name.as_ptr()),
                    PCWSTR::null(),
                    None,
                    DESKTOP_CONTROL_FLAGS(0),
                    0x0083,
                    None,
                )?;
                if let Err(error) = SetThreadDesktop(test) {
                    let _ = CloseDesktop(test);
                    return Err(error.into());
                }
                Ok(Self { previous, test })
            }
        }
    }

    impl Drop for IsolatedDesktop {
        fn drop(&mut self) {
            unsafe {
                let _ = SetThreadDesktop(self.previous);
                let _ = CloseDesktop(self.test);
            }
        }
    }

    struct FixtureWindow(HWND);

    impl Drop for FixtureWindow {
        fn drop(&mut self) {
            unsafe {
                let _ = DestroyWindow(self.0);
            }
        }
    }

    unsafe extern "system" fn fixture_proc(
        hwnd: HWND,
        message: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        unsafe {
            if message == WM_PAINT {
                let mut paint = PAINTSTRUCT::default();
                let dc = BeginPaint(hwnd, &mut paint);
                let brush = CreateSolidBrush(COLORREF(FIXTURE_COLOR.load(Ordering::Relaxed)));
                FillRect(dc, &paint.rcPaint, brush);
                let _ = DeleteObject(brush.into());
                let _ = EndPaint(hwnd, &paint);
                FIXTURE_PAINTS.fetch_add(1, Ordering::Relaxed);
                return LRESULT(0);
            }
            DefWindowProcW(hwnd, message, wparam, lparam)
        }
    }

    #[test]
    #[ignore = "samples an owned fixture on an unswitched desktop or, when explicitly enabled, the built-in screen"]
    fn guarded_window_capture_and_display_wallpaper_fallback() -> Result<()> {
        let physical = std::env::var("PRISMGLASS_WGC_VERIFY_INTERNAL").as_deref() == Ok("1");
        let _desktop = (!physical).then(IsolatedDesktop::create).transpose()?;
        let _ = unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
        let monitor = if physical {
            internal_monitor()?
        } else {
            RECT {
                left: 0,
                top: 0,
                right: 1280,
                bottom: 720,
            }
        };
        let left = monitor.left + 120;
        let top = monitor.top + 155;
        FIXTURE_COLOR.store(0x005563dc, Ordering::Relaxed);
        let _runtime = WinRuntime::enter()?;
        let graphics = if physical {
            Graphics::for_display(Graphics::preferred_display_adapter(true))?
        } else {
            Graphics::new()?
        };
        let backing = graphics.reference_wallpaper(Theme::Sky)?;
        let material = OpticalMaterial::default();
        let [width, height] = size_of_rect(monitor);
        let area = [
            monitor.left as f32,
            monitor.top as f32,
            width as f32,
            height as f32,
        ];
        let origin = [(left + 30) as f32, (top + 24) as f32];
        let region = GlassRegion::rounded([0., 0., 100., 55.], 12.);
        if physical {
            let prewarm = GlassFrame::new(
                GlassScene::new(None, &backing, area),
                origin,
                1.,
                Theme::Sky,
                &material,
            );
            let _ = graphics.glass_bgra(100, 55, &prewarm, &[region])?;
        }
        let window = unsafe {
            let instance = HINSTANCE(GetModuleHandleW(None)?.0);
            let class = w!("PrismGlassWgcFixture");
            if RegisterClassW(&WNDCLASSW {
                lpfnWndProc: Some(fixture_proc),
                lpszClassName: class,
                hInstance: instance,
                ..Default::default()
            }) == 0
            {
                return Err("Cannot register capture fixture".into());
            }
            let window = FixtureWindow(CreateWindowExW(
                WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TOPMOST,
                class,
                w!("PrismGlass controlled optical sample"),
                WS_POPUP,
                left,
                top,
                256,
                160,
                None,
                None,
                Some(instance),
                None,
            )?);
            let _ = ShowWindow(window.0, SW_SHOWNOACTIVATE);
            let _ = UpdateWindow(window.0);
            let _ = GdiFlush();
            let _ = DwmFlush();
            window
        };
        assert!(
            Source::foreground(window.0).is_none(),
            "product must never capture its own windows"
        );
        let source = Source::from_window(window.0, SourceKind::Wallpaper, true)
            .ok_or("No isolated sample window")?;
        let after = qpc_time()?;
        let mut capture = match Capture::new(&graphics, source) {
            Ok(capture) => capture,
            Err(error) if !physical && error.to_string().contains("did not expose pixels") => {
                println!(
                    "Unswitched desktop · Windows supplied no capture pixels · wallpaper fallback retained"
                );
                return Ok(());
            }
            Err(error) => return Err(format!("Opening controlled WGC source: {error}").into()),
        };
        unsafe {
            let _ = InvalidateRect(Some(window.0), None, false);
            let _ = UpdateWindow(window.0);
            let _ = GdiFlush();
            let _ = DwmFlush();
        }
        let mut serial = 0;
        let mut located = None;
        let expires = Instant::now() + Duration::from_millis(1250);
        while Instant::now() < expires {
            if let Some(frame) = capture
                .latest_since(&graphics, &mut serial, true, Some(after))
                .map_err(|error| format!("Reading first controlled WGC frame: {error}"))?
            {
                located = Some(frame);
                break;
            }
            thread::sleep(Duration::from_millis(20));
        }
        let read = located.ok_or("No WGC pixels returned from the fixture")?;
        let mut frame = GlassFrame::new(
            GlassScene::new(None, &backing, area).with_capture(None, Some(&read)),
            origin,
            1.,
            Theme::Sky,
            &material,
        );
        frame.strength = 0.;
        let pixel = |frame: &GlassFrame<'_>| -> Result<[u8; 4]> {
            let sample = graphics.glass_bgra(100, 55, frame, &[region])?;
            Ok(sample[(27 * 100 + 50) * 4..(27 * 100 + 51) * 4].try_into()?)
        };
        let observed = pixel(&frame)?;
        assert!(
            observed[2] > 200 && observed[0] < 108,
            "fixture color was not sampled: {observed:?}"
        );
        frame.scene = GlassScene::new(None, &backing, area).with_capture(Some(&read), None);
        assert_eq!(
            pixel(&frame)?,
            observed,
            "dynamic wallpaper source did not use the same physical mapping"
        );
        let cropped = RECT {
            left: left + 12,
            top: top + 12,
            right: left + 200,
            bottom: top + 128,
        };
        let frozen = capture.wallpaper_texture(&graphics, read.clone(), cropped)?;
        assert_eq!(frozen.bounds, cropped);
        frame.scene = GlassScene::new(None, &backing, area).with_capture(Some(&frozen), None);
        assert_eq!(pixel(&frame)?, observed);
        let paints = FIXTURE_PAINTS.load(Ordering::Relaxed);
        FIXTURE_COLOR.store(0x00d08a32, Ordering::Relaxed);
        unsafe {
            let _ = InvalidateRect(Some(window.0), None, false);
            let _ = UpdateWindow(window.0);
            let _ = GdiFlush();
            let _ = DwmFlush();
        }
        assert!(
            FIXTURE_PAINTS.load(Ordering::Relaxed) > paints,
            "the sample window did not paint the second color"
        );
        let mut animated = observed;
        let expires = Instant::now() + Duration::from_millis(1250);
        while Instant::now() < expires {
            if let Some(changed) = capture.latest(&graphics, &mut serial, true)? {
                let refreshed = GlassFrame {
                    scene: GlassScene::new(None, &backing, area).with_capture(Some(&changed), None),
                    ..frame
                };
                animated = pixel(&refreshed)?;
                if animated[0] > 180 && animated[2] < 75 {
                    break;
                }
            }
            thread::sleep(Duration::from_millis(20));
        }
        assert!(
            animated[0] > 180 && animated[2] < 75,
            "new native frame was not sampled: {animated:?}, capture serial {serial}"
        );
        assert_eq!(
            pixel(&frame)?,
            observed,
            "manual snapshot updated after capture"
        );
        unsafe {
            SetWindowDisplayAffinity(window.0, WDA_EXCLUDEFROMCAPTURE)
                .map_err(|error| format!("Fixture display protection: {error}"))?;
        }
        assert!(
            excluded(window.0),
            "Windows protection flag did not read back"
        );
        assert!(
            capture.latest(&graphics, &mut serial, true)?.is_none(),
            "protected window produced stale captured content"
        );
        frame.scene = GlassScene::new(None, &backing, area);
        let wallpaper = pixel(&frame)?;
        assert_ne!(wallpaper, observed);
        unsafe {
            let _ = ShowWindow(window.0, SW_HIDE);
        }
        assert!(
            capture.latest(&graphics, &mut serial, true)?.is_none(),
            "hidden window source was retained"
        );
        let output = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../artifacts/prismglass-rust-desktop/optical")
            .join(if physical {
                "wgc-internal.json"
            } else {
                "wgc-isolated.json"
            });
        fs::write(
            output,
            serde_json::to_string_pretty(&serde_json::json!({
                "backend":graphics.backend, "nativeWindowCapture":true, "sameProcessExcluded":true,
                "physicalBuiltInPanel":physical, "monitorPhysical":[monitor.left,monitor.top,width,height],
                "visibleFixtureBGRA":observed, "changedFixtureBGRA":animated, "wallpaperFallbackBGRA":wallpaper,
                "protectionReadBack":true, "protectedTextureDropped":true, "hiddenTextureDropped":true,
                "captureAfterRequestQpc":true, "manualSnapshotCroppedAndFrozen":true
            }))?,
        )?;
        println!(
            "WGC · fresh frame {observed:?} remained frozen after {animated:?} · protected source drops to wallpaper {wallpaper:?}"
        );
        Ok(())
    }
}
