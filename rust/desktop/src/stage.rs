#[path = "stage_layout.rs"]
mod layout;
pub(crate) use layout::{Options, coverage};

use std::{
    collections::BTreeMap,
    time::{Duration, Instant},
};

use windows::{
    Win32::{
        Foundation::{CloseHandle, FILETIME, HWND, LPARAM, RECT, WPARAM},
        Graphics::{
            Dwm::{
                DWM_THUMBNAIL_PROPERTIES, DWM_TNP_OPACITY, DWM_TNP_RECTDESTINATION,
                DWM_TNP_VISIBLE, DWMWA_CLOAKED, DwmGetWindowAttribute, DwmQueryThumbnailSourceSize,
                DwmRegisterThumbnail, DwmUnregisterThumbnail, DwmUpdateThumbnailProperties,
            },
            Gdi::{MONITOR_DEFAULTTONEAREST, MonitorFromRect, MonitorFromWindow},
        },
        System::Threading::{GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION},
        UI::WindowsAndMessaging::*,
    },
    core::BOOL,
};

use crate::{
    Result, stage_policy::StandaloneLayout,
    window_recovery::{Position, Recovery, restore_placement},
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct Identity {
    pub(crate) process: u32,
    pub(crate) thread: u32,
    pub(crate) birth: u64,
}

impl Identity {
    pub(crate) fn of(hwnd: HWND) -> Option<Self> {
        let mut process = 0;
        let thread = unsafe { GetWindowThreadProcessId(hwnd, Some(&mut process)) };
        if thread == 0 || process == 0 {
            return None;
        }
        unsafe {
            let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, process).ok()?;
            let mut birth = FILETIME::default();
            let (mut exit, mut kernel, mut user) = (birth, birth, birth);
            let result = GetProcessTimes(handle, &mut birth, &mut exit, &mut kernel, &mut user);
            let _ = CloseHandle(handle);
            result.ok()?;
            Some(Self {
                process,
                thread,
                birth: (u64::from(birth.dwHighDateTime) << 32) | u64::from(birth.dwLowDateTime),
            })
        }
    }
}

pub struct WindowEntry {
    pub hwnd: HWND,
    pub title: String,
}

fn window_monitor(hwnd: HWND) -> Option<isize> {
    if !unsafe { IsWindow(Some(hwnd)).as_bool() } {
        return None;
    }
    let monitor = unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) };
    (!monitor.is_invalid()).then_some(monitor.0 as isize)
}

fn can_stage(hwnd: HWND) -> bool {
    debug_assert_eq!(crate::stage_policy::MINIMIZE_BOX, WS_MINIMIZEBOX.0);
    crate::stage_policy::can_stage(unsafe { GetWindowLongPtrW(hwnd, GWL_STYLE) } as u32)
        && !Thumbnail::protected(hwnd)
}

fn require_minimize_box(hwnd: HWND) -> Result<()> {
    if can_stage(hwnd) {
        Ok(())
    } else {
        Err("所选窗口不支持最小化或受保护，不能加入台前调度。".into())
    }
}

fn work_monitor(work: RECT) -> Option<isize> {
    if work.right <= work.left || work.bottom <= work.top {
        return None;
    }
    let monitor = unsafe { MonitorFromRect(&work, MONITOR_DEFAULTTONEAREST) };
    (!monitor.is_invalid()).then_some(monitor.0 as isize)
}

struct CandidateSearch {
    monitor: isize,
    windows: Vec<WindowEntry>,
}

unsafe extern "system" fn enumerate(hwnd: HWND, value: LPARAM) -> BOOL {
    unsafe {
        let search = &mut *(value.0 as *mut CandidateSearch);
        let mut pid = 0;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        let style = WINDOW_EX_STYLE(GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32);
        if pid == std::process::id()
            || !IsWindowVisible(hwnd).as_bool()
            || !can_stage(hwnd)
            || GetWindow(hwnd, GW_OWNER).is_ok()
            || style.contains(WS_EX_TOOLWINDOW)
            || style.contains(WS_EX_NOACTIVATE)
            || window_monitor(hwnd) != Some(search.monitor)
            || crate::desktop_icons::is_shell_surface(hwnd)
        {
            return BOOL(1);
        }
        let mut cloaked = 0u32;
        let _ = DwmGetWindowAttribute(hwnd, DWMWA_CLOAKED, (&mut cloaked as *mut u32).cast(), 4);
        if cloaked != 0 {
            return BOOL(1);
        }
        let mut text = [0u16; 256];
        let count = GetWindowTextW(hwnd, &mut text);
        if count > 0 && Identity::of(hwnd).is_some() {
            search.windows.push(WindowEntry {
                hwnd,
                title: String::from_utf16_lossy(&text[..count as usize]),
            });
        }
        BOOL(1)
    }
}

pub fn window_candidates(work: RECT) -> Vec<WindowEntry> {
    let Some(monitor) = work_monitor(work) else {
        return Vec::new();
    };
    let mut search = CandidateSearch {
        monitor,
        windows: Vec::new(),
    };
    unsafe {
        let _ = EnumWindows(
            Some(enumerate),
            LPARAM((&mut search as *mut CandidateSearch) as isize),
        );
    }
    search.windows
}

fn check(hwnd: HWND) -> Result<()> {
    let result = unsafe {
        SendMessageTimeoutW(
            hwnd,
            WM_NULL,
            WPARAM(0),
            LPARAM(0),
            SMTO_ABORTIFHUNG | SMTO_BLOCK,
            28,
            None,
        )
    };
    if result.0 == 0 {
        return Err("所选窗口未响应。请处理窗口后重试。".into());
    }
    Ok(())
}

pub(crate) fn placement(hwnd: HWND) -> Result<WINDOWPLACEMENT> {
    let mut position = WINDOWPLACEMENT {
        length: size_of::<WINDOWPLACEMENT>() as u32,
        ..Default::default()
    };
    unsafe {
        GetWindowPlacement(hwnd, &mut position)?;
    }
    Ok(position)
}

