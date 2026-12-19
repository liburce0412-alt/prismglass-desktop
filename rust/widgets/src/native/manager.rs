use super::*;
use canvas::{Color, mix};
use windows::{
    Win32::{
        Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute},
        UI::Controls::{ODS_DISABLED, ODS_FOCUS, ODS_SELECTED},
    },
    core::BOOL,
};

pub(super) const DESIGN: (i32, i32) = (884, 684);
const CHANGE_PHOTO: usize = 400;
const REMOVE_PHOTO: usize = 410;
const CARDS: [Kind; 18] = [
    Kind::Weather,
    Kind::Clock,
    Kind::DigitalClock,
    Kind::Calendar,
    Kind::SunPath,
    Kind::Moon,
    Kind::System,
    Kind::Battery,
    Kind::Folders,
    Kind::Music,
    Kind::Tools,
    Kind::YearDots,
    Kind::Focus,
    Kind::Hourglass,
    Kind::Tide,
    Kind::Orrery,
    Kind::BreathingOrb,
    Kind::Bonsai,
];

#[derive(Clone, Copy, PartialEq)]
pub(super) struct Palette {
    pub bg: Color,
    pub field: Color,
    pub ink: Color,
    pub muted: Color,
    pub line: Color,
    pub active: Color,
}

impl Palette {
    pub fn for_window(theme: Theme, image: Option<&Raster>) -> Self {
        let Some(image) = image else {
            return Self::new(theme);
        };
        let pixels = image.premultiplied_bgra();
        let mut sum = [0u32; 3];
        for row in 1..=5 {
            for column in 1..=5 {
                let start = 4
                    * ((image.height * row / 6) * image.width + image.width * column / 6) as usize;
                for (i, c) in sum.iter_mut().enumerate() {
                    *c += u32::from(pixels[start + 2 - i]);
                }
            }
        }
        let [r, g, b] = sum.map(|v| (v / 25) as u8);
        let bg = (r, g, b);
        let base = Self::new(theme);
        let (wash, a) = base.field_tint();
        Self {
            bg,
            field: mix(bg, wash, f64::from(a) / 255.),
            line: mix(bg, base.ink, 0.14),
            ..base
        }
    }

    pub fn new(theme: Theme) -> Self {
        match theme {
            Theme::Sky => Self {
                bg: (233, 242, 251),
                field: (249, 252, 255),
                ink: (22, 44, 73),
                muted: (52, 73, 104),
                line: (201, 218, 235),
                active: (20, 95, 197),
            },
            Theme::Astro => Self {
                bg: (20, 29, 45),
                field: (35, 48, 68),
                ink: (242, 246, 255),
                muted: (194, 205, 225),
                line: (52, 69, 90),
                active: (35, 105, 193),
            },
        }
    }

    pub fn accent(self) -> Color {
        if self.ink.0 > 128 {
            (149, 204, 255)
        } else {
            self.active
        }
    }

    pub fn field_tint(self) -> (Color, u8) {
        if self.ink.0 > 128 {
            ((9, 20, 39), 56)
        } else {
            ((255, 255, 255), 82)
        }
    }

    pub(super) fn control_tint(self) -> (Color, u8) {
        if self.ink.0 > 128 {
            ((176, 207, 245), 26)
        } else {
            ((255, 255, 255), 41)
        }
    }

    pub(super) fn success(self) -> Color {
        if self.ink.0 > 128 {
            (157, 225, 193)
        } else {
            (8, 113, 85)
        }
    }

    pub fn danger(self) -> Color {
        if self.ink.0 > 128 {
            (255, 159, 160)
        } else {
            (159, 52, 61)
        }
    }
}

pub(super) fn control_canvas(item: &DRAWITEMSTRUCT, scale: f64) -> (Canvas, f64, f64) {
    let rect = item.rcItem;
    let width = (rect.right - rect.left).max(1);
    let height = (rect.bottom - rect.top).max(1);
    let units = (
        (f64::from(width) / scale).round().max(1.) as i32,
        (f64::from(height) / scale).round().max(1.) as i32,
    );
    (
        Canvas::new(item.hDC, width, height, units),
        f64::from(units.0),
        f64::from(units.1),
    )
}

