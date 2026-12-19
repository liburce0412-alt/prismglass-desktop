use std::{
    cell::RefCell,
    mem::size_of,
    time::{Duration, Instant},
};

use windows::{
    Win32::{
        Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM},
        Graphics::Gdi::{
            BeginPaint, CreateRoundRectRgn, CreateSolidBrush, DT_END_ELLIPSIS, DT_SINGLELINE,
            DT_VCENTER, DeleteObject, DrawTextW, EndPaint, FillRect, FrameRect, HDC, HGDIOBJ,
            InvalidateRect, PAINTSTRUCT, SelectObject, SetBkMode, SetTextColor, SetWindowRgn,
            TRANSPARENT,
        },
        System::LibraryLoader::GetModuleHandleW,
        UI::{
            Controls::WM_MOUSELEAVE,
            Input::KeyboardAndMouse::{TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent},
            WindowsAndMessaging::*,
        },
    },
    core::{PCWSTR, w},
};

use crate::{
    Result,
    app_center::{GlassBackdrop, SurfaceFont},
    apps::Target,
    dock::{Layout, Rect},
    stage::{Thumbnail, motion_rect},
    startup::Theme,
};

pub const CHOSEN: u32 = WM_APP + 57;
const CLASS: PCWSTR = w!("PrismGlassRustDockPreview");
const PER_PAGE: usize = 4;
const SOURCE_CHECK: usize = 1;
const DOCK_MOTION: Duration = Duration::from_millis(235);

#[derive(Clone)]
pub enum Choice {
    Window(Target),
    New,
}

pub struct DockPreview {
    hwnd: HWND,
    state: Box<RefCell<View>>,
    bounds: Rect,
}

struct View {
    owner: HWND,
    targets: Vec<Target>,
    thumbnails: Vec<Option<Thumbnail>>,
    states: Vec<PreviewState>,
    boxes: Vec<RECT>,
    footer: RECT,
    can_launch: bool,
    page: usize,
    selection: Option<Choice>,
    pressed: Option<usize>,
    hovered: Option<usize>,
    backdrop: Option<GlassBackdrop>,
    font: SurfaceFont,
    theme: Theme,
    scale: f64,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum PreviewState {
    Visible,
    Minimized,
    Hidden,
    Protected,
}

impl PreviewState {
    fn of(source: HWND) -> Self {
        if Thumbnail::protected(source) {
            Self::Protected
        } else if !unsafe { IsWindowVisible(source).as_bool() } {
            Self::Hidden
        } else if unsafe { IsIconic(source).as_bool() } {
            Self::Minimized
        } else {
            Self::Visible
        }
    }
}

fn inside(r: RECT, x: i32, y: i32) -> bool {
    (r.left..r.right).contains(&x) && (r.top..r.bottom).contains(&y)
}

impl View {
    fn set_page(&mut self, hwnd: HWND, page: usize) {
        self.page = page.min(self.targets.len().saturating_sub(1) / PER_PAGE);
        self.thumbnails.clear();
        self.states.clear();
        self.pressed = None;
        let inset = (7. * self.scale).round() as i32;
        let caption = (28. * self.scale).round() as i32;
        for (bounds, target) in self.boxes.iter().zip(&self.targets[self.page * PER_PAGE..]) {
            let preview = RECT {
                left: bounds.left + inset,
                top: bounds.top + inset,
                right: bounds.right - inset,
                bottom: bounds.bottom - caption,
            };
            let state = PreviewState::of(target.hwnd);
            let thumbnail = (matches!(state, PreviewState::Visible | PreviewState::Minimized)
                && target.current()
                && preview.right > preview.left
                && preview.bottom > preview.top)
                .then(|| Thumbnail::new(hwnd, target.hwnd, preview).ok())
                .flatten();
            self.thumbnails.push(thumbnail);
            self.states.push(state);
        }
        unsafe {
            let _ = InvalidateRect(Some(hwnd), None, false);
        }
    }

