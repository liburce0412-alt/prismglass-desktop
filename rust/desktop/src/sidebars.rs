use super::*;
use crate::graphics::rail_icons;
#[path = "sidebar_files.rs"]
mod files;
#[path = "sidebar_forms.rs"]
mod forms;
#[path = "sidebar_gallery.rs"]
mod gallery;
#[path = "sidebar_levels.rs"]
mod levels;
#[path = "sidebar_payload.rs"]
mod payload;
#[path = "sidebar_web.rs"]
mod web;
pub(super) use gallery::photo_resource;
#[path = "sidebar_commands.rs"]
mod commands;
pub(super) use commands::trail_color;
#[path = "sidebar_details.rs"]
mod details;
#[path = "surface_position.rs"]
mod position;
#[path = "surface_review.rs"]
mod review;
#[path = "sidebar_sky.rs"]
mod sky;
use crate::graphics::GlassRegion;
pub(super) use position::Placement;
use windows::Win32::Graphics::{
    Direct2D::{
        Common::{D2D_RECT_F, D2D1_COLOR_F},
        D2D1_ROUNDED_RECT,
    },
    DirectWrite::{DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_TEXT_ALIGNMENT_TRAILING},
    Gdi::{CombineRgn, RGN_OR},
};

struct Item {
    title: &'static str,
    icon: char,
    links: &'static [(&'static str, usize)],
}

pub(super) const FIRST: usize = 570;
const SECOND_FIELD: usize = 571;
const END_INPUT: usize = 572;
const SAVE_NOTE: usize = 573;
const ADD_TASK: usize = 574;
const SAVE_DATE: usize = 575;
const ADD_LINK: usize = 576;
const WATER: usize = 577;
const COMPLETE_TASK: usize = 578;
const OPEN_LINK: usize = 581;
const WIFI: usize = 584;
const POWER: usize = 585;
const DESKTOP: usize = 586;
const DOWNLOADS: usize = 587;
const DOCUMENTS: usize = 588;
const TASK_MANAGER: usize = 589;
const PREVIOUS: usize = 590;
const PLAY: usize = 591;
const NEXT: usize = 592;
const MIXER: usize = 593;
const COMPONENTS: usize = 594;
const LYRICS: usize = 595;
const WEATHER_SETTINGS: usize = 596;
const LEFT_PAGE: usize = 597;
const RIGHT_PAGE: usize = 598;
const CLOSE_PAGE: usize = 599;
pub(super) const LAST: usize = CLOSE_PAGE;

const LEFT: &[Item] = &[
    Item {
        title: "网络",
        icon: '\u{e701}',
        links: &[("切换 Wi-Fi", WIFI), ("网络设置", 501), ("电池状态", 502)],
    },
    Item {
        title: "天气",
        icon: '\u{e706}',
        links: &[
            ("设置天气城市", WEATHER_SETTINGS),
            ("天气与分时预报", 6),
            ("桌面天气组件", 503),
        ],
    },
    Item {
        title: "音乐",
        icon: '\u{e8d6}',
        links: &[
            ("上一首", PREVIOUS),
            ("播放／暂停", PLAY),
            ("下一首", NEXT),
            ("音量", MIXER),
            ("Dock 歌词", island::DOCK_MEDIA),
            ("歌词外观", LYRICS),
            ("桌面音乐卡", 504),
        ],
    },
    Item {
        title: "专注",
        icon: '\u{e916}',
        links: &[
            ("开始", island::FOCUS_TOGGLE),
            ("重置", island::FOCUS_RESET),
            ("专注 25 分钟", island::FOCUS_AGAIN),
            ("休息 5 分钟", island::FOCUS_BREAK),
            ("打开专注计时", 505),
            ("沙漏", 506),
        ],
    },
    Item {
        title: "常用位置",
        icon: '\u{e8b7}',
        links: &[
            ("桌面文件", DESKTOP),
            ("下载", DOWNLOADS),
            ("文档", DOCUMENTS),
            ("全部应用", 12),
        ],
    },
    Item {
        title: "性能",
        icon: '\u{e9d9}',
        links: &[
            ("打开任务管理器 ↗", TASK_MANAGER),
            ("系统监视", 510),
            ("电池", 502),
        ],
    },
    Item {
        title: "工具",
        icon: '\u{e90f}',
        links: &[
            ("截图与标注", 4),
            ("截图晾绳", 5),
            ("物理亮度", backlight::OPEN),
            ("HDR 内容亮度", display_settings::OPEN),
            ("本机工具", crate::appearance::INTEGRATIONS),
        ],
    },
    Item {
        title: "生活",
        icon: '\u{e73e}',
        links: &[
            ("生态瓶", 511),
            ("月相", 512),
            ("日历", 513),
            ("浇水 · 1 滴", WATER),
        ],
    },
    Item {
        title: "电池",
        icon: '\u{e83f}',
        links: &[
            ("打开电源设置 ↗", POWER),
            ("电池状态", 502),
            ("网络设置", 501),
        ],
    },
    // Programmatic destination only; never added to LEFT_IDS or a visible slot.
    Item {
        title: "日历",
        icon: '\u{e787}',
        links: &[],
    },
];
const BATTERY: usize = 8;
const CALENDAR: usize = 9;
const RIGHT: &[Item] = &[
    Item {
        title: "Codex 周额度",
        icon: '\u{e9d9}',
        links: &[("刷新额度", 514)],
    },
    Item {
        title: "桌面",
        icon: '\u{e8a9}',
        links: &[("应用中心", 12), ("浏览此电脑", 507), ("回收站", 509)],
    },
    Item {
        title: "随手记",
        icon: '\u{e70f}',
        links: &[("保存随手记", SAVE_NOTE), ("打开随手记窗口", 515)],
    },
    Item {
        title: "待办",
        icon: '\u{e9d5}',
        links: &[("添加", ADD_TASK), ("管理事项", 516)],
    },
    Item {
        title: "倒计时",
        icon: '\u{e787}',
        links: &[
            ("保存倒计时", SAVE_DATE),
            ("打开倒计时窗口", 517),
            ("打开日历", 513),
        ],
    },
    Item {
        title: "收藏链接",
        icon: '\u{e71b}',
        links: &[("添加", ADD_LINK), ("管理与打开链接", 518)],
    },
    Item {
        title: "计算器",
        icon: '\u{e8ef}',
        links: &[("键盘输入", crate::calculator::OPEN)],
    },
    Item {
        title: "管理",
        icon: '\u{e713}',
        links: &[
            ("此电脑", 507),
            ("回收站", 509),
            ("浏览文件", 508),
            ("显示和排列侧栏卡片", COMPONENTS),
            ("壁纸库", crate::appearance::WALLPAPERS),
            ("应用中心", 12),
        ],
    },
];

// Stable indices identify actions and artwork. Display order is a user preference.
const LEFT_IDS: &[(&str, usize)] = &[
    ("network", 0),
    ("Weather", 1),
    ("Music", 2),
    ("Focus", 3),
    ("Folders", 4),
    ("Tools", 6),
    ("System", 5),
    ("Life", 7),
];
const RIGHT_IDS: &[(&str, usize)] = &[
    ("quota", 0),
    ("notes", 2),
    ("tasks", 3),
    ("countdown", 4),
    ("links", 5),
    ("calculator", 6),
];
const MANAGE: usize = 7;

struct CardOrder {
    sides: [Vec<usize>; 2],
}

impl Default for CardOrder {
    fn default() -> Self {
        Self::from_settings(&serde_json::Value::Null)
    }
}

impl CardOrder {
    fn from_settings(settings: &serde_json::Value) -> Self {
        let visible = |ids: &[(&str, usize)], order: &str, hidden: &str| {
            let strings = |key: &str| {
                settings[key]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|v| v.as_str())
            };
            let mut items = Vec::with_capacity(ids.len() + 1);
            for key in strings(order).chain(ids.iter().map(|(key, _)| *key)) {
                if let Some(&(_, index)) = ids.iter().find(|(id, _)| id.eq_ignore_ascii_case(key))
                    && !items.contains(&index)
                    && !strings(hidden).any(|id| id.eq_ignore_ascii_case(key))
                {
                    items.push(index);
                }
            }
            items
        };
        let left = visible(LEFT_IDS, "leftCardOrder", "hiddenLeftCards");
        let mut right = visible(RIGHT_IDS, "cardOrder", "hiddenCards");
        if right.is_empty() {
            right.push(0);
        }
        right.push(MANAGE);
        Self {
            sides: [left, right],
        }
    }
}

