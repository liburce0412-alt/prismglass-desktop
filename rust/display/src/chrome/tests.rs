mod frames;

use super::*;
use windows::{
    core::{w, PCWSTR},
    Win32::System::{
        StationsAndDesktops::{
            CloseDesktop, CreateDesktopW, GetThreadDesktop, SetThreadDesktop,
            DESKTOP_CONTROL_FLAGS, HDESK,
        },
        Threading::GetCurrentThreadId,
    },
};

#[test]
fn mirrored_lamps_keep_their_hit_boxes_and_client_coordinates() {
    for dpi in [96, 120, 144, 192] {
        let mut layout = Layout {
            width: 960,
            height: 580,
            header: HEADER,
            dpi,
            right: false,
            style: WS_OVERLAPPEDWINDOW,
            zoomed: false,
        };
        for right in [false, true] {
            layout.right = right;
            for (index, button) in BUTTONS.into_iter().enumerate() {
                let center = layout.raster_center(index);
                assert_eq!(layout.hit(center, true), button);
                assert_eq!(layout.hit(center, false), HTCLIENT);
                let odd = layout.px(DIAMETER) % 2;
                assert!(((2 * center.y + odd) * 48 - 16 * dpi).abs() <= 48);
                let edge = if right {
                    layout.width - center.x
                } else {
                    center.x
                };
                let correction = if right { -odd } else { odd };
                assert!(
                    ((2 * edge + correction) * 48 - (21 + 23 * index as i32) * dpi).abs() <= 48
                );
            }
            let first = layout.raster_center(0);
            let gap = POINT {
                x: (first.x + layout.raster_center(1).x) / 2,
                y: first.y,
            };
            assert!(layout.button(gap, true).is_some());
            assert_eq!(layout.hit(gap, true), HTCAPTION);
            assert_eq!(
                layout.hit(
                    POINT {
                        x: 350,
                        y: layout.top()
                    },
                    true
                ),
                HTCLIENT
            );
            let grip = layout.px(8);
            assert_eq!(layout.hit(POINT { x: grip, y: grip }, true), HTTOPLEFT);
            let bottom = POINT {
                x: layout.width - 1 - grip,
                y: layout.height - 1 - grip,
            };
            assert_eq!(layout.hit(bottom, true), HTBOTTOMRIGHT);
        }
        layout.zoomed = true;
        assert_eq!(layout.hit(POINT { x: 0, y: 0 }, true), HTCAPTION);
        layout.style = WS_SYSMENU;
        assert!(!layout.supported(HTMAXBUTTON) && !layout.supported(HTMINBUTTON));
        assert!(layout.supported(HTCLOSE));
        assert_eq!(layout.hit(layout.raster_center(2), true), HTBORDER);
    }
}

#[test]
fn hover_and_press_retarget_without_jumps() {
    let now = Instant::now();
    let mut input = Input::new(true, now);
    input.begin(HTCLOSE, now);
    let middle = now + Duration::from_millis(60);
    let value = input.pressure.value(middle);
    assert!(value > 0. && value < 1.);
    assert_eq!(input.hover.value(now + Duration::from_millis(135)), 1.);
    input.track(None, false, middle);
    assert_eq!(input.pressure.value(middle), value);
    assert_eq!(
        input.pressure.value(middle + Duration::from_millis(135)),
        0.
    );
}

#[test]
fn leaving_the_pressed_button_disarms_it_until_a_new_click() {
    let now = Instant::now();
    let mut input = Input::new(true, now);
    input.begin(HTCLOSE, now);
    input.track(None, true, now);
    input.track(Some(HTCLOSE), true, now);
    assert_eq!(input.finish(Some(HTCLOSE), true, now), None);
    input.begin(HTCLOSE, now);
    assert_eq!(input.finish(Some(HTCLOSE), true, now), Some(HTCLOSE));
    assert_eq!(input.finish(Some(HTCLOSE), true, now), None);
    input.begin(HTMINBUTTON, now);
    input.active = false;
    assert_eq!(input.finish(Some(HTMINBUTTON), true, now), None);
}

struct Desktop(HDESK, HDESK);

impl Desktop {
    fn isolated() -> Result<Self> {
        unsafe {
            let id = GetCurrentThreadId();
            let previous = GetThreadDesktop(id)?;
            let name: Vec<_> = format!("PrismGlassChrome-{}-{id}", std::process::id())
                .encode_utf16()
                .chain([0])
                .collect();
            let desktop = CreateDesktopW(
                PCWSTR(name.as_ptr()),
                PCWSTR::null(),
                None,
                DESKTOP_CONTROL_FLAGS(0),
                0x83,
                None,
            )?;
            if let Err(error) = SetThreadDesktop(desktop) {
                let _ = CloseDesktop(desktop);
                return Err(error);
            }
            Ok(Self(previous, desktop))
        }
    }
}