    fn refresh_sources(&mut self, hwnd: HWND) {
        let before = self.targets.len();
        self.targets.retain(Target::current);
        if self.targets.is_empty() {
            self.thumbnails.clear();
            unsafe {
                let _ = KillTimer(Some(hwnd), SOURCE_CHECK);
                let _ = PostMessageW(Some(self.owner), CHOSEN, WPARAM(0), LPARAM(hwnd.0 as isize));
            }
        } else if before != self.targets.len()
            || !self.states.iter().copied().eq(self
                .targets
                .iter()
                .skip(self.page * PER_PAGE)
                .take(PER_PAGE)
                .map(|target| PreviewState::of(target.hwnd)))
        {
            self.hovered = None;
            self.set_page(hwnd, self.page);
        }
    }

    fn hit(&self, x: i32, y: i32) -> Option<usize> {
        self.boxes
            .iter()
            .take(self.thumbnails.len())
            .position(|&area| inside(area, x, y))
            .or_else(|| (self.can_launch && inside(self.footer, x, y)).then_some(PER_PAGE))
    }

    fn select(&mut self, index: usize) -> bool {
        if index == PER_PAGE {
            self.selection = self.can_launch.then_some(Choice::New);
        } else {
            self.selection = self
                .targets
                .get(self.page * PER_PAGE + index)
                .cloned()
                .map(Choice::Window);
        }
        self.selection.is_some()
    }