fn rail_height(right: bool, cards: &[usize]) -> f64 {
    if right {
        58. + 74. * cards.len().saturating_sub(1) as f64
    } else if cards.len() == LEFT_IDS.len() {
        668.
    } else {
        // fixed-rail.css: the battery row stays visible when other cards are hidden.
        46. + 72. * cards.len() as f64 + if cards.contains(&0) { 12. } else { 0. }
    }
}

pub(super) fn accessible_menu(
    owner: HWND,
    right: bool,
    data: &SidebarData,
) -> Result<Option<usize>> {
    let items = if right { RIGHT } else { LEFT };
    let mut order = data.cards.sides[usize::from(right)].clone();
    if !right {
        order.push(BATTERY);
    }
    let Some(i) = crate::appearance::menu(
        owner,
        &order
            .iter()
            .map(|&index| (items[index].title, false))
            .collect::<Vec<_>>(),
    )?
    else {
        return Ok(None);
    };
    let actions = items[order[i]]
        .links
        .iter()
        .filter(|(_, command)| !(SAVE_NOTE..=ADD_LINK).contains(command))
        .collect::<Vec<_>>();
    let next = crate::appearance::menu(
        owner,
        &actions
            .iter()
            .map(|(label, _)| (*label, false))
            .collect::<Vec<_>>(),
    )?;
    Ok(next.and_then(|n| actions.get(n).map(|(_, cmd)| *cmd)))
}

fn area(x: f64, y: f64, w: f64, h: f64) -> Rect {
    Rect {
        left: x,
        top: y,
        right: x + w,
        bottom: y + h,
    }
}
fn overlaps(a: Rect, b: Rect) -> bool {
    a.left < b.right && b.left < a.right && a.top < b.bottom && b.top < a.bottom
}
fn local(r: Rect, b: RECT) -> Rect {
    area(
        r.left - f64::from(b.left),
        r.top - f64::from(b.top),
        r.width(),
        r.height(),
    )
}
fn bounds(r: Rect) -> D2D_RECT_F {
    D2D_RECT_F {
        left: r.left as f32,
        top: r.top as f32,
        right: r.right as f32,
        bottom: r.bottom as f32,
    }
}
fn shape(r: Rect, radius: f64, rim_strength: f32) -> GlassRegion {
    GlassRegion::rounded(
        [
            r.left as f32,
            r.top as f32,
            r.width() as f32,
            r.height() as f32,
        ],
        radius as f32,
    )
    .with_rim_strength(rim_strength)
    .with_theme_ink()
}
fn color(rgb: [f32; 3], a: f32) -> D2D1_COLOR_F {
    D2D1_COLOR_F {
        r: rgb[0],
        g: rgb[1],
        b: rgb[2],
        a,
    }
}

fn lettering(theme: Theme) -> ([f32; 3], [f32; 3]) {
    if theme == Theme::Sky {
        ([0.086, 0.173, 0.286], [0.20, 0.31, 0.45])
    } else {
        ([0.96, 0.98, 1.], [0.81, 0.88, 0.96])
    }
}

pub(super) struct Rail {
    placement: Placement,
    default_y: i32,
    page: Option<web::Page>,
    page_height: Option<f64>,
    has_forecast: bool,
    web_root: Option<PathBuf>,
    web_display: String,
    both: bool,
    pub(super) layer: Layer,
    icons: rail_icons::Icons,
    forms: forms::Forms,
    sky: sky::Sky,
    right: bool,
    scale: f64,
    anchor: Rect,
    cards: Vec<usize>,
    panel_width: f64,
    selected: Option<usize>,
    pinned: bool,
    entered: Option<(usize, Instant)>,
    last_over: Instant,
    covered: Option<Instant>,
    edge: Option<Instant>,
    until: Option<Instant>,
    opened: f64,
    velocity: f64,
    target: bool,
    from_widget: bool,
    calendar_fallback: bool,
    pub(super) visible: bool,
    pub(super) dirty: bool,
    last_frame: Instant,
    glass_motion: GlassMotion,
    last_clip: Option<(RECT, Option<RECT>)>,
    stamp: String,
    data_revision: u64,
    last_calculator: Option<crate::calculator::View>,
    quota: String,
    hovered_link: Option<usize>,
    pressed: Option<usize>,
}

