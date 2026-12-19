use std::{
    cell::RefCell,
    rc::Rc,
    time::{Duration, Instant},
};
#[path = "stage_strip.rs"]
mod strip;

use windows::{
    Win32::{
        Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM},
        System::LibraryLoader::GetModuleHandleW,
        UI::{
            Controls::WM_MOUSELEAVE,
            Input::KeyboardAndMouse::{
                EnableWindow, SetFocus, TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent,
            },
            WindowsAndMessaging::*,
        },
    },
    core::{PCWSTR, w},
};

use crate::{
    Result,
    app_center::paint::Font,
    dock::Rect,
    dock_settings_ui,
    frame_pacing::next_deadline,
    graphics::Graphics,
    stage::{Stage, Thumbnail, WindowEntry, window_candidates},
    stage_policy::Session,
    stage_preview::{self, Group, Pick, Rail},
    window_recovery::Recovery,
};

const CLASS: PCWSTR = w!("PrismGlassRustStageManager");
const WINDOW_LIST: usize = 1;
const GROUP_LIST: usize = 2;
const MERGE: usize = 3;
const SPLIT: usize = 4;
const ACTIVATE: usize = 5;
const RESET: usize = 6;
const REFRESH: usize = 7;
pub const WAKE_HOST: u32 = WM_APP + 183;

pub struct StageWindow {
    pub(crate) hwnd: HWND,
    state: Box<RefCell<View>>,
}

struct View {
    stage: Stage,
    session: Session,
    strip: Option<strip::Strip>,
    controls: Vec<(HWND, [i32; 4])>,
    font: Option<Font>,
    windows: HWND,
    groups: HWND,
    status: HWND,
    entries: Vec<WindowEntry>,
    group_ids: Vec<u32>,
    thumbnails: Vec<(HWND, RECT, Thumbnail)>,
    hover: Option<usize>,
    fallback_press: Option<usize>,
    rail: Option<Rail>,
    period: Duration,
    layout_due: Option<Instant>,
    rail_due: Option<Instant>,
    pending_focus: Option<HWND>,
    work: RECT,
    coverage_due: Option<Instant>,
    hidden_by_app: bool,
    edge_since: Option<Instant>,
    edge_until: Option<Instant>,
    area: RECT,
    reduced: bool,
    scale: f64,
}

fn caption(window: HWND, value: &str) -> Result<()> {
    let wide: Vec<_> = value.encode_utf16().chain([0]).collect();
    unsafe {
        SetWindowTextW(window, PCWSTR(wide.as_ptr()))?;
    }
    Ok(())
}

fn add(window: HWND, value: &str) {
    let wide: Vec<_> = value.encode_utf16().chain([0]).collect();
    unsafe {
        SendMessageW(
            window,
            LB_ADDSTRING,
            None,
            Some(LPARAM(wide.as_ptr() as isize)),
        );
    }
}

unsafe extern "system" fn wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    unsafe {
        if msg == WM_NCCREATE {
            let create = &*(lparam.0 as *const CREATESTRUCTW);
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, create.lpCreateParams as isize);
        }
        if let Some(result) = dock_settings_ui::paint_tool(hwnd, msg, wparam, lparam) {
            return LRESULT(result);
        }
        let Some(cell) = (GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const RefCell<View>).as_ref()
        else {
            return DefWindowProcW(hwnd, msg, wparam, lparam);
        };
        let Ok(mut view) = cell.try_borrow_mut() else {
            return DefWindowProcW(hwnd, msg, wparam, lparam);
        };
        let result = match msg {
            WM_CLOSE => {
                view.session.end();
                if let Some(strip) = &mut view.strip {
                    strip.cancel_gesture();
                }
                if let Some(rail) = &mut view.rail {
                    rail.set_drag(None, None);
                    rail.hide();
                }
                view.layout_due = None;
                view.rail_due = None;
                view.stage.close();
                view.hidden_by_app = false;
                view.edge_since = None;
                view.edge_until = None;
                view.thumbnails.clear();
                view.pending_focus = None;
                let _ = ShowWindow(hwnd, SW_HIDE);
                return LRESULT(0);
            }
            WM_NCDESTROY => {
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                return DefWindowProcW(hwnd, msg, wparam, lparam);
            }
            WM_DPICHANGED => {
                let suggested = *(lparam.0 as *const RECT);
                let scale = f64::from((wparam.0 & 0xffff) as u16) / 96.;
                view.move_to_display(hwnd, suggested, scale)
            }
            WM_SYSCOMMAND if view.stage.options.locked && wparam.0 & 0xfff0 == SC_MOVE as usize => {
                return LRESULT(0);
            }
            WM_NCLBUTTONDOWN if view.stage.options.locked && wparam.0 == HTCAPTION as usize => {
                return LRESULT(0);
            }
            WM_COMMAND if view.session.open => view.command(hwnd, wparam.0 & 0xffff),
            stage_preview::EVENT if !view.session.open => return LRESULT(0),
            stage_preview::EVENT => view.rail_event(hwnd, wparam.0 as u32, lparam),
            WM_MOUSEMOVE => {
                let at = view.hit_thumbnail(lparam);
                let mut tracking = TRACKMOUSEEVENT {
                    cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_LEAVE,
                    hwndTrack: hwnd,
                    dwHoverTime: 0,
                };
                let _ = TrackMouseEvent(&mut tracking);
                view.hover_thumbnail(at)
            }
            WM_MOUSELEAVE => view.hover_thumbnail(None),
            WM_LBUTTONDOWN => {
                view.fallback_press = view.hit_thumbnail(lparam);
                Ok(())
            }
            WM_LBUTTONUP => view.pick_thumbnail(hwnd, lparam),
            _ => return DefWindowProcW(hwnd, msg, wparam, lparam),
        };
        if let Err(error) = result {
            let _ = caption(view.status, &error.to_string());
        }
        LRESULT(0)
    }
}