pub(crate) fn window_rect(hwnd: HWND) -> Result<RECT> {
    let mut rect = RECT::default();
    unsafe {
        GetWindowRect(hwnd, &mut rect)?;
    }
    Ok(rect)
}

struct Original {
    hwnd: HWND,
    identity: Identity,
    placement: WINDOWPLACEMENT,
    applied: Option<Position>,
}

impl Original {
    fn current(&self) -> bool {
        Identity::of(self.hwnd) == Some(self.identity)
    }

    fn prepare(&self) -> Result<()> {
        if !self.current() {
            return Err("所选窗口已经关闭".into());
        }
        require_minimize_box(self.hwnd)?;
        check(self.hwnd)
    }

    fn record(&mut self, recovery: &Recovery, next: Position) -> Result<()> {
        if self.applied.is_none() {
            self.placement = placement(self.hwnd)?;
        }
        let prior = match self.applied {
            Some(prior) => prior,
            None => Position::observe(self.hwnd)?,
        };
        recovery.place(self.hwnd, self.identity, self.placement, prior, next)
    }

    fn restore(&mut self, recovery: &Recovery) {
        let Some(applied) = self.applied.take() else {
            return;
        };
        if !recovery.owns(self.hwnd, self.identity) {
            return;
        }
        if !applied.matches(self.hwnd) || restore_placement(self.hwnd, self.placement).is_ok() {
            recovery.release(self.hwnd, self.identity);
        }
    }
}

pub(crate) fn close_rect(one: RECT, other: RECT) -> bool {
    [
        one.left.abs_diff(other.left),
        one.top.abs_diff(other.top),
        one.right.abs_diff(other.right),
        one.bottom.abs_diff(other.bottom),
    ]
    .into_iter()
    .all(|offset| offset <= 4)
}

struct Motion {
    window: isize,
    preserve: bool,
    from: RECT,
    to: RECT,
    velocity: [f32; 4],
}

struct Transition {
    start: Instant,
    duration: Duration,
    active: u32,
    monitor: isize,
    motions: Vec<Motion>,
    minimize: Vec<isize>,
}

struct Group {
    monitor: isize,
    members: Vec<isize>,
    standalone: StandaloneLayout,
}

#[derive(Default)]
pub struct Stage {
    windows: BTreeMap<isize, Original>,
    groups: BTreeMap<u32, Group>,
    id: u32,
    active: BTreeMap<isize, u32>,
    pub skipped: usize,
    pub options: Options,
    pub layout_notice: &'static str,
    transition: Option<Transition>,
    recovery: Recovery,
}

impl Stage {
    pub fn with_recovery(recovery: Recovery) -> Self {
        let mut stage = Self::default();
        stage.recovery = recovery;
        stage
    }

    pub fn close(&mut self) {
        self.restore();
        self.windows.clear();
        self.groups.clear();
        self.id = 0;
        self.skipped = 0;
        self.layout_notice = "";
    }

    pub fn merge(&mut self, handles: &[HWND]) -> Result<u32> {
        let mut seen = std::collections::BTreeSet::new();
        let members: Vec<_> = handles
            .iter()
            .map(|hwnd| hwnd.0 as isize)
            .filter(|key| seen.insert(*key))
            .collect();
        if members.is_empty() {
            return Err("请选择应用窗口。".into());
        }
        let monitor = window_monitor(handles[0]).ok_or("无法确定所选窗口的显示器")?;
        if handles.iter().any(|&hwnd| {
            window_monitor(hwnd) != Some(monitor) || crate::desktop_icons::is_shell_surface(hwnd)
        }) {
            return Err("请选择同一显示器上的应用窗口。".into());
        }
        let mut captured = Vec::new();
        for key in &members {
            if let Some(window) = self.windows.get(key) {
                window.prepare()?;
            } else {
                let hwnd = HWND(*key as _);
                let identity = Identity::of(hwnd).ok_or("无法确认所选窗口身份")?;
                require_minimize_box(hwnd)?;
                check(hwnd)?;
                captured.push((
                    *key,
                    Original {
                        hwnd,
                        identity,
                        placement: placement(hwnd)?,
                        applied: None,
                    },
                ));
            }
        }
        if self
            .transition
            .as_ref()
            .is_some_and(|move_| move_.monitor == monitor)
        {
            self.transition = None;
        }
        self.groups.retain(|_, group| {
            group.members.retain(|window| !members.contains(window));
            !group.members.is_empty()
        });
        self.active
            .retain(|_, group| self.groups.contains_key(group));
        self.windows.extend(captured);
        self.id += 1;
        self.groups.insert(self.id, Group {
            monitor, members, standalone: StandaloneLayout::default(),
        });
        Ok(self.id)
    }

    /// Called only for prefiltered, visible windows on the strip's own monitor.
    /// Enrollment records placement; it does not send window messages, switch,
    /// arrange, minimize, or cancel a group transition.
    pub(super) fn enroll_singleton(&mut self, hwnd: HWND, work: RECT) -> Result<()> {
        let key = hwnd.0 as isize;
        let monitor = work_monitor(work).ok_or("无法确定调度工作区的显示器")?;
        if self.windows.contains_key(&key)
            || window_monitor(hwnd) != Some(monitor)
            || !can_stage(hwnd)
            || unsafe { IsHungAppWindow(hwnd) }.as_bool()
        {
            return Ok(());
        }
        let identity = Identity::of(hwnd).ok_or("无法确认所选窗口身份")?;
        let saved = placement(hwnd)?;
        self.windows.insert(key, Original { hwnd, identity, placement: saved, applied: None });
        self.id += 1;
        self.groups.insert(self.id, Group {
            monitor, members: vec![key], standalone: StandaloneLayout::default(),
        });
        Ok(())
    }

