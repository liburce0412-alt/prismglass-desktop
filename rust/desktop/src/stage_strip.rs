//! Floating StageStrip. The ordinary group editor remains available from
//! the desktop tools menu when automatic Stage Manager is disabled.
use super::*;
use std::path::PathBuf;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetKeyState, VK_SHIFT};

pub(super) struct Strip {
    file: PathBuf,
    offset: Option<[i32; 2]>,
    scan: Instant,
    rect: RECT,
    gesture: Option<Gesture>,
}

enum Gesture {
    Move(POINT, RECT),
    Card(POINT, Pick),
}

impl Strip {
    pub fn new(file: PathBuf) -> Self {
        let offset = std::fs::read(&file)
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok());
        Self {
            file,
            offset,
            scan: Instant::now(),
            rect: RECT::default(),
            gesture: None,
        }
    }

    fn save(&self) -> Result<()> {
        crate::desktop::save_json(&self.file, &serde_json::json!(self.offset))
    }

    fn place(&mut self, hwnd: HWND, work: RECT, scale: f64, count: usize) -> Result<bool> {
        let width = (242. * scale).ceil() as i32;
        let height = ((24. + count as f64 * 136.) * scale).ceil() as i32;
        let height = height.min((work.bottom - work.top - 12).max(1));
        let [delta_x, delta_y] = self
            .offset
            .unwrap_or([8, ((work.bottom - work.top - height) / 2).max(12)]);
        let left = work.left + delta_x.clamp(0, (work.right - work.left - width).max(0));
        let top = work.top + delta_y.clamp(0, (work.bottom - work.top - height).max(0));
        let bounds = RECT {
            left,
            top,
            right: left + width,
            bottom: top + height,
        };
        if bounds == self.rect && unsafe { IsWindowVisible(hwnd).as_bool() } == (count > 0) {
            return Ok(false);
        }
        unsafe {
            SetWindowPos(
                hwnd,
                Some(HWND_TOPMOST),
                left,
                top,
                width,
                height,
                SWP_NOACTIVATE
                    | if count > 0 {
                        SWP_SHOWWINDOW
                    } else {
                        SWP_HIDEWINDOW
                    },
            )?;
        }
        self.rect = bounds;
        Ok(true)
    }
}

fn available(area: RECT, panel: RECT) -> RECT {
    let left = (panel.left - 12).clamp(area.left, area.right);
    let right = (panel.right + 12).clamp(area.left, area.right);
    let top = (panel.top - 12).clamp(area.top, area.bottom);
    let bottom = (panel.bottom + 12).clamp(area.top, area.bottom);
    if left >= right || top >= bottom {
        return area;
    }
    [
        RECT {
            right: left,
            ..area
        },
        RECT {
            left: right,
            ..area
        },
        RECT {
            bottom: top,
            ..area
        },
        RECT {
            top: bottom,
            ..area
        },
    ]
    .into_iter()
    .rev()
    .max_by_key(|r| i64::from(r.right - r.left) * i64::from(r.bottom - r.top))
    .unwrap_or(area)
}

fn cursor() -> Result<POINT> {
    let mut point = POINT::default();
    unsafe {
        GetCursorPos(&mut point)?;
    }
    Ok(point)
}

impl View {
    fn position_strip(&mut self, hwnd: HWND) -> Result<()> {
        let Some(strip) = &mut self.strip else {
            return Ok(());
        };
        let resized = strip.place(hwnd, self.work, self.scale, self.group_ids.len())?;
        self.area = available(self.work, strip.rect);
        if resized && !self.group_ids.is_empty() {
            let mut client = RECT::default();
            unsafe {
                GetClientRect(hwnd, &mut client)?;
            }
            if let Some(rail) = &mut self.rail {
                rail.resize(client, self.scale)?;
            }
            self.rail_due = Some(Instant::now());
        }
        Ok(())
    }