    fn paint(&self, hwnd: HWND) {
        unsafe {
            let mut paint = PAINTSTRUCT::default();
            let dc = BeginPaint(hwnd, &mut paint);
            let mut work = RECT::default();
            let _ = GetClientRect(hwnd, &mut work);
            let (background, tile, foreground) = match self.theme {
                Theme::Sky => (0x00f8eee4, 0x00fff8f1, 0x003f2720),
                Theme::Astro => (0x00301e1a, 0x00443429, 0x00f6ebe7),
            };
            if let Some(glass) = &self.backdrop {
                glass.paint(dc, work, 0, 0);
            } else {
                fill(dc, work, background);
            }
            let old_font = SelectObject(dc, self.font.0.into());
            SetBkMode(dc, TRANSPARENT);
            SetTextColor(dc, COLORREF(foreground));
            for (index, (&bounds, target)) in self
                .boxes
                .iter()
                .zip(&self.targets[self.page * PER_PAGE..])
                .enumerate()
            {
                if self.backdrop.is_none() || self.pressed == Some(index) {
                    fill(dc, bounds, tile);
                }
                if self.hovered == Some(index) {
                    let stroke = CreateSolidBrush(COLORREF(if self.theme == Theme::Sky {
                        0x00926b32
                    } else {
                        0x00ffdb99
                    }));
                    FrameRect(dc, &bounds, stroke);
                    let _ = DeleteObject(stroke.into());
                }
                let caption = (24. * self.scale).round() as i32;
                let line = RECT {
                    left: bounds.left + 8,
                    top: bounds.bottom - caption,
                    right: bounds.right - 7,
                    bottom: bounds.bottom,
                };
                label(dc, line, &target.title);
                if self.thumbnails.get(index).is_none_or(Option::is_none) {
                    label(
                        dc,
                        RECT {
                            top: bounds.top,
                            bottom: line.top,
                            ..line
                        },
                        match self.states[index] {
                            PreviewState::Protected => "此窗口已限制预览",
                            PreviewState::Minimized => "已最小化，可点开窗口",
                            _ => "预览暂不可用，可点开窗口",
                        },
                    );
                }
            }
            let prefix = if self.can_launch {
                "新建窗口"
            } else {
                "选择运行窗口"
            };
            let title = if self.targets.len() > PER_PAGE {
                format!(
                    "{prefix}   ·   滚轮查看更多（{}/{}）",
                    self.page + 1,
                    self.targets.len().div_ceil(PER_PAGE)
                )
            } else {
                prefix.to_owned()
            };
            if self.backdrop.is_none() || self.hovered == Some(PER_PAGE) {
                fill(dc, self.footer, tile);
            }
            label(
                dc,
                RECT {
                    left: self.footer.left + 8,
                    ..self.footer
                },
                &title,
            );
            if !old_font.is_invalid() {
                SelectObject(dc, old_font);
            }
            let _ = EndPaint(hwnd, &paint);
        }
    }
}

unsafe fn fill(dc: HDC, rect: RECT, color: u32) {
    unsafe {
        let brush = CreateSolidBrush(COLORREF(color));
        FillRect(dc, &rect, brush);
        let _ = DeleteObject(HGDIOBJ(brush.0));
    }
}

unsafe fn label(dc: HDC, mut rect: RECT, text: &str) {
    let mut wide: Vec<_> = text.encode_utf16().collect();
    unsafe {
        DrawTextW(
            dc,
            &mut wide,
            &mut rect,
            DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS,
        );
    }
}

unsafe extern "system" fn procedure(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        if msg == WM_NCCREATE {
            let create = &*(lp.0 as *const CREATESTRUCTW);
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, create.lpCreateParams as isize);
        }
        let state = (GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const RefCell<View>).as_ref();
        let Some(mut view) = state.and_then(|state| state.try_borrow_mut().ok()) else {
            if state.is_none() && msg == WM_NCHITTEST {
                return LRESULT(HTTRANSPARENT as isize);
            }
            return DefWindowProcW(hwnd, msg, wp, lp);
        };
        match msg {
            WM_TIMER if wp.0 == SOURCE_CHECK => {
                view.refresh_sources(hwnd);
                LRESULT(0)
            }
            WM_ERASEBKGND => LRESULT(1),
            WM_PAINT => {
                view.paint(hwnd);
                LRESULT(0)
            }
            WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
            WM_MOUSEMOVE | WM_MOUSELEAVE => {
                let hovered = if msg == WM_MOUSELEAVE {
                    None
                } else {
                    let mut track = TRACKMOUSEEVENT {
                        cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                        dwFlags: TME_LEAVE,
                        hwndTrack: hwnd,
                        ..Default::default()
                    };
                    let _ = TrackMouseEvent(&mut track);
                    view.hit(i32::from(lp.0 as i16), i32::from((lp.0 >> 16) as i16))
                };
                if hovered != view.hovered {
                    view.hovered = hovered;
                    let _ = InvalidateRect(Some(hwnd), None, false);
                }
                LRESULT(0)
            }
            WM_LBUTTONDOWN => {
                view.pressed = view.hit(i32::from(lp.0 as i16), i32::from((lp.0 >> 16) as i16));
                let _ = InvalidateRect(Some(hwnd), None, false);
                LRESULT(0)
            }
            WM_LBUTTONUP => {
                let released = view.hit(i32::from(lp.0 as i16), i32::from((lp.0 >> 16) as i16));
                let _ = InvalidateRect(Some(hwnd), None, false);
                if let Some(index) = view.pressed.take().filter(|index| Some(*index) == released) {
                    if !view.select(index) {
                        return LRESULT(0);
                    }
                    let _ =
                        PostMessageW(Some(view.owner), CHOSEN, WPARAM(0), LPARAM(hwnd.0 as isize));
                }
                LRESULT(0)
            }
            WM_MOUSEWHEEL => {
                let next = if (wp.0 >> 16) as i16 > 0 {
                    view.page.saturating_sub(1)
                } else {
                    view.page + 1
                };
                view.set_page(hwnd, next);
                LRESULT(0)
            }
            WM_CLOSE => {
                let _ = ShowWindow(hwnd, SW_HIDE);
                LRESULT(0)
            }
            _ => DefWindowProcW(hwnd, msg, wp, lp),
        }
    }
}

fn window_instance() -> Result<windows::Win32::Foundation::HINSTANCE> {
    unsafe {
        let instance = windows::Win32::Foundation::HINSTANCE(GetModuleHandleW(None)?.0);
        let class = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            hInstance: instance,
            lpszClassName: CLASS,
            lpfnWndProc: Some(procedure),
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            ..Default::default()
        };
        RegisterClassExW(&class);
        Ok(instance)
    }
}