pub(super) fn control_background(
    item: &DRAWITEMSTRUCT,
    canvas: &Canvas,
    width: f64,
    height: f64,
    color: Color,
    image: Option<&Raster>,
) {
    if let Some(image) = image {
        let mut offset = POINT::default();
        unsafe {
            if let Ok(parent) = GetParent(item.hwndItem)
                && ClientToScreen(item.hwndItem, &mut offset).as_bool()
                && ScreenToClient(parent, &mut offset).as_bool()
            {
                image.paint_at(
                    item.hDC,
                    offset.x,
                    offset.y,
                    item.rcItem.right,
                    item.rcItem.bottom,
                );
                return;
            }
        }
    }
    canvas.fill(0., 0., width, height, color);
}

#[derive(Clone, Copy)]
pub(super) enum Action {
    Primary,
    Normal,
    Danger,
    Tab(bool),
    Quiet,
}

pub(super) fn draw_action(
    item: &DRAWITEMSTRUCT,
    scale: f64,
    p: &Palette,
    label: &str,
    action: Action,
    image: Option<&Raster>,
) {
    let (c, width, height) = control_canvas(item, scale);
    let focus = item.itemState.0 & ODS_FOCUS.0 != 0;
    let disabled = item.itemState.0 & ODS_DISABLED.0 != 0;
    let pressed = item.itemState.0 & ODS_SELECTED.0 != 0;
    let (fill, mut ink) = match action {
        Action::Primary => (Some((p.active, 255)), (255, 255, 255)),
        Action::Normal => (Some(p.control_tint()), p.ink),
        Action::Danger => (None, p.danger()),
        Action::Tab(true) => (Some((p.accent(), 39)), p.ink),
        Action::Tab(false) => (None, p.muted),
        Action::Quiet => (None, p.ink),
    };
    let fill = if disabled {
        ink = mix(p.muted, p.bg, 0.36);
        Some((p.ink, 9))
    } else if pressed && matches!(action, Action::Primary) {
        Some((mix(p.active, (0, 0, 0), 0.16), 255))
    } else if pressed {
        Some((p.accent(), 58))
    } else {
        fill
    };
    control_background(item, &c, width, height, p.bg, image);
    let radius = if height < 33. { 8. } else { 11. };
    if let Some(wash) = fill {
        c.wash((0., 0., width, height), radius, wash);
    }
    if focus {
        c.round((0., 0., width, height), radius, None, Some(p.accent()));
        if matches!(action, Action::Primary) {
            c.round(
                (2., 2., width - 4., height - 4.),
                radius - 2.,
                None,
                Some(ink),
            );
        }
    }
    let size = if width < 53. {
        12.
    } else if height < 33. {
        13.
    } else {
        14.
    };
    c.text(
        2.,
        (height - size * 1.35) / 2.,
        width - 4.,
        size,
        label,
        ink,
        true,
    );
}

fn id_for(kind: Kind) -> usize {
    Kind::ALL
        .iter()
        .position(|&k| k == kind)
        .expect("widget kind")
}

const PHOTO_LEFT: i32 = 24;
const PHOTO_STEP: i32 = 141;
const CARD_TOP: i32 = 311;
const CARD_STEP: i32 = 45;
const CARD_COLUMN: i32 = 284;

fn button_rect(id: usize) -> (i32, i32, i32, i32) {
    if (801..=807).contains(&id) {
        return match id {
            801 => (24, 624, 70, 36),
            802 => (96, 624, 76, 36),
            803 => (203, 624, 145, 36),
            804 => (730, 624, 130, 36),
            805 => (760, 8, 100, 28),
            806 => (367, 624, 116, 36),
            _ => (735, 47, 125, 32),
        };
    }
    let column = (id % 100) as i32;
    if id >= CHANGE_PHOTO {
        let x = PHOTO_LEFT + column % 10 * PHOTO_STEP;
        return if id < REMOVE_PHOTO {
            (x, 85, 130, 78)
        } else {
            (x + 90, 198, 40, 28)
        };
    }
    let kind = Kind::ALL[column as usize];
    let hide = id >= AUTO_HIDE_BASE;
    if let Some(slot) = kind.photo() {
        let x = PHOTO_LEFT + (i32::from(slot) - 1) * PHOTO_STEP;
        return if hide {
            (x, 198, 90, 28)
        } else {
            (x, 166, 130, 32)
        };
    }
    let i = CARDS.iter().position(|&k| k == kind).expect("desktop card") as i32;
    let x = PHOTO_LEFT + i / 6 * CARD_COLUMN;
    let y = CARD_TOP + i % 6 * CARD_STEP;
    if hide {
        (x + 196, y, 72, 41)
    } else {
        (x, y, 185, 41)
    }
}