    pub(super) fn refresh_strip(&mut self, hwnd: HWND, force: bool) -> Result<()> {
        let now = Instant::now();
        let Some(strip) = &mut self.strip else {
            return Ok(());
        };
        if !force && (strip.scan > now || strip.gesture.is_some() || self.layout_due.is_some()) {
            return Ok(());
        }
        strip.scan = now + Duration::from_millis(800);
        self.stage.refresh_membership();
        let windows = window_candidates(self.work);
        for item in &windows {
            if self.stage.group_of(item.hwnd).is_none()
                && unsafe { GetWindowLongPtrW(item.hwnd, GWL_STYLE) } as u32 & WS_MINIMIZEBOX.0 != 0
            {
                // Registration alone never moves a window. Do not let an
                // unresponsive or elevated window block unrelated groups.
                let _ = self.stage.merge(&[item.hwnd]);
            }
        }
        let front = unsafe { GetForegroundWindow() };
        let active = self.stage.active_on(self.work);
        let current = self
            .stage
            .group_of(front)
            .filter(|g| self.stage.groups(self.work).any(|(id, _)| id == *g));
        self.fill(current.or(active));
        self.position_strip(hwnd)?;
        self.thumbnails(hwnd, force)?;
        if !force && self.edge_until.is_none() && current.is_some() && current != active {
            self.activate(hwnd)?;
        }
        Ok(())
    }

    fn select_group(&mut self, id: u32) -> bool {
        let Some(index) = self.group_ids.iter().position(|&value| value == id) else {
            return false;
        };
        unsafe {
            SendMessageW(self.groups, LB_SETCURSEL, Some(WPARAM(index)), None);
        }
        true
    }

    fn merge_groups(&mut self, hwnd: HWND, from: u32, to: u32) -> Result<()> {
        if from == to {
            return Ok(());
        }
        let mut members = self.stage.members(to);
        members.extend(self.stage.members(from));
        let id = self.stage.merge(&members)?;
        self.fill(Some(id));
        self.position_strip(hwnd)?;
        self.thumbnails(hwnd, true)?;
        self.activate(hwnd)
    }

    fn menu(&mut self, hwnd: HWND, id: u32) -> Result<()> {
        enum Task {
            Merge(u32),
            Split(HWND),
            Restore,
        }
        let mut commands = Vec::new();
        let name = |window| {
            self.entries
                .iter()
                .find(|entry| entry.hwnd == window)
                .map(|entry| crate::island::compact(&entry.title, 30).replace('&', "&&"))
                .unwrap_or_else(|| "应用窗口".into())
        };
        for &target in self.group_ids.iter().filter(|&&target| target != id) {
            if let Some(&window) = self.stage.members(target).first() {
                commands.push((format!("并入 · {}", name(window)), Task::Merge(target)));
            }
        }
        let members = self.stage.members(id);
        if members.len() > 1 {
            for window in members {
                commands.push((format!("拆分 · {}", name(window)), Task::Split(window)));
            }
        }
        commands.push(("恢复窗口位置".into(), Task::Restore));
        let point = cursor()?;
        let menu = unsafe { CreatePopupMenu()? };
        let selection = (|| -> Result<usize> {
            for (i, (label, _)) in commands.iter().enumerate() {
                let wide: Vec<_> = label.encode_utf16().chain([0]).collect();
                unsafe {
                    AppendMenuW(menu, MF_STRING, i + 1, PCWSTR(wide.as_ptr()))?;
                }
            }
            Ok(unsafe {
                TrackPopupMenu(
                    menu,
                    TPM_RETURNCMD | TPM_RIGHTBUTTON,
                    point.x,
                    point.y,
                    None,
                    hwnd,
                    None,
                )
            }
            .0 as usize)
        })();
        unsafe {
            let _ = DestroyMenu(menu);
        }
        let Some((_, action)) = commands.get(selection?.wrapping_sub(1)) else {
            return Ok(());
        };
        match action {
            Task::Merge(other) => self.merge_groups(hwnd, id, *other),
            Task::Split(window) => {
                self.stage.split(&[*window]);
                self.refresh_strip(hwnd, true)
            }
            Task::Restore => {
                self.stage.restore();
                self.refresh_strip(hwnd, true)
            }
        }
    }

