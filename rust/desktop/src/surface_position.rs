//! The same display / component sidecar as ComponentPosition.cs. A stored point
//! is the visible rail's top-left or the island's top-centre, never the larger
//! transparent HWND. Only explicit grip actions modify it.
use super::*;
use serde_json::{Value, json};
use std::{
    fs,
    io::{ErrorKind, Read},
    path::Path,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{VK_DOWN, VK_UP};

const LIMIT: usize = 65_536;
fn read(path: &Path) -> Result<Value> {
    let file = match fs::File::open(path) {
        Ok(file) => file,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(json!({})),
        Err(e) => return Err(e.into()),
    };
    let mut bytes = Vec::new();
    file.take((LIMIT + 1) as u64).read_to_end(&mut bytes)?;
    if bytes.len() > LIMIT {
        return Err("组件位置文件过大，原文件已保留".into());
    }
    let map: Value =
        serde_json::from_slice(bytes.strip_prefix(&[239, 187, 191]).unwrap_or(&bytes))?;
    if !map.is_object() {
        return Err("无法读取组件位置，原文件已保留".into());
    }
    Ok(map)
}

#[derive(Clone, Copy)]
struct Drag {
    origin: POINT,
    start: POINT,
    at: POINT,
}

#[derive(Default)]
pub(in crate::host) struct Placement {
    path: PathBuf,
    key: String,
    saved: Option<[f64; 2]>,
    drag: Option<Drag>,
    focused: bool,
}

impl Placement {
    pub(in crate::host) fn load(root: &Path, id: &str, kind: &str) -> Self {
        let path = root.join("component-positions.json");
        let key = format!("{id}/{kind}");
        let saved = match read(&path) {
            Ok(map) => map
                .get(&key)
                .and_then(|p| Some([p["x"].as_f64()?, p["y"].as_f64()?]))
                .filter(|p| p.iter().all(|v| (0.0..=1.0).contains(v))),
            Err(e) => {
                eprintln!("Component positions · {e}");
                None
            }
        };
        Self {
            path,
            key,
            saved,
            ..Self::default()
        }
    }

    fn save(&mut self, point: Option<POINT>, work: Rect) -> Result<()> {
        let mut map = read(&self.path)?;
        let saved = point.map(|p| {
            [
                ((f64::from(p.x) - work.left) / work.width()).clamp(0., 1.),
                ((f64::from(p.y) - work.top) / work.height()).clamp(0., 1.),
            ]
        });
        if let Some([x, y]) = saved {
            map[&self.key] = json!({"x":x,"y":y});
        } else {
            map.as_object_mut().unwrap().remove(&self.key);
        }
        if serde_json::to_vec_pretty(&map)?.len() >= LIMIT {
            return Err("组件位置文件过大，原文件已保留".into());
        }
        crate::desktop::save_json(&self.path, &map)?;
        self.saved = saved;
        Ok(())
    }
    pub(in crate::host) fn dragging(&self) -> bool {
        self.drag.is_some()
    }

    fn anchor(&self, work: Rect, normal: POINT) -> POINT {
        if let Some(drag) = self.drag {
            return drag.at;
        }
        self.saved.map_or(normal, |[x, y]| POINT {
            x: (work.left + work.width() * x).round() as i32,
            y: (work.top + work.height() * y).round() as i32,
        })
    }

    pub(super) fn resolve(&self, work: Rect, normal: POINT, footprint: Rect) -> POINT {
        clamp(self.anchor(work, normal), work, footprint)
    }

    fn step(&mut self, cursor: POINT, work: Rect, footprint: Rect, commit: bool) -> Result<()> {
        let Some(drag) = self.drag.as_mut() else {
            return Ok(());
        };
        drag.at = clamp(
            POINT {
                x: drag.origin.x + cursor.x - drag.start.x,
                y: drag.origin.y + cursor.y - drag.start.y,
            },
            work,
            footprint,
        );
        if commit {
            let drag = self.drag.take().unwrap();
            if drag.at != drag.origin {
                self.save(Some(drag.at), work)?
            }
        }
        Ok(())
    }
}

fn clamp(at: POINT, work: Rect, footprint: Rect) -> POINT {
    let x = (work.left - footprint.left).ceil() as i32;
    let y = (work.top - footprint.top).ceil() as i32;
    POINT {
        x: at
            .x
            .clamp(x, ((work.right - footprint.right).floor() as i32).max(x)),
        y: at
            .y
            .clamp(y, ((work.bottom - footprint.bottom).floor() as i32).max(y)),
    }
}

fn relative_to(bounds: Rect, at: POINT) -> Rect {
    area(
        bounds.left - f64::from(at.x),
        bounds.top - f64::from(at.y),
        bounds.width(),
        bounds.height(),
    )
}

impl Rail {
    pub(super) fn visible_footprint(&self) -> Rect {
        let mut visible = self.anchor;
        if let Some(p) = self.panel() {
            visible.left = visible.left.min(p.left);
            visible.top = visible.top.min(p.top);
            visible.right = visible.right.max(p.right);
            visible.bottom = visible.bottom.max(p.bottom);
        }
        relative_to(visible, self.origin())
    }
    pub(super) fn origin(&self) -> POINT {
        POINT {
            x: self.anchor.left.round() as i32,
            y: self.anchor.top.round() as i32,
        }
    }
    fn grip(&self) -> Rect {
        let s = self.scale;
        let y = if self.right { 2. } else { 1. };
        area(
            self.anchor.left + 20. * s,
            self.anchor.top + y * s,
            48. * s,
            if self.right { 16. } else { 14. } * s,
        )
    }
}

impl Screen {
    fn top_anchor(&self) -> POINT {
        let b = self.top_bar.bounds;
        POINT {
            x: b.left + (b.right - b.left) / 2,
            y: b.top,
        }
    }
    fn top_footprint(&self) -> Rect {
        let bounds = self.top_bar.bounds;
        relative_to(
            self.panel.region,
            POINT {
                x: (bounds.right - bounds.left) / 2,
                y: 0,
            },
        )
    }
    pub(in crate::host) fn position_top(&mut self) -> Result<()> {
        let work = self.display.work;
        let default = POINT {
            x: work.left + (work.right - work.left) / 2,
            y: work.top + 14,
        };
        let at = self
            .top_position
            .resolve(to_rect(work), default, self.top_footprint());
        let anchor = self.top_anchor();
        let (dx, dy) = (at.x - anchor.x, at.y - anchor.y);
        if dx != 0 || dy != 0 {
            if self.top_bar_visible && !self.shelf_clears_at(self.panel.region, dx, dy) {
                // Busy rail: keep the current visible position and retry next frame.
                return Ok(());
            }
            let bounds = &mut self.top_bar.bounds;
            unsafe {
                SetWindowPos(
                    self.top_bar.window.0,
                    None,
                    bounds.left + dx,
                    bounds.top + dy,
                    bounds.right - bounds.left,
                    bounds.bottom - bounds.top,
                    SWP_NOACTIVATE | SWP_NOZORDER,
                )?;
            }
            bounds.left += dx;
            bounds.right += dx;
            bounds.top += dy;
            bounds.bottom += dy;
            self.top_bar_paint = None;
        }
        Ok(())
    }
    fn grip_state(&mut self, hwnd: HWND) -> Option<(&mut Placement, POINT, Rect, Rect)> {
        if self.top_bar.window.0 == hwnd {
            let s = island::panel_scale(self.dpi);
            let at = self.top_anchor();
            let footprint = self.top_footprint();
            let y = if self.panel.mode == PanelMode::Bar {
                28.
            } else {
                34.
            };
            let grip = area(
                f64::from(at.x) - 19. * s,
                f64::from(at.y) + self.panel.region.top + y * s,
                38. * s,
                12. * s,
            );
            return Some((&mut self.top_position, at, footprint, grip));
        }
        let rail = self.rails.iter_mut().find(|r| r.layer.window.0 == hwnd)?;
        let at = rail.origin();
        let footprint = rail.visible_footprint();
        let grip = rail.grip();
        Some((&mut rail.placement, at, footprint, grip))
    }
    fn dragging_handle(&self) -> Option<HWND> {
        if self.top_position.dragging() {
            return Some(self.top_bar.window.0);
        }
        self.rails
            .iter()
            .find(|r| r.placement.dragging())
            .map(|r| r.layer.window.0)
    }
}

impl Host<'_> {
    pub(in crate::host) fn surface_key(&mut self, message: &MSG) -> Result<bool> {
        if message.message != WM_KEYDOWN || self.calculator_focus.is_some() {
            return Ok(false);
        }
        let Some(index) = self.index(message.hwnd) else {
            return Ok(false);
        };
        let screen = &mut self.screens[index];
        let work = to_rect(screen.display.work);
        let Some((place, at, footprint, _)) = screen.grip_state(message.hwnd) else {
            return Ok(false);
        };
        if !place.focused {
            return Ok(false);
        }
        let key = message.wParam.0 as u16;
        if key == VK_ESCAPE.0 {
            place.drag = None;
            place.focused = false;
            release(message.hwnd);
        } else if [VK_HOME, VK_LEFT, VK_RIGHT, VK_UP, VK_DOWN]
            .iter()
            .any(|v| v.0 == key)
        {
            if self.appearance.data["layoutLocked"] != true {
                let next = POINT {
                    x: at.x + 8 * (i32::from(key == VK_RIGHT.0) - i32::from(key == VK_LEFT.0)),
                    y: at.y + 8 * (i32::from(key == VK_DOWN.0) - i32::from(key == VK_UP.0)),
                };
                if let Err(e) = place.save(
                    (key != VK_HOME.0).then(|| clamp(next, work, footprint)),
                    work,
                ) {
                    eprintln!("Position grip · {e}");
                }
            }
        } else {
            return Ok(false);
        }
        self.timer.schedule(self.owner.0, INPUT_WAKE_MS)?;
        Ok(true)
    }

    pub(in crate::host) fn surface_pointer(&mut self, event: &Event) -> Result<bool> {
        let locked = self.appearance.data["layoutLocked"] == true;
        let (hwnd, cursor) = match *event {
            Event::Press(h, p) | Event::PointerMoved(h, p) | Event::Release(h, p) => (h, p),
            Event::Menu(h) => {
                let mut p = POINT::default();
                if unsafe { GetCursorPos(&mut p) }.is_err() {
                    return Ok(false);
                }
                (h, p)
            }
            Event::CaptureLost(h) => (h, POINT::default()),
            _ => return Ok(false),
        };
        let Some(index) = self.index(hwnd) else {
            return Ok(false);
        };
        let screen = &mut self.screens[index];
        if screen.cover.is_some() {
            return Ok(false);
        }
        let work = to_rect(screen.display.work);
        let Some((place, origin, footprint, grip)) = screen.grip_state(hwnd) else {
            return Ok(false);
        };
        match event {
            Event::Menu(_) | Event::Press(..) => {
                place.focused = false;
                if !grip.contains(cursor.x.into(), cursor.y.into()) {
                    return Ok(false);
                }
                if locked {
                    return Ok(true);
                }
                if matches!(event, Event::Menu(_)) {
                    place.drag = None;
                    release(hwnd);
                    place.save(None, work)?;
                } else {
                    place.focused = true;
                    place.drag = Some(Drag {
                        origin,
                        start: cursor,
                        at: origin,
                    });
                    unsafe {
                        SetCapture(hwnd);
                    }
                }
            }
            _ if !place.dragging() => return Ok(false),
            Event::CaptureLost(_) => {
                place.drag = None;
            }
            _ if locked
                || (self.verification != Verification::Isolated
                    && unsafe { GetAsyncKeyState(i32::from(VK_ESCAPE.0)) } < 0) =>
            {
                place.drag = None;
                release(hwnd);
            }
            _ => {
                let end = matches!(event, Event::Release(..));
                if end {
                    release(hwnd)
                }
                let stationary = end && place.drag.is_some_and(|d| cursor == d.start);
                place.step(cursor, work, footprint, end)?;
                // A drag never takes focus. A deliberate click on the grip
                // enters its keyboard mode without installing global shortcuts.
                if stationary && self.calculator_focus.is_none() {
                    unsafe {
                        if self.verification == Verification::Isolated {
                            let _ = SetActiveWindow(hwnd);
                        } else {
                            let _ = SetForegroundWindow(hwnd);
                        }
                        if self.verification == Verification::Isolated
                            || GetForegroundWindow() == hwnd
                        {
                            let _ = SetFocus(Some(hwnd));
                        }
                    }
                }
            }
        }
        self.timer.schedule(self.owner.0, INPUT_WAKE_MS)?;
        Ok(true)
    }
    // NOACTIVATE layers can stop receiving mouse messages outside their
    // visible shape. Preserve the original grip's release / Esc polling.
    pub(in crate::host) fn tick_grip(&mut self, cursor: POINT) -> Result<()> {
        let Some(hwnd) = self.screens.iter().find_map(Screen::dragging_handle) else {
            return Ok(());
        };
        let event = if unsafe { GetAsyncKeyState(i32::from(VK_LBUTTON.0)) } < 0 {
            Event::PointerMoved(hwnd, cursor)
        } else {
            Event::Release(hwnd, cursor)
        };
        if let Err(e) = self.surface_pointer(&event) {
            eprintln!("Position grip · {e}")
        }
        Ok(())
    }

    pub(in crate::host) fn verify_surface_grips(&mut self) -> Result<()> {
        if self.verification != Verification::Isolated {
            return Err("位置验证仅能在隔离桌面运行".into());
        }
        let folder = tempfile::tempdir()?;
        let mut count = 0;
        for index in 0..self.screens.len() {
            let panel = self.screens[index].top_bar.window.0;
            for (rail, kind) in [(0, "left"), (1, "right"), (2, "top")] {
                let screen = &mut self.screens[index];
                let hwnd = if rail == 2 {
                    panel
                } else {
                    screen.rails[rail].layer.window.0
                };
                let replacement = Placement::load(folder.path(), &screen.display.id, kind);
                let (place, origin, _, grip) =
                    screen.grip_state(hwnd).ok_or("窗口未找到位置手柄")?;
                let previous = std::mem::replace(place, replacement);
                let start = POINT {
                    x: ((grip.left + grip.right) / 2.).round() as i32,
                    y: ((grip.top + grip.bottom) / 2.).round() as i32,
                };
                let target = POINT {
                    x: start.x + if rail == 1 { -8 } else { 8 },
                    y: start.y + 17,
                };
                let shift = |screen: &mut Screen| -> Result<POINT> {
                    if rail == 2 {
                        screen.position_top()?
                    } else {
                        screen.rails[rail].position(
                            to_rect(screen.display.work),
                            &screen.settings,
                            screen.dock.bounds,
                            None,
                        )?;
                    }
                    let expected = if rail == 2 {
                        screen.top_bar.bounds
                    } else {
                        screen.rails[rail].layer.bounds
                    };
                    let mut actual = RECT::default();
                    unsafe {
                        GetWindowRect(hwnd, &mut actual)?;
                    }
                    if expected != actual {
                        use windows::Win32::UI::HiDpi::{
                            GetThreadDpiAwarenessContext, GetWindowDpiAwarenessContext,
                        };
                        let (window, thread, dpi) = unsafe {
                            (GetWindowDpiAwarenessContext(hwnd), GetThreadDpiAwarenessContext(), GetDpiForWindow(hwnd))
                        };
                        return Err(format!("位置手柄 {kind} 窗口实际尺寸漂移 {actual:?}，期望 {expected:?}，DPI {dpi}/{}，window {window:?}，thread {thread:?}",screen.dpi).into());
                    }
                    Ok(screen.grip_state(hwnd).unwrap().1)
                };
                let lock = self.appearance.data["layoutLocked"].clone();
                self.appearance.data["layoutLocked"] = json!(true);
                self.input(Event::Press(hwnd, start))?;
                if self.screens[index].dragging_handle().is_some() {
                    return Err("锁定后仍能拖动位置手柄".into());
                }
                self.appearance.data["layoutLocked"] = json!(false);
                self.input(Event::Press(hwnd, start))?;
                self.input(Event::PointerMoved(hwnd, target))?;
                let moved = shift(&mut self.screens[index])?;
                if moved.y != origin.y + 17 {
                    return Err(format!("{kind} 位置拖动没有跟随指针").into());
                }
                self.input(Event::CaptureLost(hwnd))?;
                release(hwnd);
                if shift(&mut self.screens[index])? != origin {
                    return Err("取消拖动没有复原位置".into());
                }
                self.input(Event::Press(hwnd, start))?;
                self.input(Event::Release(hwnd, target))?;
                let screen = &mut self.screens[index];
                let loaded = Placement::load(folder.path(), &screen.display.id, kind);
                *screen.grip_state(hwnd).unwrap().0 = loaded;
                if shift(screen)? != moved {
                    return Err("持久化后的位置没有复原".into());
                }
                self.input(Event::Press(hwnd, target))?;
                self.input(Event::Release(hwnd, target))?;
                if unsafe { GetFocus() } != hwnd {
                    return Err(format!("{kind} 点击位置手柄未获取键盘焦点").into());
                }
                for (key, expected) in [(VK_DOWN, moved.y + 8), (VK_HOME, origin.y)] {
                    if !self.surface_key(&MSG {
                        hwnd,
                        message: WM_KEYDOWN,
                        wParam: WPARAM(key.0 as usize),
                        ..Default::default()
                    })? || shift(&mut self.screens[index])?.y != expected
                    {
                        return Err("位置手柄键盘微调或复位失败".into());
                    }
                }
                let _ = unsafe { SetFocus(None) };
                *self.screens[index].grip_state(hwnd).unwrap().0 = previous;
                self.appearance.data["layoutLocked"] = lock;
                shift(&mut self.screens[index])?;
                count += 1;
            }
        }
        println!(
            "Surface grips · {count} HWNDs · locked press, pointer movement, capture loss rollback, sidecar reload, keyboard nudge and Home passed"
        );
        Ok(())
    }
}
fn release(hwnd: HWND) {
    if unsafe { GetCapture() } == hwnd {
        let _ = unsafe { ReleaseCapture() };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn component_drag_writes_once_preserves_siblings_and_handles_negative_origins() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let root = temp.path();
        let mut place = Placement::load(root, "external", "right");
        let work = area(-2560., 154., 2560., 1600.);
        let footprint = area(-520., 0., 630., 765.);
        let origin = POINT { x: -131, y: 534 };
        place.drag = Some(Drag {
            origin,
            start: origin,
            at: origin,
        });
        let end = POINT { x: -3000, y: 1900 };
        place.step(end, work, footprint, false)?;
        assert!(!place.path.exists());
        assert_eq!(
            place.resolve(work, origin, footprint),
            POINT { x: -2040, y: 989 }
        );
        place.drag = None;
        assert_eq!(place.resolve(work, origin, footprint), origin);
        place.drag = Some(Drag {
            origin,
            start: origin,
            at: origin,
        });
        place.step(end, work, footprint, true)?;
        let mut top = Placement::load(root, "primary", "top");
        top.save(Some(POINT { x: 1280, y: 240 }), area(0., 0., 2560., 1600.))?;
        let mut restored = Placement::load(root, "external", "right");
        assert_eq!(
            restored.resolve(work, origin, footprint),
            POINT { x: -2040, y: 989 }
        );
        restored.save(None, work)?;
        assert_eq!(
            Placement::load(root, "primary", "top").saved,
            Some([0.5, 0.15])
        );
        assert_eq!(Placement::load(root, "external", "right").saved, None);
        Ok(())
    }
    #[test]
    fn invalid_or_oversize_component_positions_are_never_overwritten() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let work = area(0., 0., 2560., 1600.);
        for invalid in [b"null".to_vec(), b"{broken".to_vec(), vec![b' '; LIMIT + 1]] {
            let mut place = Placement::load(temp.path(), "primary", "left");
            fs::write(&place.path, &invalid)?;
            assert!(place.save(None, work).is_err());
            assert_eq!(fs::read(&place.path)?, invalid);
        }
        Ok(())
    }
}
