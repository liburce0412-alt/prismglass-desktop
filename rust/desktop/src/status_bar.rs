use std::{
    borrow::Cow,
    sync::atomic::{AtomicBool, Ordering},
    thread,
    time::{Duration, Instant},
};

use windows::{
    Win32::{
        Foundation::HWND,
        System::{
            Com::{
                CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx,
                CoUninitialize,
            },
            SystemInformation::GetLocalTime,
        },
        UI::{
            Accessibility::{
                CUIAutomation8, IUIAutomation2, IUIAutomationInvokePattern, TreeScope_Descendants,
                UIA_InvokePatternId,
            },
            Shell::ShellExecuteW,
            WindowsAndMessaging::*,
        },
    },
    core::{PCWSTR, w},
};

use crate::{
    Result,
    dock::Rect,
    island::{Panel, PanelMode, Visual},
};

pub const FIRST: usize = 540;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(usize)]
pub enum Action {
    Workbench = FIRST,
    Theme,
    Motion,
    Refresh,
    Tasks,
    Tray,
    Bluetooth,
    Settings,
    Calendar,
    Collapse,
    Expand,
    Disk,
    Exit,
}

impl Action {
    const ALL: [Self; 13] = [
        Self::Workbench,
        Self::Theme,
        Self::Motion,
        Self::Refresh,
        Self::Tasks,
        Self::Tray,
        Self::Bluetooth,
        Self::Settings,
        Self::Calendar,
        Self::Collapse,
        Self::Expand,
        Self::Disk,
        Self::Exit,
    ];
    pub const LAST: usize = Self::Exit as usize;

    pub fn from_command(command: usize) -> Option<Self> {
        Self::ALL.get(command.checked_sub(FIRST)?).copied()
    }

    pub fn label(self) -> PCWSTR {
        match self {
            Self::Workbench => w!("工作台 · 应用中心…"),
            Self::Theme => w!("切换 Sky / Astro 主题"),
            Self::Motion => w!("暂停或继续动效"),
            Self::Refresh => w!("刷新壁纸玻璃采样"),
            Self::Tasks => w!("Windows 任务视图"),
            Self::Tray => w!("打开系统托盘"),
            Self::Bluetooth => w!("Windows 蓝牙设置…"),
            Self::Settings => w!("PrismGlass 设置…"),
            Self::Calendar => w!("日期与日历…"),
            Self::Collapse => w!("收成灵动岛"),
            Self::Expand => w!("展开媒体与提醒"),
            Self::Disk => w!("打开系统盘"),
            Self::Exit => w!("退出美化"),
        }
    }

    pub fn icon(self, paused: bool) -> Option<&'static str> {
        Some(match self {
            Self::Workbench => "welcome",
            Self::Theme => "appearance",
            Self::Motion if paused => "play",
            Self::Motion => "pause",
            Self::Refresh => "updates",
            Self::Tasks => "taskview",
            Self::Tray => "tray",
            Self::Bluetooth => "bluetooth",
            Self::Settings => "settings",
            Self::Exit => "exit",
            _ => return None,
        })
    }

    pub fn glyph(self) -> &'static str {
        match self {
            Self::Refresh => "\u{e72c}",
            Self::Tasks => "\u{e7c4}",
            Self::Tray | Self::Collapse => "\u{e70e}",
            Self::Bluetooth => "\u{e702}",
            Self::Settings => "\u{e713}",
            Self::Expand => "\u{e70d}",
            Self::Exit => "\u{f3b1}",
            Self::Motion => "\u{e769}",
            Self::Theme => "\u{e706}",
            Self::Calendar => "\u{e787}",
            Self::Workbench | Self::Disk => "",
        }
    }
}

#[derive(Clone, Copy)]
pub struct Button {
    pub action: Action,
    pub bounds: Rect,
}

pub struct Layout {
    pub buttons: Vec<Button>,
}

impl Layout {
    pub fn for_panel(panel: &Panel, scale: f64) -> Self {
        Self::new(panel.region, scale, panel.center_clock)
    }