impl Rail {
    pub(super) fn new(
        host: &Host<'_>,
        display: &Display,
        _dpi: u32,
        right: bool,
        settings: &DockSettings,
        dock: RECT,
    ) -> Result<Self> {
        let work = to_rect(display.work);
        let screen = to_rect(display.bounds);
        let scale = ((screen.height() - 240.) / 680.)
            .min((screen.width() - 48.) / 852.)
            .clamp(0.5, 1.25);
        let width = 88. * scale;
        let gap = 16. * scale;
        let inset = 16. + 4. * scale;
        let pane = ((if right { 400. } else { 368. }) * scale)
            .min((work.width() - width - 4. * gap).max(48. * scale));
        let cards = host.side_data.cards.sides[usize::from(right)].clone();
        let height = ((if right { 612. } else { 668. }) * scale)
            .min(work.height())
            .max(1.);
        let h = (rail_height(right, &cards) * scale).min(height);
        let y = (screen.top
            + ((screen.height() - (680. * scale).floor()) / 2.)
                .floor()
                .max(72.)
            + 4. * scale)
            .clamp(work.top, (work.bottom - height).max(work.top));
        let anchor = area(
            if right {
                work.right - inset - width
            } else {
                work.left + inset
            },
            y,
            width,
            h,
        );
        let full = area(
            if right {
                anchor.left - gap - pane
            } else {
                anchor.left
            },
            y,
            (width + gap + pane * if right { 1. } else { 2. }).min(work.width()),
            height,
        );
        let layer = Layer::new(
            host,
            if right {
                w!("PrismGlass 右侧栏")
            } else {
                w!("PrismGlass 左侧栏")
            },
            pixels(full),
            false,
        )?;
        let now = Instant::now();
        let mut rail = Self {
            placement: Placement::load(
                &host.data_root,
                &display.id,
                if right { "right" } else { "left" },
            ),
            default_y: y.round() as i32,
            page: None,
            page_height: None,
            has_forecast: false,
            // Host handoff fixtures exercise the immediate native fallback.
            // The WebView2 path owns a separate message-pumped acceptance run.
            web_root: (host.verification == Verification::None).then(|| host.data_root.clone()),
            web_display: display.id.clone(),
            both: false,
            layer,
            icons: rail_icons::Icons::new(&host.graphics),
            forms: forms::Forms::default(),
            sky: sky::Sky::default(),
            right,
            scale,
            anchor,
            cards,
            panel_width: pane,
            selected: None,
            pinned: false,
            entered: None,
            last_over: now,
            covered: None,
            edge: None,
            until: None,
            opened: 0.,
            velocity: 0.,
            target: false,
            from_widget: false,
            calendar_fallback: false,
            visible: false,
            dirty: true,
            last_frame: now,
            glass_motion: GlassMotion::default(),
            last_clip: None,
            stamp: String::new(),
            data_revision: 0,
            last_calculator: None,
            quota: String::new(),
            hovered_link: None,
            pressed: None,
        };
        rail.position(work, settings, dock, None)?;
        rail.clip()?;
        Ok(rail)
    }
    fn items(&self) -> &'static [Item] {
        if self.right { RIGHT } else { LEFT }
    }
    pub(super) fn position(
        &mut self,
        work: Rect,
        settings: &DockSettings,
        dock: RECT,
        stage: Option<Rect>,
    ) -> Result<()> {
        let gap = 16. * self.scale;
        let inset = 16. + 4. * self.scale;
        let w = self.anchor.width();
        let same =
            settings.enabled && settings.edge == if self.right { Edge::Right } else { Edge::Left };
        let mut x = if self.right {
            if same {
                f64::from(dock.left) - gap - w
            } else {
                work.right - inset - w
            }
        } else if same {
            f64::from(dock.right) + gap
        } else {
            work.left + inset
        };
        if let Some(stage) =
            stage.filter(|r| overlaps(*r, area(x, self.default_y.into(), w, self.anchor.height())))
        {
            x = if self.right {
                stage.left - gap - w
            } else {
                stage.right + gap
            };
        }
        let layer_width = f64::from(self.layer.bounds.right - self.layer.bounds.left);
        let left = if self.right {
            x - gap - self.panel_width
        } else {
            x
        };
        let left = left
            .clamp(work.left, (work.right - layer_width).max(work.left))
            .round() as i32;
        let at = self.origin();
        let normal = POINT {
            x: at.x + left - self.layer.bounds.left,
            y: self.default_y,
        };
        let next = self
            .placement
            .resolve(work, normal, self.visible_footprint());
        let (delta, dy) = (next.x - at.x, next.y - at.y);
        if delta != 0 || dy != 0 {
            // The editor is an owned top-level popup. Commit its draft before the rail moves.
            self.forms.end_input();
            unsafe {
                SetWindowPos(
                    self.layer.window.0,
                    None,
                    self.layer.bounds.left + delta,
                    self.layer.bounds.top + dy,
                    self.layer.bounds.right - self.layer.bounds.left,
                    self.layer.bounds.bottom - self.layer.bounds.top,
                    SWP_NOACTIVATE | SWP_NOZORDER,
                )?;
            }
            self.layer.bounds.left += delta;
            self.layer.bounds.right += delta;
            self.layer.bounds.top += dy;
            self.layer.bounds.bottom += dy;
            self.anchor.left += f64::from(delta);
            self.anchor.right += f64::from(delta);
            self.anchor.top += f64::from(dy);
            self.anchor.bottom += f64::from(dy);
            self.dirty = true;
        }
        Ok(())
    }
    fn slot(&self, i: usize) -> Rect {
        let s = self.scale;
        let x = self.anchor.left + 8. * s;
        let y = self.anchor.top;
        let row = self
            .cards
            .iter()
            .position(|&card| card == i)
            .unwrap_or_default();
        if self.right {
            let top = y + (22. + 74. * row as f64) * s;
            return if i == MANAGE {
                area(x + 10. * s, top, 52. * s, 28. * s)
            } else {
                area(x, top, 72. * s, 66. * s)
            };
        }
        let item_height = |id| if id == 0 { 78. } else { 66. };
        let first = self.cards.first().copied().unwrap_or(0);
        if i == BATTERY {
            return area(x, y + (18. + item_height(first)) * s, 72. * s, 22. * s);
        }
        let prior = self.cards[..row]
            .iter()
            .map(|&card| item_height(card) + 6.)
            .sum::<f64>();
        let top = 12. + prior + if row > 0 { 28. } else { 0. };
        area(x, y + top * s, 72. * s, item_height(i) * s)
    }
    fn card_at(&self, x: f64, y: f64) -> Option<usize> {
        if !self.right && !self.cards.is_empty() && self.slot(BATTERY).contains(x, y) {
            return Some(BATTERY);
        }
        self.cards
            .iter()
            .copied()
            .find(|&i| self.slot(i).contains(x, y))
    }
    fn update_order(&mut self, cards: &[usize]) {
        if self.cards == cards {
            return;
        }
        self.cards.clear();
        self.cards.extend_from_slice(cards);
        self.anchor.bottom = (self.anchor.top + rail_height(self.right, cards) * self.scale)
            .min(f64::from(self.layer.bounds.bottom));
        self.pressed = None;
        self.entered = None;
        self.hovered_link = None;
        if self.selected.is_some_and(|id| !cards.contains(&id) && (self.right || id != CALENDAR)) {
            self.close();
            self.selected = None;
            self.opened = 0.;
            self.velocity = 0.;
        }
        self.dirty = true;
    }
    // Use the initial WebView content bounds on the first frame, before the
    // first ResizeObserver reply. Native fallback controls have their own layout.
    fn page_height_hint(&self, i: usize) -> f64 {
        match i {
            1 if !self.has_forecast => 304.,
            1 => 521.,
            2 => 640.,
            3 => 423.,
            4 => 232.,
            5 => 426.,
            6 => 529.,
            7 => 585.,
            _ => 552.,
        }
    }

    fn panel(&self) -> Option<Rect> {
        let i = self.selected?;
        let width = self.panel_width * self.opened * if self.both { 2. } else { 1. };
        if width < 2. * self.scale {
            return None;
        }
        let height = if self.right {
            612.
        } else if self.page_height.is_some() || self.embedded_panel() {
            self.page_height.unwrap_or_else(|| self.page_height_hint(i))
        } else {
            match i {
                1 => 539.,
                7 => 603.,
                2 | 6 => 640.,
                3 => 535.,
                4 => 377.,
                5 => 474.,
                _ => 552.,
            }
        };
        let bottom = f64::from(self.layer.bounds.bottom);
        let h = (height * self.scale).min(bottom - self.anchor.top);
        let y = if self.right {
            self.anchor.top
        } else if matches!(i, 0 | BATTERY | CALENDAR) {
            self.anchor.top + 4. * self.scale
        } else {
            let nominal = match i {
                7 => 640.,
                _ => height,
            };
            (self.slot(i).top - 18. * self.scale).clamp(
                self.anchor.top,
                (bottom - h.max(nominal * self.scale) - 4. * self.scale).max(self.anchor.top),
            )
        };
        Some(area(
            if self.right {
                self.anchor.left - 16. * self.scale - width
            } else {
                self.anchor.right + 16. * self.scale
            },
            y,
            width,
            h,
        ))
    }
    fn link(&self, p: Rect, row: usize) -> Rect {
        let s = self.scale;
        let mode = self.selected.unwrap_or(0);
        let i = row as f64;
        let width = p.width() / s;
        let half = (width - 54.) / 2.;
        let col = |index: usize| 22. + (index % 2) as f64 * (half + 10.);
        let (left, top, width, height) = match (self.right, mode, row) {
            (true, 2, _) => (22., 463. + i * 45., width - 44., 38.),
            (true, 3, 0) => (width - 91., 95., 69., 40.),
            (true, 3, _) | (true, 5, 1) => (22., 507., width - 44., 38.),
            (true, 4, _) => (22., 380. + i * 46., width - 44., 38.),
            (true, 5, 0) => (22., 191., width - 44., 37.),
            (true, MANAGE, 0..=1) => (col(row), 92., half, 40.),
            (true, MANAGE, 2) => (22., 142., width - 44., 40.),
            (true, MANAGE, _) => (22., 346. + (i - 3.) * 46., width - 44., 38.),
            (false, 1, _) => (22., 401. + 40. * i, width - 44., 34.),
            (false, 2, 0..=2) => (width / 2. - 93. + 66. * i, 222., 54., 38.),
            (false, 2, _) => (22., 281. + (i - 3.) * 46., width - 44., 38.),
            (false, 3, _) => (col(row), 273. + (row / 2) as f64 * 55., half, 41.),
            (false, 4, _) => (22., 101. + i * 58., width - 44., 48.),
            (false, 7, 0..=2) => (22. + i * (width - 39.) / 3., 369., (width - 54.) / 3., 36.),
            (false, 7, _) => (22., 418., width - 44., 42.),
            _ => (22., self.header_height(mode) + 46. * i, width - 44., 38.),
        };
        area(
            p.left + left * s,
            p.top + top * s,
            (width * s).max(1.),
            height * s,
        )
    }
    fn header_height(&self, i: usize) -> f64 {
        match (self.right, i) {
            (true, 0) => 408.,
            (false, 0 | BATTERY) => 354.,
            (false, 5) => 250.,
            (false, 6) => 169.,
            (true, 6) => 484.,
            _ => 105.,
        }
    }
    fn close_button(&self, p: Rect) -> Rect {
        area(
            p.right - 49. * self.scale,
            p.top + 14. * self.scale,
            32. * self.scale,
            32. * self.scale,
        )
    }
    fn calc_face(&self, p: Rect) -> Rect {
        area(
            p.left + 22. * self.scale,
            p.top + 66. * self.scale,
            (p.width() - 44. * self.scale).max(1.),
            99. * self.scale,
        )
    }
    fn calc_key(&self, p: Rect, row: usize, column: usize) -> Rect {
        let s = self.scale;
        let width = ((p.width() - (44. + 3. * 8.) * s) / 4.).max(1.);
        area(
            p.left + 22. * s + column as f64 * (width + 8. * s),
            p.top + (179. + 60. * row as f64) * s,
            width,
            51. * s,
        )
    }
    pub(super) fn calculator_selected(&self) -> bool {
        self.right && self.selected == Some(6) && self.target
    }
    pub(super) fn open_calculator(&mut self) {
        self.selected = Some(6);
        self.pinned = true;
        self.target = true;
        self.last_over = Instant::now();
        self.dirty = true;
    }
    pub(super) fn close_calculator(&mut self) {
        if self.calculator_selected() {
            self.close();
        }
    }
    pub(super) fn calculator_key_at(&self, command: usize) -> Option<POINT> {
        let p = self
            .panel()
            .filter(|_| self.calculator_selected() && self.opened > 0.82)?;
        for (row, keys) in crate::calculator::KEYS.iter().enumerate() {
            if let Some(col) = keys.iter().position(|(_, id)| *id == command) {
                let r = self.calc_key(p, row, col);
                return Some(POINT {
                    x: ((r.left + r.right) * 0.5).round() as i32,
                    y: ((r.top + r.bottom) * 0.5).round() as i32,
                });
            }
        }
        None
    }
    fn calendar_selected(&self) -> bool {
        !self.right && self.selected == Some(CALENDAR) && self.target
    }

    fn calendar_unavailable(&mut self) {
        if self.calendar_selected() {
            self.close();
            self.selected = None;
            self.opened = 0.;
            self.velocity = 0.;
            self.calendar_fallback = true;
        }
    }

    fn close(&mut self) {
        self.forms.end_input();
        self.from_widget = false;
        if let Some(page) = self.page.as_mut() {
            page.close(self.right);
        }
        self.pinned = false;
        self.target = false;
        self.entered = None;
        self.last_over = Instant::now();
        self.dirty = true;
    }
    fn clip(&mut self) -> Result<()> {
        let local_pixels = |r| pixels(local(r, self.layer.bounds));
        let geometry = (local_pixels(self.anchor), self.panel().map(local_pixels));
        if self.last_clip == Some(geometry) {
            return Ok(());
        }
        let region = |a: RECT, diameter: f64| {
            let d = (diameter * self.scale).round() as i32;
            unsafe { CreateRoundRectRgn(a.left, a.top, a.right + 1, a.bottom + 1, d, d) }
        };
        unsafe {
            let hr = region(geometry.0, 56.);
            if hr.is_invalid() {
                return Err("侧栏圆角命中区域创建失败".into());
            }
            if let Some(p) = geometry.1 {
                let panel = region(p, if self.right { 52. } else { 56. });
                if panel.is_invalid() {
                    let _ = DeleteObject(hr.into());
                    return Err("侧栏详情区域创建失败".into());
                }
                let joined = CombineRgn(Some(hr), Some(hr), Some(panel), RGN_OR);
                let _ = DeleteObject(panel.into());
                if joined.0 == 0 {
                    let _ = DeleteObject(hr.into());
                    return Err("侧栏区域合并失败".into());
                }
            }
            if SetWindowRgn(self.layer.window.0, Some(hr), false) == 0 {
                let _ = DeleteObject(hr.into());
                return Err("侧栏命中区域更新失败".into());
            }
        }
        self.last_clip = Some(geometry);
        Ok(())
    }
    pub(super) fn step(
        &mut self,
        enabled: bool,
        auto: bool,
        front: Option<Rect>,
        cursor: POINT,
        work: Rect,
        theme: Theme,
        reduced: bool,
        now: Instant,
    ) -> Result<bool> {
        let (x, y) = (f64::from(cursor.x), f64::from(cursor.y));
        let covered = front.is_some_and(|r| overlaps(self.anchor, r));
        let at_edge = (if self.right {
            x >= work.right - 3. * self.scale && x < work.right
        } else {
            x >= work.left && x < work.left + 3. * self.scale
        }) && y >= self.anchor.top
            && y < self.anchor.bottom;
        if at_edge {
            let t = *self.edge.get_or_insert(now);
            if now.duration_since(t) >= Duration::from_millis(180) {
                self.until = Some(now + Duration::from_millis(1100));
            }
        } else {
            self.edge = None;
        }
        let over = self.anchor.contains(x, y) || self.panel().is_some_and(|p| p.contains(x, y));
        if over && self.until.is_some_and(|t| t >= now) {
            self.until = Some(now + Duration::from_millis(900));
        }
        if !covered {
            self.covered = None;
        }
        let hide = auto
            && !self.calendar_selected()
            && !self.placement.dragging()
            && covered
            && now.duration_since(*self.covered.get_or_insert(now)) >= Duration::from_millis(350)
            && self.until.is_none_or(|t| now > t);
        if !enabled || hide {
            if self.visible {
                self.layer.hide();
                self.visible = false;
                self.selected = None;
                self.opened = 0.;
                self.velocity = 0.;
                self.close();
                self.pressed = None;
                self.clip()?;
            }
            return Ok(false);
        }
        if !self.visible {
            self.visible = true;
            self.dirty = true;
        }
        let surface = self
            .panel()
            .filter(|p| p.contains(x, y))
            .unwrap_or(self.anchor);
        let (changed, glass_animating) = self.glass_motion.update(
            [
                surface.left as f32,
                surface.top as f32,
                surface.width() as f32,
                surface.height() as f32,
            ],
            [cursor.x as f32, cursor.y as f32],
            self.pressed.is_some(),
            !reduced,
            theme,
            now.saturating_duration_since(self.last_frame),
        );
        self.dirty |= changed;
        let slot = self.card_at(x, y).filter(|_| !self.placement.dragging());
        if let Some(i) = slot {
            if self.entered.is_none_or(|e| e.0 != i) {
                self.entered = Some((i, now));
                self.dirty = true;
            }
            if !self.pinned
                && self.entered.is_some_and(|(_, since)| {
                    let delay = if self.right {
                        210
                    } else if matches!(i, 0 | BATTERY) {
                        0
                    } else {
                        120
                    };
                    now.saturating_duration_since(since) >= Duration::from_millis(delay)
                })
            {
                if self.selected != Some(i) {
                    self.page_height = None;
                    self.both = false;
                    self.selected = Some(i);
                    self.dirty = true;
                }
                self.target = true;
            }
        } else if self.entered.take().is_some() {
            self.dirty = true;
        }
        if over {
            self.last_over = now;
        } else if !self.pinned
            && now.saturating_duration_since(self.last_over)
                >= Duration::from_millis(if self.right { 250 } else { 260 })
        {
            self.target = false;
        }
        let target = if self.target { 1. } else { 0. };
        let dt = now
            .saturating_duration_since(self.last_frame)
            .as_secs_f64()
            .min(0.1);
        self.last_frame = now;
        let weather_active = self.target
            && !self.right
            && self.selected == Some(1)
            && !reduced
            && !self.embedded_panel();
        if weather_active {
            self.dirty |= self.sky.advance(dt);
        } else if self.sky.time > 0. {
            self.sky.reset();
            self.dirty = true;
        }
        if self.opened != target || self.velocity != 0. {
            let error = self.opened - target;
            let momentum = self.velocity + 24. * error;
            let decay = (-24. * dt).exp();
            self.opened = (target + (error + momentum * dt) * decay).clamp(0., 1.);
            self.velocity = (self.velocity - 24. * momentum * dt) * decay;
            if reduced || (self.opened - target).abs() < 0.0005 && self.velocity.abs() < 0.01 {
                self.opened = target;
                self.velocity = 0.;
            }
            if self.opened == 0. && target == 0. {
                self.selected = None;
            }
            self.dirty = true;
        }
        let link = self.panel().and_then(|p| {
            self.selected.and_then(|i| {
                (0..self.items()[i].links.len()).find(|&j| self.link(p, j).contains(x, y))
            })
        });
        if self.hovered_link != link {
            self.hovered_link = link;
            self.dirty = true;
        }
        Ok(weather_active
            || glass_animating
            || self.opened != target
            || at_edge
            || slot.is_some() && !self.pinned && (slot != self.selected || !self.target))
    }
    pub(super) fn hit(&self, point: POINT) -> Option<usize> {
        let (x, y) = (point.x.into(), point.y.into());
        if !self.visible {
            return None;
        }
        if let Some(i) = self.card_at(x, y) {
            return Some(i);
        }
        let panel = self.panel()?;
        let i = self.selected?;
        if self.opened <= 0.82 {
            return None;
        }
        if self.close_button(panel).contains(x, y) {
            return Some(90);
        }
        // The WebView owns all content hits. Never dispatch an invisible
        // fallback command while its window is still warming up.
        if self.embedded_panel() {
            return None;
        }
        if self.right
            && let Some(command) = self.forms.hit(panel, self.scale, i, x, y)
        {
            return Some(command);
        }
        if self.calculator_selected() {
            if self.calc_face(panel).contains(x, y) {
                return Some(crate::calculator::OPEN);
            }
            for (row, keys) in crate::calculator::KEYS.iter().enumerate() {
                if let Some(col) =
                    (0..keys.len()).find(|&col| self.calc_key(panel, row, col).contains(x, y))
                {
                    return Some(keys[col].1);
                }
            }
        }
        (0..self.items()[i].links.len())
            .find(|&j| self.link(panel, j).contains(x, y))
            .map(|j| 100 + j)
    }
    pub(super) fn press(&mut self, point: POINT) {
        self.pressed = self.hit(point);
        self.dirty |= self.pressed.is_some();
    }
    pub(super) fn release(&mut self, point: POINT) -> Option<usize> {
        let pressed = self.pressed.take();
        self.dirty |= pressed.is_some();
        let hit = self.hit(point)?;
        if pressed != Some(hit) {
            return None;
        }
        if hit == 90 {
            self.close();
            return None;
        }
        if hit < self.items().len() {
            if self.pinned && self.selected == Some(hit) {
                self.close();
                return None;
            }
            self.forms.end_input();
            self.page_height = None;
            self.both = false;
            self.selected = Some(hit);
            self.pinned = true;
            self.target = true;
            self.last_over = Instant::now();
            self.dirty = true;
            return self
                .calculator_selected()
                .then_some(crate::calculator::OPEN);
        }
        if hit == crate::calculator::OPEN
            || (FIRST..=LAST).contains(&hit)
            || hit >= crate::calculator::FIRST_KEY
        {
            return Some(hit);
        }
        self.items()[self.selected?]
            .links
            .get(hit - 100)
            .map(|(_, cmd)| *cmd)
    }
    pub(super) fn draw(
        &self,
        gfx: &Graphics,
        glass: &GlassFrame<'_>,
        theme: Theme,
        data: &SidebarData,
        description: &str,
    ) -> Result<()> {
        self.draw_surface(
            gfx,
            glass,
            theme,
            data,
            description,
            self.embedded_panel(),
            true,
        )
    }

    fn draw_surface(
        &self,
        gfx: &Graphics,
        glass: &GlassFrame<'_>,
        theme: Theme,
        data: &SidebarData,
        description: &str,
        web_visible: bool,
        submit: bool,
    ) -> Result<()> {
        use windows::Win32::Graphics::Direct2D::D2D1_ELLIPSE;
        use windows_numerics::Vector2;
        let outer = local(self.anchor, self.layer.bounds);
        let s = self.scale;
        let panel = self.panel().map(|r| local(r, self.layer.bounds));
        let mut regions = vec![shape(outer, 28. * s, 0.45)];
        // The Wi-Fi capsule and the shelf's management button sit outside the selection lens.
        let has_lens =
            |&i: &usize| self.cards.contains(&i) && if self.right { i != MANAGE } else { i != 0 };
        let selected = self
            .entered
            .map(|(i, _)| i)
            .filter(has_lens)
            .or_else(|| self.selected.filter(has_lens));
        if let Some(i) = selected {
            let slot = local(self.slot(i), self.layer.bounds);
            let width = slot.width().min(72. * s);
            let height = slot.height().min(66. * s);
            let button = area(
                (slot.left + slot.right - width) * 0.5,
                (slot.top + slot.bottom - height) * 0.5,
                width,
                height,
            );
            regions.push(shape(button, 18. * s, 0.12).selected().flexible());
        }
        let panel_radius = if self.right { 26. } else { 28. } * s;
        if let Some(r) = panel {
            regions.push(shape(r, panel_radius, 0.45).with_opacity(self.opened as f32));
        }
        gfx.draw_glass_layer(&self.layer.frame, glass, &regions)?;
        let fill =
            |r: Rect, radius: f64, b: &windows::Win32::Graphics::Direct2D::ID2D1SolidColorBrush| unsafe {
                gfx.d2d.FillRoundedRectangle(
                    &D2D1_ROUNDED_RECT {
                        rect: bounds(r),
                        radiusX: radius as f32,
                        radiusY: radius as f32,
                    },
                    b,
                )
            };
        let light = theme == Theme::Sky;
        self.icons.set_light(light);
        if !web_visible
            && !self.right
            && self.selected == Some(1)
            && self.opened > 0.82
            && let Some(p) = panel
        {
            gfx.paint_overlay(&self.layer.frame, || {
                self.sky.paint(gfx, p, s, data.weather_tile.as_ref())
            })?;
        }
        let (ink, secondary) = lettering(theme);
        let highlight = if theme == Theme::Sky {
            [0.96, 0.99, 1.]
        } else {
            [0.37, 0.44, 0.63]
        };
        let accent = if theme == Theme::Sky {
            [0.075, 0.37, 0.49]
        } else {
            [0.64, 0.82, 0.97]
        };
        gfx.paint_panel_ink(&self.layer.frame, theme, s as f32, || {
            let fg = gfx.brush(color(ink, 1.))?;
            let soft = gfx.brush(color(ink, 0.84))?;
            let tinted = gfx.brush(color(accent, 1.))?;
            let active = gfx.brush(color(highlight, 0.46))?;
            let row = gfx.brush(color(highlight, 0.22))?;
            let hint = gfx.brush(color(secondary, 0.95))?;
            let mark = gfx.brush(color(
                if light {
                    [0.09, 0.41, 0.87]
                } else {
                    [0.773, 0.894, 1.]
                },
                1.,
            ))?;
            let center = ((outer.left + outer.right) / 2.) as f32;
            gfx.position_grip(
                center,
                (outer.top + if self.right { 10. } else { 8. } * s) as f32,
                s as f32,
                theme,
            )?;
            for &i in &self.cards {
                let item = &self.items()[i];
                let r = local(self.slot(i), self.layer.bounds);
                let cx = (r.left + r.right) / 2.;
                let cy = (r.top + r.bottom) / 2.;
                if self.right && i == MANAGE {
                    let rule = gfx.brush(color(ink, 0.14))?;
                    fill(area(r.left + 6. * s, r.top - 6. * s, 40. * s, s), 0., &rule);
                    let focused =
                        self.selected == Some(i) || self.entered.map(|entry| entry.0) == Some(i);
                    gfx.text(
                        item.title,
                        w!("Microsoft YaHei UI"),
                        (11. * s) as f32,
                        bounds(r),
                        if focused { &fg } else { &hint },
                    )?;
                    continue;
                }
                if self.selected == Some(i) && has_lens(&i) {
                    fill(
                        area(r.left + 2. * s, r.top + 24. * s, 3. * s, 18. * s),
                        2. * s,
                        &mark,
                    );
                }
                if i == 0 {
                    let dial_y = r.top + if self.right { 24. } else { 35. } * s;
                    self.icons
                        .dial(self.right, [cx as f32, dial_y as f32], s as f32);
                    if self.right {
                        let fraction = data.quota.trim_end_matches('%').parse::<f64>().ok();
                        if let Some(fraction) = fraction.filter(|p| *p > 0.) {
                            let progress = gfx.brush(color(
                                if theme == Theme::Sky {
                                    [0.278, 0.498, 0.682]
                                } else {
                                    [0.757, 0.898, 1.]
                                },
                                1.,
                            ))?;
                            // M10 40A21 21 0 1 1 42 40 in the source shelf's 52 unit view box.
                            let unit = 54. / 52. * s;
                            let offset = (21_f64.powi(2) - 16_f64.powi(2)).sqrt();
                            let start = offset.atan2(-16.);
                            let sweep = std::f64::consts::TAU - start + offset.atan2(16.);
                            let steps = fraction.min(100.).ceil() as usize;
                            for k in 0..=steps {
                                let angle = start + sweep * (k as f64).min(fraction) / 100.;
                                let point = Vector2 {
                                    X: (cx + 21. * angle.cos() * unit) as f32,
                                    Y: (dial_y + (14. - offset + 21. * angle.sin()) * unit) as f32,
                                };
                                unsafe {
                                    gfx.d2d.FillEllipse(
                                        &D2D1_ELLIPSE {
                                            point,
                                            radiusX: (1.5 * unit) as f32,
                                            radiusY: (1.5 * unit) as f32,
                                        },
                                        &progress,
                                    );
                                }
                            }
                        }
                        gfx.text(
                            &data.quota,
                            w!("Segoe UI"),
                            (13. * s) as f32,
                            bounds(area(r.left, r.top - 3. * s, r.width(), 48. * s)),
                            if fraction.is_some() { &fg } else { &hint },
                        )?;
                        gfx.text(
                            item.title,
                            w!("Microsoft YaHei UI"),
                            (10. * s) as f32,
                            bounds(area(r.left, r.top + 50. * s, r.width(), 16. * s)),
                            &fg,
                        )?;
                    } else {
                        let center = r.top + 36. * s;
                        if !self
                            .icons
                            .draw(false, 0, [cx as f32, center as f32], (26. * s) as f32)
                        {
                            gfx.text(
                                &item.icon.to_string(),
                                w!("Segoe Fluent Icons"),
                                (18. * s) as f32,
                                bounds(area(r.left, center - 14. * s, r.width(), 27. * s)),
                                &fg,
                            )?;
                        }
                    }
                    continue;
                }
                let detail = data.caption(self.right, i);
                let icon_y = cy - if detail.is_empty() { 8. } else { 15. } * s;
                if !self
                    .icons
                    .draw(self.right, i, [cx as f32, icon_y as f32], (26. * s) as f32)
                {
                    gfx.text(
                        &item.icon.to_string(),
                        w!("Segoe Fluent Icons"),
                        (24. * s) as f32,
                        bounds(area(r.left, icon_y - 13. * s, r.width(), 26. * s)),
                        &fg,
                    )?;
                }
                gfx.text(
                    item.title,
                    w!("Microsoft YaHei UI"),
                    (11.5 * s) as f32,
                    bounds(area(r.left, icon_y + 13. * s, r.width(), 16. * s)),
                    &fg,
                )?;
                if !detail.is_empty() {
                    gfx.text(
                        &detail,
                        w!("Microsoft YaHei UI"),
                        (10.5 * s) as f32,
                        bounds(area(r.left, icon_y + 29. * s, r.width(), 14. * s)),
                        &hint,
                    )?;
                }
            }
            if !self.right {
                gfx.text(
                    &data.charge,
                    w!("Microsoft YaHei UI"),
                    (11. * s) as f32,
                    bounds(area(
                        outer.left,
                        local(self.slot(BATTERY), self.layer.bounds).top,
                        outer.width(),
                        20. * s,
                    )),
                    &soft,
                )?;
            }
            if submit
                && web_visible
                && self.target
                && self.opened > 0.94
                && !self.page.as_ref().is_some_and(|page| page.shown)
                && let (Some(p), Some(i)) = (panel, self.selected)
            {
                let label = self.items()[i].title;
                gfx.text(
                    label,
                    w!("Microsoft YaHei UI"),
                    (17. * s) as f32,
                    bounds(p),
                    &hint,
                )?;
                gfx.text(
                    "×",
                    w!("Segoe UI Light"),
                    (20. * s) as f32,
                    bounds(self.close_button(p)),
                    &soft,
                )?;
            }
            if let (Some(p), Some(i)) = (panel, self.selected)
                && self.opened > 0.82
                && !web_visible
            {
                fill(self.close_button(p), 16. * s, &row);
                self.details(gfx, theme, p, i, data, description)?;
                if self.calculator_selected() {
                    let view = &data.calculator;
                    let face = self.calc_face(p);
                    fill(face, 16. * s, &row);
                    let char_width = 9.65 * s;
                    let room = ((face.width() - 24. * s) / char_width).floor().max(1.) as usize;
                    let tail = if view.editing {
                        view.caret
                    } else {
                        view.expression.chars().count()
                    };
                    let first = tail.saturating_sub(room.saturating_sub(1));
                    let expr: String = view.expression.chars().skip(first).take(room).collect();
                    let left = face.left + 12. * s;
                    let y = face.top + 10. * s;
                    if let Some((a, b)) = view.selection {
                        let start = a.saturating_sub(first).min(room);
                        let end = b.saturating_sub(first).min(room);
                        if start < end {
                            fill(
                                area(
                                    left + start as f64 * char_width,
                                    y,
                                    (end - start) as f64 * char_width,
                                    24. * s,
                                ),
                                2. * s,
                                &active,
                            );
                        }
                    }
                    gfx.aligned_text(
                        &expr,
                        w!("Consolas"),
                        (16. * s) as f32,
                        bounds(area(left, y, face.width() - 24. * s, 24. * s)),
                        &fg,
                        DWRITE_TEXT_ALIGNMENT_LEADING,
                    )?;
                    if view.editing {
                        fill(
                            area(
                                left + view.caret.saturating_sub(first).min(room) as f64
                                    * char_width,
                                y + 1. * s,
                                1.2 * s,
                                22. * s,
                            ),
                            0.,
                            &tinted,
                        );
                    }
                    let warning = gfx.brush(color(
                        if theme == Theme::Sky {
                            [0.59, 0.17, 0.20]
                        } else {
                            [1., 0.69, 0.65]
                        },
                        1.,
                    ))?;
                    let result_size = if view.error {
                        17.
                    } else if view.result.len() > 15 {
                        23.
                    } else {
                        31.
                    };
                    gfx.aligned_text(
                        &view.result,
                        w!("Microsoft YaHei UI"),
                        (result_size * s) as f32,
                        bounds(area(left, y + 30. * s, face.width() - 24. * s, 48. * s)),
                        if view.error { &warning } else { &fg },
                        DWRITE_TEXT_ALIGNMENT_TRAILING,
                    )?;
                    let primary = if light {
                        [0.075, 0.396, 0.812]
                    } else {
                        [0.149, 0.412, 0.784]
                    };
                    let equals = gfx.brush(color(primary, 1.))?;
                    let pressed = gfx.brush(color(primary.map(|v| v * 0.82), 1.))?;
                    let on_primary = gfx.brush(color([1.; 3], 1.))?;
                    let operator = gfx.brush(color(accent, 0.14))?;
                    for (j, keys) in crate::calculator::KEYS.iter().enumerate() {
                        for (k, (label, id)) in keys.iter().enumerate() {
                            let key = self.calc_key(p, j, k);
                            let (base, text) = if self.pressed == Some(*id) {
                                (&pressed, &on_primary)
                            } else if *id == crate::calculator::LAST_KEY {
                                (&equals, &on_primary)
                            } else if k == 3 || *label == "+" {
                                (&operator, &fg)
                            } else {
                                (&row, &fg)
                            };
                            fill(key, 13. * s, base);
                            gfx.text(
                                label,
                                w!("Microsoft YaHei UI"),
                                (if j == 0 { 16. } else { 18. } * s) as f32,
                                bounds(key),
                                text,
                            )?;
                        }
                    }
                }
                for (j, &(label, command)) in self.items()[i].links.iter().enumerate() {
                    let r = local(self.link(self.panel().unwrap(), j), self.layer.bounds);
                    fill(
                        r,
                        10. * s,
                        if self.hovered_link == Some(j) {
                            &active
                        } else {
                            &row
                        },
                    );
                    if matches!(command, PREVIOUS | PLAY | NEXT) {
                        let symbol = match command {
                            PREVIOUS => "previous",
                            NEXT => "next",
                            _ if data.music_status == "播放中" => "pause",
                            _ => "play",
                        };
                        if self.icons.control_with_state(
                            symbol,
                            [
                                ((r.left + r.right) * 0.5) as f32,
                                ((r.top + r.bottom) * 0.5) as f32,
                            ],
                            (18. * s) as f32,
                            data.media_available[command - PREVIOUS],
                        ) {
                            continue;
                        }
                    }
                    let label = match (command, data.focus_state()) {
                        (island::FOCUS_TOGGLE, Some(state)) => state.toggle(),
                        (island::FOCUS_RESET, Some(state)) => state.reset(),
                        _ => label,
                    };
                    if r.width() < 180. * s {
                        gfx.text(
                            label,
                            w!("Microsoft YaHei UI"),
                            (12. * s) as f32,
                            bounds(r),
                            &fg,
                        )?;
                        continue;
                    }
                    gfx.aligned_text(
                        label,
                        w!("Microsoft YaHei UI"),
                        (13. * s) as f32,
                        bounds(area(
                            r.left + 12. * s,
                            r.top,
                            r.width() - 32. * s,
                            r.height(),
                        )),
                        &fg,
                        DWRITE_TEXT_ALIGNMENT_LEADING,
                    )?;
                    gfx.text(
                        "›",
                        w!("Segoe UI"),
                        (19. * s) as f32,
                        bounds(area(r.right - 28. * s, r.top, 22. * s, r.height())),
                        &soft,
                    )?;
                }
            }
            Ok(())
        })?;
        if !submit {
            return Ok(());
        }
        gfx.flip(&self.layer.surface, &self.layer.frame, 0)?;
        let name = self
            .selected
            .map(|i| {
                format!(
                    "PrismGlass {}侧栏 · {} · {}",
                    if self.right { "右" } else { "左" },
                    self.items()[i].title,
                    description
                )
            })
            .unwrap_or_else(|| format!("PrismGlass {}侧栏", if self.right { "右" } else { "左" }));
        let title: Vec<_> = name.encode_utf16().chain([0]).collect();
        let _ = unsafe { SetWindowTextW(self.layer.window.0, PCWSTR(title.as_ptr())) };
        self.layer.show()
    }
    pub(super) fn selected(&self) -> Option<(bool, usize)> {
        self.selected.map(|i| (self.right, i))
    }
}