    pub fn split_into_singletons(&mut self, handles: &[HWND], work: RECT) -> Result<(u32, HWND)> {
        self.refresh_membership();
        let monitor = work_monitor(work).ok_or("无法确定调度工作区的显示器")?;
        let mut seen = std::collections::BTreeSet::new();
        let detached = handles.iter().copied().filter_map(|hwnd| {
            let key = hwnd.0 as isize;
            let previous = self.group_of(hwnd)?;
            let source = self.groups.get(&previous)?;
            if source.members.len() <= 1 || source.monitor != monitor
                || !seen.insert(key) || self.windows.get(&key)?.prepare().is_err()
            {
                return None;
            }
            Some(key)
        }).collect::<Vec<_>>();
        let first = *detached.first().ok_or("请选择当前屏幕上包含多个窗口的组成员。")?;
        if self.transition.as_ref().is_some_and(|move_| move_.monitor == monitor) {
            self.transition = None;
        }
        self.groups.retain(|_, group| {
            crate::stage_policy::detach_members(
                &mut group.members,
                &detached,
                &mut group.standalone,
            );
            !group.members.is_empty()
        });
        self.active.retain(|_, group| self.groups.contains_key(group));
        let first_group = self.id + 1;
        for key in detached {
            self.id += 1;
            self.groups.insert(self.id, Group {
                monitor, members: vec![key], standalone: StandaloneLayout::pending(),
            });
        }
        Ok((first_group, HWND(first as _)))
    }

    pub fn split(&mut self, handles: &[HWND]) {
        if self.transition.as_ref().is_some_and(|move_| {
            handles.iter().any(|hwnd| {
                let key = hwnd.0 as isize;
                move_.minimize.contains(&key)
                    || move_.motions.iter().any(|motion| motion.window == key)
            })
        }) {
            self.transition = None;
        }
        for hwnd in handles {
            let handle = hwnd.0 as isize;
            if let Some(mut original) = self.windows.remove(&handle) {
                original.restore(&self.recovery);
            }
            self.groups.retain(|_, group| {
                group.members.retain(|window| *window != handle);
                !group.members.is_empty()
            });
        }
        self.active
            .retain(|_, group| self.groups.contains_key(group));
    }

    pub fn refresh_membership(&mut self) {
        self.windows.retain(|_, member| {
            (unsafe { IsWindow(Some(member.hwnd)).as_bool() })
                && Identity::of(member.hwnd).is_none_or(|identity| identity == member.identity)
        });
        self.groups.retain(|_, group| {
            group.members.retain(|key| self.windows.contains_key(key));
            !group.members.is_empty()
        });
        self.active.retain(|_, id| self.groups.contains_key(id));
        if let Some(transition) = &mut self.transition {
            transition
                .motions
                .retain(|motion| self.windows.contains_key(&motion.window));
            transition
                .minimize
                .retain(|key| self.windows.contains_key(key));
            if !self.groups.contains_key(&transition.active) {
                self.transition = None;
            }
        }
        let mut additions = Vec::new();
        for (id, group) in &mut self.groups {
            let mut moved: BTreeMap<isize, Vec<isize>> = BTreeMap::new();
            for key in &group.members {
                let member = self.windows.get_mut(key).expect("tracked stage member");
                if !member.current() || unsafe { IsIconic(member.hwnd).as_bool() } {
                    continue;
                }
                if let Some(monitor) = window_monitor(member.hwnd)
                    && monitor != group.monitor
                    && let Ok(manual) = placement(member.hwnd)
                {
                    // The independent move becomes the new standalone placement.
                    member.placement = manual;
                    if member.applied.take().is_some() {
                        self.recovery.release(member.hwnd, member.identity);
                    }
                    moved.entry(monitor).or_default().push(*key);
                }
            }
            for (monitor, members) in moved {
                if members.len() == group.members.len() {
                    if self.active.get(&group.monitor) == Some(id) {
                        self.active.remove(&group.monitor);
                    }
                    group.monitor = monitor;
                } else {
                    group.members.retain(|key| !members.contains(key));
                    additions.push(Group {
                        monitor, members, standalone: StandaloneLayout::default(),
                    });
                }
            }
        }
        for group in additions {
            self.id += 1;
            self.groups.insert(self.id, group);
        }
    }