impl View {
    fn px(&self, dip: i32) -> i32 {
        (f64::from(dip) * self.scale).round() as i32
    }

    fn rescale(&mut self, scale: f64) -> Result<()> {
        if self.scale == scale && self.font.is_some() {
            return Ok(());
        }
        // Reproject the original DIP rectangles each time. Scaling the last pixel
        // positions accumulates drift and would also move the independent preview rail.
        let font = Font::new((15. * scale).round() as i32, false);
        unsafe {
            let mut batch = BeginDeferWindowPos(self.controls.len() as i32)?;
            for &(child, bounds) in &self.controls {
                let [x, y, w, h] = bounds.map(|dip| (f64::from(dip) * scale).round() as i32);
                batch = DeferWindowPos(
                    batch,
                    child,
                    None,
                    x,
                    y,
                    w,
                    h,
                    SWP_NOZORDER | SWP_NOACTIVATE,
                )?;
            }
            EndDeferWindowPos(batch)?;
            for &(child, _) in &self.controls {
                SendMessageW(
                    child,
                    WM_SETFONT,
                    Some(WPARAM(font.0.0 as usize)),
                    Some(LPARAM(1)),
                );
            }
            for (list, dip) in [(self.windows, 29.), (self.groups, 36.)] {
                let height = (dip * scale).round() as isize;
                SendMessageW(list, LB_SETITEMHEIGHT, None, Some(LPARAM(height)));
            }
        }
        self.font = Some(font);
        self.scale = scale;
        Ok(())
    }

    fn move_to_display(&mut self, hwnd: HWND, suggested: RECT, scale: f64) -> Result<()> {
        unsafe {
            SetWindowPos(
                hwnd,
                None,
                suggested.left,
                suggested.top,
                suggested.right - suggested.left,
                suggested.bottom - suggested.top,
                SWP_NOZORDER | SWP_NOACTIVATE,
            )?;
        }
        self.rescale(scale)?;
        self.arrange_previews(hwnd)
    }

    fn arrange_previews(&mut self, hwnd: HWND) -> Result<()> {
        if self.strip.is_none() && self.group_ids.is_empty() {
            if let Some(rail) = &mut self.rail {
                rail.hide();
            }
            self.thumbnails.clear();
            return Ok(());
        }
        let mut client = RECT::default();
        unsafe { GetClientRect(hwnd, &mut client)? };
        let strip = if self.strip.is_some() {
            client
        } else {
            RECT {
                left: self.px(18),
                right: client.right - self.px(18),
                top: self.px(416),
                bottom: self
                    .px(580)
                    .min(client.bottom - self.px(8))
                    .max(self.px(417)),
            }
        };
        if let Some(rail) = &mut self.rail
            && rail.resize(strip, self.scale).is_err()
        {
            self.rail = None;
        }
        self.thumbnails(hwnd, true)?;
        if self.rail.is_some() {
            self.rail_due = Some(Instant::now());
        }
        Ok(())
    }

