use std::{
    cell::RefCell,
    fs,
    path::{Path, PathBuf},
};

use prismglass_display::rounded;
use windows::{
    Win32::{
        Foundation::{COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, RECT, WPARAM},
        Graphics::Gdi::*,
        System::LibraryLoader::GetModuleHandleW,
        UI::{
            Controls::{DRAWITEMSTRUCT, EM_SETCUEBANNER, ODS_DISABLED, ODS_FOCUS, ODS_SELECTED},
            HiDpi::GetDpiForWindow,
            Input::KeyboardAndMouse::{
                GetFocus, GetKeyState, SetFocus, VK_CONTROL, VK_DOWN, VK_ESCAPE, VK_RETURN,
            },
            WindowsAndMessaging::*,
        },
    },
    core::{PCWSTR, w},
};

use crate::{
    Result,
    app_center::paint::{self, Face, Font, GlassBackdrop, Palette, rgb},
    backlight,
    desktop::save_json,
    display_settings, dock_settings_ui, island,
    startup::Theme,
    updates,
};

pub const OPEN: usize = 16;
pub const THEME: usize = 17;
pub const COMMAND: u32 = WM_APP + 40;
pub const CLASS: PCWSTR = w!("PrismGlassRustSettings");
const SEARCH: usize = 201;
const RESULTS: usize = 202;
const TEXT_SCALE: usize = 203;
const ACTIVATE: usize = 204;
const NAVIGATION: usize = 205;
const APPS: usize = 206;
const PAGES: &[(&str, char)] = &[
    ("开始使用", '\u{e80f}'),
    ("外观", '\u{e790}'),
    ("天气城市", '\u{e706}'),
    ("桌面组件", '\u{e8a9}'),
    ("Dock", '\u{e8a1}'),
    ("歌词与媒体", '\u{e8d6}'),
    ("显示器", '\u{e7f4}'),
    ("截图与晾绳", '\u{e722}'),
    ("本机工具", '\u{e90f}'),
    ("启动与更新", '\u{e777}'),
];

fn page_of(cmd: usize) -> usize {
    match cmd {
        THEME | 410..=414 | 416 | 418 | 419 | 422 => 1,
        6 => 2,
        7 | 8 | 415 | 520 | 521 => 3,
        1..=3 | 12 | dock_settings_ui::TOGGLE | dock_settings_ui::MARGIN => 4,
        island::OPEN
        | island::TOGGLE
        | island::DOCK_MEDIA
        | island::DOCK_LRC
        | crate::lyrics::ONLINE
        | 523 => 5,
        display_settings::OPEN | display_settings::GENERAL | backlight::OPEN => 6,
        4 | 5 | crate::addons::SHELF_SETTINGS => 7,
        crate::appearance::INTEGRATIONS | 522 => 8,
        _ => 9,
    }
}
const SCALES: [u32; 4] = [90, 100, 115, 130];

const SETTINGS: &[(usize, &str, &str)] = &[
    (THEME, "切换主题", "Sky Astro 深色 浅色 外观 玻璃 星夜"),
    (
        crate::appearance::MATERIAL,
        "选择玻璃材质",
        "玻璃 折射 透明 磨砂 Glasswork 材质 预设",
    ),
    (
        crate::appearance::OPTICS,
        "调整玻璃或保存预设",
        "边缘 折射 色散 模糊 高光 强度 不透明度 材质",
    ),
    (
        crate::appearance::COLORS,
        "玻璃颜色与散射",
        "颜色 红绿蓝 透明 颗粒 饱和度 扩散",
    ),
    (
        crate::appearance::LIGHT,
        "玻璃光照与边缘",
        "反射 高光 阴影 折射率 对比 亮度 自适应",
    ),
    (
        crate::appearance::SIDES,
        "此屏的左、右侧栏",
        "侧栏 工具 遮挡 自动隐藏",
    ),
    (
        520,
        "打开左侧栏工具",
        "键盘 网络 电池 天气 音乐 专注 生态瓶 性能 屏幕亮度",
    ),
    (
        521,
        "打开右侧栏工具",
        "键盘 Codex 周额度 笔记 事项 倒计时 链接 计算器",
    ),
    (
        crate::appearance::CURSOR,
        "指针轨迹",
        "鼠标 光标 粒子 星光 丝带",
    ),
    (
        crate::appearance::POINTER,
        "指针样式与大小",
        "鼠标 Windows 圆润 macOS",
    ),
    (
        crate::appearance::LIVE,
        "玻璃背景来源",
        "动态壁纸 窗口采样 实时 桌面 折射",
    ),
    (
        crate::appearance::MOTION,
        "减少桌面动画",
        "降低动效 无障碍 系统动画 Windows 跟随",
    ),
    (
        crate::appearance::WALLPAPERS,
        "打开壁纸库",
        "图片 收藏 设为壁纸 当前显示器",
    ),
    (
        crate::appearance::INTEGRATIONS,
        "桌面工具与授权",
        "额度 Codex OCR NPU 本机 识别",
    ),
    (
        crate::addons::SHELF_SETTINGS,
        "配置截图与晾绳",
        "快捷键 截图目录 剪贴板 顶边 关闭",
    ),
    (1, "Dock 停靠在底部", "底端 下方 停靠栏 位置"),
    (2, "Dock 停靠在左侧", "左侧 左边 向左 停靠栏 位置"),
    (3, "Dock 停靠在右侧", "右边 向右 停靠栏 位置"),
    (
        dock_settings_ui::TOGGLE,
        "启用或关闭此屏 Dock",
        "隐藏 显示 每屏 dock",
    ),
    (
        dock_settings_ui::MARGIN,
        "调整此屏 Dock 边距",
        "边缘 偏移 距离 每屏 dock",
    ),
    (
        display_settings::OPEN,
        "打开 Windows HDR 设置",
        "HDR 内容亮度 SDR 屏幕 显示器",
    ),
    (
        display_settings::GENERAL,
        "打开 Windows 显示设置",
        "分辨率 缩放 显示器",
    ),
    (
        backlight::OPEN,
        "打开物理背光控制",
        "设备亮度 DDC WMI 外屏 内屏",
    ),
    (6, "天气与城市设置", "天气 温度 城市 南昌"),
    (7, "桌面组件", "时钟 专注 沙漏 日历 个人工具 小组件"),
    (8, "台前调度", "窗口分组 切换 缩略图"),
    (island::OPEN, "媒体与提醒", "灵动岛 音乐 通知 播放 暂停"),
    (
        island::DOCK_MEDIA,
        "切换 Dock 图标与歌词",
        "歌词样式 当前曲目 媒体 播放",
    ),
    (
        island::DOCK_LRC,
        "导入当前歌曲的 LRC 歌词",
        "本地 歌词 文件 媒体 时间轴",
    ),
    (
        crate::lyrics::ONLINE,
        "允许或停止在线匹配歌词",
        "精确曲目 歌词来源 网络",
    ),
    (523, "选择歌词风格", "八种字体 配色 背景 预设"),
    (
        island::TOGGLE,
        "显示或隐藏此屏顶栏",
        "顶栏 时钟 每屏 灵动岛",
    ),
    (4, "开始截图", "捕捉 屏幕 snip"),
    (5, "打开截图晾绳", "截图 保存 pegline"),
    (12, "打开应用中心", "应用 启动 搜索固定"),
    (updates::STATUS, "桌面版版本与更新状态", "版本 构建 更新器"),
    (updates::CHECK, "检查桌面版更新", "下载 升级"),
];

fn color(r: u8, g: u8, b: u8) -> COLORREF {
    COLORREF(u32::from(r) | u32::from(g) << 8 | u32::from(b) << 16)
}

struct Geometry {
    hero: RECT,
    wish_scale: f64,
    two_lines: bool,
    dpi: f64,
    scale: f64,
}