    pub fn groups(&self, work: RECT) -> impl Iterator<Item = (u32, usize)> + '_ {
        let monitor = work_monitor(work);
        self.groups
            .iter()
            .filter(move |(_, group)| Some(group.monitor) == monitor)
            .map(|(id, group)| (*id, group.members.len()))
    }

    pub fn active_on(&self, work: RECT) -> Option<u32> {
        self.active.get(&work_monitor(work)?).copied()
    }

    pub fn group_of(&self, hwnd: HWND) -> Option<u32> {
        self.groups
            .iter()
            .find_map(|(id, group)| group.members.contains(&(hwnd.0 as isize)).then_some(*id))
    }

    pub fn members(&self, id: u32) -> Vec<HWND> {
        self.preview_members(id)
            .into_iter()
            .map(|(window, _)| window)
            .collect()
    }

    pub fn preview_members(&self, id: u32) -> Vec<(HWND, Identity)> {
        self.groups
            .get(&id)
            .into_iter()
            .flat_map(|group| &group.members)
            .filter_map(|key| {
                self.windows
                    .get(key)
                    .filter(|window| window.current())
                    .map(|window| (window.hwnd, window.identity))
            })
            .collect()
    }

    pub fn focus_member(&self, hwnd: HWND) -> Result<()> {
        let member = self
            .windows
            .get(&(hwnd.0 as isize))
            .ok_or("窗口已离开调度组")?;
        let active = window_monitor(hwnd).and_then(|monitor| self.active.get(&monitor).copied());
        if !member.current() || active.is_none() || self.group_of(hwnd) != active {
            return Err("窗口已离开当前调度组".into());
        }
        if !unsafe { SetForegroundWindow(hwnd).as_bool() } {
            return Err("Windows 未允许切换到所选窗口".into());
        }
        Ok(())
    }

    fn plan_layout(
        &self,
        group: u32,
        work: RECT,
        members: &[HWND],
    ) -> std::result::Result<Vec<RECT>, &'static str> {
        let saved = match members {
            [member] => self.groups[&group]
                .standalone
                .saved(self.windows[&(member.0 as isize)].placement),
            _ => None,
        };
        match saved {
            Some(placement) => layout::arrange_from(work, members, self.options, Some(placement)),
            None => layout::arrange(work, members, self.options),
        }
    }

    fn finish_switch(&mut self, id: u32, monitor: isize, placed: bool) {
        if let Some(group) = self.groups.get_mut(&id).filter(|group| group.monitor == monitor) {
            group.standalone.finish(placed);
            self.active.insert(monitor, id);
        }
    }

    pub fn activate(&mut self, group: u32, work: RECT, reduced: bool) -> Result<()> {
        let requested = self
            .groups
            .get(&group)
            .map_or(0, |group| group.members.len());
        self.refresh_membership();
        let monitor = work_monitor(work).ok_or("无法确定调度工作区的显示器")?;
        if self
            .groups
            .get(&group)
            .is_none_or(|target| target.monitor != monitor)
        {
            return Err("窗口组已离开此显示器。".into());
        }
        if let Some(transition) = &mut self.transition
            && transition.monitor != monitor
        {
            transition.duration = Duration::ZERO;
            self.tick()?;
        }
        let active = &self.groups[&group].members;
        let eligible: Vec<_> = active
            .iter()
            .copied()
            .filter(|key| {
                window_monitor(self.windows[key].hwnd) == Some(monitor)
                    && self.windows[key].prepare().is_ok()
            })
            .collect();
        if eligible.is_empty() {
            return Err("这一组暂时没有可操作的窗口。".into());
        }
        let members = eligible
            .iter()
            .map(|key| self.windows[key].hwnd)
            .collect::<Vec<_>>();
        let layout = self.plan_layout(group, work, &members);
        self.layout_notice = layout.as_ref().err().copied().unwrap_or("");
        let mut failed = requested.saturating_sub(eligible.len());
        let mut motions = Vec::with_capacity(eligible.len());
        for (index, key) in eligible.into_iter().enumerate() {
            let window = self
                .windows
                .get_mut(&key)
                .expect("group member has original placement");
            if !can_stage(window.hwnd) {
                failed += 1;
                continue;
            }
            let iconic = unsafe { IsIconic(window.hwnd).as_bool() };
            let preserve = layout.is_err();
            let area = layout
                .as_ref()
                .map_or(RECT::default(), |slots| slots[index]);
            let Some(from) = (if iconic || preserve {
                Some(area)
            } else {
                window_rect(window.hwnd).ok()
            }) else {
                failed += 1;
                continue;
            };
            let velocity = self
                .transition
                .as_ref()
                .and_then(|current| {
                    let moving = current.motions.iter().find(|motion| motion.window == key)?;
                    let (position, duration) = phase(current);
                    Some(moving.at(position, duration).1)
                })
                .unwrap_or([0.; 4]);
            if iconic {
                let requested =
                    placement(window.hwnd).map(|prior| Position::Restored(prior.rcNormalPosition));
                match requested.and_then(|requested| {
                    window.record(&self.recovery, requested)?;
                    if !unsafe { ShowWindowAsync(window.hwnd, SW_RESTORE).as_bool() } {
                        if window.applied.is_none() {
                            self.recovery.release(window.hwnd, window.identity);
                        }
                        return Err("Windows 无法还原窗口".into());
                    }
                    Ok(requested)
                }) {
                    Ok(requested) => window.applied = Some(requested),
                    Err(_) => {
                        failed += 1;
                        continue;
                    }
                }
            }
            motions.push(Motion {
                window: key,
                preserve,
                from,
                to: area,
                velocity,
            });
        }
        if motions.is_empty() {
            return Err("Windows 无法展开所选窗口组。".into());
        }
        let minimize = self
            .windows
            .keys()
            .filter(|key| {
                !active.contains(key)
                    && window_monitor(self.windows[*key].hwnd) == Some(monitor)
                    && self.windows[*key].prepare().is_ok()
            })
            .copied()
            .collect();
        self.transition = Some(Transition {
            start: Instant::now(),
            duration: Duration::from_millis(if reduced { 0 } else { 230 }),
            active: group,
            monitor,
            motions,
            minimize,
        });
        self.skipped = failed;
        self.tick()?;
        Ok(())
    }

    pub fn tick(&mut self) -> Result<bool> {
        let Some(mut animation) = self.transition.take() else {
            return Ok(false);
        };
        let (step, duration) = phase(&animation);
        animation.motions.retain(|move_| {
            let window = self
                .windows
                .get_mut(&move_.window)
                .expect("move references tracked window");
            if !window.current() || window_monitor(window.hwnd) != Some(animation.monitor) {
                self.skipped += 1;
                return false;
            }
            if !can_stage(window.hwnd) {
                // The app can withdraw WS_MINIMIZEBOX during an in-flight switch.
                // Roll back only geometry still owned by Stage; do not move it again.
                self.skipped += 1;
                window.restore(&self.recovery);
                return false;
            }
            if move_.preserve {
                return true;
            }
            let bounds = move_.at(step, duration).0;
            let wanted = Position::Bounds(bounds);
            if window.record(&self.recovery, wanted).is_err() {
                self.skipped += 1;
                window.restore(&self.recovery);
                return false;
            }
            let result = unsafe {
                SetWindowPos(
                    window.hwnd,
                    None,
                    bounds.left,
                    bounds.top,
                    bounds.right - bounds.left,
                    bounds.bottom - bounds.top,
                    SWP_NOACTIVATE | SWP_NOZORDER | SWP_ASYNCWINDOWPOS,
                )
            };
            if result.is_err() {
                self.skipped += 1;
                window.restore(&self.recovery);
                self.recovery.release(window.hwnd, window.identity);
                return false;
            }
            window.applied = Some(wanted);
            true
        });
        if animation.motions.is_empty() {
            return Err("这一组的窗口已离开本次切换。".into());
        }
        if step < 1. {
            self.transition = Some(animation);
            return Ok(true);
        }
        for key in animation.minimize {
            let window = self
                .windows
                .get_mut(&key)
                .expect("minimize references tracked window");
            if !window.current()
                || window_monitor(window.hwnd) != Some(animation.monitor)
                || !can_stage(window.hwnd)
                || unsafe { IsIconic(window.hwnd).as_bool() }
            {
                continue;
            }
            let minimized =
                placement(window.hwnd).map(|prior| Position::Minimized(prior.rcNormalPosition));
            let minimized = minimized.and_then(|wanted| {
                window.record(&self.recovery, wanted)?;
                if !unsafe { ShowWindowAsync(window.hwnd, SW_MINIMIZE).as_bool() } {
                    if window.applied.is_none() {
                        self.recovery.release(window.hwnd, window.identity);
                    }
                    return Err("Windows 无法最小化窗口".into());
                }
                Ok(wanted)
            });
            match minimized {
                Ok(wanted) => window.applied = Some(wanted),
                Err(_) => self.skipped += 1,
            }
        }
        self.finish_switch(
            animation.active,
            animation.monitor,
            animation.motions.iter().any(|motion| !motion.preserve),
        );
        Ok(false)
    }

    pub fn restore(&mut self) {
        self.transition = None;
        self.active.clear();
        for window in self.windows.values_mut() {
            window.restore(&self.recovery);
        }
    }
}