impl Screen {
    pub(super) fn take_calendar_fallback(&mut self) -> bool {
        std::mem::take(&mut self.rails[0].calendar_fallback)
    }

    pub(super) fn side_frame(
        &mut self,
        gfx: &Graphics,
        theme: Theme,
        states: [bool; 4],
        front: Option<Rect>,
        cursor: POINT,
        stage: Option<Rect>,
        data: &SidebarData,
        reduced: bool,
        now: Instant,
    ) -> Result<bool> {
        let mut anim = false;
        let work = to_rect(self.display.work);
        for i in 0..self.rails.len() {
            let r = &mut self.rails[i];
            r.has_forecast = data
                .weather_tile
                .as_ref()
                .is_some_and(|w| w.ready && w.temperature.is_some());
            r.update_order(&data.cards.sides[i]);
            if r.calendar_selected() && (!states[i] || r.cards.is_empty() || r.web_root.is_none()) {
                r.calendar_unavailable();
            }
            r.position(work, &self.settings, self.dock.bounds, stage)?;
            anim |= r.step(
                (states[i] && !r.cards.is_empty()) || r.from_widget,
                states[i + 2],
                front,
                cursor,
                work,
                theme,
                reduced,
                now,
            )?;
            if !r.visible {
                continue;
            }
            if r.right {
                r.forms.sync(data);
            }
            r.sync_page(data, theme, reduced, now);
            let description = data.detail(r.selected());
            if r.stamp != description {
                r.stamp = description.clone();
                r.dirty = true;
            }
            if r.data_revision != data.revision {
                r.data_revision = data.revision;
                r.dirty = true;
            }
            if r.calculator_selected() && r.last_calculator.as_ref() != Some(&data.calculator) {
                r.last_calculator = Some(data.calculator.clone());
                r.dirty = true;
            }
            if r.right && r.quota != data.quota {
                r.quota.clone_from(&data.quota);
                r.dirty = true;
            }
            if r.dirty {
                r.dirty = false;
                r.clip()?;
                let r = &self.rails[i];
                let mut glass = self.window_glass(r.layer.bounds, theme);
                glass.motion = r.glass_motion.input;
                r.draw(gfx, &glass, theme, data, &description)?;
            }
        }
        Ok(anim)
    }
}