    fn fill(&mut self, preserve: Option<u32>) {
        let select = preserve.or_else(|| self.group());
        self.stage.refresh_membership();
        self.entries = window_candidates(self.area);
        self.entries.sort_by(|a, b| a.title.cmp(&b.title));
        unsafe {
            SendMessageW(self.windows, LB_RESETCONTENT, None, None);
            SendMessageW(self.groups, LB_RESETCONTENT, None, None);
        }
        for entry in &self.entries {
            let label = match self.stage.group_of(entry.hwnd) {
                Some(group) => format!("{}    ·  第 {group} 组", entry.title),
                None => entry.title.clone(),
            };
            add(self.windows, &label);
        }
        if self.strip.is_none() {
            for &(child, _) in &self.controls {
                unsafe {
                    let show = match GetDlgCtrlID(child) as usize {
                        WINDOW_LIST => !self.entries.is_empty(),
                        dock_settings_ui::EMPTY_WINDOWS => self.entries.is_empty(),
                        _ => continue,
                    };
                    let _ = ShowWindow(child, if show { SW_SHOWNOACTIVATE } else { SW_HIDE });
                }
            }
        }
        self.group_ids.clear();
        for (group, count) in self.stage.groups(self.area) {
            let selected = self.stage.active_on(self.area) == Some(group);
            add(
                self.groups,
                &format!(
                    "第 {group} 组 · {count} 个窗口{}",
                    if selected { " · 已展开" } else { "" }
                ),
            );
            self.group_ids.push(group);
        }
        if !self.group_ids.is_empty() {
            let index = select
                .and_then(|id| self.group_ids.iter().position(|group| *group == id))
                .unwrap_or(0);
            unsafe {
                SendMessageW(self.groups, LB_SETCURSEL, Some(WPARAM(index)), None);
            }
        }
        self.sync_actions();
    }

    fn sync_actions(&self) {
        if self.strip.is_some() {
            return;
        }
        let selection = self.selection();
        let can_split = selection
            .iter()
            .any(|&window| self.stage.group_of(window).is_some_and(|group| self.stage.members(group).len() > 1));
        for &(child, _) in &self.controls {
            unsafe {
                let enabled = match GetDlgCtrlID(child) as usize {
                    WINDOW_LIST => !self.entries.is_empty(),
                    MERGE => !selection.is_empty(),
                    SPLIT => can_split,
                    _ => continue,
                };
                let _ = EnableWindow(child, enabled);
            }
        }
    }

    fn fit_groups(&mut self, hwnd: HWND) -> Result<()> {
        if self.strip.is_some() {
            return Ok(());
        }
        let empty = self.group_ids.is_empty();
        let mut current = RECT::default();
        unsafe {
            GetWindowRect(hwnd, &mut current)?;
            let height = self.px(if empty { 342 } else { 656 });
            let y = current
                .top
                .min(self.work.bottom - height)
                .max(self.work.top);
            SetWindowPos(
                hwnd,
                None,
                current.left,
                y,
                self.px(340),
                height,
                SWP_NOACTIVATE | SWP_NOZORDER,
            )?;
            for &(child, _) in &self.controls {
                match GetDlgCtrlID(child) as usize {
                    GROUP_LIST | ACTIVATE | RESET => {
                        let _ = ShowWindow(child, if empty { SW_HIDE } else { SW_SHOWNOACTIVATE });
                    }
                    dock_settings_ui::GROUP_TITLE => caption(
                        child,
                        if empty {
                            "尚未创建窗口组"
                        } else {
                            "窗口组"
                        },
                    )?,
                    dock_settings_ui::STATUS => {
                        MoveWindow(
                            child,
                            self.px(18),
                            self.px(if empty { 287 } else { 590 }),
                            self.px(304),
                            self.px(48),
                            true,
                        )?;
                    }
                    _ => {}
                }
            }
        }
        self.arrange_previews(hwnd)
    }

    fn selection(&self) -> Vec<HWND> {
        self.entries
            .iter()
            .enumerate()
            .filter(|(index, _)| unsafe {
                SendMessageW(self.windows, LB_GETSEL, Some(WPARAM(*index)), None).0 > 0
            })
            .map(|(_, entry)| entry.hwnd)
            .collect()
    }

    fn group(&self) -> Option<u32> {
        let index = unsafe { SendMessageW(self.groups, LB_GETCURSEL, None, None) }.0;
        self.group_ids.get(index as usize).copied()
    }