impl Drop for Desktop {
    fn drop(&mut self) {
        unsafe {
            let _ = SetThreadDesktop(self.0);
            let _ = CloseDesktop(self.1);
        }
    }
}

fn coord(p: POINT) -> LPARAM {
    LPARAM((p.x as u16 as isize) | ((p.y as u16 as isize) << 16))
}

unsafe fn drain() {
    let mut msg = MSG::default();
    while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
        DispatchMessageW(&msg);
    }
}

unsafe fn click(hwnd: HWND, index: usize, cancel: bool) -> Result<()> {
    let mut bounds = RECT::default();
    GetWindowRect(hwnd, &mut bounds)?;
    let layout = Layout::new(hwnd, bounds);
    let mut point = layout.raster_center(index);
    point.x += bounds.left;
    point.y += bounds.top;
    let hit = SendMessageW(hwnd, WM_NCHITTEST, None, Some(coord(point)));
    assert_eq!(hit.0 as u32, BUTTONS[index]);
    let button = Some(WPARAM(hit.0 as usize));
    SendMessageW(hwnd, WM_NCMOUSEMOVE, button, Some(coord(point)));
    SendMessageW(hwnd, WM_NCLBUTTONDOWN, button, Some(coord(point)));
    assert_eq!(GetCapture(), hwnd);
    if cancel {
        SendMessageW(
            hwnd,
            WM_MOUSEMOVE,
            None,
            Some(coord(POINT { x: 80, y: 85 })),
        );
    }
    assert!(ScreenToClient(hwnd, &mut point).as_bool());
    SendMessageW(hwnd, WM_LBUTTONUP, None, Some(coord(point)));
    assert_ne!(GetCapture(), hwnd);
    drain();
    Ok(())
}

#[test]
#[ignore = "creates real test windows on an unswitched Windows desktop"]
fn private_desktop_frame_commands_and_shelf_mode() -> Result<()> {
    let _desktop = Desktop::isolated()?;
    unsafe {
        let hwnd = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            w!("STATIC"),
            w!("PrismGlass 测试"),
            WS_OVERLAPPEDWINDOW,
            70,
            70,
            620,
            380,
            None,
            None,
            None,
            None,
        )?;
        let mut original = RECT::default();
        GetClientRect(hwnd, &mut original)?;
        attach(hwnd, false)?;
        attach(hwnd, false)?;
        let mut client = RECT::default();
        GetClientRect(hwnd, &mut client)?;
        assert_eq!(original, client);
        assert_eq!(GetWindowLongW(hwnd, GWL_STYLE) as u32 & WS_CAPTION.0, 0);
        let _ = ShowWindow(hwnd, SW_SHOWNORMAL);
        let _ = SetActiveWindow(hwnd);
        drain();
        assert_eq!(GetActiveWindow(), hwnd);
        set_reduced_motion(true);
        drain();
        click(hwnd, 0, true)?;
        assert!(IsWindow(Some(hwnd)).as_bool());
        click(hwnd, 2, false)?;
        assert!(IsZoomed(hwnd).as_bool());
        let mut bounds = RECT::default();
        GetWindowRect(hwnd, &mut bounds)?;
        let mut monitor = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        GetMonitorInfoW(
            MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST),
            &mut monitor,
        )
        .ok()?;
        assert_eq!(bounds, monitor.rcWork);
        click(hwnd, 2, false)?;
        assert!(!IsZoomed(hwnd).as_bool());
        set_right(true);
        set_dark(hwnd, true);
        drain();
        click(hwnd, 1, false)?;
        assert!(IsIconic(hwnd).as_bool());
        let _ = ShowWindow(hwnd, SW_RESTORE);
        let _ = SetActiveWindow(hwnd);
        drain();
        set_enabled(hwnd, false);
        set_enabled(hwnd, false);
        frames::check_outline(hwnd, false)?;
        let current = GetWindowLongW(hwnd, GWL_STYLE) as u32;
        SetWindowLongW(
            hwnd,
            GWL_STYLE,
            ((current & !WS_OVERLAPPEDWINDOW.0) | WS_POPUP.0) as i32,
        );
        SetWindowPos(
            hwnd,
            None,
            0,
            0,
            630,
            402,
            SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOZORDER,
        )?;
        GetClientRect(hwnd, &mut client)?;
        assert_eq!((client.right, client.bottom), (630, 402));
        SetWindowLongW(hwnd, GWL_STYLE, current as i32);
        set_enabled(hwnd, true);
        set_enabled(hwnd, true);
        drain();
        frames::check_outline(hwnd, true)?;
        click(hwnd, 0, false)?;
        assert!(!IsWindow(Some(hwnd)).as_bool());
        assert!(frame(hwnd).is_none());
        set_right(false);
        set_reduced_motion(false);
    }
    Ok(())
}