impl Geometry {
    fn px(&self, value: f64) -> i32 {
        (value * self.dpi).round() as i32
    }
    fn text(&self, value: f64) -> i32 {
        self.px(value * self.scale)
    }

    fn rows(&self, space: i32, count: usize, min: f64, preferred: f64) -> (i32, i32) {
        // Let the native list scroll at whole-row boundaries. Even a small
        // viewport should not crop the last visible action in half.
        let visible = (space / self.text(min)).clamp(1, count.max(1) as i32);
        let height = (space / visible).clamp(1, self.text(preferred));
        (height, visible * height)
    }
}

struct View {
    owner: HWND,
    controls: [HWND; 6],
    nav: HWND,
    apps: HWND,
    page: usize,
    matches: Vec<usize>,
    text_scale: u32,
    theme: Theme,
    font: Font,
    path: PathBuf,
    appearance: Option<crate::appearance::Appearance>,
    full: bool,
    glass: Option<GlassBackdrop>,
}

// Use real EDIT, LISTBOX, COMBOBOX and BUTTON controls for native input and accessibility.
const EDIT: usize = 1;
const LIST: usize = 2;
const COMBO: usize = 4;
const BUTTON: usize = 5;

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

fn row_button(r: RECT, dpi: f64, scale: u32) -> RECT {
    let gap = (9. * dpi).round() as i32;
    let width = (94. * dpi * f64::from(scale) / 100.)
        .min(f64::from(r.right - r.left) * 0.38)
        .round() as i32;
    RECT {
        left: r.right - width - gap,
        right: r.right - gap,
        top: r.top + (r.bottom - r.top) / 5,
        bottom: r.bottom - (r.bottom - r.top) / 5,
    }
}

fn font(face: PCWSTR, size: i32, italic: bool) -> HFONT {
    unsafe {
        CreateFontW(
            -size,
            0,
            0,
            0,
            FW_NORMAL.0 as i32,
            u32::from(italic),
            0,
            0,
            DEFAULT_CHARSET,
            OUT_DEFAULT_PRECIS,
            CLIP_DEFAULT_PRECIS,
            ANTIALIASED_QUALITY,
            FF_DONTCARE.0.into(),
            face,
        )
    }
}

fn symbol(dc: HDC, glyph: char, mut bounds: RECT, size: i32, ink: COLORREF) {
    unsafe {
        let icon = font(w!("Segoe Fluent Icons"), size, false);
        let saved = SaveDC(dc);
        SelectObject(dc, icon.into());
        SetTextColor(dc, ink);
        SetBkMode(dc, TRANSPARENT);
        DrawTextW(
            dc,
            &mut [glyph as u16],
            &mut bounds,
            DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
        );
        let _ = RestoreDC(dc, saved);
        let _ = DeleteObject(icon.into());
    }
}

fn paint_wish_text(dc: HDC, bounds: RECT, chars: &mut [u16]) -> bool {
    let (w, h) = (bounds.right - bounds.left, bounds.bottom - bounds.top);
    if w <= 0 || h <= 0 {
        return false;
    }
    let mut info = BITMAPINFO::default();
    info.bmiHeader = BITMAPINFOHEADER {
        biSize: size_of::<BITMAPINFOHEADER>() as u32,
        biWidth: w,
        biHeight: -h,
        biPlanes: 1,
        biBitCount: 32,
        biCompression: BI_RGB.0,
        ..Default::default()
    };
    unsafe {
        let mut bits = std::ptr::null_mut();
        let Ok(bitmap) = CreateDIBSection(Some(dc), &info, DIB_RGB_COLORS, &mut bits, None, 0)
        else {
            return false;
        };
        let mask = CreateCompatibleDC(Some(dc));
        if mask.is_invalid() || bits.is_null() {
            if !mask.is_invalid() {
                let _ = DeleteDC(mask);
            }
            let _ = DeleteObject(bitmap.into());
            return false;
        }
        let previous = SelectObject(mask, bitmap.into());
        let previous_font = SelectObject(mask, GetCurrentObject(dc, OBJ_FONT));
        let pixels = std::slice::from_raw_parts_mut(bits.cast::<u8>(), w as usize * h as usize * 4);
        pixels.fill(0);
        SetBkMode(mask, TRANSPARENT);
        SetTextColor(mask, color(255, 255, 255));
        let mut local = RECT {
            right: w,
            bottom: h,
            ..Default::default()
        };
        DrawTextW(mask, chars, &mut local, DT_CENTER | DT_NOPREFIX);
        let _ = GdiFlush();
        let mut left = w;
        let mut right = 0;
        for row in pixels.chunks_exact(w as usize * 4) {
            if let Some(x) = row.chunks_exact(4).position(|p| p[1] > 0) {
                left = left.min(x as i32);
            }
            if let Some(x) = row.chunks_exact(4).rposition(|p| p[1] > 0) {
                right = right.max(x as i32);
            }
        }
        let extent = ((right - left) as f32 * 0.95106 + h as f32 * 0.30902).max(1.);
        for (y, row) in pixels.chunks_exact_mut(w as usize * 4).enumerate() {
            for (x, pixel) in row.chunks_exact_mut(4).enumerate() {
                let alpha = pixel[1];
                if alpha == 0 {
                    continue;
                }
                let t = ((x as f32 - left as f32) * 0.95106 + y as f32 * 0.30902) / extent;
                let [r, g, b] = crate::startup::wish_ink_at(t);
                let premultiply = |c: u8| ((u16::from(c) * u16::from(alpha) + 127) / 255) as u8;
                pixel.copy_from_slice(&[premultiply(b), premultiply(g), premultiply(r), alpha]);
            }
        }
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            SourceConstantAlpha: 255,
            AlphaFormat: AC_SRC_ALPHA as u8,
            BlendFlags: 0,
        };
        let result = right > left
            && GdiAlphaBlend(dc, bounds.left, bounds.top, w, h, mask, 0, 0, w, h, blend).as_bool();
        SelectObject(mask, previous_font);
        SelectObject(mask, previous);
        let _ = DeleteObject(bitmap.into());
        let _ = DeleteDC(mask);
        result
    }
}

impl View {
    fn geometry(&self, hwnd: HWND) -> Geometry {
        let dpi = f64::from(unsafe { GetDpiForWindow(hwnd) }.max(96)) / 96.;
        let scale = f64::from(self.text_scale) / 100.;
        let mut viewport = RECT::default();
        let _ = unsafe { GetClientRect(hwnd, &mut viewport) };
        let gutter = (24. * dpi).round() as i32;
        let nav = self.nav_width(viewport.right, dpi);
        let two_lines = (viewport.right - gutter * 2 - nav) as f64 / dpi < 382. * scale;
        let wish_height = if two_lines { 184. } else { 144. };
        // In the smallest window, reserve two whole rows for actions even at
        // 130% text size. Only the decorative greeting scales to fit.
        let available = f64::from(viewport.bottom) / dpi - 100. - 125. * scale;
        let wish_scale = scale.min((available / wish_height).max(0.9));
        let height = wish_height * wish_scale;
        Geometry {
            hero: RECT {
                left: gutter + nav,
                top: (60. * dpi).round() as i32,
                right: viewport.right - gutter,
                bottom: (60. * dpi).round() as i32 + (height * dpi).round() as i32,
            },
            wish_scale,
            two_lines,
            dpi,
            scale,
        }
    }

    fn nav_width(&self, width: i32, dpi: f64) -> i32 {
        if f64::from(width) / dpi < 510. {
            return 0;
        }
        let longest = 5. * 15. * f64::from(self.text_scale) / 100.;
        let preferred = (76. + longest).max(if f64::from(width) / dpi < 650. {
            0.
        } else {
            164.
        });
        (preferred * dpi).round() as i32
    }