    fn new(region: Rect, scale: f64, center_clock: bool) -> Self {
        use Action::*;
        let width = region.width() / scale;
        let viewport = region.width() + 8.;
        let compact = viewport <= 850.;
        let narrow = viewport <= 700.;
        let gap = if compact { 3. / scale } else { 9. };
        let icon = (18. + 14. / scale).max(30.);
        let middle = width / 2.;
        let height = region.height().min(crate::island::BAR_HEIGHT * scale);
        let mut buttons = Vec::with_capacity(Action::ALL.len());
        let mut push = |action, start: f64, end: f64| {
            let inset = if action == Collapse {
                0.
            } else {
                (height * 0.5 - 16. * scale).max(0.)
            };
            buttons.push(Button {
                action,
                bounds: Rect {
                    left: region.left + start * scale,
                    top: region.top + inset,
                    right: region.left + end * scale,
                    bottom: region.top + height - inset,
                },
            })
        };

        // Keep the CSS gaps and breakpoints. During contraction the center
        // must still have a drag target after laying out the edge controls.
        let space = (middle - 34.).max(0.);
        let mut left = 15.;
        let brand = if narrow {
            icon
        } else {
            icon + 7. / scale + 56.
        };
        for action in [Workbench, Theme, Motion, Refresh] {
            let span = if action == Workbench { brand } else { icon };
            if left + span > space || (compact && action == Refresh) {
                break;
            }
            push(action, left, left + span);
            left += span + gap;
            if action == Workbench && !compact {
                left += 12.;
            }
        }

        let mut right = width - 12.;
        for action in [Calendar, Settings, Bluetooth, Tray, Tasks, Exit, Disk] {
            if narrow && action == Calendar
                || compact && matches!(action, Bluetooth | Exit)
                || viewport <= 1200. && action == Disk
            {
                continue;
            }
            let span = match action {
                Calendar if !center_clock => 112.,
                Disk => 108.,
                _ => icon,
            };
            if width - right + span > space {
                continue;
            }
            push(action, right - span, right);
            right -= span + gap;
        }
        let gutter = if compact { 235. } else { 380. };
        let handle = (middle - gutter)
            .max(50. / scale)
            .min(middle - left)
            .min(right - middle)
            .max(0.);
        push(Collapse, middle - handle, middle + handle);
        Self { buttons }
    }

    pub fn hit(&self, x: f64, y: f64) -> Option<Action> {
        self.buttons
            .iter()
            .find(|item| item.bounds.contains(x, y))
            .map(|item| item.action)
    }

    pub fn has_calendar(&self) -> bool {
        self.buttons
            .iter()
            .any(|item| item.action == Action::Calendar)
    }
}

pub fn system_root() -> String {
    let drive = std::env::var("SystemDrive").unwrap_or_else(|_| "C:".to_owned());
    format!("{}\\", drive.trim_end_matches('\\'))
}

pub fn disk_caption() -> String {
    use windows::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
    let root = system_root();
    let path: Vec<_> = root.encode_utf16().chain([0]).collect();
    let drive = root.trim_end_matches('\\');
    let mut available = 0;
    if unsafe { GetDiskFreeSpaceExW(PCWSTR(path.as_ptr()), Some(&mut available), None, None) }
        .is_ok()
    {
        format!("{drive} {:.1} GB 可用", available as f64 / 1073741824.)
    } else {
        drive.to_owned()
    }
}

pub fn date(time: &str) -> String {
    let now = unsafe { GetLocalTime() };
    let weekdays = ["周日", "周一", "周二", "周三", "周四", "周五", "周六"];
    let weekday = weekdays.get(usize::from(now.wDayOfWeek)).unwrap_or(&"");
    format!("{:02}/{:02}{weekday} {time}", now.wMonth, now.wDay)
}

pub(crate) fn center_caption<'a>(
    visual: &'a Visual,
    center_date: Option<&'a str>,
    width: f32,
) -> (&'a str, Cow<'a, str>) {
    let (summary, detail) = visual.text.rsplit_once("  ").unwrap_or((&visual.text, ""));
    let Some(date) = center_date else {
        return (summary, Cow::Borrowed(detail));
    };
    let (day, time) = date.rsplit_once(' ').unwrap_or(("", date));
    if width < 116. {
        return (time, Cow::Borrowed(""));
    }
    if summary == "桌面" && !day.is_empty() {
        return (day, Cow::Borrowed(time));
    }
    if !detail.is_empty() && width >= 216. {
        return (summary, Cow::Owned(format!("{detail} · {time}")));
    }
    (summary, Cow::Borrowed(time))
}