    fn thumbnails(&mut self, hwnd: HWND, reveal: bool) -> Result<()> {
        self.thumbnails.clear();
        self.hover = None;
        self.fallback_press = None;
        if self.rail.is_some() {
            let selected = self.group();
            let groups = self
                .stage
                .groups(self.area)
                .map(|(group, _)| Group {
                    id: group,
                    selected: selected == Some(group),
                    active: self.stage.active_on(self.area) == Some(group),
                    members: self.stage.preview_members(group),
                })
                .collect();
            if let Some(rail) = &mut self.rail {
                rail.groups(groups, reveal);
            }
            self.request_rail(hwnd);
            return Ok(());
        }
        let Some(group) = self.group() else {
            return Ok(());
        };
        for (index, window) in self.stage.members(group).into_iter().take(4).enumerate() {
            let left = 18 + 156 * (index as i32 % 2);
            let top = 421 + 78 * (index as i32 / 2);
            let area = RECT {
                left: self.px(left),
                top: self.px(top),
                right: self.px(left + 144),
                bottom: self.px(top + 72),
            };
            if let Ok(thumb) = Thumbnail::new(hwnd, window, area) {
                self.thumbnails.push((window, area, thumb));
            }
        }
        Ok(())
    }

    fn hit_thumbnail(&self, location: LPARAM) -> Option<usize> {
        let x = i32::from(location.0 as i16);
        let y = i32::from((location.0 >> 16) as i16);
        self.thumbnails.iter().position(|(_, area, _)| {
            (area.left..area.right).contains(&x) && (area.top..area.bottom).contains(&y)
        })
    }

    fn hover_thumbnail(&mut self, selected: Option<usize>) -> Result<()> {
        if self.reduced || self.hover == selected {
            return Ok(());
        }
        if let Some((_, bounds, thumbnail)) =
            self.hover.and_then(|prior| self.thumbnails.get(prior))
        {
            thumbnail.place(*bounds)?;
        }
        self.hover = selected;
        if let Some((_, bounds, thumbnail)) = selected.and_then(|index| self.thumbnails.get(index))
        {
            let inset = self.px(3);
            thumbnail.place(RECT {
                left: bounds.left - inset,
                top: bounds.top - inset,
                right: bounds.right + inset,
                bottom: bounds.bottom + inset,
            })?;
        }
        Ok(())
    }

    fn pick_thumbnail(&mut self, hwnd: HWND, location: LPARAM) -> Result<()> {
        let Some(index) = self
            .fallback_press
            .take()
            .filter(|index| self.hit_thumbnail(location) == Some(*index))
        else {
            return Ok(());
        };
        let window = self.thumbnails[index].0;
        if self.group().is_some() && self.group() == self.stage.active_on(self.area) {
            return self.stage.focus_member(window);
        }
        self.pending_focus = Some(window);
        self.activate(hwnd)
    }

    fn rail_event(&mut self, hwnd: HWND, message: u32, data: LPARAM) -> Result<()> {
        if self.strip.is_some() {
            return self.strip_event(hwnd, message, data);
        }
        if let Some(Pick { group, window }) = self
            .rail
            .as_mut()
            .and_then(|rail| rail.input(message, data))
        {
            if let Some(index) = self.group_ids.iter().position(|id| *id == group) {
                unsafe {
                    SendMessageW(self.groups, LB_SETCURSEL, Some(WPARAM(index)), None);
                }
                if self.stage.active_on(self.area) == Some(group) {
                    if let Some(window) = window {
                        self.stage.focus_member(window)?;
                    }
                } else {
                    self.pending_focus = window;
                    self.activate(hwnd)?;
                }
                self.thumbnails(hwnd, false)?;
            }
        }
        if matches!(message, WM_MOUSEMOVE | WM_MOUSELEAVE | WM_MOUSEWHEEL) {
            self.request_rail(hwnd);
        }
        Ok(())
    }

    fn wake_host(hwnd: HWND) {
        if let Ok(owner) = unsafe { GetWindow(hwnd, GW_OWNER) } {
            let _ = unsafe { PostMessageW(Some(owner), WAKE_HOST, WPARAM(0), LPARAM(0)) };
        }
    }

    fn request_rail(&mut self, hwnd: HWND) {
        let Some(rail) = &self.rail else {
            return;
        };
        let due = rail.input_deadline(Instant::now(), self.period);
        if self.rail_due.is_none_or(|current| current > due) {
            self.rail_due = Some(due);
            Self::wake_host(hwnd);
        }
    }

    fn activate(&mut self, hwnd: HWND) -> Result<()> {
        let group = self.group().ok_or("请选择窗口组。")?;
        if let Err(error) = self.stage.activate(group, self.area, self.reduced) {
            self.pending_focus = None;
            return caption(self.status, &error.to_string());
        }
        caption(self.status, "正在切换窗口组…")?;
        self.layout_due = Some(Instant::now());
        Self::wake_host(hwnd);
        Ok(())
    }

