use std::{fs, path::PathBuf, time::Duration};

use windows::Win32::System::{
    StationsAndDesktops::{
        CloseDesktop, CreateDesktopW, DESKTOP_CONTROL_FLAGS, GetThreadDesktop, HDESK,
        SetThreadDesktop,
    },
    Threading::GetCurrentThreadId,
};

use super::*;

const ROUTE: [Pos; 12] = [
    (240., 182.),
    (257., 168.),
    (282., 157.),
    (305., 157.),
    (327., 166.),
    (346., 182.),
    (365., 200.),
    (382., 210.),
    (399., 208.),
    (417., 197.),
    (431., 177.),
    (436., 160.),
];
const TINT: [u8; 3] = [121, 195, 227];

fn render(motion: &Motion, bounds: Bounds, pointer: Pos, mode: CursorMode) -> Vec<u8> {
    let mut frame = vec![0; bounds.width * bounds.height * 4];
    motion.draw(
        Frame {
            bounds,
            bytes: &mut frame,
        },
        pointer,
        mode,
        TINT,
        1.,
    );
    frame
}

#[test]
fn three_styles_have_distinct_alpha_and_stop_after_their_lifetime() {
    let mut previous = Vec::new();
    for mode in [CursorMode::Particles, CursorMode::Stars, CursorMode::Ribbon] {
        let mut motion = Motion::default();
        let start = Instant::now();
        for (index, point) in ROUTE.into_iter().enumerate() {
            assert_eq!(
                motion.step(
                    point,
                    start + Duration::from_millis(index as u64 * 16),
                    mode,
                    1.
                ),
                index > 0
            );
        }
        let pointer = ROUTE[ROUTE.len() - 1];
        let bounds = motion.bounds(pointer, 1.).unwrap();
        assert!(bounds.width <= 256 && bounds.height <= 128);
        let frame = render(&motion, bounds, pointer, mode);
        assert!(frame.chunks_exact(4).filter(|p| p[3] > 50).count() > 20);
        assert!(
            frame
                .chunks_exact(4)
                .all(|p| p[..3].iter().all(|&c| c <= p[3])),
            "layer requires premultiplied BGRA"
        );
        assert!(frame != previous);
        previous = frame;
        assert!(!motion.step(pointer, start + Duration::from_secs(2), mode, 1.));
        assert!(!motion.step(pointer, start + Duration::from_secs(3), mode, 1.));
    }
}

#[test]
fn ribbon_crosses_negative_screen_coordinates_without_joining_a_warp() {
    let mut motion = Motion::default();
    let start = Instant::now();
    let mode = CursorMode::Ribbon;
    for (index, point) in [(-27., -12.), (-10., -4.), (4., 2.), (13., 7.)]
        .into_iter()
        .enumerate()
    {
        motion.step(
            point,
            start + Duration::from_millis(index as u64 * 18),
            mode,
            1.25,
        );
    }
    let pointer = (13., 7.);
    let bounds = motion.bounds(pointer, 1.25).unwrap();
    assert!(bounds.x < 0 && bounds.y < 0);
    let frame = render(&motion, bounds, pointer, mode);
    let across_origin = ((-bounds.y) as usize * bounds.width + (-bounds.x) as usize) * 4;
    assert!(frame[across_origin + 3] > 0);
    assert!(!motion.step((2400., -90.), start + Duration::from_millis(72), mode, 1.25));
    assert!(motion.traces.is_empty() && motion.sparks.is_empty());
    assert!(motion.step((2410., -92.), start + Duration::from_millis(86), mode, 1.25));
    assert!(motion.bounds((2410., -92.), 1.25).unwrap().width <= 128);
}

pub(crate) struct IsolatedDesktop {
    original: HDESK,
    isolated: HDESK,
}

impl IsolatedDesktop {
    pub(crate) fn open() -> Result<Self> {
        unsafe {
            let original = GetThreadDesktop(GetCurrentThreadId())?;
            let name = format!(
                "PrismGlassToolTest-{}-{}",
                std::process::id(),
                GetCurrentThreadId()
            );
            let name = name.encode_utf16().chain(Some(0)).collect::<Vec<_>>();
            // Create and use an otherwise empty desktop without switching the input desktop.
            const READ_CREATE_WRITE: u32 = 0x0083;
            let isolated = CreateDesktopW(
                PCWSTR(name.as_ptr()),
                PCWSTR::null(),
                None,
                DESKTOP_CONTROL_FLAGS(0),
                READ_CREATE_WRITE,
                None,
            )?;
            if let Err(error) = SetThreadDesktop(isolated) {
                let _ = CloseDesktop(isolated);
                return Err(error.into());
            }
            Ok(Self { original, isolated })
        }
    }
}

impl Drop for IsolatedDesktop {
    fn drop(&mut self) {
        unsafe {
            let _ = SetThreadDesktop(self.original);
            let _ = CloseDesktop(self.isolated);
        }
    }
}

