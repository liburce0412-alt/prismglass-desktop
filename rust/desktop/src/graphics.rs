use std::{
    cell::{OnceCell, RefCell},
    collections::BTreeMap,
    os::windows::ffi::OsStrExt,
    path::{Path, PathBuf},
    slice,
};

use windows::Win32::{
    Foundation::{HMODULE, HWND, LUID},
    Graphics::{
        Direct2D::{Common::*, *},
        Direct3D::{Fxc::D3DCompile, *},
        Direct3D11::*,
        DirectComposition::*,
        DirectWrite::*,
        Dxgi::{Common::*, *},
        Imaging::{
            CLSID_WICImagingFactory, GUID_WICPixelFormat32bppPBGRA, IWICImagingFactory,
            IWICPalette, WICBitmapDitherTypeNone, WICBitmapPaletteTypeCustom,
        },
    },
    Storage::FileSystem::FILE_FLAGS_AND_ATTRIBUTES,
    System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance},
    UI::{
        Controls::{IImageList, ILD_TRANSPARENT},
        Shell::{
            SHFILEINFOW, SHGFI_ICON, SHGFI_LARGEICON, SHGFI_SYSICONINDEX, SHGSI_ICON,
            SHGSI_SYSICONINDEX, SHGetFileInfoW, SHGetImageList, SHGetStockIconInfo,
            SHIL_EXTRALARGE, SHSTOCKICONID, SHSTOCKICONINFO, SIID_RECYCLER, SIID_RECYCLERFULL,
        },
        WindowsAndMessaging::{DestroyIcon, GetSystemMetrics, HICON, SM_CMONITORS},
    },
};
use windows::core::{IUnknown, Interface, PCSTR, PCWSTR, s, w};
use windows_numerics::{Matrix3x2, Vector2};

use crate::{
    Result,
    desktop::{Action, DesktopFrame},
    dock::Rect,
    island::{Accent, Panel, PanelMode, PanelRowRole, Visual},
    presentation_trace::{self, PresentationTrace},
    startup::{PEN_ANGLE, Shot, Theme, WAIT_AXES, WAIT_CENTER, WAIT_ROLL, ease, rim_point},
    status_bar::{self, Action as BarAction},
    wallpaper::{Apartment, Wallpaper},
};

#[path = "garden_art.rs"]
mod garden_art;
#[path = "island_ink.rs"]
mod island_ink;
#[path = "rail_icons.rs"]
pub(crate) mod rail_icons;
#[path = "optical.rs"]
mod optical;
pub use optical::{
    CAPTURE_INTERVAL_MS, GLASS_STYLES, GlassFrame, GlassMotion, GlassRegion, GlassScene,
    LiveBackdrop, LiveTexture, OpticalMaterial, WallpaperSnapshot, WindowPreviewCapture,
};
pub(crate) use optical::{WallpaperIdentity, wallpaper_snapshot_identity};

const FORMAT: DXGI_FORMAT = DXGI_FORMAT_B8G8R8A8_UNORM;

#[repr(C)]
struct Uniforms {
    frame: [f32; 4],
    lens: [f32; 4],
    motion: [f32; 4],
    glint: [f32; 4],
    image_transform: [f32; 4],
    image_border: [f32; 4],
}

pub struct Graphics {
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    dxgi: IDXGIDevice,
    d2d_factory: ID2D1Factory1,
    pub(crate) d2d: ID2D1DeviceContext,
    write: IDWriteFactory,
    vs: ID3D11VertexShader,
    ps: ID3D11PixelShader,
    constants: ID3D11Buffer,
    sampler: ID3D11SamplerState,
    optical: OnceCell<std::result::Result<optical::Pipeline, String>>,
    ink_shadow: OnceCell<Option<ID2D1Effect>>,
    wish_ink: OnceCell<Option<ID2D1LinearGradientBrush>>,
    garden: RefCell<Option<(usize, ID2D1Bitmap1)>>,
    controls: OnceCell<rail_icons::Icons>,
    lettering: Vec<(Vector2, f32)>,
    icons: [Option<ID2D1Bitmap1>; Action::ALL.len()],
    recycle_icons: [Option<ID2D1Bitmap1>; 2],
    shortcut_icons: RefCell<BTreeMap<PathBuf, Option<ID2D1Bitmap1>>>,
    pub backend: &'static str,
    presentation_trace: Option<PresentationTrace>,
}

pub struct Target {
    texture: ID3D11Texture2D,
    rtv: ID3D11RenderTargetView,
    bitmap: ID2D1Bitmap1,
    pub width: u32,
    pub height: u32,
}

#[derive(Clone)]
pub struct WallpaperTexture {
    view: ID3D11ShaderResourceView,
    mapping: [f32; 4],
    border: [f32; 3],
    tile: bool,
}

pub struct Composition {
    window: HWND,
    chain: IDXGISwapChain1,
    _target: IDCompositionTarget,
    _visual: IDCompositionVisual,
    device: IDCompositionDevice,
    effect: IDCompositionEffectGroup,
}

fn shader(entry: PCSTR, profile: PCSTR) -> Result<ID3DBlob> {
    compile_shader(
        include_bytes!("scene.hlsl"),
        s!("scene.hlsl"),
        entry,
        profile,
    )
}

fn compile_shader(
    source: &[u8],
    filename: PCSTR,
    entry: PCSTR,
    profile: PCSTR,
) -> Result<ID3DBlob> {
    let mut blob = None;
    let mut diagnostics = None;
    let result = unsafe {
        D3DCompile(
            source.as_ptr().cast(),
            source.len(),
            filename,
            None,
            None::<&ID3DInclude>,
            entry,
            profile,
            0,
            0,
            &mut blob,
            Some(&mut diagnostics),
        )
    };
    if let Err(error) = result {
        let notes = diagnostics.as_ref().map(blob_data).unwrap_or_default();
        return Err(format!("D3DCompile {error}: {}", String::from_utf8_lossy(notes)).into());
    }
    Ok(blob.ok_or("D3DCompile produced no shader")?)
}

fn blob_data(blob: &ID3DBlob) -> &[u8] {
    unsafe { slice::from_raw_parts(blob.GetBufferPointer().cast(), blob.GetBufferSize()) }
}

fn blend_position(a: Vector2, b: Vector2, t: f32) -> Vector2 {
    point(a.X + (b.X - a.X) * t, a.Y + (b.Y - a.Y) * t)
}

fn point(x: f32, y: f32) -> Vector2 {
    Vector2 { X: x, Y: y }
}

fn color(r: f32, g: f32, b: f32, a: f32) -> D2D1_COLOR_F {
    D2D1_COLOR_F { r, g, b, a }
}

fn rect(left: f32, top: f32, right: f32, bottom: f32) -> D2D_RECT_F {
    D2D_RECT_F {
        left,
        top,
        right,
        bottom,
    }
}

fn physical(bounds: Rect) -> D2D_RECT_F {
    rect(
        bounds.left as f32,
        bounds.top as f32,
        bounds.right as f32,
        bounds.bottom as f32,
    )
}

fn relative(bounds: Rect, origin: [f32; 2]) -> [f32; 4] {
    [
        bounds.left as f32 - origin[0],
        bounds.top as f32 - origin[1],
        bounds.width() as f32,
        bounds.height() as f32,
    ]
}

fn lettering() -> Vec<(Vector2, f32)> {
    // One original cursive stroke. Coordinates are cubic control points, in writing order.
    const CURVES: [[f32; 6]; 27] = [
        [15., -39., 21., -55., 28., -43.],
        [36., -30., 14., -2., 30., 0.],
        [44., 2., 57., -22., 62., -36.],
        [56., -20., 53., 4., 66., 0.],
        [81., -4., 91., -34., 84., -42.],
        [79., -49., 73., -16., 100., -23.],
        [118., -27., 135., -44., 123., -43.],
        [104., -43., 94., -19., 103., -5.],
        [112., 9., 135., -5., 147., -30.],
        [164., -58., 172., -87., 163., -86.],
        [148., -86., 137., -31., 142., -13.],
        [146., 5., 154., 7., 165., -2.],
        [176., -14., 192., -45., 199., -36.],
        [192., -46., 167., -37., 170., -15.],
        [172., 10., 189., 9., 209., -26.],
        [221., -46., 238., -46., 235., -29.],
        [233., -10., 213., 10., 205., -4.],
        [196., -21., 220., -50., 233., -39.],
        [245., -26., 252., -29., 263., -40.],
        [262., -30., 253., -8., 253., -1.],
        [263., -22., 280., -45., 292., -40.],
        [299., -35., 286., -11., 288., -3.],
        [297., -21., 315., -44., 326., -38.],
        [336., -32., 317., -11., 328., -3.],
        [345., 6., 369., -28., 368., -38.],
        [363., -52., 337., -19., 349., -4.],
        [359., 11., 385., -3., 404., -18.],
    ];
    let mut position = point(0., -20.);
    let mut vertices = vec![(position, 0.)];
    let mut distance = 0.;
    for [x1, y1, x2, y2, x3, y3] in CURVES {
        let a = position;
        let b = point(x1, y1);
        let c = point(x2, y2);
        let d = point(x3, y3);
        for sample in 1..=12 {
            let t = sample as f32 / 12.;
            let s = 1. - t;
            let next = point(
                s * s * s * a.X + 3. * s * s * t * b.X + 3. * s * t * t * c.X + t * t * t * d.X,
                s * s * s * a.Y + 3. * s * s * t * b.Y + 3. * s * t * t * c.Y + t * t * t * d.Y,
            );
            distance += (next.X - position.X).hypot(next.Y - position.Y);
            vertices.push((next, distance));
            position = next;
        }
    }
    vertices
}