impl Host {
    pub(super) fn manager_controls(&mut self) -> io::Result<()> {
        let mut new_button = |id, value: &str| -> io::Result<()> {
            let label = wide(value);
            let hwnd = child(
                self.manager,
                self.instance,
                w!("BUTTON"),
                PCWSTR(label.as_ptr()),
                WS_TABSTOP | WINDOW_STYLE(BS_OWNERDRAW as u32),
                id,
                (0, 0, 0, 0),
            )?;
            self.buttons.push(hwnd);
            Ok(())
        };
        for kind in Kind::PHOTOS.into_iter().chain(CARDS) {
            let index = id_for(kind);
            new_button(TOGGLE_BASE + index, kind.title())?;
            new_button(
                AUTO_HIDE_BASE + index,
                &format!("{} · 遮挡时收起", kind.title()),
            )?;
            if let Some(slot) = kind.photo() {
                new_button(
                    CHANGE_PHOTO + usize::from(slot - 1),
                    &format!("换图 · {}", kind.title()),
                )?;
                new_button(
                    REMOVE_PHOTO + usize::from(slot - 1),
                    &format!("移除 · {}", kind.title()),
                )?;
            }
        }
        for (id, label) in [
            (801, "Sky"),
            (802, "Astro"),
            (803, "减少动态效果"),
            (804, "关闭组件宿主"),
            (805, "个人工具"),
            (806, "锁定布局"),
            (807, "＋ 添加照片"),
        ] {
            new_button(id, label)?;
        }
        self.update_manager();
        Ok(())
    }

    fn manager_geometry(&self) -> (f64, i32, i32) {
        let rect = client(self.manager);
        let dpi = f64::from(unsafe { GetDpiForWindow(self.manager) }.max(96)) / 96.;
        let scale = dpi
            .min(f64::from(rect.right) / f64::from(DESIGN.0))
            .min(f64::from(rect.bottom) / f64::from(DESIGN.1))
            .max(0.1);
        (
            scale,
            (rect.right - (f64::from(DESIGN.0) * scale).round() as i32) / 2,
            0,
        )
    }

    pub(super) fn update_manager(&self) {
        let (scale, left, top) = self.manager_geometry();
        let units = |n: i32| (f64::from(n) * scale).round() as i32;
        let (_, right_inset) = chrome::header_insets(self.manager);
        let right = client(self.manager).right - right_inset - units(14);
        let dpi = unsafe { GetDpiForWindow(self.manager) }.max(96) as i32;
        for &button in &self.buttons {
            let id = unsafe { GetDlgCtrlID(button) } as usize;
            let (x, y, w, h) = button_rect(id);
            let mut px = left + units(x);
            let py = if id == 805 {
                px = px.min(right - units(w));
                (22 * dpi + 48) / 96 - units(h) / 2
            } else {
                top + units(y)
            };
            unsafe {
                let _ = MoveWindow(button, px, py, units(w), units(h), false);
                let enabled = match id {
                    REMOVE_PHOTO..=415 => {
                        let populated = self.photos.contains_key(&Kind::PHOTOS[id - REMOVE_PHOTO]);
                        let _ = ShowWindow(button, if populated { SW_SHOWNA } else { SW_HIDE });
                        populated
                    }
                    807 => self.photos.len() < Kind::PHOTOS.len(),
                    _ => true,
                };
                let _ = windows::Win32::UI::Input::KeyboardAndMouse::EnableWindow(button, enabled);
            }
            changed(button);
        }
        changed(self.manager);
    }