    fn frame(&mut self, hwnd: HWND) -> Result<bool> {
        let moving = self.stage.tick()?;
        if !moving {
            self.fill(self.stage.active_on(self.area));
            self.thumbnails(hwnd, false)?;
            if let Some(window) = self.pending_focus.take() {
                self.stage.focus_member(window)?;
            }
            let message = if !self.stage.layout_notice.is_empty() {
                self.stage.layout_notice.to_string()
            } else if self.stage.skipped == 0 {
                "窗口组已展开。".into()
            } else {
                format!("已展开可用窗口，{} 个未参与切换。", self.stage.skipped)
            };
            caption(self.status, &message)?;
        }
        Ok(moving)
    }

    fn split_selected(&mut self, hwnd: HWND, selected: &[HWND]) -> Result<()> {
        let (group, focus) = self.stage.split_into_singletons(selected, self.area)?;
        self.fill(Some(group));
        self.thumbnails(hwnd, true)?;
        self.pending_focus = Some(focus);
        self.activate(hwnd)
    }

    fn command(&mut self, hwnd: HWND, id: usize) -> Result<()> {
        self.pending_focus = None;
        let was_empty = self.group_ids.is_empty();
        match id {
            WINDOW_LIST => self.sync_actions(),
            MERGE => {
                let group = self.stage.merge(&self.selection())?;
                self.fill(Some(group));
                self.thumbnails(hwnd, true)?;
                caption(self.status, "窗口组已建立。")?;
            }
            SPLIT => self.split_selected(hwnd, &self.selection())?,
            ACTIVATE => self.activate(hwnd)?,
            RESET => {
                self.stage.restore();
                self.layout_due = None;
                self.fill(None);
                self.thumbnails(hwnd, false)?;
                caption(self.status, "窗口已恢复。")?;
            }
            REFRESH => {
                self.fill(None);
                self.thumbnails(hwnd, false)?;
            }
            GROUP_LIST => self.thumbnails(hwnd, true)?,
            _ => {}
        }
        if was_empty != self.group_ids.is_empty() {
            self.fit_groups(hwnd)?;
        }
        Ok(())
    }
}