    fn resize(&mut self, hwnd: HWND, update_font: bool) {
        if self.controls[EDIT].is_invalid() {
            return;
        }
        let geo = self.geometry(hwnd);
        if update_font {
            let replacement = font(w!("Microsoft YaHei UI"), geo.text(15.), false);
            if !replacement.is_invalid() {
                for control in self
                    .controls
                    .into_iter()
                    .chain([self.nav, self.apps])
                    .filter(|h| !h.is_invalid())
                {
                    unsafe {
                        SendMessageW(
                            control,
                            WM_SETFONT,
                            Some(WPARAM(replacement.0 as usize)),
                            Some(LPARAM(0)),
                        );
                    }
                }
                self.font = Font(replacement);
            }
        }
        let mut viewport = RECT::default();
        let _ = unsafe { GetClientRect(hwnd, &mut viewport) };
        let compact = self.nav_width(viewport.right, geo.dpi) == 0;
        let x = geo.hero.left;
        let width = geo.hero.right - x;
        let top = if self.page == 0 {
            geo.hero.bottom + geo.px(14.)
        } else {
            geo.hero.top + geo.text(44.)
        };
        let label_h = geo.text(23.);
        let field_h = geo.text(31.);
        let list_y = top;
        let bottom = viewport.bottom - geo.px(16.) - field_h;
        let button_w = geo.text(88.);
        let combo_w = geo.text(84.);
        let scale_w = geo.text(68.);
        let (safe_left, safe_right) = prismglass_display::chrome::header_insets(hwnd);
        let (row_height, list_height) =
            geo.rows(bottom - list_y - geo.px(10.), self.matches.len(), 46., 54.);
        let header_h = geo.text(27.);
        let header_y = ((geo.px(32.) - header_h) / 2).max(geo.px(3.));
        let search_padding = geo.px(10.);
        let edit_h = geo.text(19.);
        let apps_left = safe_left + geo.px(9.);
        let search_end = geo.hero.right.min(viewport.right - safe_right - geo.px(8.));
        let apps_width = geo
            .text(if compact { 114. } else { 102. })
            .min((search_end - apps_left - geo.px(92.)).max(1));
        let label_x = x.max(apps_left + apps_width + geo.px(14.));
        let label_width = if compact || search_end - label_x < geo.text(84.) + geo.px(84.) {
            0
        } else {
            geo.text(84.)
        };
        let search_start = if compact {
            apps_left + apps_width + geo.px(12.)
        } else {
            label_x + label_width
        };
        let lead = if label_width == 0 {
            geo.px(29.)
        } else {
            search_padding
        };
        for (control, [left, y, w, h]) in self.controls.into_iter().zip([
            [
                label_x,
                header_y + (header_h - label_h) / 2,
                label_width,
                label_h,
            ],
            [
                search_start + lead,
                header_y + (header_h - edit_h) / 2,
                ((search_end - search_start).min(geo.px(370.)) - lead - search_padding).max(1),
                edit_h,
            ],
            [x, list_y, width, list_height],
            [x, bottom + geo.px(6.), scale_w, field_h],
            [x + scale_w, bottom, combo_w, geo.text(146.)],
            [geo.hero.right - button_w, bottom, button_w, field_h],
        ]) {
            let _ = unsafe { MoveWindow(control, left, y, w, h, false) };
        }
        if !self.nav.is_invalid() {
            let nav_width = self.nav_width(viewport.right, geo.dpi);
            let (nav_row_height, nav_height) = geo.rows(
                viewport.bottom - geo.hero.top - geo.px(12.),
                PAGES.len(),
                34.,
                41.,
            );
            let _ = unsafe {
                MoveWindow(
                    self.nav,
                    geo.px(6.),
                    geo.hero.top,
                    (nav_width - geo.px(8.)).max(1),
                    nav_height,
                    false,
                )
            };
            let _ =
                unsafe { MoveWindow(self.apps, apps_left, header_y, apps_width, header_h, false) };
            unsafe {
                let _ = ShowWindow(self.nav, if compact { SW_HIDE } else { SW_SHOWNOACTIVATE });
                let _ = ShowWindow(
                    self.controls[0],
                    if label_width == 0 {
                        SW_HIDE
                    } else {
                        SW_SHOWNOACTIVATE
                    },
                );
                let heading = wide(if compact {
                    PAGES[self.page].0
                } else {
                    "应用中心"
                });
                let _ = SetWindowTextW(self.apps, PCWSTR(heading.as_ptr()));
                let cue = if label_width == 0 {
                    w!("搜索设置")
                } else {
                    w!("")
                };
                SendMessageW(
                    self.controls[EDIT],
                    EM_SETCUEBANNER,
                    Some(WPARAM(1)),
                    Some(LPARAM(cue.as_ptr() as isize)),
                );
                SendMessageW(
                    self.nav,
                    LB_SETITEMHEIGHT,
                    Some(WPARAM(0)),
                    Some(LPARAM(nav_row_height as isize)),
                );
                SendMessageW(
                    self.controls[LIST],
                    LB_SETITEMHEIGHT,
                    Some(WPARAM(0)),
                    Some(LPARAM(row_height as isize)),
                );
            }
        }
        let _ = unsafe {
            RedrawWindow(
                Some(hwnd),
                None,
                None,
                RDW_INVALIDATE | RDW_ERASE | RDW_ALLCHILDREN,
            )
        };
    }

    fn filter(&mut self) {
        let mut value = [0u16; 256];
        let len = unsafe { GetWindowTextW(self.controls[EDIT], &mut value) }.max(0) as usize;
        let query = String::from_utf16_lossy(&value[..len]).to_lowercase();
        self.matches.clear();
        let list = self.controls[LIST];
        unsafe {
            SendMessageW(list, LB_RESETCONTENT, None, None);
        }
        for &(command, label, terms) in SETTINGS {
            if !self.full
                && !matches!(
                    command,
                    1..=6
                        | 12
                        | THEME
                        | dock_settings_ui::TOGGLE
                        | dock_settings_ui::MARGIN
                        | backlight::OPEN
                        | display_settings::OPEN
                        | display_settings::GENERAL
                        | updates::STATUS
                        | updates::CHECK
                )
            {
                continue;
            }
            if query.trim().is_empty() {
                if self.page == 0
                    && !matches!(
                        command,
                        6 | 7 | 8 | 12 | THEME | crate::appearance::MATERIAL
                    )
                {
                    continue;
                }
                if self.page != 0 && page_of(command) != self.page {
                    continue;
                }
            }
            let searchable = format!("{label} {terms}").to_lowercase();
            if !query
                .split_whitespace()
                .all(|term| searchable.contains(term))
            {
                continue;
            }
            let caption = wide(label);
            unsafe {
                SendMessageW(
                    list,
                    LB_ADDSTRING,
                    None,
                    Some(LPARAM(caption.as_ptr() as isize)),
                );
            }
            self.matches.push(command);
        }
        unsafe {
            if self.matches.is_empty() {
                SendMessageW(
                    list,
                    LB_ADDSTRING,
                    None,
                    Some(LPARAM(w!("没有匹配的设置").as_ptr() as isize)),
                );
            }
            SendMessageW(list, LB_SETCURSEL, Some(WPARAM(0)), None);
            let _ = windows::Win32::UI::Input::KeyboardAndMouse::EnableWindow(
                self.controls[BUTTON],
                !self.matches.is_empty(),
            );
            if let Ok(hwnd) = GetParent(list) {
                self.resize(hwnd, false);
            }
        }
    }

    fn activate(&self, hwnd: HWND) {
        let selected = unsafe { SendMessageW(self.controls[LIST], LB_GETCURSEL, None, None) }.0;
        if let Some(&command) = self.matches.get(selected as usize) {
            let _ = unsafe {
                PostMessageW(
                    Some(self.owner),
                    COMMAND,
                    WPARAM(command),
                    LPARAM(hwnd.0 as isize),
                )
            };
        }
    }