impl DockPreview {
    pub fn show(
        owner: HWND,
        layout: &Layout,
        icon: Rect,
        targets: Vec<Target>,
        theme: Theme,
        can_launch: bool,
    ) -> Result<Self> {
        let count = targets.len().min(PER_PAGE);
        if count == 0 {
            return Err("当前应用没有可预览的窗口".into());
        }
        let columns = count.min(2) as i32;
        let rows = count.div_ceil(columns as usize) as i32;
        let scale = layout.scale;
        let bounds = layout.popup(
            icon,
            (194. * f64::from(columns) + 16.) * scale,
            (139. * f64::from(rows) + 44.) * scale,
        );
        let (width, height) = (
            bounds.width().round() as i32,
            bounds.height().round() as i32,
        );
        let gap = (8. * scale).round() as i32;
        let footer_height = (29. * scale).round() as i32;
        let cell_width = (width - (columns + 1) * gap) / columns;
        let cell_height = (height - (rows + 2) * gap - footer_height) / rows;
        if cell_width < 25 || cell_height < 25 {
            return Err("当前工作区无法放置窗口预览".into());
        }
        let boxes = (0..count as i32)
            .map(|index| {
                let left = gap + (index % columns) * (cell_width + gap);
                let top = gap + (index / columns) * (cell_height + gap);
                RECT {
                    left,
                    top,
                    right: left + cell_width,
                    bottom: top + cell_height,
                }
            })
            .collect();
        let footer = RECT {
            left: gap,
            top: height - footer_height - gap,
            right: width - gap,
            bottom: height - gap,
        };
        let state = Box::new(RefCell::new(View {
            owner,
            targets,
            thumbnails: Vec::new(),
            states: Vec::new(),
            boxes,
            footer,
            can_launch,
            page: 0,
            selection: None,
            pressed: None,
            hovered: None,
            backdrop: None,
            font: SurfaceFont::new((13. * scale).round() as i32, false),
            theme,
            scale,
        }));
        unsafe {
            let instance = window_instance()?;
            let hwnd = CreateWindowExW(
                WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                CLASS,
                w!("PrismGlass Dock 窗口预览"),
                WS_POPUP,
                bounds.left.round() as i32,
                bounds.top.round() as i32,
                width,
                height,
                Some(owner),
                None,
                Some(instance),
                Some((&*state as *const RefCell<View>).cast()),
            )?;
            let panel = Self {
                hwnd,
                state,
                bounds,
            };
            let diameter = (32. * scale).round() as i32;
            let outline = CreateRoundRectRgn(0, 0, width + 1, height + 1, diameter, diameter);
            if !outline.is_invalid() && SetWindowRgn(hwnd, Some(outline), false) == 0 {
                let _ = DeleteObject(outline.into());
            }
            panel.state.borrow_mut().set_page(hwnd, 0);
            SetTimer(Some(hwnd), SOURCE_CHECK, 250, None);
            SetWindowPos(
                hwnd,
                Some(HWND_TOPMOST),
                0,
                0,
                0,
                0,
                SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW,
            )?;
            Ok(panel)
        }
    }

    pub fn hwnd(&self) -> HWND {
        self.hwnd
    }
    pub(crate) fn bounds(&self) -> Rect {
        self.bounds
    }

    pub(crate) fn set_backdrop(&self, glass: GlassBackdrop) {
        self.state.borrow_mut().backdrop = Some(glass);
        let _ = unsafe { InvalidateRect(Some(self.hwnd), None, false) };
    }
    pub fn contains(&self, point: POINT) -> bool {
        self.bounds.contains(point.x.into(), point.y.into())
    }
    pub fn choice(&self) -> Option<Choice> {
        self.state.borrow_mut().selection.take()
    }
}

impl Drop for DockPreview {
    fn drop(&mut self) {
        self.state.get_mut().thumbnails.clear();
        unsafe {
            let _ = DestroyWindow(self.hwnd);
        }
    }
}

pub struct DockTransition {
    window: HWND,
    thumbnail: Option<Thumbnail>,
    source: Target,
    outer: RECT,
    icon: RECT,
    from: RECT,
    velocity: [f32; 4],
    started: Instant,
    restoring: bool,
}