fn save_frame(name: &str, layer: &mut Layer) -> Result<()> {
    let Some(root) = std::env::var_os("PRISMGLASS_CURSOR_PROOF_DIR").map(PathBuf::from) else {
        return Ok(());
    };
    let bitmap = layer.bitmap.as_mut().unwrap();
    let (width, height) = bitmap.size;
    let frame = bitmap.frame(Bounds {
        x: 0,
        y: 0,
        width,
        height,
    });
    // Composite the exact presented pixels on the same neutral background for the three comparisons.
    let rgb: Vec<_> = frame
        .bytes
        .chunks_exact(4)
        .flat_map(|p| {
            let remaining = 255 - u16::from(p[3]);
            [p[2], p[1], p[0]]
                .into_iter()
                .zip([9, 14, 24])
                .map(move |(color, base)| {
                    color.saturating_add(((base * remaining + 127) / 255) as u8)
                })
        })
        .collect();
    let mut png = png::Encoder::new(
        fs::File::create(root.join(name))?,
        width as u32,
        height as u32,
    );
    png.set_color(png::ColorType::Rgb);
    png.write_header()?.write_image_data(&rgb)?;
    Ok(())
}

#[test]
#[ignore = "Requires permission to create an isolated Windows desktop; never switches it to input"]
fn native_cursor_layer_is_click_through_and_pauses_without_input_desktop() -> Result<()> {
    unsafe extern "system" fn target_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
        if msg == WM_NCHITTEST {
            LRESULT(HTCLIENT as isize)
        } else {
            unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
        }
    }
    let _scope = IsolatedDesktop::open()?;
    struct Underlay(HWND);
    impl Drop for Underlay {
        fn drop(&mut self) {
            let _ = unsafe { DestroyWindow(self.0) };
        }
    }
    let underneath = Underlay(unsafe {
        let instance = HINSTANCE(GetModuleHandleW(None)?.0);
        let class = w!("PrismGlassCursorInputFixture");
        assert_ne!(
            RegisterClassW(&WNDCLASSW {
                hInstance: instance,
                lpszClassName: class,
                lpfnWndProc: Some(target_proc),
                ..Default::default()
            }),
            0
        );
        CreateWindowExW(
            WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
            class,
            w!("Synthetic cursor input target"),
            WS_POPUP | WS_VISIBLE,
            205,
            123,
            285,
            118,
            None,
            None,
            Some(instance),
            None,
        )?
    });
    let mut service = CursorTrail::default();
    assert!(!service.update(CursorMode::Off, TINT, None, 1.)?);
    assert!(service.layer.is_none());
    let mut last_window = HWND::default();
    for (mode, name) in [
        (CursorMode::Particles, "cursor-particles.png"),
        (CursorMode::Stars, "cursor-stars.png"),
        (CursorMode::Ribbon, "cursor-ribbon.png"),
    ] {
        let start = Instant::now();
        for (index, point) in ROUTE.into_iter().enumerate() {
            let pointer = POINT {
                x: point.0 as i32,
                y: point.1 as i32,
            };
            assert_eq!(
                service.sample(
                    mode,
                    TINT,
                    pointer,
                    1.,
                    start + Duration::from_millis(index as u64 * 16)
                )?,
                index > 0
            );
        }
        let layer = service.layer.as_mut().unwrap();
        let hwnd = layer.hwnd;
        unsafe {
            assert!(IsWindowVisible(hwnd).as_bool());
            let flags = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32;
            let required =
                (WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW).0;
            assert_eq!(flags & required, required);
            assert_eq!(
                SendMessageW(hwnd, WM_NCHITTEST, None, None).0,
                HTTRANSPARENT as isize
            );
            assert_eq!(
                SendMessageW(hwnd, WM_MOUSEACTIVATE, None, None).0,
                MA_NOACTIVATE as isize
            );
            let mut painted_area = windows::Win32::Foundation::RECT::default();
            GetWindowRect(hwnd, &mut painted_area)?;
            let bitmap = layer.bitmap.as_mut().unwrap();
            let (width, height) = bitmap.size;
            let actual = bitmap.frame(Bounds {
                x: painted_area.left,
                y: painted_area.top,
                width,
                height,
            });
            let (offset, pixel) = actual
                .bytes
                .chunks_exact(4)
                .enumerate()
                .max_by_key(|(_, rgba)| rgba[3])
                .unwrap();
            assert!(pixel[3] > 50);
            let opaque = POINT {
                x: painted_area.left + (offset % width) as i32,
                y: painted_area.top + (offset / width) as i32,
            };
            assert_eq!(
                WindowFromPoint(opaque),
                underneath.0,
                "hit testing must reach the fixture under an actual painted pixel"
            );
            if !last_window.is_invalid() {
                assert!(!IsWindow(Some(last_window)).as_bool());
            }
        }
        save_frame(name, layer)?;
        let point = ROUTE[ROUTE.len() - 1];
        let point = POINT {
            x: point.0 as i32,
            y: point.1 as i32,
        };
        assert!(!service.sample(mode, TINT, point, 1., start + Duration::from_secs(2))?);
        assert!(!unsafe { IsWindowVisible(hwnd) }.as_bool());
        assert!(!service.sample(mode, TINT, point, 1., start + Duration::from_secs(3))?);
        last_window = hwnd;
    }
    assert!(!service.update(CursorMode::Ribbon, TINT, None, 1.)?);
    assert!(service.layer.is_none());
    assert!(!unsafe { IsWindow(Some(last_window)) }.as_bool());
    eprintln!(
        "Three alpha-layer modes presented, opaque-pixel hit testing reached the owned underlay, idle hid each layer and reduced motion destroyed it."
    );
    Ok(())
}