    pub(super) fn manager_action(&mut self, id: usize) -> io::Result<()> {
        if let Some(&kind) = id.checked_sub(TOGGLE_BASE).and_then(|i| Kind::ALL.get(i)) {
            return self.toggle(kind);
        }
        if let Some(&kind) = id
            .checked_sub(AUTO_HIDE_BASE)
            .and_then(|i| Kind::ALL.get(i))
        {
            return self.handle(Command::ToggleAutoHide(kind));
        }
        match id {
            CHANGE_PHOTO..=405 => {
                let slot = Kind::PHOTOS[id - CHANGE_PHOTO];
                if let Some(path) = platform::pick_photo(self.manager) {
                    self.replace_photo(slot, path)?;
                    self.handle(Command::Show(slot))?;
                }
            }
            REMOVE_PHOTO..=415 => self.remove_photo(Kind::PHOTOS[id - REMOVE_PHOTO])?,
            801 | 802 => self.handle(Command::Theme(if id == 801 {
                Theme::Sky
            } else {
                Theme::Astro
            }))?,
            803 => self.handle(Command::Motion(!self.state.data.reduced_motion))?,
            804 => {
                let _ = unsafe { DestroyWindow(self.manager) };
            }
            805 => self.show_personal(personal::Page::Notes)?,
            806 => self.handle(Command::LockLayout(!self.state.data.layout_locked))?,
            807 => {
                let empty: Vec<_> = Kind::PHOTOS
                    .into_iter()
                    .filter(|k| !self.photos.contains_key(k))
                    .collect();
                let files = platform::pick_photos(self.manager);
                if files.len() > empty.len() {
                    return Err(io::Error::other(format!("还可添加 {} 张照片", empty.len())));
                }
                for (slot, path) in empty.into_iter().zip(files) {
                    self.replace_photo(slot, path)?;
                    self.handle(Command::Show(slot))?;
                }
            }
            _ => {}
        }
        Ok(())
    }

    pub(super) fn paint_manager(&self, dc: HDC) {
        let r = client(self.manager);
        let (scale, left, top) = self.manager_geometry();
        let image = self
            .backdrops
            .get(&Surface::Manager)
            .filter(|p| p.width == r.right && p.height == r.bottom);
        let palette = Palette::for_window(self.state.data.theme, image);
        if let Some(image) = image {
            image.paint_at(dc, 0, 0, r.right, r.bottom);
        } else {
            Canvas::new(dc, 1, 1, (1, 1)).fill(
                0.,
                0.,
                f64::from(r.right),
                f64::from(r.bottom),
                palette.bg,
            );
        }
        let saved = unsafe { SaveDC(dc) };
        unsafe {
            let _ = SetViewportOrgEx(dc, left, top, None);
        }
        let c = Canvas::new(
            dc,
            (f64::from(DESIGN.0) * scale).round() as i32,
            (f64::from(DESIGN.1) * scale).round() as i32,
            DESIGN,
        );
        let (inset, _) = chrome::header_insets(self.manager);
        let x = ((f64::from(inset - left) / scale) + 14.).max(24.);
        let dpi = f64::from(unsafe { GetDpiForWindow(self.manager) }.max(96));
        c.text(
            x,
            22. * dpi / 96. / scale - 10.,
            180.,
            15.,
            "桌面组件",
            palette.ink,
            false,
        );
        c.text(24., 48., 68., 19., "照片", palette.ink, false);
        c.text(
            81.,
            53.,
            120.,
            13.,
            &format!("{} / 6", self.photos.len()),
            palette.muted,
            false,
        );
        c.line(&[(24., 237.), (860., 237.)], 1., palette.line);
        c.text(24., 250., 105., 19., "桌面卡片", palette.ink, false);
        let enabled = CARDS.iter().filter(|&&kind| self.enabled(kind)).count();
        c.text(
            120.,
            255.,
            180.,
            13.,
            &format!("已显示 {enabled} / 18"),
            palette.muted,
            false,
        );
        for (col, name) in ["时间与天气", "常用信息", "专注与节奏"].iter().enumerate()
        {
            let x = f64::from(PHOTO_LEFT + col as i32 * CARD_COLUMN);
            c.text(x + 4., 288., 156., 13., name, palette.muted, false);
            c.text(x + 196., 288., 72., 12., "遮挡收起", palette.muted, true);
            for row in 1..6 {
                let y = f64::from(CARD_TOP + row * CARD_STEP) - 2.;
                c.line(&[(x + 4., y), (x + 263., y)], 1., palette.line);
            }
        }
        c.line(&[(24., 601.), (860., 601.)], 1., palette.line);
        unsafe {
            let _ = RestoreDC(dc, saved);
        }
    }