    fn action_text(&self, command: usize) -> String {
        use crate::appearance::*;
        let a = self.appearance.as_ref();
        match command {
            THEME => if self.theme == Theme::Sky {
                "Sky · 晴空"
            } else {
                "Astro · 星夜"
            }
            .into(),
            MATERIAL => a
                .and_then(|a| {
                    crate::graphics::GLASS_STYLES
                        .iter()
                        .find(|(id, _)| *id == a.material.key)
                })
                .map_or("自定义", |x| x.1)
                .into(),
            OPTICS => a.map_or_else(|| "调整".into(), |a| format!("{:.0}%", a.strength * 100.)),
            MOTION => if a.is_some_and(|a| a.reduced) {
                "已开启"
            } else {
                "跟随系统"
            }
            .into(),
            LIVE => if a.is_some_and(|a| a.live) {
                "实时窗口"
            } else {
                "本屏壁纸"
            }
            .into(),
            POINTER => a.map_or_else(|| "选择".into(), |a| format!("{:.0}%", a.pointer_size)),
            6 => "选择城市".into(),
            7 => "配置组件".into(),
            8 => "管理窗口".into(),
            12 => "浏览应用".into(),
            WALLPAPERS => "浏览壁纸".into(),
            4 => "框选".into(),
            5 => "查看截图".into(),
            1..=3 => "设为停靠边".into(),
            updates::CHECK => "检查更新".into(),
            _ => "打开".into(),
        }
    }

    fn draw_row(&self, draw: &DRAWITEMSTRUCT) -> bool {
        let id = draw.CtlID as usize;
        if matches!(id, APPS | ACTIVATE) {
            return self.draw_button(draw);
        }
        let nav = draw.CtlID as usize == NAVIGATION;
        if !nav && draw.CtlID as usize != RESULTS {
            return false;
        }
        if draw.itemID == u32::MAX {
            return true;
        }
        let index = draw.itemID as usize;
        let command = self.matches.get(index).copied();
        let (label, symbol) = if nav {
            let Some(&(s, c)) = PAGES.get(index) else {
                return true;
            };
            (s, c)
        } else {
            (
                command
                    .and_then(|id| SETTINGS.iter().find(|(cmd, _, _)| *cmd == id))
                    .map_or("没有匹配的设置", |(_, s, _)| *s),
                '›',
            )
        };
        let dp = f64::from(unsafe { GetDpiForWindow(draw.hwndItem) }.max(96)) / 96.;
        let px = |n: f64| (n * dp).round() as i32;
        let r = draw.rcItem;
        let selected = draw.itemState.0 & ODS_SELECTED.0 != 0;
        let palette = Palette::new(self.theme);
        unsafe {
            let save = SaveDC(draw.hDC);
            SetBkMode(draw.hDC, TRANSPARENT);
            self.control_backdrop(draw.hwndItem, draw.hDC, r);
            let inset = RECT {
                left: r.left + px(4.),
                right: r.right - px(4.),
                top: r.top + px(2.),
                bottom: r.bottom - px(2.),
            };
            let focused = draw.itemState.0 & ODS_FOCUS.0 != 0;
            if selected || focused {
                palette.face(
                    draw.hDC,
                    inset,
                    px(9.),
                    if selected && nav {
                        Face::Selected
                    } else {
                        Face::Hover
                    },
                    focused,
                );
            }
            SetTextColor(draw.hDC, rgb(palette.ink));
            SelectObject(draw.hDC, self.font.0.into());
            let mut label = wide(label);
            let chip = row_button(r, dp, self.text_scale);
            let mut text_rect = RECT {
                left: r.left + px(if nav { 39. } else { 17. }),
                right: if nav {
                    r.right - px(5.)
                } else {
                    chip.left - px(11.)
                },
                ..r
            };
            let count = label.len() - 1;
            DrawTextW(
                draw.hDC,
                &mut label[..count],
                &mut text_rect,
                DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS | DT_NOPREFIX,
            );
            let glyph_font = font(
                if nav {
                    w!("Segoe Fluent Icons")
                } else {
                    w!("Microsoft YaHei UI")
                },
                if nav {
                    px(16.)
                } else {
                    px(12. * f64::from(self.text_scale) / 100.)
                },
                false,
            );
            let prior = SelectObject(draw.hDC, glyph_font.into());
            SetTextColor(
                draw.hDC,
                rgb(if nav { palette.accent } else { palette.ink }),
            );
            let mut glyph = wide(&if nav {
                symbol.to_string()
            } else {
                command.map_or_else(String::new, |id| self.action_text(id))
            });
            let len = glyph.len() - 1;
            let mut location = if nav {
                RECT {
                    left: r.left + px(12.),
                    right: r.left + px(35.),
                    ..r
                }
            } else {
                chip
            };
            if !nav && command.is_some() {
                palette.face(draw.hDC, location, px(9.), Face::Control, false);
            }
            DrawTextW(
                draw.hDC,
                &mut glyph[..len],
                &mut location,
                DT_CENTER | DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX,
            );
            SelectObject(draw.hDC, prior);
            let _ = DeleteObject(glyph_font.into());
            if !nav && !selected {
                rounded::paint_alpha(
                    draw.hDC,
                    RECT {
                        left: r.left + px(15.),
                        right: r.right - px(15.),
                        top: r.bottom - 1,
                        bottom: r.bottom,
                    },
                    0,
                    Some(rgb(palette.ink)),
                    None,
                    24,
                );
            }
            let _ = RestoreDC(draw.hDC, save);
        }
        true
    }

    fn draw_button(&self, draw: &DRAWITEMSTRUCT) -> bool {
        let r = draw.rcItem;
        let dpi = f64::from(unsafe { GetDpiForWindow(draw.hwndItem) }.max(96)) / 96.;
        let radius = (9. * dpi).round() as i32;
        let palette = Palette::new(self.theme);
        unsafe {
            let dc = draw.hDC;
            let state = SaveDC(dc);
            self.control_backdrop(draw.hwndItem, dc, r);
            let pressed = draw.itemState.0 & ODS_SELECTED.0 != 0;
            let face = if draw.itemState.0 & ODS_DISABLED.0 != 0 {
                Face::Disabled
            } else if pressed {
                Face::Selected
            } else {
                Face::Control
            };
            let ink = palette.face(dc, r, radius, face, draw.itemState.0 & ODS_FOCUS.0 != 0);
            SetBkMode(dc, TRANSPARENT);
            SetTextColor(dc, rgb(ink));
            SelectObject(dc, self.font.0.into());
            let mut name = [0u16; 80];
            let len = GetWindowTextW(draw.hwndItem, &mut name) as usize;
            let mut content = r;
            if draw.CtlID as usize == TEXT_SCALE {
                content.right -= (18. * dpi).round() as i32;
                let icon = RECT {
                    left: r.right - (24. * dpi).round() as i32,
                    right: r.right - (5. * dpi).round() as i32,
                    ..r
                };
                symbol(
                    dc,
                    if pressed { '\u{e70e}' } else { '\u{e70d}' },
                    icon,
                    (10. * dpi).round() as i32,
                    rgb(ink),
                );
            }
            DrawTextW(
                dc,
                &mut name[..len],
                &mut content,
                DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX,
            );
            let _ = RestoreDC(dc, state);
        }
        true
    }

    fn scale(&mut self, hwnd: HWND) {
        let selected = unsafe { SendMessageW(self.controls[COMBO], CB_GETCURSEL, None, None) }.0;
        if let Some(&scale) = SCALES.get(selected as usize) {
            match save_json(&self.path, &serde_json::json!({ "textScale": scale })) {
                Ok(()) => {
                    self.text_scale = scale;
                    self.resize(hwnd, true);
                }
                Err(_) => unsafe {
                    MessageBoxW(
                        Some(hwnd),
                        w!("无法保存文字大小"),
                        w!("PrismGlass 设置"),
                        MB_OK | MB_ICONERROR,
                    );
                },
            }
        }
    }