fn system_icons(
    d2d: &ID2D1DeviceContext,
) -> Result<(
    [Option<ID2D1Bitmap1>; Action::ALL.len()],
    [Option<ID2D1Bitmap1>; 2],
)> {
    let _com = Apartment::new()?;
    let factory = imaging_factory()?;
    Ok((
        Action::ALL.map(|action| shell_icon(d2d, &factory, &action.executable()?)),
        [SIID_RECYCLER, SIID_RECYCLERFULL].map(|kind| stock_icon(d2d, &factory, kind)),
    ))
}

pub(crate) fn imaging_factory() -> windows::core::Result<IWICImagingFactory> {
    unsafe {
        CoCreateInstance(
            &CLSID_WICImagingFactory,
            None::<&IUnknown>,
            CLSCTX_INPROC_SERVER,
        )
    }
}

fn shell_icon(
    d2d: &ID2D1DeviceContext,
    factory: &IWICImagingFactory,
    path: &Path,
) -> Option<ID2D1Bitmap1> {
    bitmap_for_icon(d2d, factory, shell_hicon(path)?)
}

pub(crate) fn shell_hicon(path: &Path) -> Option<HICON> {
    let source: Vec<_> = path.as_os_str().encode_wide().chain([0]).collect();
    unsafe {
        let mut file = SHFILEINFOW::default();
        let indexed = SHGetFileInfoW(
            PCWSTR(source.as_ptr()),
            FILE_FLAGS_AND_ATTRIBUTES(0),
            Some(&mut file),
            size_of::<SHFILEINFOW>() as u32,
            SHGFI_SYSICONINDEX,
        );
        if indexed != 0 {
            if let Some(icon) = large_icon(file.iIcon) {
                return Some(icon);
            }
        }
        let found = SHGetFileInfoW(
            PCWSTR(source.as_ptr()),
            FILE_FLAGS_AND_ATTRIBUTES(0),
            Some(&mut file),
            size_of::<SHFILEINFOW>() as u32,
            SHGFI_ICON | SHGFI_LARGEICON,
        );
        if found == 0 || file.hIcon.is_invalid() {
            return None;
        }
        Some(file.hIcon)
    }
}

fn large_icon(index: i32) -> Option<HICON> {
    unsafe {
        SHGetImageList::<IImageList>(SHIL_EXTRALARGE as i32)
            .ok()?
            .GetIcon(index, ILD_TRANSPARENT.0)
            .ok()
    }
}

fn stock_icon(
    d2d: &ID2D1DeviceContext,
    factory: &IWICImagingFactory,
    kind: SHSTOCKICONID,
) -> Option<ID2D1Bitmap1> {
    let mut stock = SHSTOCKICONINFO {
        cbSize: size_of::<SHSTOCKICONINFO>() as u32,
        ..Default::default()
    };
    unsafe {
        if SHGetStockIconInfo(kind, SHGSI_SYSICONINDEX, &mut stock).is_ok() {
            if let Some(bitmap) = large_icon(stock.iSysImageIndex)
                .and_then(|icon| bitmap_for_icon(d2d, factory, icon))
            {
                return Some(bitmap);
            }
        }
        SHGetStockIconInfo(kind, SHGSI_ICON, &mut stock).ok()?;
    }
    bitmap_for_icon(d2d, factory, stock.hIcon)
}

pub(crate) fn bitmap_for_icon(
    d2d: &ID2D1DeviceContext,
    factory: &IWICImagingFactory,
    icon: HICON,
) -> Option<ID2D1Bitmap1> {
    if icon.is_invalid() {
        return None;
    }
    unsafe {
        let bitmap = factory.CreateBitmapFromHICON(icon);
        let _ = DestroyIcon(icon);
        let converted = factory.CreateFormatConverter().ok()?;
        converted
            .Initialize(
                &bitmap.ok()?,
                &GUID_WICPixelFormat32bppPBGRA,
                WICBitmapDitherTypeNone,
                None::<&IWICPalette>,
                0.,
                WICBitmapPaletteTypeCustom,
            )
            .ok()?;
        d2d.CreateBitmapFromWicBitmap(&converted, None).ok()
    }
}

impl Graphics {
    pub fn preferred_display_adapter(internal_only: bool) -> Option<LUID> {
        if !internal_only && unsafe { GetSystemMetrics(SM_CMONITORS) } != 1 {
            return None;
        }
        let targets = prismglass_display::active_targets().ok()?;
        let (low, high) = prismglass_display::internal_render_adapter(&targets, internal_only)?;
        Some(LUID {
            LowPart: low,
            HighPart: high,
        })
    }

    pub fn new() -> Result<Self> {
        Self::for_display(None)
    }

    pub fn for_display(preferred: Option<LUID>) -> Result<Self> {
        if let Some(luid) = preferred {
            let create_on_target = || -> Result<Self> {
                let factory: IDXGIFactory4 =
                    unsafe { CreateDXGIFactory2(DXGI_CREATE_FACTORY_FLAGS(0))? };
                let adapter: IDXGIAdapter = unsafe { factory.EnumAdapterByLuid(luid)? };
                let (device, context) =
                    Self::create_device(Some(&adapter), D3D_DRIVER_TYPE_UNKNOWN)?;
                Self::from_device(device, context, "D3D11 hardware")
            };
            match create_on_target() {
                Ok(graphics) => return Ok(graphics),
                Err(error) => eprintln!(
                    "Internal display adapter {:08x}:{:08x} unavailable · using default D3D11 · {error}",
                    luid.HighPart as u32, luid.LowPart
                ),
            }
        }
        let (device, context, backend) = match Self::create_device(None, D3D_DRIVER_TYPE_HARDWARE) {
            Ok((device, context)) => (device, context, "D3D11 hardware"),
            Err(error) => {
                eprintln!("Hardware rendering unavailable: {error}");
                let (device, context) = Self::create_device(None, D3D_DRIVER_TYPE_WARP)?;
                (device, context, "D3D11 WARP")
            }
        };
        Self::from_device(device, context, backend)
    }

    fn create_device(
        adapter: Option<&IDXGIAdapter>,
        driver: D3D_DRIVER_TYPE,
    ) -> Result<(ID3D11Device, ID3D11DeviceContext)> {
        let mut device = None;
        let mut context = None;
        unsafe {
            D3D11CreateDevice(
                adapter,
                driver,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                None,
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                Some(&mut context),
            )?;
        }
        Ok((
            device.ok_or("Missing D3D11 device")?,
            context.ok_or("Missing D3D11 immediate context")?,
        ))
    }