impl DockTransition {
    pub fn start(
        owner: HWND,
        source: Target,
        outer: RECT,
        icon: RECT,
        restoring: bool,
        now: Instant,
    ) -> Result<Self> {
        let from = if restoring { icon } else { outer };
        let window = unsafe {
            CreateWindowExW(
                WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT,
                CLASS,
                w!("PrismGlass Dock 窗口过渡"),
                WS_POPUP | WS_DISABLED,
                from.left,
                from.top,
                from.right - from.left,
                from.bottom - from.top,
                Some(owner),
                None,
                Some(window_instance()?),
                None,
            )?
        };
        let mut view = Self {
            window,
            thumbnail: None,
            source,
            outer,
            icon,
            from,
            velocity: [0.; 4],
            started: now,
            restoring,
        };
        let client = RECT {
            right: from.right - from.left,
            bottom: from.bottom - from.top,
            ..RECT::default()
        };
        view.thumbnail = Some(Thumbnail::new(window, view.source.hwnd, client)?);
        unsafe {
            SetWindowPos(
                window,
                Some(HWND_TOPMOST),
                0,
                0,
                0,
                0,
                SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW,
            )?;
        }
        Ok(view)
    }

    pub fn matches(&self, target: &Target) -> bool {
        self.source.hwnd == target.hwnd && self.source.current()
    }

    fn at(&self, now: Instant) -> (RECT, [f32; 4], bool) {
        let elapsed = now.saturating_duration_since(self.started);
        let goal = if self.restoring {
            self.outer
        } else {
            self.icon
        };
        let seconds = DOCK_MOTION.as_secs_f32();
        let (bounds, velocity) = motion_rect(
            self.from,
            goal,
            self.velocity,
            (elapsed.as_secs_f32() / seconds).min(1.),
            seconds,
        );
        (bounds, velocity, elapsed < DOCK_MOTION)
    }

    pub fn reverse(&mut self, now: Instant) {
        let (current, velocity, _) = self.at(now);
        self.from = current;
        self.velocity = velocity;
        self.started = now;
        self.restoring = !self.restoring;
    }

    pub fn advance(&mut self, now: Instant) -> Result<bool> {
        if !self.source.current() || Thumbnail::protected(self.source.hwnd) {
            return Ok(false);
        }
        let (bounds, _, active) = self.at(now);
        let width = (bounds.right - bounds.left).max(1);
        let height = (bounds.bottom - bounds.top).max(1);
        unsafe {
            SetWindowPos(
                self.window,
                Some(HWND_TOPMOST),
                bounds.left,
                bounds.top,
                width,
                height,
                SWP_NOACTIVATE,
            )?;
        }
        if let Some(thumbnail) = &self.thumbnail {
            thumbnail.place(RECT {
                left: 0,
                top: 0,
                right: width,
                bottom: height,
            })?;
        }
        Ok(active)
    }

    pub fn finish(&self) -> Result<()> {
        if self.restoring
            && self.source.current()
            && unsafe { IsIconic(self.source.hwnd).as_bool() }
        {
            crate::apps::activate_window(&self.source, false)?;
        }
        Ok(())
    }
}

impl Drop for DockTransition {
    fn drop(&mut self) {
        self.thumbnail.take();
        unsafe {
            let _ = DestroyWindow(self.window);
        }
    }
}