impl StageWindow {
    pub fn new(
        owner: HWND,
        scale: f64,
        reduced: bool,
        graphics: Rc<Graphics>,
        recovery: Recovery,
        position: Option<std::path::PathBuf>,
    ) -> Result<Self> {
        let floating = position.is_some();
        unsafe {
            let instance = HINSTANCE(GetModuleHandleW(None)?.0);
            if GetClassInfoW(Some(instance), CLASS, &mut WNDCLASSW::default()).is_err()
                && RegisterClassW(&WNDCLASSW {
                    lpfnWndProc: Some(wnd_proc),
                    hInstance: instance,
                    lpszClassName: CLASS,
                    hCursor: LoadCursorW(None, IDC_ARROW)?,
                    ..Default::default()
                }) == 0
            {
                return Err(windows::core::Error::from_win32().into());
            }
            let mut state = Box::new(RefCell::new(View {
                stage: Stage::with_recovery(recovery),
                session: Session::default(),
                strip: position.map(strip::Strip::new),
                controls: Vec::new(),
                font: None,
                windows: HWND::default(),
                groups: HWND::default(),
                status: HWND::default(),
                entries: Vec::new(),
                group_ids: Vec::new(),
                thumbnails: Vec::new(),
                hover: None,
                fallback_press: None,
                rail: None,
                period: Duration::from_nanos(16_666_667),
                layout_due: None,
                rail_due: None,
                pending_focus: None,
                work: RECT::default(),
                coverage_due: None,
                hidden_by_app: false,
                edge_since: None,
                edge_until: None,
                area: RECT::default(),
                reduced,
                scale,
            }));
            let hwnd = CreateWindowExW(
                if floating {
                    WS_EX_TOOLWINDOW | WS_EX_NOREDIRECTIONBITMAP | WS_EX_NOACTIVATE
                } else {
                    WS_EX_TOOLWINDOW | WS_EX_CONTROLPARENT
                },
                CLASS,
                w!("PrismGlass 台前调度"),
                if floating {
                    WS_POPUP | WS_CLIPCHILDREN
                } else {
                    WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX | WS_CLIPCHILDREN
                },
                CW_USEDEFAULT,
                CW_USEDEFAULT,
                320,
                640,
                Some(owner),
                None,
                Some(instance),
                Some((&mut *state as *mut RefCell<View>).cast()),
            )?;
            let stage = Self { hwnd, state };
            if !floating {
                dock_settings_ui::attach(hwnd)?;
            }
            let mut view = stage.state.borrow_mut();
            let mut controls = Vec::new();
            let mut control = |kind: PCWSTR,
                               label: PCWSTR,
                               style: WINDOW_STYLE,
                               id: usize,
                               box_: [i32; 4]|
             -> Result<HWND> {
                let [x, y, width, height] = box_.map(|dip| (f64::from(dip) * scale).round() as i32);
                let window = CreateWindowExW(
                    WINDOW_EX_STYLE(0),
                    kind,
                    label,
                    WS_CHILD
                        | if floating {
                            WINDOW_STYLE(0)
                        } else {
                            WS_VISIBLE
                        }
                        | style,
                    x,
                    y,
                    width,
                    height,
                    Some(hwnd),
                    Some(HMENU(id as isize as _)),
                    Some(instance),
                    None,
                )?;
                controls.push((window, box_));
                Ok(window)
            };
            view.windows = control(
                w!("ListBox"),
                w!(""),
                WS_TABSTOP
                    | WS_VSCROLL
                    | WINDOW_STYLE(
                        (LBS_EXTENDEDSEL
                            | LBS_NOTIFY
                            | LBS_NOINTEGRALHEIGHT
                            | LBS_OWNERDRAWFIXED
                            | LBS_HASSTRINGS) as u32,
                    ),
                WINDOW_LIST,
                [18, 52, 304, 146],
            )?;
            control(
                w!("Static"),
                w!("此屏幕暂无可用窗口"),
                WINDOW_STYLE(windows::Win32::System::SystemServices::SS_OWNERDRAW.0),
                dock_settings_ui::EMPTY_WINDOWS,
                [18, 52, 304, 146],
            )?;
            control(
                w!("Button"),
                w!("合并所选"),
                WS_TABSTOP | WINDOW_STYLE(BS_OWNERDRAW as u32),
                MERGE,
                [18, 208, 102, 36],
            )?;
            control(
                w!("Button"),
                w!("拆出所选"),
                WS_TABSTOP | WINDOW_STYLE(BS_OWNERDRAW as u32),
                SPLIT,
                [128, 208, 102, 36],
            )?;
            control(
                w!("Button"),
                w!("刷新"),
                WS_TABSTOP | WINDOW_STYLE(BS_OWNERDRAW as u32),
                REFRESH,
                [238, 208, 84, 36],
            )?;
            control(
                w!("Static"),
                w!("窗口组"),
                WINDOW_STYLE(windows::Win32::System::SystemServices::SS_OWNERDRAW.0),
                dock_settings_ui::GROUP_TITLE,
                [18, 252, 220, 26],
            )?;
            view.groups = control(
                w!("ListBox"),
                w!(""),
                WS_TABSTOP
                    | WS_VSCROLL
                    | WINDOW_STYLE(
                        (LBS_NOTIFY | LBS_NOINTEGRALHEIGHT | LBS_OWNERDRAWFIXED | LBS_HASSTRINGS)
                            as u32,
                    ),
                GROUP_LIST,
                [18, 286, 304, 74],
            )?;
            control(
                w!("Button"),
                w!("切换组"),
                WS_TABSTOP | WINDOW_STYLE(BS_OWNERDRAW as u32),
                ACTIVATE,
                [18, 368, 148, 36],
            )?;
            control(
                w!("Button"),
                w!("恢复窗口"),
                WS_TABSTOP | WINDOW_STYLE(BS_OWNERDRAW as u32),
                RESET,
                [174, 368, 148, 36],
            )?;
            view.status = control(
                w!("Static"),
                w!("选择窗口后合并。按住 Ctrl 可选择多个窗口。"),
                WINDOW_STYLE(windows::Win32::System::SystemServices::SS_OWNERDRAW.0),
                dock_settings_ui::STATUS,
                [18, 590, 304, 50],
            )?;
            view.controls = controls;
            view.rescale(scale)?;
            view.rail = if floating {
                Some(Rail::new(hwnd, instance, graphics, reduced)?.floating())
            } else {
                Rail::new(hwnd, instance, graphics, reduced).ok()
            };
            drop(view);
            Ok(stage)
        }
    }

    pub fn configure(&self, options: crate::stage::Options) -> Result<()> {
        let mut view = self
            .state
            .try_borrow_mut()
            .map_err(|_| "台前调度正在切换窗口")?;
        view.stage.options = options;
        view.coverage_due = None;
        if !options.hide_covered && view.hidden_by_app {
            view.hidden_by_app = false;
            view.edge_since = None;
            view.edge_until = None;
            unsafe {
                SetWindowPos(
                    self.hwnd,
                    Some(HWND_TOPMOST),
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW | SWP_NOACTIVATE,
                )?;
            }
        }
        Ok(())
    }