impl Drop for Stage {
    fn drop(&mut self) {
        self.restore();
    }
}

fn phase(transition: &Transition) -> (f32, f32) {
    let duration = transition.duration.as_secs_f32();
    let elapsed = transition.start.elapsed().as_secs_f32();
    if duration == 0. {
        (1., 1.)
    } else {
        ((elapsed / duration).min(1.), duration)
    }
}

impl Motion {
    fn at(&self, t: f32, duration: f32) -> (RECT, [f32; 4]) {
        motion_rect(self.from, self.to, self.velocity, t, duration)
    }
}

pub(crate) fn motion_rect(
    from: RECT,
    to: RECT,
    initial_velocity: [f32; 4],
    t: f32,
    duration: f32,
) -> (RECT, [f32; 4]) {
    let from = [from.left, from.top, from.right, from.bottom];
    let to = [to.left, to.top, to.right, to.bottom];
    let mut velocity = [0.; 4];
    let mut pose = [0; 4];
    for i in 0..4 {
        let delta = (to[i] - from[i]) as f32;
        let initial = initial_velocity[i] * duration;
        let mix = t * t * (3. - 2. * t);
        pose[i] = (from[i] as f32 + delta * mix + initial * t * (1. - t).powi(2)).round() as i32;
        velocity[i] = (delta * 6. * t * (1. - t) + initial * (3. * t * t - 4. * t + 1.)) / duration;
    }
    (
        RECT {
            left: pose[0],
            top: pose[1],
            right: pose[2],
            bottom: pose[3],
        },
        velocity,
    )
}

pub struct Thumbnail(isize);

impl Thumbnail {
    pub(crate) fn protected(source: HWND) -> bool {
        let mut affinity = 0;
        unsafe { GetWindowDisplayAffinity(source, &mut affinity).is_ok() && affinity != WDA_NONE.0 }
    }

    pub fn new(destination: HWND, source: HWND, bounds: RECT) -> Result<Self> {
        if Self::protected(source) {
            return Err("此窗口已限制预览".into());
        }
        unsafe {
            let thumb = Self(DwmRegisterThumbnail(destination, source)?);
            thumb.place(bounds)?;
            Ok(thumb)
        }
    }

    pub fn place(&self, bounds: RECT) -> Result<()> {
        unsafe {
            let source = DwmQueryThumbnailSourceSize(self.0)?;
            if source.cx <= 0 || source.cy <= 0 {
                return Err("窗口缩略图暂不可用".into());
            }
            let scale = (f64::from(bounds.right - bounds.left) / f64::from(source.cx))
                .min(f64::from(bounds.bottom - bounds.top) / f64::from(source.cy));
            let width = (f64::from(source.cx) * scale).round() as i32;
            let height = (f64::from(source.cy) * scale).round() as i32;
            let left = (bounds.left + bounds.right - width) / 2;
            let top = (bounds.top + bounds.bottom - height) / 2;
            DwmUpdateThumbnailProperties(
                self.0,
                &DWM_THUMBNAIL_PROPERTIES {
                    dwFlags: DWM_TNP_VISIBLE | DWM_TNP_RECTDESTINATION | DWM_TNP_OPACITY,
                    fVisible: BOOL(1),
                    opacity: 255,
                    rcDestination: RECT {
                        left,
                        top,
                        right: left + width,
                        bottom: top + height,
                    },
                    ..Default::default()
                },
            )?;
            Ok(())
        }
    }
}

impl Drop for Thumbnail {
    fn drop(&mut self) {
        unsafe {
            let _ = DwmUnregisterThumbnail(self.0);
        }
    }
}