    fn control_backdrop(&self, control: HWND, dc: HDC, bounds: RECT) {
        let Ok(parent) = (unsafe { GetParent(control) }) else {
            return;
        };
        let mut viewport = RECT::default();
        let mut origin = windows::Win32::Foundation::POINT::default();
        unsafe {
            let _ = GetClientRect(parent, &mut viewport);
            MapWindowPoints(
                Some(control),
                Some(parent),
                std::slice::from_mut(&mut origin),
            );
            let saved = SaveDC(dc);
            IntersectClipRect(dc, bounds.left, bounds.top, bounds.right, bounds.bottom);
            let _ = OffsetRect(&mut viewport, -origin.x, -origin.y);
            self.backdrop(dc, viewport);
            let _ = RestoreDC(dc, saved);
        }
    }

    fn backdrop(&self, dc: HDC, viewport: RECT) {
        if let Some(glass) = &self.glass {
            glass.paint_viewport(dc, viewport);
        } else {
            let palette = Palette::new(self.theme);
            paint::gradient(dc, viewport, palette.top, palette.bottom);
        }
    }

    fn search_field(&self, hwnd: HWND, geo: &Geometry) -> Option<RECT> {
        let mut field = RECT::default();
        let mut origin = windows::Win32::Foundation::POINT::default();
        unsafe {
            GetWindowRect(self.controls[EDIT], &mut field).ok()?;
            ClientToScreen(hwnd, &mut origin).ok().ok()?;
            let _ = OffsetRect(&mut field, -origin.x, -origin.y);
            let _ = InflateRect(&mut field, geo.px(10.), geo.text(4.));
            if !IsWindowVisible(self.controls[0]).as_bool() {
                field.left -= geo.px(19.);
            }
        }
        Some(field)
    }

    fn paint(&self, hwnd: HWND, dc: HDC) {
        let theme = Palette::new(self.theme);
        let mut viewport = RECT::default();
        let _ = unsafe { GetClientRect(hwnd, &mut viewport) };
        let geo = self.geometry(hwnd);
        let rect = geo.hero;
        self.backdrop(dc, viewport);
        unsafe {
            if let Some(field) = self.search_field(hwnd, &geo) {
                let edge = if GetFocus() == self.controls[EDIT] {
                    theme.accent
                } else {
                    theme.line
                };
                paint::round(
                    dc,
                    field,
                    geo.px(9.),
                    theme.field(self.glass.as_ref(), field),
                    Some(edge),
                );
                if !IsWindowVisible(self.controls[0]).as_bool() {
                    let bounds = RECT {
                        right: field.left + geo.px(29.),
                        ..field
                    };
                    symbol(dc, '\u{e721}', bounds, geo.px(14.), rgb(theme.ink));
                }
            }
            if self.page != 0 {
                let heading = font(w!("Microsoft YaHei UI"), geo.text(24.), false);
                let old = SelectObject(dc, heading.into());
                SetTextColor(dc, rgb(theme.ink));
                SetBkMode(dc, TRANSPARENT);
                let mut caption = wide(PAGES[self.page].0);
                let n = caption.len() - 1;
                let mut r = RECT {
                    bottom: rect.top + geo.text(40.),
                    ..rect
                };
                DrawTextW(
                    dc,
                    &mut caption[..n],
                    &mut r,
                    DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX,
                );
                SelectObject(dc, old);
                let _ = DeleteObject(heading.into());
                return;
            }
            let state = SaveDC(dc);
            let radius = geo.px(30.);
            let clip =
                CreateRoundRectRgn(rect.left, rect.top, rect.right, rect.bottom, radius, radius);
            let _ = ExtSelectClipRgn(dc, Some(clip), RGN_AND);
            let _ = DeleteObject(clip.into());
            // The gold hand-lettering retains its own blue background in Sky.
            let (top, bottom) = if self.theme == Theme::Sky {
                ([74, 126, 165], [32, 65, 112])
            } else {
                ([47, 54, 99], [18, 28, 58])
            };
            crate::app_center::paint::gradient(dc, rect, top, bottom);
            SetBkMode(dc, TRANSPARENT);
            let label = |text: &str, face, size, italic, y, h, ink: Option<COLORREF>| {
                let wish = |n| geo.px(n * geo.wish_scale);
                let font = font(face, wish(size), italic);
                let previous = SelectObject(dc, font.into());
                let mut chars = wide(text);
                let mut bounds = RECT {
                    top: rect.top + wish(y),
                    bottom: rect.top + wish(y + h),
                    ..rect
                };
                let chars = &mut chars[..text.encode_utf16().count()];
                if ink.is_some() || !paint_wish_text(dc, bounds, chars) {
                    SetTextColor(dc, ink.unwrap_or_else(|| color(255, 241, 207)));
                    DrawTextW(dc, chars, &mut bounds, DT_CENTER | DT_NOPREFIX);
                }
                let _ = SelectObject(dc, previous);
                let _ = DeleteObject(font.into());
            };
            label(
                "感谢您使用 PrismGlass。",
                w!("Microsoft YaHei UI"),
                15.,
                false,
                18.,
                24.,
                Some(color(237, 247, 255)),
            );
            let title = if geo.two_lines {
                "我们的心愿是\n世界和平"
            } else {
                "我们的心愿是世界和平"
            };
            let chinese_h = if geo.two_lines { 101. } else { 61. };
            let glyphs = title
                .lines()
                .map(|line| line.chars().count())
                .max()
                .unwrap_or(1) as f64;
            let title_size = (f64::from(rect.right - rect.left - geo.px(24.))
                / (glyphs * geo.dpi * geo.wish_scale))
                .clamp(19., 43.);
            label(
                title,
                w!("KaiTi"),
                title_size,
                false,
                44.,
                chinese_h,
                Some(color(169, 155, 214)),
            );
            label(title, w!("KaiTi"), title_size, false, 43., chinese_h, None);
            label(
                "Our wish is world peace.",
                w!("Georgia"),
                19.,
                true,
                53. + chinese_h,
                30.,
                Some(color(255, 233, 198)),
            );
            let _ = RestoreDC(dc, state);
            rounded::paint_alpha(dc, rect, radius / 2, None, Some(rgb(theme.line)), 92);
        }
    }
}

// Only the closed face is painted here. Keep the native list, selection,
// keyboard navigation and accessibility provider owned by the combo box.
unsafe extern "system" fn scale_selector(
    hwnd: HWND,
    msg: u32,
    wp: WPARAM,
    lp: LPARAM,
    id: usize,
    _: usize,
) -> LRESULT {
    use windows::Win32::UI::{
        Controls::ODS_FLAGS,
        Shell::{DefSubclassProc, RemoveWindowSubclass},
    };
    unsafe {
        if msg == WM_NCDESTROY {
            let _ = RemoveWindowSubclass(hwnd, Some(scale_selector), id);
        } else if msg == WM_ERASEBKGND {
            return LRESULT(1);
        } else if matches!(msg, WM_PAINT | WM_PRINT | WM_PRINTCLIENT)
            && let Ok(parent) = GetParent(hwnd)
            && let Some(cell) =
                (GetWindowLongPtrW(parent, GWLP_USERDATA) as *const RefCell<View>).as_ref()
            && let Ok(view) = cell.try_borrow()
        {
            let mut from_window = PAINTSTRUCT::default();
            let dc = if msg == WM_PAINT {
                BeginPaint(hwnd, &mut from_window)
            } else {
                HDC(wp.0 as _)
            };
            let mut area = RECT::default();
            let _ = GetClientRect(hwnd, &mut area);
            let mut flags = ODS_FLAGS(0);
            if GetFocus() == hwnd {
                flags.0 |= ODS_FOCUS.0;
            }
            if SendMessageW(hwnd, CB_GETDROPPEDSTATE, None, None).0 != 0 {
                flags.0 |= ODS_SELECTED.0;
            }
            view.draw_button(&DRAWITEMSTRUCT {
                CtlID: id as u32,
                hwndItem: hwnd,
                hDC: dc,
                rcItem: area,
                itemState: flags,
                ..Default::default()
            });
            if msg == WM_PAINT {
                let _ = EndPaint(hwnd, &from_window);
            }
            return LRESULT(0);
        }
        let result = DefSubclassProc(hwnd, msg, wp, lp);
        if matches!(
            msg,
            WM_SETFOCUS
                | WM_KILLFOCUS
                | WM_LBUTTONDOWN
                | WM_LBUTTONUP
                | WM_KEYDOWN
                | CB_SHOWDROPDOWN
                | CB_SETCURSEL
        ) {
            let _ = InvalidateRect(Some(hwnd), None, false);
        }
        result
    }
}