    pub(super) fn draw_manager_button(&self, item: &DRAWITEMSTRUCT) {
        let id = item.CtlID as usize;
        let r = client(self.manager);
        let image = self
            .backdrops
            .get(&Surface::Manager)
            .filter(|p| p.width == r.right && p.height == r.bottom);
        let p = Palette::for_window(self.state.data.theme, image);
        let (scale, _, _) = self.manager_geometry();
        if (TOGGLE_BASE..=405).contains(&id) {
            let (c, width, height) = control_canvas(item, scale);
            let pressed = item.itemState.0 & ODS_SELECTED.0 != 0;
            let focus = item.itemState.0 & ODS_FOCUS.0 != 0;
            control_background(item, &c, width, height, p.bg, image);
            if id >= CHANGE_PHOTO {
                let kind = Kind::PHOTOS[id - CHANGE_PHOTO];
                let has_photo = self.photos.get(&kind);
                let area = (0., 0., width, height);
                let wash = if pressed {
                    (p.accent(), 49)
                } else {
                    p.control_tint()
                };
                c.wash(area, 12., wash);
                c.round(
                    area,
                    12.,
                    None,
                    Some(if focus { p.accent() } else { p.line }),
                );
                if let Some(photo) = has_photo {
                    c.image(
                        photo,
                        (4., 4., width - 8., height - 8.),
                        if pressed { 190 } else { 255 },
                    );
                    c.round(
                        (width - 30., height - 26., 26., 22.),
                        7.,
                        Some(p.field),
                        None,
                    );
                    c.text(width - 30., height - 25., 26., 14., "↺", p.accent(), true);
                } else {
                    let x = width / 2.;
                    let y = height / 2.;
                    c.line(&[(x - 9., y), (x + 9., y)], 1.7, p.muted);
                    c.line(&[(x, y - 9.), (x, y + 9.)], 1.7, p.muted);
                }
                return;
            }
            let Some(&kind) = Kind::ALL.get(id % 100) else {
                return;
            };
            let secondary = id >= AUTO_HIDE_BASE;
            let active = if secondary {
                self.state.data.auto_hide.contains(&kind)
            } else {
                self.enabled(kind)
            };
            if focus || pressed {
                c.round(
                    (0., 0., width, height),
                    9.,
                    pressed.then_some(p.field),
                    focus.then_some(p.accent()),
                );
            }
            if secondary {
                let x = if kind.photo().is_some() {
                    4.
                } else {
                    (width - 16.) / 2.
                };
                let y = (height - 16.) / 2.;
                c.round(
                    (x, y, 16., 16.),
                    5.,
                    Some(if active { p.active } else { p.field }),
                    (!active).then_some(mix(p.muted, p.bg, 0.42)),
                );
                if active {
                    c.line(
                        &[(x + 3., y + 8.), (x + 7., y + 12.), (x + 13., y + 4.)],
                        1.6,
                        (255, 255, 255),
                    );
                }
                if kind.photo().is_some() {
                    c.text(26., y, width - 26., 12., "遮挡收起", p.muted, false);
                }
            } else {
                let y = (height - 21.) / 2.;
                c.text(4., y + 1., width - 48., 14., kind.title(), p.ink, false);
                let x = width - 40.;
                c.round(
                    (x, y, 36., 21.),
                    10.5,
                    Some(if active {
                        p.active
                    } else {
                        mix(p.muted, p.bg, 0.59)
                    }),
                    None,
                );
                c.ellipse(
                    (x + if active { 25.5 } else { 10.5 }, y + 10.5),
                    (8.3, 8.3),
                    Some((255, 255, 255)),
                    None,
                );
            }
            return;
        }
        let (label, action) = match id {
            REMOVE_PHOTO..=415 => ("移除", Action::Danger),
            801 => ("Sky", Action::Tab(self.state.data.theme == Theme::Sky)),
            802 => ("Astro", Action::Tab(self.state.data.theme == Theme::Astro)),
            803 => ("减少动态效果", Action::Tab(self.state.data.reduced_motion)),
            804 => ("关闭组件宿主", Action::Danger),
            805 => ("个人工具", Action::Quiet),
            806 if self.state.data.layout_locked => ("解锁布局", Action::Tab(true)),
            806 => ("锁定布局", Action::Tab(false)),
            807 => ("＋ 添加照片", Action::Primary),
            _ => return,
        };
        draw_action(item, scale, &p, label, action, image);
    }