pub fn verify_fixture(
    work: RECT,
    second_display: Option<RECT>,
    owner: HWND,
    graphics: std::rc::Rc<crate::graphics::Graphics>,
) -> Result<()> {
    use windows::core::w;

    struct Fixture(HWND);
    impl Drop for Fixture {
        fn drop(&mut self) {
            unsafe {
                let _ = DestroyWindow(self.0);
            }
        }
    }
    let make = |work: RECT, offset| -> Result<Fixture> {
        unsafe {
            let window = CreateWindowExW(
                WINDOW_EX_STYLE(0),
                w!("Static"),
                w!("PrismGlass synthetic stage window"),
                WS_OVERLAPPEDWINDOW,
                work.left + 52 + offset,
                work.top + 48 + offset,
                290,
                168,
                None,
                None,
                None,
                None,
            )?;
            SetWindowPos(
                window,
                None,
                0,
                0,
                0,
                0,
                SWP_SHOWWINDOW | SWP_NOACTIVATE | SWP_NOZORDER | SWP_NOMOVE | SWP_NOSIZE,
            )?;
            Ok(Fixture(window))
        }
    };
    let a = make(work, 0)?;
    let b = make(work, 60)?;
    let c = make(work, 128)?;
    let d = make(work, 175)?;
    let rail = make(work, 220)?;
    let windows = [a.0, b.0, c.0, d.0];
    let pump = || {
        let mut message = MSG::default();
        for window in windows {
            unsafe {
                while PeekMessageW(&mut message, Some(window), 0, 0, PM_REMOVE).as_bool() {
                    DispatchMessageW(&message);
                }
            }
        }
    };
    let originals: Vec<_> = windows
        .iter()
        .map(|window| window_rect(*window))
        .collect::<Result<_>>()?;
    crate::stage_ui::verify_preview(owner, work, graphics, windows)?;

    let mut stage = Stage::default();
    let first = stage.merge(&[a.0, b.0])?;
    let second = stage.merge(&[c.0, d.0])?;
    if let Some(other) = second_display {
        let e = make(other, 0)?;
        let f = make(other, 60)?;
        let initial = window_rect(e.0)?;
        if stage.merge(&[a.0, e.0]).is_ok() {
            return Err("Stage merged fixtures from different monitors".into());
        }
        let other_group = stage.merge(&[e.0, f.0])?;
        stage.activate(first, work, true)?;
        pump();
        if !close_rect(window_rect(e.0)?, initial) || unsafe { IsIconic(e.0).as_bool() } {
            return Err("Stage changed the inactive monitor's fixture".into());
        }
        stage.activate(other_group, other, true)?;
        pump();
        if stage.active_on(work) != Some(first)
            || stage.active_on(other) != Some(other_group)
            || unsafe { IsIconic(a.0).as_bool() }
            || stage.activate(other_group, work, true).is_ok()
        {
            return Err("Stage did not preserve independent monitor selections".into());
        }
        unsafe {
            SetWindowPos(
                e.0,
                None,
                work.left + 85,
                work.top + 65,
                330,
                190,
                SWP_NOACTIVATE | SWP_NOZORDER,
            )?;
        }
        let manual = window_rect(e.0)?;
        stage.refresh_membership();
        let Some(moved_group) = stage.group_of(e.0).filter(|id| *id != other_group) else {
            return Err("Stage did not follow the moved fixture to its monitor".into());
        };
        stage.activate(moved_group, work, true)?;
        pump();
        stage.restore();
        pump();
        if !close_rect(window_rect(e.0)?, manual) {
            return Err("Stage exit overwrote an independent move between monitors".into());
        }
        stage.split(&[e.0, f.0]);
        println!(
            "Stage fixture · independent monitor groups, cross-monitor moves and exit restoration"
        );
    }
    {
        let retiring = make(work, 18)?;
        let survivor = make(work, 72)?;
        let group = stage.merge(&[retiring.0, survivor.0])?;
        stage.activate(group, work, false)?;
        drop(retiring);
        stage.refresh_membership();
        stage.tick()?;
        if stage.groups(work).find(|(id, _)| *id == group) != Some((group, 1)) {
            return Err("Stage retained a closed member in its group or transition".into());
        }
        drop(survivor);
        stage.refresh_membership();
        if stage.groups(work).any(|(id, _)| id == group) || stage.active_on(work) == Some(group) {
            return Err("Stage retained an empty group after its last window closed".into());
        }
    }
    let thumb = Thumbnail::new(
        rail.0,
        a.0,
        RECT {
            left: 12,
            top: 12,
            right: 204,
            bottom: 120,
        },
    )?;
    unsafe {
        windows::Win32::Graphics::Dwm::DwmFlush()?;
    }
    println!("Stage fixture · DWM live-thumbnail registration and placement");

    let advance = |stage: &mut Stage, elapsed| -> Result<()> {
        stage
            .transition
            .as_mut()
            .ok_or("Missing fixture transition")?
            .start = Instant::now() - Duration::from_millis(elapsed);
        stage.tick()?;
        Ok(())
    };
    stage.activate(first, work, false)?;
    advance(&mut stage, 90)?;
    let moved_a = window_rect(a.0)?;
    if close_rect(moved_a, originals[0]) {
        return Err("Stage motion did not move the first fixture".into());
    }
    stage.activate(
        first,
        RECT {
            left: work.left + 48,
            ..work
        },
        false,
    )?;
    if !stage.transition.as_ref().is_some_and(|transition| {
        transition.motions.iter().any(|motion| {
            motion.window == a.0.0 as isize && motion.velocity.iter().any(|axis| axis.abs() > 10.)
        })
    }) {
        return Err("Shared window lost its live motion velocity on retarget".into());
    }
    stage.activate(second, work, false)?;
    advance(&mut stage, 84)?;
    stage.activate(first, work, false)?;
    let from = stage
        .transition
        .as_ref()
        .ok_or("Reversal lost the active transition")?
        .motions
        .iter()
        .find(|motion| motion.window == a.0.0 as isize)
        .ok_or("Reversed group lost a fixture")?
        .from;
    if !close_rect(from, moved_a) {
        return Err("Reverse did not use the live window position".into());
    }
    advance(&mut stage, 330)?;
    pump();
    if stage.active_on(work) != Some(first)
        || !unsafe { IsIconic(c.0).as_bool() && IsIconic(d.0).as_bool() }
    {
        return Err("Stage did not activate the selected group".into());
    }
    stage.split(&[a.0]);
    pump();
    if !close_rect(window_rect(a.0)?, originals[0]) {
        return Err("Splitting a fixture did not restore its original bounds".into());
    }
    stage.restore();
    pump();
    for (window, original) in windows.into_iter().zip(&originals) {
        if unsafe { IsIconic(window).as_bool() } || !close_rect(window_rect(window)?, *original) {
            return Err("Stage exit did not restore a fixture window".into());
        }
    }
    println!(
        "Stage fixture · native group switch, transition reversal, split and exit restoration"
    );
    drop(thumb);
    let closed_window = d.0;
    drop(d);
    stage.activate(second, work, true)?;
    pump();
    // A surviving single window that already fits keeps its previous size
    // and position. Applying a group-sized tile here would violate "fit".
    if stage.skipped != 1
        || stage.active_on(work) != Some(second)
        || !close_rect(window_rect(c.0)?, originals[2])
    {
        return Err(
            "Stage did not continue with the remaining window after a closed member".into(),
        );
    }
    stage.restore();
    pump();
    if !close_rect(window_rect(c.0)?, originals[2]) {
        return Err("Stage did not restore the remaining window".into());
    }
    println!("Stage fixture · closed member skipped; surviving window switched and restored");
    stage.split(&[closed_window]);
    let before = window_rect(b.0)?;
    stage.activate(first, work, true)?;
    pump();
    let manual = RECT {
        left: before.left + 33,
        top: before.top + 26,
        right: before.right + 33,
        bottom: before.bottom + 26,
    };
    unsafe {
        SetWindowPos(
            b.0,
            None,
            manual.left,
            manual.top,
            manual.right - manual.left,
            manual.bottom - manual.top,
            SWP_NOZORDER | SWP_NOACTIVATE,
        )?;
    }
    stage.restore();
    pump();
    if !close_rect(window_rect(b.0)?, manual) {
        return Err("Stage overwrote the user's independent window position".into());
    }
    println!("Stage fixture · external position change preserved on exit");

    let closed = stage.merge(&[a.0, c.0])?;
    let (publish, receive) = std::sync::mpsc::sync_channel(1);
    let (unblock, wait) = std::sync::mpsc::sync_channel::<()>(1);
    let fixture_thread = std::thread::spawn(move || {
        if let Ok(window) = make(work, 200) {
            let _ = publish.send(window.0.0 as isize);
            let _ = wait.recv_timeout(Duration::from_secs(2));
        }
    });
    let (blocked, time) = match receive.recv_timeout(Duration::from_secs(1)) {
        Ok(frozen) => {
            let start = Instant::now();
            let blocked = stage.merge(&[c.0, HWND(frozen as _)]).is_err();
            (blocked, start.elapsed())
        }
        Err(_) => (false, Duration::MAX),
    };
    let _ = unblock.send(());
    let _ = fixture_thread.join();
    if !blocked || time > Duration::from_millis(500) || stage.group_of(c.0) != Some(closed) {
        return Err("Stage did not handle an unresponsive native window conservatively".into());
    }
    println!(
        "Stage fixture · unresponsive HWND rejected in {:.0} ms; valid groups preserved",
        time.as_secs_f64() * 1000.
    );
    crate::window_recovery::verify_crash(a.0, b.0)?;
    Ok(())
}