pub fn append_menu(menu: HMENU, mode: PanelMode) -> Result<()> {
    let items = unsafe { CreatePopupMenu()? };
    let result = (|| -> Result<()> {
        for action in Action::ALL {
            let label = if action == Action::Collapse && mode == PanelMode::Pill {
                w!("恢复全宽顶栏")
            } else {
                action.label()
            };
            unsafe {
                AppendMenuW(items, MF_STRING, action as usize, label)?;
            }
        }
        unsafe {
            AppendMenuW(menu, MF_POPUP, items.0 as usize, w!("顶栏操作"))?;
        }
        Ok(())
    })();
    if result.is_err() {
        let _ = unsafe { DestroyMenu(items) };
    }
    result
}

static TRAY_PENDING: AtomicBool = AtomicBool::new(false);

pub fn open_task_view(owner: HWND) -> Result<()> {
    let result = unsafe {
        ShellExecuteW(
            Some(owner),
            w!("open"),
            w!("explorer.exe"),
            w!("shell:::{3080F90E-D7AD-11D9-BD98-0000947B0257}"),
            None,
            SW_SHOWNORMAL,
        )
    };
    if result.0 as isize <= 32 {
        return Err("Windows 无法打开任务视图".into());
    }
    Ok(())
}

pub fn open_system_tray() -> Result<()> {
    if TRAY_PENDING.swap(true, Ordering::AcqRel) {
        return Ok(());
    }
    let worker = thread::Builder::new()
        .name("PrismGlass Explorer tray".into())
        .spawn(|| {
            if invoke_tray_chevron().is_err() {
                let _ = crate::local_tools::shell(HWND::default(), "ms-settings:taskbar");
            }
            TRAY_PENDING.store(false, Ordering::Release);
        });
    if let Err(error) = worker {
        TRAY_PENDING.store(false, Ordering::Release);
        return Err(error.into());
    }
    Ok(())
}