    pub(super) fn watches_coverage(&self) -> bool {
        !self.display_scope.is_some_and(empty)
            && self
                .state
                .data
                .auto_hide
                .iter()
                .any(|&kind| self.enabled(kind))
    }

    pub(super) fn sync_coverage(&mut self) {
        if self.display_scope.is_some_and(empty) {
            return;
        }
        self.coverage_at = Some(Instant::now());
        let mut windows: Vec<RECT> = Vec::new();
        if self.watches_coverage() {
            let _ = unsafe {
                EnumWindows(
                    Some(collect_application),
                    LPARAM((&raw mut windows) as isize),
                )
            };
        }
        let mut changed_visibility = false;
        for (&kind, view) in &mut self.views {
            if !self
                .state
                .data
                .layouts
                .get(&kind)
                .is_some_and(|layout| layout.visible)
                || self.drag.as_ref().is_some_and(|drag| drag.kind == kind)
            {
                continue;
            }
            let mut bounds = RECT::default();
            if unsafe { GetWindowRect(view.hwnd, &mut bounds) }.is_err() {
                continue;
            }
            let covered = self.state.data.auto_hide.contains(&kind)
                && windows.iter().any(|r| {
                    r.right.min(bounds.right) - r.left.max(bounds.left) > 8
                        && r.bottom.min(bounds.bottom) - r.top.max(bounds.top) > 8
                });
            if view.visible == covered {
                view.visible = !covered;
                changed_visibility = true;
                unsafe {
                    let _ = ShowWindow(view.hwnd, if covered { SW_HIDE } else { SW_SHOWNA });
                }
                if !covered {
                    view.last = Instant::now();
                    changed(view.hwnd);
                }
            }
        }
        if changed_visibility {
            if let Some(notify) = &self.weather_visibility {
                notify(self.visible(Kind::Weather) || self.visible(Kind::SunPath));
            }
            self.schedule();
            self.wake_glass();
        }
    }
}

unsafe extern "system" fn collect_application(hwnd: HWND, data: LPARAM) -> BOOL {
    unsafe {
        if !IsWindowVisible(hwnd).as_bool()
            || IsIconic(hwnd).as_bool()
            || GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32
                & (WS_EX_NOACTIVATE | WS_EX_TRANSPARENT).0
                != 0
        {
            return BOOL(1);
        }
        let mut pid = 0;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        if pid == std::process::id() {
            return BOOL(1);
        }
        let mut class = [0; 64];
        let count = GetClassNameW(hwnd, &mut class).max(0) as usize;
        if matches!(
            String::from_utf16_lossy(&class[..count]).as_str(),
            "Progman"
                | "WorkerW"
                | "Shell_TrayWnd"
                | "Shell_SecondaryTrayWnd"
                | "tooltips_class32"
                | "RainmeterMeterWindow"
        ) {
            return BOOL(1);
        }
        let mut cloaked = 0u32;
        let _ = DwmGetWindowAttribute(hwnd, DWMWA_CLOAKED, (&raw mut cloaked).cast(), 4);
        let mut rect = RECT::default();
        if cloaked == 0 && GetWindowRect(hwnd, &mut rect).is_ok() && !empty(rect) {
            (*(data.0 as *mut Vec<RECT>)).push(rect);
        }
        BOOL(1)
    }
}