#[cfg(test)]
mod eligibility_tests {
    use super::*;
    use windows::core::w;

    // Runs only with owned synthetic HWNDs. Reject before any recovery helper,
    // placement mutation, thumbnail, capture, focus change or provider call.
    #[test]
    fn non_minimizable_window_is_rejected_before_grouping_or_applying_a_transition() -> Result<()> {
        let _desk = crate::addons::IsolatedDesktop::open()?;
        struct TestWindow(HWND);
        impl Drop for TestWindow {
            fn drop(&mut self) { unsafe { let _ = DestroyWindow(self.0); } }
        }
        let mut style = WS_OVERLAPPEDWINDOW & !WS_MINIMIZEBOX;
        let window = TestWindow(unsafe {
            CreateWindowExW(WINDOW_EX_STYLE(0), w!("Static"), w!("Stage eligibility fixture"),
                style | WS_VISIBLE, 115, 108, 338, 215, None, None, None, None)?
        });
        let original = window_rect(window.0)?;
        let mut stage = Stage::default();
        assert!(stage.merge(&[window.0]).is_err());
        assert!(stage.group_of(window.0).is_none());
        style |= WS_MINIMIZEBOX;
        unsafe { SetWindowLongPtrW(window.0, GWL_STYLE, (style | WS_VISIBLE).0 as isize) };
        let group = stage.merge(&[window.0])?;
        let monitor = window_monitor(window.0).ok_or("Fixture display unavailable")?;
        unsafe { SetWindowLongPtrW(window.0, GWL_STYLE, ((style & !WS_MINIMIZEBOX) | WS_VISIBLE).0 as isize) };
        assert!(stage.activate(group, original, true).is_err());
        assert_eq!(stage.group_of(window.0), Some(group));
        stage.transition = Some(Transition {
            start: Instant::now(),
            duration: Duration::ZERO,
            active: group,
            monitor,
            motions: vec![Motion {
                window: window.0.0 as isize, preserve: false, from: original,
                to: RECT { left: original.left + 41, ..original }, velocity: [0.; 4],
            }],
            minimize: vec![],
        });
        assert!(stage.tick().is_err());
        assert_eq!(stage.skipped, 1);
        assert_eq!(stage.active_on(original), None);
        assert_eq!(window_rect(window.0)?, original);
        assert!(!unsafe { IsIconic(window.0) }.as_bool());
        Ok(())
    }
}

#[cfg(test)]
mod singleton_tests {
    use super::*;
    use windows::core::w;