unsafe extern "system" fn result_list(
    hwnd: HWND,
    msg: u32,
    wp: WPARAM,
    lp: LPARAM,
    id: usize,
    pressed: usize,
) -> LRESULT {
    use windows::Win32::UI::{
        Input::KeyboardAndMouse::{GetCapture, ReleaseCapture, SetCapture},
        Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass},
    };
    unsafe {
        let arm = |command| {
            let _ = SetWindowSubclass(hwnd, Some(result_list), id, command);
        };
        if msg == WM_NCDESTROY {
            let _ = RemoveWindowSubclass(hwnd, Some(result_list), id);
            return DefSubclassProc(hwnd, msg, wp, lp);
        }
        if pressed != 0 && matches!(msg, WM_CANCELMODE | WM_CAPTURECHANGED) {
            arm(0);
        }
        if !matches!(msg, WM_LBUTTONDOWN | WM_LBUTTONUP | WM_LBUTTONDBLCLK) {
            return DefSubclassProc(hwnd, msg, wp, lp);
        }
        let Ok(parent) = GetParent(hwnd) else {
            return DefSubclassProc(hwnd, msg, wp, lp);
        };
        let action = (|| {
            let index = SendMessageW(hwnd, LB_ITEMFROMPOINT, None, Some(lp)).0;
            if index < 0 || index >> 16 != 0 {
                return None;
            }
            let mut row = RECT::default();
            if SendMessageW(
                hwnd,
                LB_GETITEMRECT,
                Some(WPARAM(index as usize)),
                Some(LPARAM((&mut row as *mut RECT) as isize)),
            )
            .0 == -1
            {
                return None;
            }
            let model = (GetWindowLongPtrW(parent, GWLP_USERDATA) as *const RefCell<View>)
                .as_ref()?
                .try_borrow()
                .ok()?;
            let command = *model.matches.get(index as usize)?;
            let box_ = row_button(
                row,
                f64::from(GetDpiForWindow(hwnd)) / 96.,
                model.text_scale,
            );
            let x = i32::from(lp.0 as u16 as i16);
            let y = i32::from((lp.0 >> 16) as u16 as i16);
            ((box_.left..box_.right).contains(&x) && (box_.top..box_.bottom).contains(&y))
                .then_some((index, command, model.owner))
        })();
        if msg == WM_LBUTTONDOWN
            && let Some((index, command, _)) = action
        {
            let _ = SetFocus(Some(hwnd));
            SendMessageW(hwnd, LB_SETCURSEL, Some(WPARAM(index as usize)), None);
            SetCapture(hwnd);
            arm(command);
            return LRESULT(0);
        }
        if msg == WM_LBUTTONDBLCLK && action.is_some() {
            arm(0);
            return LRESULT(0);
        }
        if msg == WM_LBUTTONUP && pressed != 0 {
            arm(0);
            if GetCapture() == hwnd {
                let _ = ReleaseCapture();
            }
            if let Some((_, command, owner)) = action
                && command == pressed
            {
                let _ = PostMessageW(
                    Some(owner),
                    COMMAND,
                    WPARAM(command),
                    LPARAM(parent.0 as isize),
                );
            }
            return LRESULT(0);
        }
        DefSubclassProc(hwnd, msg, wp, lp)
    }
}
unsafe extern "system" fn procedure(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        if msg == WM_NCCREATE {
            let create = &*(lp.0 as *const CREATESTRUCTW);
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, create.lpCreateParams as isize);
        }
        let Some(cell) = (GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const RefCell<View>).as_ref()
        else {
            return DefWindowProcW(hwnd, msg, wp, lp);
        };
        if msg == WM_PRINT {
            return DefWindowProcW(hwnd, msg, wp, lp);
        }
        if msg == WM_PRINTCLIENT {
            let dc = HDC(wp.0 as _);
            let Ok(view) = cell.try_borrow() else {
                return LRESULT(0);
            };
            view.paint(hwnd, dc);
            let children = view
                .controls
                .into_iter()
                .chain([view.nav, view.apps])
                .collect::<Vec<_>>();
            drop(view);
            for control in children {
                if !IsWindowVisible(control).as_bool() {
                    continue;
                }
                let mut origin = windows::Win32::Foundation::POINT::default();
                let mut rect = RECT::default();
                if GetClientRect(control, &mut rect).is_err() {
                    continue;
                }
                MapWindowPoints(Some(control), Some(hwnd), std::slice::from_mut(&mut origin));
                let saved = SaveDC(dc);
                let _ = OffsetViewportOrgEx(dc, origin.x, origin.y, None);
                IntersectClipRect(dc, 0, 0, rect.right, rect.bottom);
                let id = GetDlgCtrlID(control) as usize;
                if matches!(id, APPS | ACTIVATE) {
                    let mut state = windows::Win32::UI::Controls::ODS_FLAGS(0);
                    if !windows::Win32::UI::Input::KeyboardAndMouse::IsWindowEnabled(control)
                        .as_bool()
                    {
                        state.0 |= ODS_DISABLED.0;
                    }
                    if GetFocus() == control {
                        state.0 |= ODS_FOCUS.0;
                    }
                    if let Ok(view) = cell.try_borrow() {
                        view.draw_button(&DRAWITEMSTRUCT {
                            CtlID: id as u32,
                            hwndItem: control,
                            hDC: dc,
                            rcItem: rect,
                            itemState: state,
                            ..Default::default()
                        });
                    }
                } else {
                    SendMessageW(
                        control,
                        WM_PRINT,
                        Some(wp),
                        Some(LPARAM(
                            (PRF_CLIENT | PRF_CHILDREN | PRF_ERASEBKGND) as isize,
                        )),
                    );
                }
                let _ = RestoreDC(dc, saved);
            }
            return LRESULT(0);
        }
        let Ok(mut view) = cell.try_borrow_mut() else {
            return DefWindowProcW(hwnd, msg, wp, lp);
        };
        match msg {
            WM_DRAWITEM if lp.0 != 0 => {
                if view.draw_row(&*(lp.0 as *const DRAWITEMSTRUCT)) {
                    return LRESULT(1);
                }
            }
            WM_PAINT => {
                let mut paint = PAINTSTRUCT::default();
                let dc = BeginPaint(hwnd, &mut paint);
                view.paint(hwnd, dc);
                let _ = EndPaint(hwnd, &paint);
            }
            WM_ERASEBKGND => return LRESULT(1),
            WM_CTLCOLORSTATIC | WM_CTLCOLOREDIT | WM_CTLCOLORLISTBOX => {
                let dc = HDC(wp.0 as _);
                let palette = Palette::new(view.theme);
                let child = HWND(lp.0 as _);
                if msg == WM_CTLCOLORSTATIC || child == view.nav || child == view.controls[LIST] {
                    let mut bounds = RECT::default();
                    let _ = GetClientRect(child, &mut bounds);
                    view.control_backdrop(child, dc, bounds);
                    SetTextColor(dc, rgb(palette.ink));
                    SetBkMode(dc, TRANSPARENT);
                    return LRESULT(GetStockObject(NULL_BRUSH).0 as isize);
                }
                let color = if child == view.controls[EDIT] {
                    view.search_field(hwnd, &view.geometry(hwnd))
                        .map_or(palette.edit, |field| {
                            palette.field(view.glass.as_ref(), field)
                        })
                } else {
                    palette.edit
                };
                return LRESULT(palette.edit_brush(dc, color));
            }
            WM_SIZE | prismglass_display::chrome::LAYOUT_CHANGED => view.resize(hwnd, false),
            WM_DPICHANGED => {
                let rect = &*(lp.0 as *const RECT);
                let _ = SetWindowPos(
                    hwnd,
                    None,
                    rect.left,
                    rect.top,
                    rect.right - rect.left,
                    rect.bottom - rect.top,
                    SWP_NOZORDER | SWP_NOACTIVATE,
                );
                view.resize(hwnd, true);
            }
            WM_GETMINMAXINFO => {
                let info = &mut *(lp.0 as *mut MINMAXINFO);
                let geo = view.geometry(hwnd);
                info.ptMinTrackSize.x = geo.px(380.);
                info.ptMinTrackSize.y = geo.px(480.);
            }
            WM_COMMAND => match (wp.0 & 0xffff, (wp.0 >> 16) as u32) {
                (APPS, BN_CLICKED) => {
                    if IsWindowVisible(view.nav).as_bool() {
                        let _ = PostMessageW(
                            Some(view.owner),
                            COMMAND,
                            WPARAM(12),
                            LPARAM(hwnd.0 as isize),
                        );
                    } else {
                        let mut choices: Vec<_> = PAGES
                            .iter()
                            .enumerate()
                            .map(|(i, p)| (p.0, i == view.page))
                            .collect();
                        choices.push(("应用中心", false));
                        let button = view.apps;
                        let owner = view.owner;
                        let nav = view.nav;
                        drop(view);
                        match crate::appearance::menu(button, &choices) {
                            Ok(Some(index)) if index < PAGES.len() => {
                                SendMessageW(nav, LB_SETCURSEL, Some(WPARAM(index)), None);
                                let _ = PostMessageW(
                                    Some(hwnd),
                                    WM_COMMAND,
                                    WPARAM(NAVIGATION | ((LBN_SELCHANGE as usize) << 16)),
                                    LPARAM(nav.0 as isize),
                                );
                            }
                            Ok(Some(_)) => {
                                let _ = PostMessageW(
                                    Some(owner),
                                    COMMAND,
                                    WPARAM(12),
                                    LPARAM(hwnd.0 as isize),
                                );
                            }
                            _ => {}
                        }
                        return LRESULT(0);
                    }
                }
                (NAVIGATION, LBN_SELCHANGE) => {
                    let selected = SendMessageW(view.nav, LB_GETCURSEL, None, None).0;
                    if (0..PAGES.len() as isize).contains(&selected) {
                        view.page = selected as usize;
                        let _ = SetWindowTextW(view.controls[EDIT], w!(""));
                        view.filter();
                        let title = wide(&format!("PrismGlass 设置 · {}", PAGES[view.page].0));
                        let _ = SetWindowTextW(hwnd, PCWSTR(title.as_ptr()));
                    }
                }
                (SEARCH, EN_CHANGE) => view.filter(),
                (SEARCH, EN_SETFOCUS | EN_KILLFOCUS) => {
                    if let Some(field) = view.search_field(hwnd, &view.geometry(hwnd)) {
                        let _ = InvalidateRect(Some(hwnd), Some(&field), false);
                    }
                }
                (RESULTS, LBN_DBLCLK) | (ACTIVATE, BN_CLICKED) => view.activate(hwnd),
                (TEXT_SCALE, CBN_SELCHANGE) => view.scale(hwnd),
                _ => {}
            },
            WM_CLOSE => {
                let _ = ShowWindow(hwnd, SW_HIDE);
            }
            WM_NCDESTROY => {
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                drop(view);
                return DefWindowProcW(hwnd, msg, wp, lp);
            }
            _ => {
                // Default handling of WM_WINDOWPOSCHANGED sends WM_SIZE synchronously.
                drop(view);
                return DefWindowProcW(hwnd, msg, wp, lp);
            }
        }
        LRESULT(0)
    }
}