impl Host<'_> {
    pub(super) fn show_calendar_card(&mut self) -> Result<()> {
        self.tools.show_widget(
            self.owner.0, &self.data_root, self.theme, self.reduced,
            prismglass_widgets::WidgetKind::Calendar,
        )
    }

    pub(super) fn open_calendar(&mut self, index: usize) -> Result<()> {
        let Some(screen) = self.screens.get_mut(index) else { return self.show_calendar_card() };
        let rail = &mut screen.rails[0];
        if !self.appearance.sides(&screen.display.id)[0]
            || self.side_data.cards.sides[0].is_empty() || rail.web_root.is_none()
        {
            return self.show_calendar_card();
        }
        if !rail.calendar_selected() {
            rail.page_height = None;
            rail.both = false;
            rail.selected = Some(CALENDAR);
        }
        let now = Instant::now();
        rail.pinned = true;
        rail.target = true;
        rail.last_over = now;
        rail.until = Some(now + Duration::from_millis(1800));
        rail.dirty = true;
        self.timer.schedule(self.owner.0, INPUT_WAKE_MS)
    }

    pub(super) fn open_widget_rail(
        &mut self,
        index: usize,
        kind: prismglass_widgets::WidgetKind,
    ) -> Result<()> {
        use prismglass_widgets::WidgetKind::*;
        let card = match kind {
            Calendar => return self.open_calendar(index),
            Weather => 1,
            Music => 2,
            Focus => 3,
            Folders => 4,
            System => 5,
            Tools => 6,
            Battery => BATTERY,
            _ => return Ok(()),
        };
        let screen = self.screens.get_mut(index).ok_or("未找到组件所在的屏幕")?;
        let rail = &mut screen.rails[0];
        rail.from_widget = true;
        rail.page_height = None;
        rail.both = false;
        rail.selected = Some(card);
        rail.pinned = true;
        rail.target = true;
        rail.last_over = Instant::now();
        rail.until = Some(rail.last_over + Duration::from_millis(1800));
        rail.dirty = true;
        Ok(())
    }
}