pub fn verify_fixture(owner: HWND, layout: &Layout, icon: Rect, theme: Theme) -> Result<()> {
    struct Fixture(HWND);
    impl Drop for Fixture {
        fn drop(&mut self) {
            unsafe {
                let _ = DestroyWindow(self.0);
            }
        }
    }
    let create = |title: PCWSTR, x: i32| -> Result<Fixture> {
        unsafe {
            let window = CreateWindowExW(
                WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                w!("STATIC"),
                title,
                WS_POPUP | WS_VISIBLE,
                x,
                60,
                270,
                180,
                None,
                None,
                None,
                None,
            )?;
            Ok(Fixture(window))
        }
    };
    let first = create(w!("PrismGlass Dock fixture one"), 60)?;
    let second = create(w!("PrismGlass Dock fixture two"), 380)?;
    let targets = vec![
        Target::verified(first.0, "Dock fixture one".into())
            .ok_or("first window identity missing")?,
        Target::verified(second.0, "Dock fixture two".into())
            .ok_or("second window identity missing")?,
    ];
    let first_target = targets[0].clone();
    let panel = DockPreview::show(owner, layout, icon, targets, theme, true)?;
    let view = panel.state.borrow();
    if view.thumbnails.iter().filter(|item| item.is_some()).count() != 2 {
        return Err("DWM did not register both controlled source windows".into());
    }
    let cell = view.boxes[1];
    drop(view);
    let x = (cell.left + cell.right) / 2;
    let y = (cell.top + cell.bottom) / 2;
    let point = LPARAM(x as isize | ((y as isize) << 16));
    unsafe {
        SendMessageW(panel.hwnd(), WM_LBUTTONUP, None, Some(point));
    }
    if panel.choice().is_some() {
        return Err("Dock preview activated on release without a press".into());
    }
    unsafe {
        SendMessageW(panel.hwnd(), WM_LBUTTONDOWN, None, Some(point));
        SendMessageW(panel.hwnd(), WM_LBUTTONUP, None, Some(point));
    }
    let Some(Choice::Window(target)) = panel.choice() else {
        return Err("Dock preview selected the wrong action".into());
    };
    if target.hwnd != second.0 || !target.current() {
        return Err("Dock preview selected the wrong window".into());
    }
    // Only the owned fixture is protected. Windows may disable display-affinity
    // changes on a non-composited desktop; closed-window handling still runs there.
    unsafe {
        if SetWindowDisplayAffinity(second.0, WDA_EXCLUDEFROMCAPTURE).is_ok() {
            SendMessageW(panel.hwnd(), WM_TIMER, Some(WPARAM(SOURCE_CHECK)), None);
            if panel.state.borrow().thumbnails[1].is_some()
                || panel.state.borrow().states[1] != PreviewState::Protected
            {
                return Err("Dock retained the thumbnail of a newly protected window".into());
            }
            SetWindowDisplayAffinity(second.0, WDA_NONE)?;
            SendMessageW(panel.hwnd(), WM_TIMER, Some(WPARAM(SOURCE_CHECK)), None);
            if panel.state.borrow().thumbnails[1].is_none() {
                return Err(
                    "Dock did not restore the thumbnail after protection was removed".into(),
                );
            }
            println!(
                "Dock preview released and restored the controlled window across protection changes"
            );
        }
    }
    drop(second);
    unsafe {
        SendMessageW(panel.hwnd(), WM_TIMER, Some(WPARAM(SOURCE_CHECK)), None);
    }
    if panel.state.borrow().targets.len() != 1 || panel.state.borrow().thumbnails.len() != 1 {
        return Err("The open Dock preview retained its closed window".into());
    }
    if target.current() || crate::apps::activate_window(&target, false).is_ok() {
        return Err("Dock accepted a retired preview target".into());
    }
    let outer = RECT {
        left: 60,
        top: 60,
        right: 330,
        bottom: 240,
    };
    let icon = RECT {
        left: icon.left.round() as i32,
        top: icon.top.round() as i32,
        right: icon.right.round() as i32,
        bottom: icon.bottom.round() as i32,
    };
    let now = Instant::now();
    let mut animation = DockTransition::start(owner, first_target, outer, icon, false, now)?;
    if animation.at(now + DOCK_MOTION).0 != icon {
        return Err("Dock minimize animation has the wrong icon anchor".into());
    }
    let mid = now + Duration::from_millis(84);
    let before = animation.at(mid);
    animation.advance(mid)?;
    animation.reverse(mid);
    let after = animation.at(mid);
    let continuous = before
        .1
        .iter()
        .zip(after.1)
        .all(|(before, after)| (before - after).abs() < 0.03);
    if before.0 != after.0 || !continuous || animation.at(mid + DOCK_MOTION).0 != outer {
        return Err("Dock restore moved through a jump while reversing".into());
    }
    animation.advance(mid + DOCK_MOTION)?;
    println!(
        "Dock DWM preview linked two windows, hit the correct card and rejected its closed source"
    );
    println!(
        "Dock DWM transition linked the fixture, targeted its actual icon and kept position and velocity on reversal"
    );
    Ok(())
}