pub struct Preferences {
    hwnd: HWND,
    view: Box<RefCell<View>>,
}

impl Preferences {
    pub fn new(owner: HWND, root: &Path, theme: Theme, full: bool) -> Result<Self> {
        let path = root.join("welcome.json");
        let text_scale = fs::read(&path)
            .ok()
            .and_then(|bytes| serde_json::from_slice::<serde_json::Value>(&bytes).ok())
            .and_then(|data| data["textScale"].as_u64())
            .and_then(|scale| {
                SCALES
                    .iter()
                    .find(|&&value| u64::from(value) == scale)
                    .copied()
            })
            .unwrap_or(100);
        let view = Box::new(RefCell::new(View {
            owner,
            controls: [HWND::default(); 6],
            nav: HWND::default(),
            apps: HWND::default(),
            page: 0,
            matches: Vec::new(),
            text_scale,
            theme,
            font: Font(HFONT::default()),
            path,
            full,
            glass: None,
            appearance: full
                .then(|| crate::appearance::Appearance::load(root).ok())
                .flatten(),
        }));
        unsafe {
            let instance = HINSTANCE(GetModuleHandleW(None)?.0);
            if GetClassInfoW(Some(instance), CLASS, &mut WNDCLASSW::default()).is_err()
                && RegisterClassW(&WNDCLASSW {
                    lpfnWndProc: Some(procedure),
                    hInstance: instance,
                    lpszClassName: CLASS,
                    hCursor: LoadCursorW(None, IDC_ARROW)?,
                    ..Default::default()
                }) == 0
            {
                return Err(windows::core::Error::from_win32().into());
            }
            let hwnd = CreateWindowExW(
                WS_EX_CONTROLPARENT,
                CLASS,
                w!("PrismGlass 设置 · 开始使用"),
                WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN,
                CW_USEDEFAULT,
                CW_USEDEFAULT,
                850,
                570,
                Some(owner),
                None,
                Some(instance),
                Some((&*view as *const RefCell<View>).cast()),
            )?;
            let window = Self { hwnd, view };
            let children = [
                (w!("Static"), w!("搜索设置"), WINDOW_STYLE(0), 0),
                (
                    w!("Edit"),
                    w!(""),
                    WS_TABSTOP | WINDOW_STYLE(ES_AUTOHSCROLL as u32),
                    SEARCH,
                ),
                (
                    w!("ListBox"),
                    w!(""),
                    WS_TABSTOP
                        | WS_VSCROLL
                        | WINDOW_STYLE(
                            (LBS_NOTIFY
                                | LBS_NOINTEGRALHEIGHT
                                | LBS_OWNERDRAWFIXED
                                | LBS_HASSTRINGS) as u32,
                        ),
                    RESULTS,
                ),
                (w!("Static"), w!("文字大小"), WINDOW_STYLE(0), 0),
                (
                    w!("ComboBox"),
                    w!(""),
                    WS_TABSTOP | WS_VSCROLL | WINDOW_STYLE(CBS_DROPDOWNLIST as u32),
                    TEXT_SCALE,
                ),
                (
                    w!("Button"),
                    w!("打开所选"),
                    WS_TABSTOP | WINDOW_STYLE(BS_OWNERDRAW as u32),
                    ACTIVATE,
                ),
            ];
            for (index, (kind, label, style, id)) in children.into_iter().enumerate() {
                let control = CreateWindowExW(
                    WINDOW_EX_STYLE(0),
                    kind,
                    label,
                    WS_CHILD | WS_VISIBLE | style,
                    0,
                    0,
                    1,
                    1,
                    Some(hwnd),
                    Some(HMENU(id as _)),
                    Some(instance),
                    None,
                )?;
                window.view.borrow_mut().controls[index] = control;
                if id == TEXT_SCALE {
                    windows::Win32::UI::Shell::SetWindowSubclass(
                        control,
                        Some(scale_selector),
                        TEXT_SCALE,
                        0,
                    )
                    .ok()?;
                }
                if id == RESULTS {
                    windows::Win32::UI::Shell::SetWindowSubclass(
                        control,
                        Some(result_list),
                        RESULTS,
                        0,
                    )
                    .ok()?;
                }
            }
            {
                let mut state = window.view.borrow_mut();
                state.nav = CreateWindowExW(
                    WINDOW_EX_STYLE(0),
                    w!("ListBox"),
                    w!("设置分类"),
                    WS_CHILD
                        | WS_VISIBLE
                        | WS_TABSTOP
                        | WS_VSCROLL
                        | WINDOW_STYLE(
                            (LBS_NOTIFY
                                | LBS_OWNERDRAWFIXED
                                | LBS_HASSTRINGS
                                | LBS_NOINTEGRALHEIGHT) as u32,
                        ),
                    0,
                    0,
                    1,
                    1,
                    Some(hwnd),
                    Some(HMENU(NAVIGATION as _)),
                    Some(instance),
                    None,
                )?;
                state.apps = CreateWindowExW(
                    WINDOW_EX_STYLE(0),
                    w!("Button"),
                    w!("应用中心"),
                    WS_CHILD | WS_VISIBLE | WS_TABSTOP | WINDOW_STYLE(BS_OWNERDRAW as u32),
                    0,
                    0,
                    1,
                    1,
                    Some(hwnd),
                    Some(HMENU(APPS as _)),
                    Some(instance),
                    None,
                )?;
                for (page, _) in PAGES {
                    let name = wide(page);
                    SendMessageW(
                        state.nav,
                        LB_ADDSTRING,
                        None,
                        Some(LPARAM(name.as_ptr() as isize)),
                    );
                }
                SendMessageW(state.nav, LB_SETCURSEL, Some(WPARAM(0)), None);
                let combo = state.controls[COMBO];
                for scale in SCALES {
                    let text = wide(&format!("{scale}%"));
                    SendMessageW(
                        combo,
                        CB_ADDSTRING,
                        None,
                        Some(LPARAM(text.as_ptr() as isize)),
                    );
                }
                let selected = SCALES
                    .iter()
                    .position(|scale| *scale == text_scale)
                    .unwrap_or(1);
                SendMessageW(combo, CB_SETCURSEL, Some(WPARAM(selected)), None);
                state.resize(hwnd, true);
                state.filter();
            }
            prismglass_display::chrome::attach(hwnd, theme == Theme::Astro)?;
            prismglass_display::chrome::set_drag_height(hwnd, 52);
            window.theme(theme);
            Ok(window)
        }
    }