#[derive(Default)]
pub(super) struct SidebarData {
    pub(super) sample: bool,
    config: serde_json::Value,
    text_scale: u64,
    locked: bool,
    network_payload: serde_json::Value,
    charging: bool,
    remaining_charge: Option<u32>,
    received: u64,
    sent: u64,
    network_sample: Option<(Instant, [u64; 2])>,
    pub(super) song: String,
    pub(super) artist: String,
    cards: CardOrder,
    pub(super) calculator: crate::calculator::View,
    revision: u64,
    remaining: Option<u64>,
    pub(super) weather: String,
    pub(super) weather_brief: String,
    pub(super) weather_meta: String,
    weather_tile: Option<prismglass_widgets::WeatherTile>,
    pub(super) music: String,
    pub(super) music_status: String,
    pub(super) media_available: [bool; 3],
    network_details: Vec<String>,
    cpu: Option<u32>,
    ram: Option<u32>,
    cpu_sample: Option<[u64; 3]>,
    pub(super) battery: String,
    pub(super) memory: String,
    network: String,
    charge: String,
    temperature: String,
    focus: String,
    personal: Option<prismglass_widgets::SidebarSummary>,
    personal_due: Option<Instant>,
    personal_stamps: [Option<std::time::SystemTime>; 2],
    pub(super) quota: String,
    pub(super) quota_info: String,
}
impl SidebarData {
    fn caption(&self, right: bool, i: usize) -> String {
        match (right, i) {
            (false, 1) => self.temperature.clone(),
            (false, 2) => if self.music_status.is_empty() {
                "待播放"
            } else {
                "当前曲目"
            }
            .into(),
            (false, 3) => self.focus.clone(),
            (false, 5) => self.cpu.map_or_else(|| "—".into(), |v| format!("{v}%")),
            (true, 1) => "应用 / 文件".into(),
            (true, 2) => if self.personal.as_ref().is_some_and(|p| !p.note.is_empty()) {
                "已记录"
            } else {
                "空白便笺"
            }
            .into(),
            (true, 3) => self.personal.as_ref().map_or_else(String::new, |p| {
                if p.open_tasks == 0 {
                    "暂无待办".into()
                } else {
                    format!("{} 项待办", p.open_tasks)
                }
            }),
            (true, 4) => self.countdown(),
            (true, 5) => self
                .personal
                .as_ref()
                .filter(|p| !p.links.is_empty())
                .map_or_else(|| "未添加".into(), |p| format!("{} 个网址", p.links.len())),
            (true, 6) => "四则运算".into(),
            _ => String::new(),
        }
    }
    fn countdown(&self) -> String {
        let Some((_, value)) = self
            .personal
            .as_ref()
            .and_then(|p| p.date.as_deref())
            .and_then(|v| v.rsplit_once("  "))
        else {
            return "设置日期".into();
        };
        let now = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
        let Some(today) =
            chrono::NaiveDate::from_ymd_opt(now.wYear.into(), now.wMonth.into(), now.wDay.into())
        else {
            return "设置日期".into();
        };
        let Ok(target) = chrono::NaiveDate::parse_from_str(value, "%Y-%m-%d") else {
            return "设置日期".into();
        };
        match (target - today).num_days() {
            0 => "就是今天".into(),
            n if n > 0 => format!("{n} 天后"),
            n => format!("{} 天前", -n),
        }
    }
    fn detail(&self, selected: Option<(bool, usize)>) -> String {
        match selected {
            Some((false, 0 | BATTERY)) => format!("{}  ·  {}", self.network, self.battery),
            Some((false, 1)) => self.weather.clone(),
            Some((false, 2)) => self.music.clone(),
            Some((false, 3)) => "专注计时与休息".into(),
            Some((false, 4)) => "文件、驱动器与常用目录".into(),
            Some((false, 5)) => self.memory.clone(),
            Some((false, 6)) => "截图、标注、显示器和本机工具".into(),
            Some((false, 7)) => self
                .personal
                .as_ref()
                .map_or_else(|| "桌面生态瓶".into(), |p| p.garden.clone()),
            Some((true, 0)) => self.quota_info.clone(),
            Some((true, 1)) => "应用、文件与驱动器".into(),
            Some((true, 2)) => self
                .personal
                .as_ref()
                .map(|p| &p.note)
                .filter(|s| !s.is_empty())
                .cloned()
                .unwrap_or_else(|| "写下第一条随手记".into()),
            Some((true, 3)) => self
                .personal
                .as_ref()
                .filter(|p| !p.tasks.is_empty())
                .map(|p| p.tasks.join("\n"))
                .unwrap_or_else(|| "暂无待办".into()),
            Some((true, 4)) => self
                .personal
                .as_ref()
                .and_then(|p| p.date.clone())
                .unwrap_or_else(|| "设置目标日期".into()),
            Some((true, 5)) => self
                .personal
                .as_ref()
                .filter(|p| !p.links.is_empty())
                .map(|p| p.links.join("\n"))
                .unwrap_or_else(|| "尚未收藏链接".into()),
            Some((true, 6)) => format!(
                "{} = {}",
                self.calculator.expression, self.calculator.result
            ),
            Some((true, 7)) => "当前显示器".into(),
            _ => String::new(),
        }
    }
    pub(super) fn refresh(&mut self, root: &std::path::Path) {
        if let Ok(bytes) = std::fs::read(root.join("appearance.json"))
            && bytes.len() <= 1_048_576
            && let Ok(settings) = serde_json::from_slice(&bytes)
        {
            self.cards = CardOrder::from_settings(&settings);
            self.config = settings;
        }
        self.locked = self.config["layoutLocked"] == true;
        self.text_scale = self.config["textScale"]
            .as_u64()
            .unwrap_or(100)
            .clamp(90, 130);
        if self.sample {
            // Public data for the opt-in physical composition fixture. Never
            // read the current network name or application media in this mode.
            self.charge = "电量 96%".into();
            self.battery = "电池 96%  ·  已接通电源".into();
            self.network = "Wi-Fi 已连接".into();
            self.network_payload = serde_json::json!({
                "connected":true, "wifi":true, "name":"Wi-Fi", "speed":300,
                "receive":300, "transmit":300, "signal":80
            });
            self.cpu = Some(11);
            self.ram = Some(46);
            self.temperature = "—".into();
            self.poll_personal(root, Instant::now());
            self.update_time();
            return;
        }
        let previous = (
            self.charge.clone(),
            self.temperature.clone(),
            self.personal.as_ref().map(|p| p.open_tasks),
        );
        use windows::Win32::System::{
            Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS},
            SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX},
        };
        let mut power = SYSTEM_POWER_STATUS::default();
        let has_power = unsafe { GetSystemPowerStatus(&mut power) }.is_ok()
            && power.BatteryFlag & 128 == 0
            && power.BatteryLifePercent <= 100;
        self.battery = if has_power {
            format!(
                "电池 {}%  ·  {}",
                power.BatteryLifePercent,
                if power.ACLineStatus == 1 {
                    "已接通电源"
                } else {
                    "使用电池"
                }
            )
        } else {
            "电池状态不可用".into()
        };
        self.charging = has_power && power.BatteryFlag & 8 != 0;
        self.remaining_charge =
            (has_power && power.BatteryLifeTime != u32::MAX).then_some(power.BatteryLifeTime);
        self.charge = if has_power {
            format!("电量 {}%", power.BatteryLifePercent)
        } else {
            "电量 —".into()
        };
        self.network_details.clear();
        if let Some(sample) = levels::network_bytes() {
            let now = Instant::now();
            if let Some((old, bytes)) = self.network_sample.replace((now, sample)) {
                let elapsed = now.saturating_duration_since(old).as_secs_f64().max(0.1);
                self.received = (sample[0].saturating_sub(bytes[0]) as f64 / elapsed) as u64;
                self.sent = (sample[1].saturating_sub(bytes[1]) as f64 / elapsed) as u64;
            }
        }
        self.network_payload = serde_json::json!({"connected":false});
        self.network =
            windows::Networking::Connectivity::NetworkInformation::GetInternetConnectionProfile()
                .map(|p| {
                    let wireless = p.IsWlanConnectionProfile().unwrap_or(false);
                    self.network_payload=serde_json::json!({"connected":true,"wifi":wireless,
                        "name":p.ProfileName().map(|v|v.to_string()).unwrap_or_else(|_|if wireless {"Wi-Fi"}else{"以太网"}.into())});
                    self.network_details.push(format!("连接类型     {}", if wireless { "Wi-Fi" } else { "有线或虚拟网络" }));
                    if let Ok(adapter) = p.NetworkAdapter()
                        && let (Ok(rx), Ok(tx)) = (adapter.InboundMaxBitsPerSecond(), adapter.OutboundMaxBitsPerSecond()) {
                        self.network_details.push(format!("链路速度     ↓ {} Mbps   ↑ {} Mbps", rx / 1_000_000, tx / 1_000_000));
                        self.network_payload["speed"]=(rx.max(tx)/1_000_000).into();
                        self.network_payload["receive"]=(rx/1_000_000).into();
                        self.network_payload["transmit"]=(tx/1_000_000).into();
                    }
                    if let Ok(signal) = p.GetSignalBars().and_then(|bars| bars.Value()) {
                        self.network_details.push(format!("信号质量     {signal} / 5"));
                        self.network_payload["signal"]=(signal as u32*20).into();
                    }
                    if wireless {
                        "Wi-Fi 已连接"
                    } else {
                        "网络已连接"
                    }
                })
                .unwrap_or("未取得网络连接状态")
                .into();
        self.poll_personal(root, Instant::now());
        self.update_time();
        let mut ram = MEMORYSTATUSEX {
            dwLength: size_of::<MEMORYSTATUSEX>() as u32,
            ..Default::default()
        };
        self.ram = None;
        let mut times = [windows::Win32::Foundation::FILETIME::default(); 3];
        if unsafe {
            windows::Win32::System::Threading::GetSystemTimes(
                Some(&mut times[0]),
                Some(&mut times[1]),
                Some(&mut times[2]),
            )
        }
        .is_ok()
        {
            let sample =
                times.map(|v| u64::from(v.dwHighDateTime) << 32 | u64::from(v.dwLowDateTime));
            if let Some(previous) = self.cpu_sample.replace(sample) {
                let total =
                    sample[1].saturating_sub(previous[1]) + sample[2].saturating_sub(previous[2]);
                if total > 0 {
                    let busy = total.saturating_sub(sample[0].saturating_sub(previous[0]));
                    self.cpu = Some(((busy * 100 + total / 2) / total).min(100) as u32);
                }
            }
        }
        self.memory = if unsafe { GlobalMemoryStatusEx(&mut ram) }.is_ok() {
            self.ram = Some(ram.dwMemoryLoad);
            format!(
                "内存占用 {}%  ·  可用 {:.1} GB",
                ram.dwMemoryLoad,
                ram.ullAvailPhys as f64 / 1073741824.
            )
        } else {
            "内存状态不可用".into()
        };
        self.weather_tile = crate::weather::cached_widget_weather(root)
            .ok()
            .and_then(|(_, w)| w);
        self.weather = self
            .weather_tile
            .as_ref()
            .map(|w| {
                let temp = w
                    .temperature
                    .map_or_else(String::new, |x| format!("{x:.0}°  "));
                self.temperature = temp.trim_end().into();
                self.weather_meta = if w.source.is_empty() {
                    w.timed_status()
                } else {
                    format!("{} · {}", w.source, w.timed_status())
                };
                self.weather_brief = if (w.ready || w.expired) && w.temperature.is_some() {
                    let city = w.city.split(" · ").next().unwrap_or("天气");
                    let prefix = if w.expired { "上次 · " } else { "" };
                    format!("{prefix}{city}  {}", self.temperature)
                } else {
                    String::new()
                };
                format!("{}  ·  {temp}{}  ·  {}", w.city, w.condition, w.status)
            })
            .unwrap_or_else(|| {
                self.temperature = "—".into();
                self.weather_brief.clear();
                self.weather_meta.clear();
                "选择城市后显示当地天气".into()
            });
        if previous
            != (
                self.charge.clone(),
                self.temperature.clone(),
                self.personal.as_ref().map(|p| p.open_tasks),
            )
        {
            self.revision = self.revision.wrapping_add(1);
        }
    }
    pub(super) fn focus_state(&self) -> Option<island::FocusState> {
        Some(island::FocusState::new(
            &self.personal.as_ref()?.focus,
            self.remaining?,
        ))
    }

    pub(super) fn personal_changed(&mut self) {
        self.personal_due = Some(Instant::now() + Duration::from_millis(70));
    }

    pub(super) fn poll_personal(&mut self, root: &std::path::Path, now: Instant) {
        if self.personal_due.is_some_and(|due| now < due) {
            return;
        }
        self.personal_due = Some(now + Duration::from_millis(750));
        let folder = root.join("widgets");
        let stamps = ["widgets.json", "随手记.txt"].map(|name| {
            std::fs::metadata(folder.join(name))
                .and_then(|f| f.modified())
                .ok()
        });
        if self.personal.is_some() && stamps == self.personal_stamps {
            return;
        }
        if let Ok(next) = prismglass_widgets::sidebar_summary(&folder) {
            self.personal = Some(next);
            self.personal_stamps = stamps;
            self.revision = self.revision.wrapping_add(1);
        }
    }

    pub(super) fn update_time(&mut self) {
        if let Some(p) = &self.personal {
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_millis() as u64;
            let seconds = p.focus.remaining_ms(now).div_ceil(1000);
            if self.remaining != Some(seconds) {
                self.remaining = Some(seconds);
                self.focus = format!("{:02}:{:02}", seconds / 60, seconds % 60);
                self.revision = self.revision.wrapping_add(1);
            }
        }
    }
}