    fn from_device(
        device: ID3D11Device,
        context: ID3D11DeviceContext,
        backend: &'static str,
    ) -> Result<Self> {
        let vertex = shader(s!("vertex"), s!("vs_4_0"))?;
        let pixel = shader(s!("pixel"), s!("ps_4_0"))?;
        unsafe {
            let dxgi = device.cast::<IDXGIDevice>()?;
            if let Ok(info) = dxgi.GetAdapter().and_then(|adapter| adapter.GetDesc()) {
                let end = info
                    .Description
                    .iter()
                    .position(|unit| *unit == 0)
                    .unwrap_or(info.Description.len());
                println!(
                    "D3D11 adapter · {} · 0x{:08x}:0x{:08x}",
                    String::from_utf16_lossy(&info.Description[..end]),
                    info.AdapterLuid.HighPart as u32,
                    info.AdapterLuid.LowPart,
                );
            }
            let d2d_factory: ID2D1Factory1 =
                D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
            let d2d = d2d_factory
                .CreateDevice(&dxgi)?
                .CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE)?;
            d2d.SetDpi(96., 96.);
            d2d.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            let write = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
            let mut vs = None;
            let mut ps = None;
            device.CreateVertexShader(
                blob_data(&vertex),
                None::<&ID3D11ClassLinkage>,
                Some(&mut vs),
            )?;
            device.CreatePixelShader(
                blob_data(&pixel),
                None::<&ID3D11ClassLinkage>,
                Some(&mut ps),
            )?;
            let mut constants = None;
            device.CreateBuffer(
                &D3D11_BUFFER_DESC {
                    ByteWidth: size_of::<Uniforms>() as u32,
                    Usage: D3D11_USAGE_DEFAULT,
                    BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
                    ..Default::default()
                },
                None,
                Some(&mut constants),
            )?;
            let mut sampler = None;
            device.CreateSamplerState(
                &D3D11_SAMPLER_DESC {
                    Filter: D3D11_FILTER_MIN_MAG_MIP_LINEAR,
                    AddressU: D3D11_TEXTURE_ADDRESS_CLAMP,
                    AddressV: D3D11_TEXTURE_ADDRESS_CLAMP,
                    AddressW: D3D11_TEXTURE_ADDRESS_CLAMP,
                    ComparisonFunc: D3D11_COMPARISON_NEVER,
                    MaxLOD: f32::MAX,
                    ..Default::default()
                },
                Some(&mut sampler),
            )?;
            let (icons, recycle_icons) = system_icons(&d2d).unwrap_or_default();
            println!("Shell icons cached: {} / 3", icons.iter().flatten().count());
            Ok(Self {
                device,
                context,
                dxgi,
                d2d_factory,
                d2d,
                write,
                vs: vs.ok_or("Missing vertex shader")?,
                ps: ps.ok_or("Missing pixel shader")?,
                constants: constants.ok_or("Missing scene constant buffer")?,
                sampler: sampler.ok_or("Missing scene texture sampler")?,
                optical: OnceCell::new(),
                ink_shadow: OnceCell::new(),
                wish_ink: OnceCell::new(),
                garden: RefCell::new(None),
                controls: OnceCell::new(),
                lettering: lettering(),
                icons,
                recycle_icons,
                shortcut_icons: RefCell::new(BTreeMap::new()),
                backend,
                presentation_trace: PresentationTrace::from_environment(),
            })
        }
    }

    fn shortcut_icon(&self, path: &Path) -> Option<ID2D1Bitmap1> {
        let mut icons = self.shortcut_icons.borrow_mut();
        if let Some(cached) = icons.get(path) {
            return cached.clone();
        }
        if icons.len() >= 64 {
            icons.clear();
        }
        let icon = Apartment::new().ok().and_then(|_com| {
            imaging_factory()
                .ok()
                .and_then(|factory| shell_icon(&self.d2d, &factory, path))
        });
        icons.insert(path.to_owned(), icon.clone());
        icon
    }

    fn texture(&self, width: u32, height: u32, cpu_read: bool) -> Result<ID3D11Texture2D> {
        self.create_texture(width, height, cpu_read, 1)
    }

    fn create_texture(
        &self,
        width: u32,
        height: u32,
        cpu_read: bool,
        levels: u32,
    ) -> Result<ID3D11Texture2D> {
        debug_assert!(!cpu_read || levels == 1);
        let mut texture = None;
        let desc = D3D11_TEXTURE2D_DESC {
            Width: width,
            Height: height,
            MipLevels: levels,
            ArraySize: 1,
            Format: FORMAT,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Usage: if cpu_read {
                D3D11_USAGE_STAGING
            } else {
                D3D11_USAGE_DEFAULT
            },
            BindFlags: if cpu_read {
                0
            } else {
                (D3D11_BIND_RENDER_TARGET | D3D11_BIND_SHADER_RESOURCE).0 as u32
            },
            CPUAccessFlags: if cpu_read {
                D3D11_CPU_ACCESS_READ.0 as u32
            } else {
                0
            },
            MiscFlags: if levels > 1 {
                D3D11_RESOURCE_MISC_GENERATE_MIPS.0 as u32
            } else {
                0
            },
            ..Default::default()
        };
        unsafe {
            self.device
                .CreateTexture2D(&desc, None, Some(&mut texture))?;
        }
        Ok(texture.ok_or("Missing D3D11 texture")?)
    }

    // Prepare the reducing pyramid once per wallpaper change. Limit the
    // extra allocation to ~12 MiB per screen. Streaming captures, swapchain
    // buffers and Direct2D targets stay single-level and never regenerate it
    // as the pointer moves. SampleLevel clamps to zero on such resources.
    fn cached_scene(
        &self,
        width: u32,
        height: u32,
        write: impl FnOnce(&ID3D11Texture2D),
    ) -> Result<ID3D11ShaderResourceView> {
        let can_reduce = width.saturating_mul(height) <= 4096 * 2304
            && width.max(height) >= 8
            && unsafe { self.device.CheckFormatSupport(FORMAT) }
                .is_ok_and(|flags| flags & D3D11_FORMAT_SUPPORT_MIP_AUTOGEN.0 as u32 != 0);
        let reduced = can_reduce
            .then(|| self.create_texture(width, height, false, 4).ok())
            .flatten();
        let (texture, mips) = match reduced {
            Some(texture) => (texture, true),
            None => (self.texture(width, height, false)?, false),
        };
        write(&texture);
        let view = self.resource(&texture)?;
        if mips {
            unsafe { self.context.GenerateMips(&view) };
        }
        Ok(view)
    }

    pub fn target(&self, width: u32, height: u32) -> Result<Target> {
        let texture = self.texture(width, height, false)?;
        let mut rtv = None;
        unsafe {
            self.device
                .CreateRenderTargetView(&texture, None, Some(&mut rtv))?;
            let surface = texture.cast::<IDXGISurface>()?;
            let bitmap = self.d2d.CreateBitmapFromDxgiSurface(
                &surface,
                Some(&D2D1_BITMAP_PROPERTIES1 {
                    pixelFormat: D2D1_PIXEL_FORMAT {
                        format: FORMAT,
                        alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                    },
                    dpiX: 96.,
                    dpiY: 96.,
                    bitmapOptions: D2D1_BITMAP_OPTIONS_TARGET | D2D1_BITMAP_OPTIONS_CANNOT_DRAW,
                    ..Default::default()
                }),
            )?;
            Ok(Target {
                texture,
                bitmap,
                rtv: rtv.ok_or("Missing render target view")?,
                width,
                height,
            })
        }
    }

    /// Normal startup, timeout, failure and replay use a flat system color until
    /// a per-monitor sample is ready. The synthetic scenery is opt-in QA data.
    pub(crate) fn initial_backdrop(&self, theme: Theme, fixture: bool) -> Result<ID3D11ShaderResourceView> {
        if fixture {
            self.reference_wallpaper(theme)
        } else {
            Ok(self.upload_wallpaper(crate::wallpaper::neutral())?.view)
        }
    }

    pub fn reference_wallpaper(&self, theme: Theme) -> Result<ID3D11ShaderResourceView> {
        let reference = self.target(1280, 720)?;
        self.paint_reference(&reference, theme);
        self.cached_scene(reference.width, reference.height, |image| unsafe {
            self.context.CopySubresourceRegion(image, 0, 0, 0, 0, &reference.texture, 0, None);
        })
    }

    pub fn paint_reference(&self, target: &Target, theme: Theme) {
        self.pixels(
            target,
            None,
            None,
            &Uniforms {
                frame: [
                    target.width as f32,
                    target.height as f32,
                    (theme == Theme::Astro) as u32 as f32,
                    0.,
                ],
                lens: [0.; 4],
                motion: [0., 1., 0., 0.],
                glint: [0.; 4],
                image_transform: [0.; 4],
                image_border: [0.; 4],
            },
        );
    }

    pub fn upload_wallpaper(&self, wallpaper: Wallpaper) -> Result<WallpaperTexture> {
        let view = self.cached_scene(wallpaper.width, wallpaper.height, |texture| unsafe {
            self.context.UpdateSubresource(
                texture,
                0,
                None,
                wallpaper.pixels.as_ptr().cast(),
                wallpaper.width * 4,
                0,
            );
        })?;
        Ok(WallpaperTexture {
            view,
            mapping: wallpaper.transform,
            border: wallpaper.border,
            tile: wallpaper.tile,
        })
    }

    fn resource(&self, texture: &ID3D11Texture2D) -> Result<ID3D11ShaderResourceView> {
        let mut view = None;
        unsafe {
            self.device
                .CreateShaderResourceView(texture, None, Some(&mut view))?;
        }
        Ok(view.ok_or("Missing wallpaper texture view")?)
    }

    fn pixels(
        &self,
        target: &Target,
        backdrop: Option<&ID3D11ShaderResourceView>,
        wallpaper: Option<&WallpaperTexture>,
        uniform: &Uniforms,
    ) {
        unsafe {
            let context = &self.context;
            context.ClearState();
            context.OMSetRenderTargets(
                Some(&[Some(target.rtv.clone())]),
                None::<&ID3D11DepthStencilView>,
            );
            context.RSSetViewports(Some(&[D3D11_VIEWPORT {
                Width: target.width as f32,
                Height: target.height as f32,
                MaxDepth: 1.,
                ..Default::default()
            }]));
            context.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            context.UpdateSubresource(
                &self.constants,
                0,
                None,
                (uniform as *const Uniforms).cast(),
                0,
                0,
            );
            context.VSSetShader(&self.vs, None);
            context.PSSetShader(&self.ps, None);
            context.PSSetConstantBuffers(0, Some(&[Some(self.constants.clone())]));
            context.PSSetSamplers(0, Some(&[Some(self.sampler.clone())]));
            context.PSSetShaderResources(
                0,
                Some(&[backdrop.cloned(), wallpaper.map(|wall| wall.view.clone())]),
            );
            context.Draw(3, 0);
            context.OMSetRenderTargets(None, None::<&ID3D11DepthStencilView>);
            context.PSSetShaderResources(0, Some(&[None, None]));
        }
    }

    pub fn compose(&self, hwnd: HWND, width: u32, height: u32) -> Result<Composition> {
        self.attach(hwnd, width, height, DXGI_ALPHA_MODE_IGNORE)
    }

    pub fn compose_layer(&self, hwnd: HWND, width: u32, height: u32) -> Result<Composition> {
        self.attach(hwnd, width, height, DXGI_ALPHA_MODE_PREMULTIPLIED)
    }

    fn attach(
        &self,
        hwnd: HWND,
        width: u32,
        height: u32,
        alpha: DXGI_ALPHA_MODE,
    ) -> Result<Composition> {
        unsafe {
            let factory: IDXGIFactory2 = CreateDXGIFactory2(DXGI_CREATE_FACTORY_FLAGS(0))?;
            let chain = factory.CreateSwapChainForComposition(
                &self.device,
                &DXGI_SWAP_CHAIN_DESC1 {
                    Width: width,
                    Height: height,
                    Format: FORMAT,
                    SampleDesc: DXGI_SAMPLE_DESC {
                        Count: 1,
                        Quality: 0,
                    },
                    BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
                    BufferCount: 2,
                    Scaling: DXGI_SCALING_STRETCH,
                    SwapEffect: DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL,
                    AlphaMode: alpha,
                    ..Default::default()
                },
                None::<&IDXGIOutput>,
            )?;
            let device: IDCompositionDevice = DCompositionCreateDevice(&self.dxgi)?;
            let target = device.CreateTargetForHwnd(hwnd, true)?;
            let visual = device.CreateVisual()?;
            let effect = device.CreateEffectGroup()?;
            visual.SetEffect(&effect)?;
            visual.SetContent(&chain)?;
            target.SetRoot(&visual)?;
            device.Commit()?;
            Ok(Composition {
                window: hwnd,
                chain,
                _target: target,
                _visual: visual,
                device,
                effect,
            })
        }
    }

    pub fn draw_preview_controls(&self, composition: &Composition, frame: &Target) -> Result<()> {
        let Some(image) = prismglass_display::chrome::lamp_image(composition.window) else {
            return Ok(());
        };
        let width = image.width as u32;
        let height = image.height as u32;
        let bitmap = unsafe {
            self.d2d.CreateBitmap(
                D2D_SIZE_U { width, height },
                Some(image.pixels.as_ptr().cast()),
                width * 4,
                &D2D1_BITMAP_PROPERTIES1 {
                    pixelFormat: D2D1_PIXEL_FORMAT {
                        format: FORMAT,
                        alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                    },
                    dpiX: 96.,
                    dpiY: 96.,
                    ..Default::default()
                },
            )?
        };
        let area = rect(
            image.left as f32,
            0.,
            (image.left + image.width) as f32,
            image.height as f32,
        );
        self.paint_overlay(frame, || {
            unsafe {
                self.d2d.DrawBitmap(
                    &bitmap,
                    Some(&area),
                    1.,
                    D2D1_INTERPOLATION_MODE_NEAREST_NEIGHBOR,
                    None,
                    None,
                );
            }
            Ok(())
        })
    }

    pub fn present(&self, composition: &Composition, frame: &Target) -> Result<()> {
        self.flip(composition, frame, 1)
    }

    pub fn flip(&self, composition: &Composition, frame: &Target, interval: u32) -> Result<()> {
        self.submit(composition, frame, interval, DXGI_PRESENT(0))
            .map(|_| ())
    }

    pub fn try_flip(&self, composition: &Composition, frame: &Target) -> Result<bool> {
        self.submit(composition, frame, 0, DXGI_PRESENT_DO_NOT_WAIT)
    }

    fn submit(
        &self,
        composition: &Composition,
        frame: &Target,
        interval: u32,
        flags: DXGI_PRESENT,
    ) -> Result<bool> {
        unsafe {
            let copy_started = self
                .presentation_trace
                .as_ref()
                .map_or(0, |_| presentation_trace::timestamp());
            let buffer: ID3D11Texture2D = composition.chain.GetBuffer(0)?;
            self.context.CopyResource(&buffer, &frame.texture);
            let present_started = self
                .presentation_trace
                .as_ref()
                .map_or(0, |_| presentation_trace::timestamp());
            let result = composition.chain.Present(interval, flags);
            if let Some(trace) = &self.presentation_trace {
                trace.record(
                    composition.window,
                    &composition.chain,
                    copy_started,
                    present_started,
                    result.is_ok(),
                );
            }
            if flags == DXGI_PRESENT_DO_NOT_WAIT && result == DXGI_ERROR_WAS_STILL_DRAWING {
                return Ok(false);
            }
            result.ok()?;
            Ok(true)
        }
    }

    pub fn acknowledge(&self, composition: &Composition) -> Result<()> {
        unsafe {
            self.device.GetDeviceRemovedReason()?;
            composition.device.WaitForCommitCompletion()?;
            windows::Win32::Graphics::Dwm::DwmFlush()?;
        }
        Ok(())
    }

    pub fn capture_buffer(&self, frame: &Target) -> Result<ID3D11Texture2D> {
        self.texture(frame.width, frame.height, true)
    }

    pub fn read_pixels(
        &self,
        frame: &Target,
        staging: &ID3D11Texture2D,
        pixels: &mut Vec<u8>,
    ) -> Result<()> {
        let row_bytes = frame.width as usize * 4;
        pixels.resize(row_bytes * frame.height as usize, 0);
        unsafe {
            self.context.CopyResource(staging, &frame.texture);
            let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
            self.context
                .Map(staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))?;
            for (row, destination) in pixels.chunks_exact_mut(row_bytes).enumerate() {
                let source = mapped
                    .pData
                    .cast::<u8>()
                    .add(row * mapped.RowPitch as usize);
                destination.copy_from_slice(slice::from_raw_parts(source, row_bytes));
            }
            self.context.Unmap(staging, 0);
        }
        Ok(())
    }

    pub fn draw(
        &self,
        target: &Target,
        backdrop: &ID3D11ShaderResourceView,
        wallpaper: Option<&WallpaperTexture>,
        theme: Theme,
        shot: Shot,
        desktop: &DesktopFrame,
    ) -> Result<()> {
        self.draw_startup(target, backdrop, wallpaper, theme, shot, Some(desktop))
    }

    pub fn draw_cover(
        &self,
        target: &Target,
        backdrop: &ID3D11ShaderResourceView,
        wallpaper: Option<&WallpaperTexture>,
        theme: Theme,
        shot: Shot,
    ) -> Result<()> {
        self.draw_startup(target, backdrop, wallpaper, theme, shot, None)
    }

    fn draw_startup(
        &self,
        target: &Target,
        backdrop: &ID3D11ShaderResourceView,
        wallpaper: Option<&WallpaperTexture>,
        theme: Theme,
        shot: Shot,
        desktop: Option<&DesktopFrame>,
    ) -> Result<()> {
        let width = target.width as f32;
        let height = target.height as f32;
        let scale = (width * 540. / (height * 780.)).min(1.);
        let [glint_x, glint_y] = rim_point(shot.center, shot.axes, shot.roll, shot.glint_angle);
        let glint_strength = (1. - ease(0., 0.025, shot.writing)) * (1. - shot.handoff);
        self.pixels(
            target,
            Some(backdrop),
            wallpaper,
            &Uniforms {
                frame: [
                    width,
                    height,
                    (theme == Theme::Astro) as u32 as f32,
                    shot.handoff,
                ],
                lens: [shot.center[0], shot.center[1], shot.axes[0], shot.axes[1]]
                    .map(|value| value * scale),
                motion: [
                    shot.roll,
                    0.,
                    glint_strength,
                    wallpaper.map_or(0., |wall| if wall.tile { 2. } else { 1. }),
                ],
                glint: [glint_x * scale, glint_y * scale, 0., 0.],
                image_transform: wallpaper.map_or([0.; 4], |wall| wall.mapping),
                image_border: wallpaper.map_or([0.; 4], |wall| {
                    [wall.border[0], wall.border[1], wall.border[2], 0.]
                }),
            },
        );
        self.paint_overlay(target, || self.overlay(width, height, theme, shot, desktop))
    }

    pub(crate) fn paint_overlay(
        &self,
        target: &Target,
        paint: impl FnOnce() -> Result<()>,
    ) -> Result<()> {
        unsafe {
            self.d2d.SetTarget(&target.bitmap);
            self.d2d.BeginDraw();
            let result = paint();
            let end = self.d2d.EndDraw(None, None);
            self.d2d.SetTarget(None::<&ID2D1Image>);
            result?;
            end?;
        }
        Ok(())
    }

    pub(crate) fn paint_glass_ink(
        &self,
        target: &Target,
        scale: f32,
        paint: impl FnOnce() -> Result<()>,
    ) -> Result<()> {
        unsafe {
            let ink = self.d2d.CreateCommandList()?;
            self.d2d.SetTarget(&ink);
            self.d2d.BeginDraw();
            let painted = paint();
            let ended = self.d2d.EndDraw(None, None);
            self.d2d.SetTarget(None::<&ID2D1Image>);
            painted?;
            ended?;
            ink.Close()?;
            // glass-typography.css applies the same dark lettering shadow to both themes.
            let shadow = self
                .ink_shadow
                .get_or_init(|| {
                    let shadow = self.d2d.CreateEffect(&CLSID_D2D1Shadow).ok()?;
                    let color = [6_f32 / 255., 14. / 255., 28. / 255., 0.72]
                        .map(f32::to_ne_bytes)
                        .concat();
                    shadow
                        .SetValue(
                            D2D1_SHADOW_PROP_COLOR.0 as u32,
                            D2D1_PROPERTY_TYPE_VECTOR4,
                            &color,
                        )
                        .ok()?;
                    Some(shadow)
                })
                .as_ref();
            if let Some(shadow) = shadow {
                shadow.SetValue(
                    D2D1_SHADOW_PROP_BLUR_STANDARD_DEVIATION.0 as u32,
                    D2D1_PROPERTY_TYPE_FLOAT,
                    &scale.to_ne_bytes(),
                )?;
                shadow.SetInput(0, &ink, true);
            }
            let result = self.paint_overlay(target, || {
                if let Some(shadow) = shadow {
                    self.d2d.DrawImage(
                        &shadow.GetOutput()?,
                        Some(&Vector2 { X: 0., Y: scale }),
                        None,
                        D2D1_INTERPOLATION_MODE_LINEAR,
                        D2D1_COMPOSITE_MODE_SOURCE_OVER,
                    );
                }
                self.d2d.DrawImage(
                    &ink,
                    None,
                    None,
                    D2D1_INTERPOLATION_MODE_LINEAR,
                    D2D1_COMPOSITE_MODE_SOURCE_OVER,
                );
                Ok(())
            });
            if let Some(shadow) = shadow {
                shadow.SetInput(0, None::<&ID2D1Image>, true);
            }
            result
        }
    }

    pub(crate) fn brush(&self, color: D2D1_COLOR_F) -> Result<ID2D1SolidColorBrush> {
        Ok(unsafe { self.d2d.CreateSolidColorBrush(&color, None)? })
    }

    pub(crate) fn text(
        &self,
        text: &str,
        family: windows::core::PCWSTR,
        size: f32,
        bounds: D2D_RECT_F,
        brush: &ID2D1Brush,
    ) -> Result<()> {
        self.aligned_text(
            text,
            family,
            size,
            bounds,
            brush,
            DWRITE_TEXT_ALIGNMENT_CENTER,
        )
    }

    pub(crate) fn aligned_text(
        &self,
        text: &str,
        family: windows::core::PCWSTR,
        size: f32,
        bounds: D2D_RECT_F,
        brush: &ID2D1Brush,
        alignment: DWRITE_TEXT_ALIGNMENT,
    ) -> Result<()> {
        unsafe {
            let format = self.write.CreateTextFormat(
                family,
                None::<&IDWriteFontCollection>,
                DWRITE_FONT_WEIGHT_NORMAL,
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                size.max(1.),
                w!("zh-CN"),
            )?;
            format.SetTextAlignment(alignment)?;
            format.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;
            format.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
            self.d2d.DrawText(
                &text.encode_utf16().collect::<Vec<_>>(),
                &format,
                &bounds,
                brush,
                D2D1_DRAW_TEXT_OPTIONS_CLIP,
                DWRITE_MEASURING_MODE_NATURAL,
            );
        }
        Ok(())
    }

    fn overlay(
        &self,
        width: f32,
        height: f32,
        theme: Theme,
        shot: Shot,
        desktop: Option<&DesktopFrame>,
    ) -> Result<()> {
        let s = (height / 540.).min(width / 780.);
        let x = width * 0.5;
        let alpha = 1. - ease(0.24, 0.85, shot.handoff);
        if let Some(desktop) = desktop.filter(|_| shot.handoff > 0.) {
            self.desktop(
                width,
                height,
                theme,
                ease(0.02, 0.82, shot.handoff),
                desktop,
            )?;
        }
        if alpha <= 0. {
            return Ok(());
        }
        let pearl = self.brush(color(1., 0.965, 0.894, alpha))?;
        let white = self.brush(color(0.866, 0.93, 0.995, alpha))?;
        self.text(
            "PrismGlass",
            w!("Segoe UI Variable Display"),
            15. * s,
            rect(
                x - 110. * s,
                height * 0.096 - 12. * s,
                x + 110. * s,
                height * 0.096 + 12. * s,
            ),
            &white,
        )?;

        if shot.writing > 0. {
            let [pen_x, pen_y] = rim_point(WAIT_CENTER, WAIT_AXES, WAIT_ROLL, PEN_ANGLE);
            self.write_welcome(
                x + pen_x * s * 540.,
                height * 0.5 + (pen_y * 540. + 20.) * s,
                s,
                alpha,
                shot.writing,
                &pearl,
            )?;
        }
        if shot.wish > 0. {
            let greeting = "我们的心愿是世界和平";
            let baseline = height * 0.636;
            let text_rect = rect(
                x - 110. * s,
                baseline - 26. * s,
                x + 132. * s,
                baseline + 26. * s,
            );
            // The welcome page's 108-degree pearl/gold gradient is anchored to the complete inscription.
            let gradient = self.wish_ink.get_or_init(|| unsafe {
                let stops = crate::startup::WISH_INK.map(|(position, rgb): (f32, [u8; 3])| {
                    D2D1_GRADIENT_STOP {
                        position,
                        color: color(
                            f32::from(rgb[0]) / 255.,
                            f32::from(rgb[1]) / 255.,
                            f32::from(rgb[2]) / 255.,
                            1.,
                        ),
                    }
                });
                let stops = self
                    .d2d
                    .CreateGradientStopCollection(
                        &stops,
                        D2D1_COLOR_SPACE_SRGB,
                        D2D1_COLOR_SPACE_SRGB,
                        D2D1_BUFFER_PRECISION_8BPC_UNORM,
                        D2D1_EXTEND_MODE_CLAMP,
                        D2D1_COLOR_INTERPOLATION_MODE_STRAIGHT,
                    )
                    .ok()?;
                self.d2d
                    .CreateLinearGradientBrush(
                        &D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
                            startPoint: point(0., 0.),
                            endPoint: point(1., 0.),
                        },
                        None,
                        &stops,
                    )
                    .ok()
            });
            let brush: &ID2D1Brush = if let Some(ink) = gradient {
                let half = (220. * 0.95106 + 26. * 0.30902) * s * 0.5;
                unsafe {
                    ink.SetStartPoint(point(x - half * 0.95106, baseline - half * 0.30902));
                    ink.SetEndPoint(point(x + half * 0.95106, baseline + half * 0.30902));
                    ink.SetOpacity(alpha);
                }
                ink
            } else {
                &pearl
            };
            let reveal = if shot.wish >= 1. {
                text_rect.right
            } else {
                text_rect.left + greeting.chars().count() as f32 * 22. * s * shot.wish
            };
            unsafe {
                self.d2d.PushAxisAlignedClip(
                    &rect(text_rect.left, text_rect.top, reveal, text_rect.bottom),
                    D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
                );
            }
            let painted = self.aligned_text(
                greeting,
                w!("KaiTi"),
                22. * s,
                text_rect,
                brush,
                DWRITE_TEXT_ALIGNMENT_LEADING,
            );
            unsafe {
                self.d2d.PopAxisAlignedClip();
            }
            painted?;
        }

        let y = desktop
            .and_then(|desktop| desktop.layout.as_ref())
            .filter(|layout| layout.edge == crate::dock::Edge::Bottom)
            .map_or(height * 0.774, |layout| {
                (layout.plate().top as f32 - 41. * s).min(height * 0.774)
            });
        let half = 132. * s;
        let (percent, message) = shot.stage.display();
        let tip = x - half + half * 2. * percent as f32 / 100.;
        let track = self.brush(color(0.66, 0.80, 0.98, 0.29 * alpha))?;
        let blue = self.brush(color(0.50, 0.83, 1., 0.95 * alpha))?;
        unsafe {
            self.d2d.DrawLine(
                point(x - half, y),
                point(x + half, y),
                &track,
                2. * s,
                None::<&ID2D1StrokeStyle>,
            );
            self.d2d.DrawLine(
                point(x - half, y),
                point(tip, y),
                &blue,
                2. * s,
                None::<&ID2D1StrokeStyle>,
            );
            self.d2d.FillEllipse(
                &D2D1_ELLIPSE {
                    point: point(tip, y),
                    radiusX: 2.6 * s,
                    radiusY: 2.6 * s,
                },
                &pearl,
            );
        }
        self.text(
            &format!("{message}   {percent}%"),
            w!("Microsoft YaHei UI"),
            12. * s,
            rect(x - 200. * s, y + 8. * s, x + 200. * s, y + 36. * s),
            &white,
        )?;
        Ok(())
    }

    fn write_welcome(
        &self,
        left: f32,
        top: f32,
        s: f32,
        alpha: f32,
        progress: f32,
        ink: &ID2D1SolidColorBrush,
    ) -> Result<()> {
        let end_distance = self.lettering.last().expect("lettering contains a start").1 * progress;
        let limit = self
            .lettering
            .partition_point(|(_, distance)| *distance < end_distance)
            .max(1);
        let (before, prior) = self.lettering[limit - 1];
        let (after, following) = self.lettering[limit];
        let tip = blend_position(before, after, (end_distance - prior) / (following - prior));
        let transform = |p: Vector2| point(p.X * s + left, p.Y * s + top);
        let points: Vec<_> = self.lettering[1..limit]
            .iter()
            .map(|(p, _)| transform(*p))
            .chain(std::iter::once(transform(tip)))
            .collect();
        unsafe {
            let geometry = self.d2d_factory.CreatePathGeometry()?;
            let sink = geometry.Open()?;
            sink.BeginFigure(transform(self.lettering[0].0), D2D1_FIGURE_BEGIN_HOLLOW);
            sink.AddLines(&points);
            sink.EndFigure(D2D1_FIGURE_END_OPEN);
            sink.Close()?;
            let round = self.d2d_factory.CreateStrokeStyle(
                &D2D1_STROKE_STYLE_PROPERTIES1 {
                    startCap: D2D1_CAP_STYLE_ROUND,
                    endCap: D2D1_CAP_STYLE_ROUND,
                    lineJoin: D2D1_LINE_JOIN_ROUND,
                    miterLimit: 1.,
                    ..Default::default()
                },
                None,
            )?;
            let glow = self.brush(color(0.99, 0.76, 0.43, 0.13 * alpha))?;
            self.d2d.DrawGeometry(&geometry, &glow, 6.2 * s, &round);
            self.d2d.DrawGeometry(&geometry, ink, 2.8 * s, &round);
            if progress < 1. {
                let tip = transform(tip);
                self.d2d.FillEllipse(
                    &D2D1_ELLIPSE {
                        point: tip,
                        radiusX: 6. * s,
                        radiusY: 6. * s,
                    },
                    &glow,
                );
                self.d2d.FillEllipse(
                    &D2D1_ELLIPSE {
                        point: tip,
                        radiusX: 3. * s,
                        radiusY: 3. * s,
                    },
                    ink,
                );
            }
        }
        Ok(())
    }

    fn desktop(
        &self,
        width: f32,
        height: f32,
        theme: Theme,
        alpha: f32,
        desktop: &DesktopFrame,
    ) -> Result<()> {
        let s = (height / 540.).min(width / 780.);
        let x = width * 0.5;
        let top = self.brush(match theme {
            Theme::Sky => color(0.128, 0.228, 0.326, 0.73 * alpha),
            Theme::Astro => color(0.075, 0.114, 0.209, 0.82 * alpha),
        })?;
        let border = self.brush(color(0.78, 0.89, 1., 0.40 * alpha))?;
        let white = self.brush(color(0.92, 0.968, 1., alpha))?;
        let bar = D2D1_ROUNDED_RECT {
            rect: rect(x - 68. * s, 15. * s, x + 68. * s, 49. * s),
            radiusX: 17. * s,
            radiusY: 17. * s,
        };
        unsafe {
            self.d2d.FillRoundedRectangle(&bar, &top);
            self.d2d
                .DrawRoundedRectangle(&bar, &border, s, None::<&ID2D1StrokeStyle>);
        }
        self.text(
            &desktop.clock,
            w!("Segoe UI Variable Text"),
            15. * s,
            bar.rect,
            &white,
        )?;
        self.dock_layer(theme, alpha, desktop, true, true)
    }

    pub fn draw_optical_pill(
        &self,
        target: &Target,
        glass: &GlassFrame<'_>,
        label: &str,
    ) -> Result<()> {
        let region = GlassRegion::rounded(
            [0., 0., target.width as f32, target.height as f32],
            16. * glass.dpi_scale,
        )
        .with_rim_strength(0.45)
        .with_theme_ink();
        self.draw_glass_layer(target, glass, &[region])?;
        self.paint_overlay(target, || {
            let ink = self.brush(if glass.theme == Theme::Sky {
                color(0.086, 0.173, 0.286, 1.)
            } else {
                color(0.95, 0.97, 1., 1.)
            })?;
            self.text(
                label,
                w!("Microsoft YaHei UI"),
                13. * glass.dpi_scale,
                rect(0., 0., target.width as f32, target.height as f32),
                &ink,
            )
        })
    }

    pub fn draw_dock_lyric(
        &self,
        target: &Target,
        glass: &GlassFrame<'_>,
        lyric: &str,
        next: Option<&str>,
        preset: &crate::lyrics::Preset,
        phase: f32,
    ) -> Result<()> {
        use crate::lyrics::Motion;
        use std::f32::consts::PI;
        let scale = glass.dpi_scale;
        let width = target.width as f32;
        let height = target.height as f32;
        let progress = phase.clamp(0., 1.);
        let remaining = 1. - progress;
        let region =
            GlassRegion::rounded([0., 0., width, height], height * 0.46).with_readability(0.45);
        self.draw_glass_layer(target, glass, &[region])?;
        self.paint_overlay(target, || {
            let (primary, accent) = preset.colors();
            let [r, g, b, a] = primary;
            let ink = self.brush(color(r, g, b, a * progress.sqrt()))?;
            let family: Vec<_> = preset.face.encode_utf16().chain([0]).collect();
            let family = PCWSTR(family.as_ptr());
            let face = preset.motion();
            let first = if next.is_some() {
                height * 0.56
            } else {
                height - 1. * scale
            };
            let center = [width * 0.5, first * 0.54];
            let (shift, angle, sx, sy) = match face {
                Motion::Float => (remaining * 5., 0., 1., 1.),
                Motion::Wave => (
                    (progress * 2. * PI).sin() * remaining * 4.,
                    (progress * 2. * PI).sin() * remaining * 0.055,
                    1.,
                    1.,
                ),
                Motion::Spring => (
                    remaining.powi(2) * (progress * 3. * PI).cos() * 13.,
                    0.,
                    1. + remaining * (progress * 2. * PI).sin() * 0.13,
                    1.,
                ),
                Motion::Flip => (0., 0., 1., 0.16 + (progress * PI * 0.5).sin() * 0.84),
                Motion::Blur => (remaining * 3., 0., 1., 1.),
                Motion::Ripple => (0., 0., 1. - remaining * 0.22, 1. + remaining * 0.10),
                Motion::Stretch => (
                    0.,
                    0.,
                    1. + remaining.powi(2) * 0.30,
                    1. - remaining.powi(2) * 0.30,
                ),
                Motion::Fade => (0., 0., 1., 1.),
            };
            let [r, g, b, a] = accent;
            if a > 0. {
                let tracer = self.brush(color(r, g, b, a * progress * 0.65))?;
                let spread = if matches!(face, Motion::Ripple) {
                    0.16 + progress * 0.13
                } else {
                    0.24
                };
                unsafe {
                    self.d2d.DrawLine(
                        point(width * (0.5 - spread), height - 4. * scale),
                        point(width * (0.5 + spread), height - 4. * scale),
                        &tracer,
                        scale,
                        None::<&ID2D1StrokeStyle>,
                    );
                }
            }
            let line = rect(10. * scale, 4. * scale, width - 10. * scale, first);
            let (sin, cos) = angle.sin_cos();
            let pose = Matrix3x2 {
                M11: cos * sx,
                M12: sin * sx,
                M21: -sin * sy,
                M22: cos * sy,
                M31: center[0] * (1. - cos * sx) + center[1] * sin * sy,
                M32: center[1] * (1. - cos * sy) - center[0] * sin * sx + shift * scale,
            };
            let halo = if matches!(face, Motion::Blur | Motion::Stretch) {
                let opacity = if matches!(face, Motion::Blur) {
                    remaining * 0.27
                } else {
                    a * 0.72
                };
                Some((
                    self.brush(color(r, g, b, opacity))?,
                    if matches!(face, Motion::Blur) {
                        remaining * 3. * scale
                    } else {
                        scale
                    },
                ))
            } else {
                None
            };
            unsafe {
                self.d2d.SetTransform(&pose);
            }
            let main = (|| -> Result<()> {
                if let Some((halo, offset)) = halo {
                    self.text(
                        lyric,
                        family,
                        18. * scale,
                        rect(
                            line.left - offset,
                            line.top,
                            line.right + offset * 2.,
                            line.bottom,
                        ),
                        &halo,
                    )?;
                }
                self.text(lyric, family, 18. * scale, line, &ink)
            })();
            unsafe {
                self.d2d.SetTransform(&Matrix3x2 {
                    M11: 1.,
                    M12: 0.,
                    M21: 0.,
                    M22: 1.,
                    M31: 0.,
                    M32: 0.,
                });
            }
            main?;
            if let Some(next) = next {
                let [r, g, b, a] = preset.secondary();
                let secondary = self.brush(color(r, g, b, a))?;
                self.text(
                    next,
                    family,
                    12. * scale,
                    rect(9. * scale, first, width - 9. * scale, height - 6. * scale),
                    &secondary,
                )?;
            }
            Ok(())
        })
    }

    #[cfg(test)]
    pub fn draw_top_bar(
        &self,
        target: &Target,
        theme: Theme,
        time: &str,
        visual: &Visual,
        scale: f32,
        pulse: u8,
    ) -> Result<()> {
        let backdrop = self.reference_wallpaper(theme)?;
        let material = OpticalMaterial::default();
        let scene = GlassScene::new(None, &backdrop, [0., 0., 1280., 720.]);
        let glass = GlassFrame::new(scene, [458., 12.], scale, theme, &material);
        self.draw_optical_top_bar(target, &glass, time, visual, pulse)
    }

    #[cfg(test)]
    pub fn draw_optical_top_bar(
        &self,
        target: &Target,
        glass: &GlassFrame<'_>,
        time: &str,
        visual: &Visual,
        pulse: u8,
    ) -> Result<()> {
        let bounds = [0., 0., target.width as f32, target.height as f32];
        let scale = crate::island::panel_zoom(glass.dpi_scale);
        self.draw_top_optics(target, glass, bounds, PanelMode::Pill, false)?;
        self.paint_panel_ink(target, glass.theme, scale, || {
            self.top_bar_ink(scale, &status_bar::date(time), visual, pulse, bounds, glass.theme, true)
        })
    }


    fn draw_top_optics(
        &self,
        target: &Target,
        glass: &GlassFrame<'_>,
        bounds: [f32; 4],
        mode: PanelMode,
        moving: bool,
    ) -> Result<()> {
        let scale = crate::island::panel_zoom(glass.dpi_scale);
        let radius = crate::island::panel_radius(f64::from(bounds[3]), f64::from(scale)) as f32;
        let mut region = GlassRegion::rounded(bounds, radius)
            .with_rim_strength(0.45)
            .with_theme_ink()
            .physical_pixels();
        if mode == PanelMode::Bar {
            region = region.capsule();
        } else if !moving {
            region = region.flexible();
        }
        self.draw_glass_layer(target, glass, &[region])
    }

    pub(crate) fn paint_panel_ink(&self, target:&Target, theme:Theme, scale:f32, paint:impl FnOnce()->Result<()>) -> Result<()> {
        if theme == Theme::Sky {
            self.paint_overlay(target, paint)
        } else {
            self.paint_glass_ink(target, scale, paint)
        }
    }


    pub fn draw_dock_layer(
        &self,
        target: &Target,
        glass: &GlassFrame<'_>,
        desktop: &DesktopFrame,
    ) -> Result<()> {
        let regions = desktop
            .layout
            .as_ref()
            .filter(|_| desktop.dock_enabled)
            .map(|layout| GlassRegion::dock(relative(layout.plate(), glass.origin)));
        self.draw_glass_layer(target, glass, regions.as_slice())?;
        self.paint_overlay(target, || {
            let transform = Matrix3x2 {
                M11: 1.,
                M12: 0.,
                M21: 0.,
                M22: 1.,
                M31: -glass.origin[0],
                M32: -glass.origin[1],
            };
            unsafe {
                self.d2d.SetTransform(&transform);
            }
            let result = self.dock_layer(glass.theme, 1., desktop, false, false);
            unsafe {
                self.d2d.SetTransform(&Matrix3x2 {
                    M31: 0.,
                    M32: 0.,
                    ..transform
                });
            }
            result
        })
    }

    fn panel(&self, theme: Theme, alpha: f32) -> D2D1_COLOR_F {
        match theme {
            Theme::Sky => color(0.128, 0.228, 0.326, 0.73 * alpha),
            Theme::Astro => color(0.075, 0.114, 0.209, 0.82 * alpha),
        }
    }

    fn dock_layer(
        &self,
        theme: Theme,
        alpha: f32,
        desktop: &DesktopFrame,
        labels: bool,
        draw_plate: bool,
    ) -> Result<()> {
        if !desktop.dock_enabled {
            return Ok(());
        }
        let Some(layout) = &desktop.layout else {
            return Ok(());
        };
        let top = self.brush(self.panel(theme, alpha))?;
        let border = self.brush(color(0.78, 0.89, 1., 0.40 * alpha))?;
        let white = self.brush(color(0.92, 0.968, 1., alpha))?;
        let dpi = layout.scale as f32;
        if draw_plate {
            let plate = D2D1_ROUNDED_RECT {
                rect: physical(layout.plate()),
                radiusX: 24. * dpi,
                radiusY: 24. * dpi,
            };
            unsafe {
                self.d2d.FillRoundedRectangle(&plate, &top);
                self.d2d
                    .DrawRoundedRectangle(&plate, &border, dpi, None::<&ID2D1StrokeStyle>);
            }
        }
        let tint = self.brush(color(0.46, 0.64, 0.85, 0.23 * alpha))?;
        let divider = self.brush(color(0.81, 0.90, 1., 0.34 * alpha))?;
        let active_dot = self.brush(color(0.18, 0.62, 1., alpha))?;
        for bounds in layout.dividers(&desktop.slots) {
            unsafe {
                self.d2d.FillRectangle(&physical(bounds), &divider);
            }
        }
        for (index, slot) in desktop.slots.iter().enumerate() {
            let action = desktop.order[index];
            let icon = physical(slot.icon);
            let box_ = D2D1_ROUNDED_RECT {
                rect: icon,
                radiusX: 10. * dpi,
                radiusY: 10. * dpi,
            };
            if desktop.selection == Some(index) {
                unsafe {
                    self.d2d.FillRoundedRectangle(&box_, &tint);
                }
            }
            let bitmap = match action {
                Action::Shortcut(path) => self.shortcut_icon(&desktop.shortcuts[path]),
                Action::Running(application) => self.shortcut_icon(&desktop.apps[application].path),
                Action::Recycle => self.recycle_icons[usize::from(desktop.recycle_full)].clone(),
                _ => Action::ALL
                    .iter()
                    .position(|value| *value == action)
                    .and_then(|index| self.icons[index].clone()),
            };
            if let Some(bitmap) = bitmap {
                let padding = (icon.right - icon.left) * 0.02;
                let image = rect(
                    icon.left + padding,
                    icon.top + padding,
                    icon.right - padding,
                    icon.bottom - padding,
                );
                unsafe {
                    self.d2d.DrawBitmap(
                        &bitmap,
                        Some(&image),
                        alpha,
                        D2D1_INTERPOLATION_MODE_LINEAR,
                        None,
                        None,
                    );
                }
            } else if action == Action::AppCenter {
                let span = icon.right - icon.left;
                let (x, y) = (
                    (icon.left + icon.right) * 0.5,
                    (icon.top + icon.bottom) * 0.5,
                );
                for column in -1..=1 {
                    for row in -1..=1 {
                        unsafe {
                            self.d2d.FillEllipse(
                                &D2D1_ELLIPSE {
                                    point: point(
                                        x + column as f32 * span * 0.265,
                                        y + row as f32 * span * 0.265,
                                    ),
                                    radiusX: span * 0.091,
                                    radiusY: span * 0.091,
                                },
                                &white,
                            );
                        }
                    }
                }
            } else {
                self.text(
                    action.glyph(),
                    w!("Segoe MDL2 Assets"),
                    (icon.right - icon.left) * 0.44,
                    icon,
                    &white,
                )?;
            }
            if let Some(active) = desktop.activity(action) {
                let dot = D2D1_ROUNDED_RECT {
                    rect: physical(layout.running_mark(slot.icon, active)),
                    radiusX: 1.5 * dpi,
                    radiusY: 1.5 * dpi,
                };
                unsafe {
                    self.d2d
                        .FillRoundedRectangle(&dot, if active { &active_dot } else { &white });
                }
            }
            if labels && desktop.selection == Some(index) {
                let position = layout.popup(slot.icon, 108. * f64::from(dpi), 30. * f64::from(dpi));
                let label = D2D1_ROUNDED_RECT {
                    rect: physical(position),
                    radiusX: 15. * dpi,
                    radiusY: 15. * dpi,
                };
                unsafe {
                    self.d2d.FillRoundedRectangle(&label, &top);
                    self.d2d
                        .DrawRoundedRectangle(&label, &border, dpi, None::<&ID2D1StrokeStyle>);
                }
                self.text(
                    desktop.label(action),
                    w!("Microsoft YaHei UI"),
                    12. * dpi,
                    label.rect,
                    &white,
                )?;
            }
        }
        Ok(())
    }
}