    pub fn show(&self, work: Rect, left: f64, scale: f64, period: Duration) -> Result<()> {
        let mut view = self.state.borrow_mut();
        view.period = period;
        if unsafe { IsIconic(self.hwnd) }.as_bool() {
            let _ = unsafe { ShowWindow(self.hwnd, SW_RESTORE) };
        }
        let scale = if view.strip.is_none() {
            scale.min((work.height() / 670.).max(0.5))
        } else {
            scale
        };
        view.rescale(scale)?;
        let top = work.top + f64::from(view.px(14));
        let width = f64::from(view.px(340));
        let left = left.min(work.right - width).max(work.left);
        let open = (left + width + f64::from(view.px(18))).round();
        if work.right - open < f64::from(view.px(250)) {
            return Err("当前工作区过窄，无法同时放置调度栏和应用窗口。".into());
        }
        view.work = RECT {
            left: work.left.round() as i32,
            top: work.top.round() as i32,
            right: work.right.round() as i32,
            bottom: work.bottom.round() as i32,
        };
        view.hidden_by_app = false;
        view.coverage_due = None;
        view.edge_since = None;
        view.edge_until = None;
        view.area = RECT {
            left: open as i32,
            top: work.top.round() as i32,
            right: work.right.round() as i32,
            bottom: work.bottom.round() as i32,
        };
        view.session.begin();
        if view.strip.is_some() {
            if let Err(error) = view.refresh_strip(self.hwnd, true) {
                view.session.end();
                view.stage.close();
                unsafe { let _ = ShowWindow(self.hwnd, SW_HIDE); }
                return Err(error);
            }
            drop(view);
            self.advance_frame(Instant::now(), period);
            return Ok(());
        }
        view.fill(None);
        let height = view.px(if view.group_ids.is_empty() { 342 } else { 656 });
        unsafe {
            SetWindowPos(
                self.hwnd,
                Some(HWND_TOPMOST),
                left.round() as i32,
                top.round() as i32,
                width as i32,
                height,
                SWP_NOACTIVATE,
            )?;
            view.fit_groups(self.hwnd)?;
            let _ = ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
            let _ = SetForegroundWindow(self.hwnd);
            let focus = if view.entries.is_empty() {
                GetDlgItem(Some(self.hwnd), REFRESH as i32).unwrap_or(view.windows)
            } else {
                view.windows
            };
            let _ = SetFocus(Some(focus));
        }
        drop(view);
        self.advance_frame(Instant::now(), period);
        Ok(())
    }

    pub fn refresh_theme(&self) {
        if self.state.borrow().strip.is_none() {
            dock_settings_ui::refresh_theme(self.hwnd);
        }
    }

    pub fn advance_frame(&self, now: Instant, period: Duration) -> Option<Instant> {
        if !unsafe { IsWindowVisible(self.hwnd) }.as_bool() {
            return None;
        }
        let mut view = self.state.borrow_mut();
        if !view.session.open {
            return None;
        }
        if view.period != period {
            view.period = period;
            view.layout_due = view.layout_due.map(|_| now);
            view.rail_due = view.rail_due.map(|_| now);
        }
        if let Some(due) = view.layout_due.filter(|due| *due <= now) {
            view.layout_due = match view.frame(self.hwnd) {
                Ok(true) => Some(next_deadline(Some(due), now, period)),
                Ok(false) => None,
                Err(error) => {
                    view.stage.restore();
                    let _ = caption(view.status, &error.to_string());
                    None
                }
            };
        }
        if let Some(due) = view.rail_due.filter(|due| *due <= now) {
            match view.rail.as_mut().map(|rail| rail.frame(now)) {
                Some(Ok(interval)) => {
                    let interval = if interval == 16 {
                        period
                    } else {
                        Duration::from_millis(u64::from(interval))
                    };
                    view.rail_due = Some(next_deadline(Some(due), now, interval));
                }
                Some(Err(error)) => {
                    view.rail_due = None;
                    view.rail.take();
                    let _ = view.thumbnails(self.hwnd, false);
                    let _ = caption(view.status, &error.to_string());
                }
                None => view.rail_due = None,
            }
        }
        view.layout_due.into_iter().chain(view.rail_due).min()
    }

    pub fn handles(&self, message: &MSG) -> bool {
        if message.message == WM_MOUSEWHEEL && self.bounds().is_some() {
            let inside = self
                .state
                .borrow()
                .rail
                .as_ref()
                .is_some_and(|rail| rail.accepts_wheel(message.lParam));
            if inside {
                unsafe {
                    SendMessageW(
                        self.hwnd,
                        stage_preview::EVENT,
                        Some(WPARAM(WM_MOUSEWHEEL as usize)),
                        Some(LPARAM(message.wParam.0 as isize)),
                    );
                }
                return true;
            }
        }
        unsafe {
            self.state.borrow().strip.is_none()
                && IsWindowVisible(self.hwnd).as_bool()
                && IsDialogMessageW(self.hwnd, message).as_bool()
        }
    }