    pub(super) fn strip_event(&mut self, hwnd: HWND, message: u32, data: LPARAM) -> Result<()> {
        let Some(rail) = &mut self.rail else {
            return Ok(());
        };
        let at = rail.pick(data);
        let grip = i32::from((data.0 >> 16) as i16) < self.px(24);
        let Some(strip) = &mut self.strip else {
            return Ok(());
        };
        match message {
            WM_LBUTTONDOWN => {
                if grip && !self.stage.options.locked {
                    strip.gesture = Some(Gesture::Move(cursor()?, strip.rect));
                } else if let Some(pick) = at {
                    strip.gesture = Some(Gesture::Card(cursor()?, pick));
                }
            }
            WM_CAPTURECHANGED => {
                strip.gesture = None;
                self.rail.as_mut().unwrap().set_drag(None, None);
            }
            WM_RBUTTONUP => {
                if grip && !self.stage.options.locked {
                    strip.offset = None;
                    strip.save()?;
                    self.position_strip(hwnd)?;
                } else if let Some(pick) = at {
                    self.menu(hwnd, pick.group)?;
                }
            }
            WM_MOUSEMOVE => match strip.gesture {
                Some(Gesture::Move(start, rect)) => {
                    let point = cursor()?;
                    strip.offset = Some([
                        rect.left - self.work.left + point.x - start.x,
                        rect.top - self.work.top + point.y - start.y,
                    ]);
                    self.position_strip(hwnd)?;
                }
                Some(Gesture::Card(start, pressed)) => {
                    let point = cursor()?;
                    let dx = (point.x - start.x) as f32;
                    let dy = (point.y - start.y) as f32;
                    let moved = dx.hypot(dy) > 8.;
                    let destination = at
                        .map(|pick| pick.group)
                        .filter(|group| moved && *group != pressed.group);
                    self.rail
                        .as_mut()
                        .unwrap()
                        .set_drag(moved.then_some((pressed.group, dx, dy)), destination);
                }
                None => {
                    self.rail.as_mut().unwrap().input(message, data);
                }
            },
            WM_LBUTTONUP => {
                self.rail.as_mut().unwrap().set_drag(None, None);
                match strip.gesture.take() {
                    Some(Gesture::Move(..)) => strip.save()?,
                    Some(Gesture::Card(start, pressed)) => {
                        let end = cursor()?;
                        let moved = ((end.x - start.x) as f32).hypot((end.y - start.y) as f32) > 8.;
                        if moved {
                            if let Some(target) = at {
                                self.merge_groups(hwnd, pressed.group, target.group)?;
                            }
                        } else if at.is_some_and(|target| target.group == pressed.group) {
                            let active = self.stage.active_on(self.work);
                            if let Some(id) = active.filter(|id| {
                                *id != pressed.group
                                    && unsafe { GetKeyState(VK_SHIFT.0 as i32) } < 0
                            }) {
                                self.merge_groups(hwnd, pressed.group, id)?;
                            } else if self.select_group(pressed.group) {
                                let target = pressed
                                    .window
                                    .or_else(|| self.stage.members(pressed.group).first().copied());
                                if active == Some(pressed.group) {
                                    if let Some(window) = target {
                                        self.stage.focus_member(window)?;
                                    }
                                } else {
                                    self.pending_focus = target;
                                    self.activate(hwnd)?;
                                }
                            }
                        }
                    }
                    None => {}
                }
            }
            _ => {
                self.rail.as_mut().unwrap().input(message, data);
            }
        }
        self.request_rail(hwnd);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct TestWindow(HWND);
    impl Drop for TestWindow {
        fn drop(&mut self) {
            unsafe {
                let _ = DestroyWindow(self.0);
            }
        }
    }

    #[test]
    #[ignore = "Exercises the floating Stage Strip over four temporary windows on a non-input desktop"]
    fn floating_strip_projects_real_windows_and_respects_lock_and_reset() -> Result<()> {
        let _desktop = crate::addons::IsolatedDesktop::open()?;
        use windows::Win32::UI::HiDpi::{
            DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetThreadDpiAwarenessContext,
        };
        unsafe {
            SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        }
        let folder = tempfile::tempdir()?;
        let file = folder.path().join("stage-position.json");
        crate::desktop::save_json(&file, &serde_json::json!([137, 72]))?;
        let make = |n: i32| -> Result<TestWindow> {
            Ok(TestWindow(unsafe {
                CreateWindowExW(
                    WINDOW_EX_STYLE(0),
                    w!("Static"),
                    w!("Stage preview fixture"),
                    WS_OVERLAPPEDWINDOW | WS_VISIBLE,
                    470 + n * 50,
                    60 + n * 30,
                    343,
                    205,
                    None,
                    None,
                    None,
                    None,
                )?
            }))
        };
        let windows = [make(0)?, make(1)?, make(2)?, make(3)?];
        let handles = windows.each_ref().map(|w| w.0);
        let read = |window| -> Result<RECT> {
            let mut r = RECT::default();
            unsafe {
                GetWindowRect(window, &mut r)?;
            }
            Ok(r)
        };
        let initial = handles.map(|window| read(window).unwrap());
        let strip = StageWindow::new(
            HWND::default(),
            1.,
            true,
            Rc::new(Graphics::new()?),
            Recovery::default(),
            Some(file.clone()),
        )?;
        let options = |locked| {
            crate::stage::Options::read(&serde_json::json!({
                "stageHideCovered":false,"layoutLocked":locked,"stageGroupLayout":"columns"
            }))
        };
        strip.configure(options(true))?;
        let (first, second) = {
            let mut view = strip.state.borrow_mut();
            (
                view.stage.merge(&handles[..2])?,
                view.stage.merge(&handles[2..])?,
            )
        };
        let period = Duration::from_millis(16);
        let bounds = Rect {
            left: 0.,
            top: 0.,
            right: 1300.,
            bottom: 850.,
        };
        strip.show(bounds, 8., 1., period)?;
        let panel = strip.bounds().ok_or("Floating strip is hidden")?;
        assert_eq!(
            (panel.left, panel.top, panel.width(), panel.height()),
            (137., 72., 242., 296.)
        );
        let grip = LPARAM(121 | 9 << 16);
        {
            let mut view = strip.state.borrow_mut();
            let rail = view
                .rail
                .as_ref()
                .ok_or("Stage composition surface unavailable")?;
            assert!(rail.pick(grip).is_none());
            for (id, y) in [(first, 80), (second, 216)] {
                let pick = rail
                    .pick(LPARAM(121 | y << 16))
                    .ok_or("Missing preview card")?;
                assert_eq!(pick.group, id);
                assert!(view.stage.members(id).contains(&pick.window.unwrap()));
            }
            view.strip_event(strip.hwnd, WM_RBUTTONUP, grip)?;
            assert_eq!(view.strip.as_ref().unwrap().offset, Some([137, 72]));
        }
        strip.configure(options(false))?;
        {
            let mut view = strip.state.borrow_mut();
            view.strip_event(strip.hwnd, WM_RBUTTONUP, grip)?;
            assert!(view.strip.as_ref().unwrap().offset.is_none());
            assert!(Strip::new(file).offset.is_none());
            assert_eq!(read(strip.hwnd)?.left, 8);
            assert!(view.select_group(second));
            // Recovery::place starts the current executable as a watchdog, which
            // requires the normal desktop host. Its switch/restore fixture runs there.
            assert_eq!(view.group(), Some(second));
        }
        drop(strip);
        assert_eq!(handles.map(|window| read(window).unwrap()), initial);
        Ok(())
    }

    #[test]
    fn stage_strip_uses_the_largest_rect_around_the_moved_grip() {
        let work = RECT {
            left: -1920,
            top: -180,
            right: 0,
            bottom: 860,
        };
        let strip = RECT {
            left: -1912,
            top: 70,
            right: -1670,
            bottom: 560,
        };
        assert_eq!(
            available(work, strip),
            RECT {
                left: -1658,
                ..work
            }
        );
        let other_side = RECT {
            left: -252,
            right: -10,
            ..strip
        };
        assert_eq!(
            available(work, other_side),
            RECT {
                right: -264,
                ..work
            }
        );
    }
}