impl Composition {
    pub fn set_opacity(&self, opacity: f32) -> Result<()> {
        unsafe {
            self.effect.SetOpacity2(opacity)?;
            self.device.Commit()?;
        }
        Ok(())
    }

    pub fn resize(&self, width: u32, height: u32) -> Result<()> {
        unsafe {
            self.chain
                .ResizeBuffers(0, width, height, FORMAT, DXGI_SWAP_CHAIN_FLAG(0))?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod adapter_tests {
    use super::*;

    #[test]
    fn missing_preferred_adapter_keeps_the_default_renderer_available() -> Result<()> {
        let unavailable = LUID {
            LowPart: u32::MAX,
            HighPart: -1,
        };
        let graphics = Graphics::for_display(Some(unavailable))?;
        assert!(matches!(graphics.backend, "D3D11 hardware" | "D3D11 WARP"));
        let target = graphics.target(4, 4)?;
        assert_eq!((target.width, target.height), (4, 4));
        Ok(())
    }
}

#[cfg(test)]
mod initial_backdrop_tests {
    use super::*;

    #[test]
    fn generated_monitor_sources_keep_negative_origin_crop_and_never_mix_colors() -> Result<()> {
        let _apartment = Apartment::new()?;
        let gpu = Graphics::new()?;
        let material = crate::graphics::OpticalMaterial::default();
        let deliberately_wrong_reference = gpu.reference_wallpaper(Theme::Astro)?;
        let screens = [
            ([-104, -24, -56, 12], 1.5, [[7u8, 48, 12, 255], [23, 230, 38, 255]]),
            ([0, 0, 48, 36], 1., [[145, 22, 207, 255], [244, 181, 35, 255]]),
        ];
        for (bounds, dpi, palette) in screens {
            let [x0, y0, x1, y1] = bounds;
            let (w, h) = ((x1 - x0) as u32, (y1 - y0) as u32);
            let source: Vec<u8> = (0..h).flat_map(|y| {
                (0..w).flat_map(move |x| palette[((x / 6 + y / 6) % 2) as usize])
            }).collect();
            let wallpaper = gpu.upload_wallpaper(Wallpaper {
                width: w, height: h, pixels: source.clone(),
                transform: [1., 1., 0., 0.], border: [0.; 3], tile: false,
                origin: "generated monitor stripe fixture",
            })?;
            let scene = crate::graphics::GlassScene::new(Some(&wallpaper), &deliberately_wrong_reference,
                [x0 as f32, y0 as f32, w as f32, h as f32]);
            let render = |origin: [f32; 2], width: u32, height: u32| -> Result<Vec<u8>> {
                let mut sample = crate::graphics::GlassFrame::new(scene, origin, dpi, Theme::Astro, &material);
                // Same unfiltered path used to export monitor wallpaper for WebView.
                sample.strength = 0.;
                gpu.glass_bgra(width, height, &sample, &[
                    crate::graphics::GlassRegion::rounded([-12., -12., width as f32 + 24., height as f32 + 24.], 0.),
                ])
            };
            let close_bytes = |actual: &[u8], expected: &[u8], context: &str| {
                assert_eq!(actual.len(), expected.len());
                let max = actual.iter().zip(expected).map(|(&a, &b)| a.abs_diff(b)).max().unwrap_or(0);
                assert!(max <= 1, "synthetic {bounds:?} Windows GPU {context}: max channel difference {max}");
            };
            let whole = render([x0 as f32, y0 as f32], w, h)?;
            close_bytes(&whole, &source, "front source selection");
            let [dx, dy, width, height] = [10u32, 7, 24, 19];
            let crop = render([x0 as f32 + dx as f32, y0 as f32 + dy as f32], width, height)?;
            let mut cropped = Vec::new();
            for row in dy..dy + height {
                let start = ((row * w + dx) * 4) as usize;
                cropped.extend_from_slice(&whole[start..start + (width * 4) as usize]);
            }
            close_bytes(&crop, &cropped, "cropped pane");
        }
        Ok(())
    }

    #[test]
    fn native_startup_and_theme_replay_cannot_draw_fixture_scenery_by_default() -> Result<()> {
        let _apartment = Apartment::new()?;
        let gpu = Graphics::new()?;
        for theme in [Theme::Sky, Theme::Astro] {
            let view = gpu.initial_backdrop(theme, false)?;
            let resource = unsafe { view.GetResource()? };
            let texture = resource.cast::<ID3D11Texture2D>()?;
            let mut description = D3D11_TEXTURE2D_DESC::default();
            unsafe { texture.GetDesc(&mut description) };
            assert_eq!((description.Width, description.Height), (1, 1));
            // Read back only our generated 1x1 texture, never a screen or window.
            let target = gpu.target(1, 1)?;
            unsafe { gpu.context.CopySubresourceRegion(&target.texture, 0, 0, 0, 0, &resource, 0, None) };
            let mut bytes = Vec::new();
            gpu.read_pixels(&target, &gpu.capture_buffer(&target)?, &mut bytes)?;
            assert_eq!(bytes, crate::wallpaper::neutral().pixels);
            let fixture = unsafe { gpu.initial_backdrop(theme, true)?.GetResource()? }
                .cast::<ID3D11Texture2D>()?;
            unsafe { fixture.GetDesc(&mut description) };
            assert!(description.Width > 1 && description.Height > 1);
        }
        Ok(())
    }
}