    fn update_coverage(&self, now: Instant) {
        let Ok(mut view) = self.state.try_borrow_mut() else {
            return;
        };
        if !view.session.open
            || !view.stage.options.hide_covered
            || view.coverage_due.is_some_and(|due| now < due)
            || view.layout_due.is_some()
            || unsafe {
                IsIconic(self.hwnd).as_bool()
                    || !view.hidden_by_app && !IsWindowVisible(self.hwnd).as_bool()
            }
        {
            return;
        }
        let state = crate::stage::coverage(view.work);
        view.coverage_due =
            Some(now + Duration::from_millis(if state.edge_eligible { 55 } else { 220 }));
        if state.edge_eligible {
            let mut cursor = POINT::default();
            let mut panel = RECT::default();
            let work = view.work;
            let quarter = (work.bottom - work.top) / 4;
            let at_edge = unsafe { GetCursorPos(&mut cursor).is_ok() }
                && (work.left..work.left + 4).contains(&cursor.x)
                && (work.top + quarter..work.bottom - quarter).contains(&cursor.y);
            let on_panel = !view.hidden_by_app
                && unsafe { GetWindowRect(self.hwnd, &mut panel).is_ok() }
                && (panel.left..panel.right).contains(&cursor.x)
                && (panel.top..panel.bottom).contains(&cursor.y);
            if at_edge {
                view.edge_since.get_or_insert(now);
            } else {
                view.edge_since = None;
            }
            if view.edge_since.is_some_and(|since| {
                now.saturating_duration_since(since) >= Duration::from_millis(180)
            }) || view.edge_until.is_some() && on_panel
            {
                view.edge_until = Some(now + Duration::from_millis(550));
            } else if view.edge_until.is_some_and(|until| now >= until) {
                view.edge_until = None;
            }
        } else {
            view.edge_since = None;
            view.edge_until = None;
        }
        let hide = state.covered && view.edge_until.is_none();
        if view.hidden_by_app != hide {
            view.hidden_by_app = hide;
            unsafe {
                let _ = ShowWindow(self.hwnd, if hide { SW_HIDE } else { SW_SHOWNOACTIVATE });
            }
        }
    }

    pub fn bounds(&self) -> Option<Rect> {
        self.update_coverage(Instant::now());
        if !self.state.try_borrow().ok()?.session.open {
            return None;
        }
        if let Ok(mut view) = self.state.try_borrow_mut()
            && view.strip.is_some()
            && !view.hidden_by_app
            && let Err(error) = view.refresh_strip(self.hwnd, false)
        {
            let _ = caption(view.status, &error.to_string());
        }
        let mut bounds = RECT::default();
        unsafe {
            if !IsWindowVisible(self.hwnd).as_bool()
                || IsIconic(self.hwnd).as_bool()
                || GetWindowRect(self.hwnd, &mut bounds).is_err()
            {
                return None;
            }
        }
        Some(Rect {
            left: bounds.left.into(),
            top: bounds.top.into(),
            right: bounds.right.into(),
            bottom: bounds.bottom.into(),
        })
    }
}

pub fn verify_preview(
    owner: HWND,
    work: RECT,
    gfx: Rc<Graphics>,
    windows: [HWND; 4],
) -> Result<()> {
    let stage = StageWindow::new(owner, 1., false, gfx, Recovery::default(), None)?;
    let (first, second) = {
        let mut view = stage.state.borrow_mut();
        (
            view.stage.merge(&windows[..2])?,
            view.stage.merge(&windows[2..])?,
        )
    };
    let bounds = Rect {
        left: f64::from(work.left),
        top: f64::from(work.top),
        right: f64::from(work.right),
        bottom: f64::from(work.bottom),
    };
    stage.show(
        bounds,
        bounds.left + 16.,
        1.,
        Duration::from_nanos(16_666_667),
    )?;
    {
        let mut view = stage.state.borrow_mut();
        let rail = view
            .rail
            .as_mut()
            .ok_or("Native Stage preview composition is unavailable")?;
        rail.verify(first, second, windows)?;
    }
    Ok(())
}

impl Drop for StageWindow {
    fn drop(&mut self) {
        self.state.get_mut().stage.restore();
        self.state.get_mut().thumbnails.clear();
        unsafe {
            let _ = DestroyWindow(self.hwnd);
        }
    }
}