    pub fn update_appearance(&self, appearance: &crate::appearance::Appearance) {
        let mut view = self.view.borrow_mut();
        view.appearance = Some(appearance.clone());
        let _ = unsafe { InvalidateRect(Some(view.controls[LIST]), None, false) };
    }

    pub fn theme(&self, theme: Theme) {
        let mut view = self.view.borrow_mut();
        if view.theme != theme {
            view.theme = theme;
            view.glass = None;
        }
        drop(view);
        prismglass_display::chrome::set_dark(self.hwnd, theme == Theme::Astro);
        unsafe {
            let _ = RedrawWindow(
                Some(self.hwnd),
                None,
                None,
                RDW_INVALIDATE | RDW_ERASE | RDW_ALLCHILDREN,
            );
        }
    }

    pub fn hero_bounds(&self) -> Option<RECT> {
        if !unsafe { IsWindowVisible(self.hwnd) }.as_bool() {
            return None;
        }
        let mut r = RECT::default();
        unsafe {
            GetClientRect(self.hwnd, &mut r).ok()?;
        }
        let mut origin = windows::Win32::Foundation::POINT {
            x: r.left,
            y: r.top,
        };
        if !unsafe { ClientToScreen(self.hwnd, &mut origin) }.as_bool() {
            return None;
        }
        Some(RECT {
            left: origin.x,
            top: origin.y,
            right: origin.x + r.right - r.left,
            bottom: origin.y + r.bottom - r.top,
        })
    }

    pub fn set_hero(&self, width: u32, height: u32, pixels: Vec<u8>) {
        let Some(glass) = GlassBackdrop::new(width as i32, height as i32, &pixels) else {
            return;
        };
        self.view.borrow_mut().glass = Some(glass);
        let _ = unsafe {
            RedrawWindow(
                Some(self.hwnd),
                None,
                None,
                RDW_INVALIDATE | RDW_ALLCHILDREN,
            )
        };
    }

    pub fn show(&self, work: RECT) -> Result<()> {
        let dpi = f64::from(unsafe { GetDpiForWindow(self.hwnd) }.max(96)) / 96.;
        let width = ((985. * dpi).round() as i32).min(work.right - work.left);
        let height = ((700. * dpi).round() as i32).min(work.bottom - work.top);
        unsafe {
            if IsIconic(self.hwnd).as_bool() {
                let _ = ShowWindow(self.hwnd, SW_RESTORE);
            }
            SetWindowPos(
                self.hwnd,
                None,
                work.left + (work.right - work.left - width) / 2,
                work.top + (work.bottom - work.top - height) / 2,
                width,
                height,
                SWP_NOZORDER | SWP_SHOWWINDOW,
            )?;
            let _ = SetForegroundWindow(self.hwnd);
            let _ = SetFocus(Some(self.view.borrow().controls[EDIT]));
        }
        Ok(())
    }

    pub fn handles(&self, msg: &MSG) -> bool {
        unsafe {
            if !IsWindowVisible(self.hwnd).as_bool()
                || (msg.hwnd != self.hwnd && !IsChild(self.hwnd, msg.hwnd).as_bool())
            {
                return false;
            }
            if msg.message == WM_KEYDOWN {
                let view = self.view.borrow();
                let key = msg.wParam.0 as u16;
                if key == u16::from(b'F') && GetKeyState(i32::from(VK_CONTROL.0)) < 0 {
                    let _ = SetFocus(Some(view.controls[EDIT]));
                    return true;
                }
                if key == VK_DOWN.0 && GetFocus() == view.controls[EDIT] {
                    let _ = SetFocus(Some(view.controls[LIST]));
                    return true;
                }
                if key == VK_RETURN.0
                    && [
                        view.controls[EDIT],
                        view.controls[LIST],
                        view.controls[BUTTON],
                    ]
                    .contains(&msg.hwnd)
                {
                    view.activate(self.hwnd);
                    return true;
                }
                if key == VK_ESCAPE.0 {
                    let _ = ShowWindow(self.hwnd, SW_HIDE);
                    return true;
                }
            }
            IsDialogMessageW(self.hwnd, msg).as_bool()
        }
    }

    pub fn verify(&self) -> Result<()> {
        let [_, search, list, _, _, button] = self.view.borrow().controls;
        unsafe {
            if !IsWindowVisible(self.hwnd).as_bool() {
                return Err("Native settings window did not become visible".into());
            }
            SetWindowTextW(search, w!("向左"))?;
            if SendMessageW(list, LB_GETCOUNT, None, None).0 != 1 {
                return Err("Native settings did not find the left Dock entry".into());
            }
            PostMessageW(
                Some(self.hwnd),
                WM_COMMAND,
                WPARAM(ACTIVATE),
                LPARAM(button.0 as isize),
            )?;
        }
        Ok(())
    }
}

impl Drop for Preferences {
    fn drop(&mut self) {
        let _ = unsafe { DestroyWindow(self.hwnd) };
    }
}