fn invoke_tray_chevron() -> Result<()> {
    let deadline = Instant::now() + Duration::from_secs(3);
    unsafe {
        CoInitializeEx(None, COINIT_MULTITHREADED).ok()?;
        let result = (|| -> Result<()> {
            if [
                "TopLevelWindowForOverflowXamlIsland",
                "NotifyIconOverflowWindow",
            ]
            .into_iter()
            .any(|name| {
                let wide: Vec<_> = name.encode_utf16().chain([0]).collect();
                FindWindowW(PCWSTR(wide.as_ptr()), None)
                    .is_ok_and(|window| IsWindowVisible(window).as_bool())
            }) {
                return Ok(());
            }
            let tray = FindWindowW(w!("Shell_TrayWnd"), None)?;
            let automation: IUIAutomation2 =
                CoCreateInstance(&CUIAutomation8, None, CLSCTX_INPROC_SERVER)?;
            automation.SetConnectionTimeout(700)?;
            automation.SetTransactionTimeout(700)?;
            let tray = automation.ElementFromHandle(tray)?;
            let condition = automation.CreateTrueCondition()?;
            let descendants = tray.FindAll(TreeScope_Descendants, &condition)?;
            for index in 0..descendants.Length()?.min(200) {
                if Instant::now() >= deadline {
                    break;
                }
                let element = descendants.GetElement(index)?;
                let known = element
                    .CurrentAutomationId()
                    .is_ok_and(|id| id == "SystemTrayChevron")
                    || element
                        .CurrentClassName()
                        .is_ok_and(|class| class == "SystemTray.ChevronIconView");
                if known && Instant::now() < deadline {
                    let invoke: IUIAutomationInvokePattern =
                        element.GetCurrentPatternAs(UIA_InvokePatternId)?;
                    invoke.Invoke()?;
                    return Ok(());
                }
            }
            Err("Windows 未提供可打开的隐藏图标区".into())
        })();
        CoUninitialize();
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edge_groups_use_the_same_non_overlapping_hits_at_both_dpis() {
        for dpi in [96, 120] {
            let scale = f64::from(dpi) / 96.;
            for width in [218., 316., 560., 1280., 2548.] {
                let region = Rect {
                    left: 41.,
                    top: 12.,
                    right: 41. + width * scale,
                    bottom: 12. + 40. * scale,
                };
                let layout = Layout::new(region, scale, false);
                for button in &layout.buttons {
                    let bounds = button.bounds;
                    assert!(bounds.left >= region.left && bounds.right <= region.right);
                    assert_eq!(
                        layout.hit(
                            (bounds.left + bounds.right) * 0.5,
                            (bounds.top + bounds.bottom) * 0.5
                        ),
                        Some(button.action)
                    );
                    assert_eq!(
                        Action::from_command(button.action as usize),
                        Some(button.action)
                    );
                    assert!(
                        layout
                            .buttons
                            .iter()
                            .all(|other| button.action == other.action
                                || bounds.right <= other.bounds.left
                                || other.bounds.right <= bounds.left)
                    );
                }
                assert_eq!(
                    layout.buttons.iter().any(|b| b.action == Action::Disk),
                    width >= 1280.
                );
                if width >= 1280. {
                    assert_eq!(layout.buttons.len(), Action::ALL.len() - 1);
                }
            }
        }
    }

    #[test]
    fn idle_calendar_uses_an_icon_sized_hit_and_activity_restores_the_wide_clock() {
        use crate::island::Island;

        let mut island = Island::default();
        let now = Instant::now();
        let region = Rect {
            left: 41.,
            top: 12.,
            right: 1321.,
            bottom: 52.,
        };
        let calendar = |island: &Island, span: f64| {
            let panel = island.panel(PanelMode::Bar, region, 1., now);
            let layout = Layout::for_panel(&panel, 1.);
            let bounds = layout
                .buttons
                .iter()
                .find(|button| button.action == Action::Calendar)
                .unwrap()
                .bounds;
            assert_eq!(bounds.width(), span);
            assert_eq!(layout.hit(bounds.right - 1., 32.), Some(Action::Calendar));
            bounds
        };
        let compact = calendar(&island, 32.);
        island.weather = "南昌 12°".into();
        let wide = calendar(&island, 112.);
        assert_eq!(compact.right, wide.right);
    }

    #[test]
    fn island_caption_keeps_local_time_when_the_right_clock_is_unavailable() {
        use crate::island::{Accent, Island};

        let date = "12/19周六 23:40";
        let idle = Island::default().visual(Instant::now());
        let (summary, detail) = center_caption(&idle, Some(date), 272.);
        assert_eq!((summary, detail.as_ref()), ("12/19周六", "23:40"));

        let focus = Visual {
            text: "专注中  25:00".into(),
            accent: Accent::Notice,
            notice: None,
        };
        let (summary, detail) = center_caption(&focus, None, 272.);
        assert_eq!((summary, detail.as_ref()), ("专注中", "25:00"));
        let (summary, detail) = center_caption(&focus, Some(date), 272.);
        assert_eq!((summary, detail.as_ref()), ("专注中", "25:00 · 23:40"));
        let (summary, detail) = center_caption(&focus, Some(date), 100.);
        assert_eq!((summary, detail.as_ref()), ("23:40", ""));
    }

    #[test]
    fn native_menu_contains_every_status_action_including_keyboard_restore() {
        let root = unsafe { CreatePopupMenu().unwrap() };
        append_menu(root, PanelMode::Pill).unwrap();
        unsafe {
            let menu = GetSubMenu(root, 0);
            assert_eq!(GetMenuItemCount(Some(menu)), Action::ALL.len() as i32);
            for (index, action) in Action::ALL.into_iter().enumerate() {
                assert_eq!(GetMenuItemID(menu, index as i32), action as u32);
            }
            let mut label = [0; 50];
            let length = GetMenuStringW(
                menu,
                Action::Collapse as u32,
                Some(&mut label),
                MF_BYCOMMAND,
            );
            assert_eq!(
                String::from_utf16_lossy(&label[..length as usize]),
                "恢复全宽顶栏"
            );
            DestroyMenu(root).unwrap();
        }
    }

    #[test]
    fn workbench_frames_render_the_full_bar_and_clip_the_other_two_states() {
        use crate::{
            graphics::{GlassFrame, GlassScene, Graphics, OpticalMaterial},
            island::{self, Island, PanelMotion},
            startup::Theme,
        };
        let gfx = Graphics::new().unwrap();
        let material = OpticalMaterial::default();
        let island = Island::default();
        let folder = std::env::var_os("PRISMGLASS_TOPBAR_PROOF").map(std::path::PathBuf::from);
        for (dpi, theme, label) in [
            (96, Theme::Sky, "sky-96dpi"),
            (120, Theme::Astro, "astro-120dpi"),
        ] {
            let scale = f32::from(dpi as u16) / 96.;
            let width = 2560 - 56;
            let height = (island::PANEL_HEIGHT * f64::from(scale)).ceil() as u32;
            let target = gfx.target(width, height).unwrap();
            let backing = gfx.target(width, height).unwrap();
            gfx.paint_reference(&backing, theme);
            let reference = gfx.reference_wallpaper(theme).unwrap();
            let staging = gfx.capture_buffer(&target).unwrap();
            let now = Instant::now();
            let mut motion = PanelMotion::new(now, f64::from(width) / f64::from(scale));
            let glass = GlassFrame::new(
                GlassScene::new(None, &reference, [-2560., -164., 2560., 1600.]),
                [-2560. + 28., -164. + 14.],
                scale,
                theme,
                &material,
            );
            let mut pixels = Vec::new();
            for (mode, name) in [
                (PanelMode::Bar, "bar"),
                (PanelMode::Pill, "pill"),
                (PanelMode::Expanded, "expanded"),
            ] {
                motion.set(mode);
                motion.tick(now, true);
                let (mode, bounds) =
                    motion.geometry(f64::from(width), f64::from(height), f64::from(scale));
                let panel = island.panel(mode, bounds, f64::from(scale), now);
                gfx.draw_island_panel(
                    &target,
                    &glass,
                    "01:24",
                    &island.visual(now),
                    0,
                    &panel,
                    "10/05周一 01:24",
                    "C: 58.7 GB 可用",
                    None,
                    None,
                )
                .unwrap();
                gfx.read_pixels(&target, &staging, &mut pixels).unwrap();
                let alpha = |x: u32, y: u32| pixels[((y * width + x) * 4 + 3) as usize];
                let mid_y = (20. * scale).round() as u32;
                assert!(alpha(width / 2, mid_y) > 0);
                assert_eq!(alpha(18, mid_y) > 0, mode == PanelMode::Bar);
                assert_eq!(alpha(width - 19, mid_y) > 0, mode == PanelMode::Bar);
                assert_eq!(
                    alpha(width / 2, (110. * scale).round() as u32) > 0,
                    mode == PanelMode::Expanded
                );
                if let Some(folder) = &folder {
                    std::fs::create_dir_all(folder).unwrap();
                    let mut base = Vec::new();
                    gfx.read_pixels(&backing, &staging, &mut base).unwrap();
                    for (behind, front) in base.chunks_exact_mut(4).zip(pixels.chunks_exact(4)) {
                        let cover = u32::from(front[3]);
                        for index in 0..3 {
                            behind[index] = (u32::from(front[index])
                                + (u32::from(behind[index]) * (255 - cover) + 127) / 255)
                                .min(255) as u8;
                        }
                        behind.swap(0, 2);
                        behind[3] = 255;
                    }
                    let file =
                        std::fs::File::create(folder.join(format!("workbench-{label}-{name}.png")))
                            .unwrap();
                    let mut png = png::Encoder::new(file, width, height);
                    png.set_color(png::ColorType::Rgba);
                    png.write_header().unwrap().write_image_data(&base).unwrap();
                }
            }
        }
    }
}