    #[test]
    fn stage_enrollment_and_split_preserve_windows_until_activation() -> Result<()> {
        let _desk = crate::addons::IsolatedDesktop::open()?;
        struct TestWindow(HWND);
        impl Drop for TestWindow {
            fn drop(&mut self) { unsafe { let _ = DestroyWindow(self.0); } }
        }
        let make = |offset: i32| -> Result<TestWindow> {
            Ok(TestWindow(unsafe {
                CreateWindowExW(WINDOW_EX_STYLE(0), w!("Static"), w!("Stage singleton fixture"),
                    WS_OVERLAPPEDWINDOW | WS_VISIBLE, 110 + offset, 100 + offset,
                    320, 203, None, None, None, None)?
            }))
        };
        let (a, b, c) = (make(0)?, make(38)?, make(79)?);
        let initial = [window_rect(a.0)?, window_rect(b.0)?, window_rect(c.0)?];
        let work = initial[0];
        let mut stage = Stage::default();
        for hwnd in [a.0, b.0, c.0, c.0] {
            stage.enroll_singleton(hwnd, work)?;
        }
        assert_eq!(stage.groups(work).count(), 3);
        assert!(stage.active_on(work).is_none());
        let spare = stage.group_of(c.0);
        let merged = stage.merge(&[a.0, b.0])?;
        let (selected, focus) = stage.split_into_singletons(&[b.0, b.0], work)?;
        assert_eq!(focus, b.0);
        assert_ne!(selected, merged);
        assert_eq!(stage.members(selected), vec![b.0]);
        assert_eq!(stage.members(merged), vec![a.0]);
        assert_eq!(stage.group_of(c.0), spare);
        assert!(stage.groups[&selected].standalone.saved(()).is_some());
        assert!(stage.split_into_singletons(&[b.0], work).is_err());
        assert!(stage.active_on(work).is_none());
        for (hwnd, prior) in [a.0, b.0, c.0].into_iter().zip(initial) {
            assert_eq!(window_rect(hwnd)?, prior);
            assert!(!unsafe { IsIconic(hwnd) }.as_bool());
            assert!(stage.windows[&(hwnd.0 as isize)].applied.is_none());
        }
        stage.close();
        assert_eq!(stage.groups(work).count(), 0);
        Ok(())
    }

    #[test]
    fn split_plans_original_bounds_for_both_windows_and_prunes_closed_groups() -> Result<()> {
        let _desktop = crate::addons::IsolatedDesktop::open()?;
        struct Owned(HWND);
        impl Drop for Owned {
            fn drop(&mut self) {
                unsafe { let _ = DestroyWindow(self.0); }
            }
        }
        let make = |x, y, width, height| -> Result<Owned> {
            // No system input, shell enumeration or thumbnail. The unselected
            // spare is an actual independent window, not a fabricated handle.
            Ok(Owned(unsafe {
                CreateWindowExW(
                    WINDOW_EX_STYLE(0), w!("Static"), w!("Stage split bounds fixture"),
                    WS_OVERLAPPEDWINDOW & !WS_THICKFRAME,
                    x, y, width, height, None, None, None, None,
                )?
            }))
        };
        let a = make(100, 100, 220, 150)?;
        let b = make(150, 130, 245, 165)?;
        let c = make(180, 175, 245, 170)?;
        let work = RECT { left: 40, top: 40, right: 820, bottom: 600 };
        let (a0, b0, c0) = (window_rect(a.0)?, window_rect(b.0)?, window_rect(c.0)?);
        let mut stage = Stage::default();
        let pair = stage.merge(&[a.0, b.0])?;
        stage.enroll_singleton(c.0, work)?;
        let spare = stage.group_of(c.0).ok_or("spare not enrolled")?;

        // Stand in only for the previous tiling, using these owned HWNDs.
        // The assertions call the actual layout code used by Stage::activate.
        for (hwnd, x) in [(a.0, 55), (b.0, 417)] {
            unsafe {
                SetWindowPos(hwnd, None, x, 52, 344, 280, SWP_NOACTIVATE | SWP_NOZORDER)?;
            }
        }
        let tiled = [window_rect(a.0)?, window_rect(b.0)?];
        assert!(!close_rect(tiled[0], a0) && !close_rect(tiled[1], b0));
        let (detached, selected) = stage.split_into_singletons(&[b.0], work)?;
        assert_eq!(selected, b.0);
        assert_eq!(stage.group_of(a.0), Some(pair));
        assert_eq!(stage.group_of(c.0), Some(spare));
        for (group, hwnd, original, tile) in [
            (pair, a.0, a0, tiled[0]),
            (detached, b.0, b0, tiled[1]),
        ] {
            let layout = stage.plan_layout(group, work, &stage.members(group))?;
            assert_eq!(layout.len(), 1);
            assert!(close_rect(layout[0], original), "split kept tiled bounds: {:?} != {:?}", layout[0], original);
            assert!(!close_rect(layout[0], tile));
            assert!(close_rect(window_rect(hwnd)?, tile), "planning moved the HWND");
        }
        assert_eq!(window_rect(c.0)?, c0);
        assert!(stage.groups[&spare].standalone.saved(()).is_none());

        // The native window below simulates a same-monitor move/resize
        // after a first completed layout. No recovery helper or system
        // input is needed to update this owned test window.
        let monitor = work_monitor(work).ok_or("fixture monitor missing")?;
        stage.finish_switch(detached, monitor, false); // Bounds not accepted: still pending.
        assert!(close_rect(stage.plan_layout(detached, work, &[b.0])?[0], b0));
        stage.finish_switch(detached, monitor, true);
        unsafe {
            SetWindowPos(b.0, None, 218, 163, 323, 199, SWP_NOACTIVATE | SWP_NOZORDER)?;
        }
        let manually_changed = window_rect(b.0)?;
        assert!(!close_rect(manually_changed, b0));
        assert!(close_rect(stage.plan_layout(detached, work, &[b.0])?[0], manually_changed));

        // Closing either side must purge only its group. With only the spare
        // left and 'remember' selected, actual activation needs no placement
        // change, no background minimization and no recovery subprocess.
        drop(a);
        stage.refresh_membership();
        assert_eq!(stage.groups(work).count(), 2);
        assert!(!stage.groups.contains_key(&pair));
        assert_eq!(stage.group_of(b.0), Some(detached));
        drop(b);
        stage.refresh_membership();
        assert_eq!(stage.groups(work).collect::<Vec<_>>(), vec![(spare, 1)]);
        stage.options = Options::read(&serde_json::json!({"stageSingleSize":"remember"}));
        stage.activate(spare, work, true)?;
        assert_eq!(stage.active_on(work), Some(spare));
        assert!(stage.windows[&(c.0.0 as isize)].applied.is_none());
        assert_eq!(window_rect(c.0)?, c0);
        stage.close();
        assert!(stage.active_on(work).is_none());
        assert_eq!(stage.groups(work).count(), 0);
        stage.enroll_singleton(c.0, work)?;
        assert_eq!(stage.groups(work).count(), 1);
        assert!(stage.active_on(work).is_none());
        Ok(())
    }
}
