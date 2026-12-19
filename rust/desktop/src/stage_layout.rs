use super::*;
use windows::Win32::{
    Foundation::POINT,
    Graphics::Gdi::{GetMonitorInfoW, MONITORINFO},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Layout {
    Auto,
    Columns,
    Grid,
    Preserve,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Options {
    layout: Layout,
    remember: bool,
    limit: [i32; 2],
    pub hide_covered: bool,
    pub locked: bool,
}

impl Default for Options {
    fn default() -> Self {
        Self::read(&serde_json::Value::Null)
    }
}

impl Options {
    pub fn read(data: &serde_json::Value) -> Self {
        let percent = |key: &str| data[key].as_i64().unwrap_or(85).clamp(50, 100) as i32;
        Self {
            layout: match data["stageGroupLayout"].as_str() {
                Some("columns") => Layout::Columns,
                Some("grid") => Layout::Grid,
                Some("preserve") => Layout::Preserve,
                _ => Layout::Auto,
            },
            remember: data["stageSingleSize"] == "remember",
            limit: [percent("stageMaxWidth"), percent("stageMaxHeight")],
            hide_covered: data["stageHideCovered"] != false,
            locked: data["layoutLocked"] == true,
        }
    }
}

// StageManager.LayoutCells uses a 12 physical pixel gutter on every monitor.
// Auto and grid both use the square-root column count.
fn cells(work: RECT, count: usize, layout: Layout) -> Option<Vec<RECT>> {
    let n = i32::try_from(count).ok().filter(|n| *n > 0)?;
    let columns = if layout == Layout::Columns {
        n
    } else {
        (count as f64).sqrt().ceil() as i32
    };
    let rows = (n + columns - 1) / columns;
    let width = (work.right - work.left - 12 * (columns - 1)) / columns;
    let height = (work.bottom - work.top - 12 * (rows - 1)) / rows;
    if width < 1 || height < 1 {
        return None;
    }
    Some(
        (0..n)
            .map(|i| {
                let left = work.left + i % columns * (width + 12);
                let top = work.top + i / columns * (height + 12);
                RECT {
                    left,
                    top,
                    right: left + width,
                    bottom: top + height,
                }
            })
            .collect(),
    )
}

#[derive(Clone, Copy)]
struct SizeLimits {
    min: [i32; 2],
    max: [i32; 2],
}

fn fit(
    old: RECT,
    cell: RECT,
    single: bool,
    options: Options,
    limits: Option<SizeLimits>,
) -> Option<RECT> {
    let w = cell.right - cell.left;
    let h = cell.bottom - cell.top;
    let mut width = old.right - old.left;
    let mut height = old.bottom - old.top;
    if let Some(limits) = limits {
        if single {
            width = width.min(w * options.limit[0] / 100);
            height = height.min(h * options.limit[1] / 100);
        } else {
            width = w;
            height = h;
        }
        width = limits.min[0].max(width.min(limits.max[0]));
        height = limits.min[1].max(height.min(limits.max[1]));
    }
    if width < 1 || height < 1 || width > w || height > h {
        return None;
    }
    let left = if single {
        old.left.clamp(cell.left, cell.right - width)
    } else {
        cell.left + (w - width) / 2
    };
    let top = if single {
        old.top.clamp(cell.top, cell.bottom - height)
    } else {
        cell.top + (h - height) / 2
    };
    Some(RECT {
        left,
        top,
        right: left + width,
        bottom: top + height,
    })
}

fn monitor_info(work: RECT) -> Option<MONITORINFO> {
    unsafe {
        let monitor = MonitorFromRect(&work, MONITOR_DEFAULTTONEAREST);
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        GetMonitorInfoW(monitor, &mut info)
            .as_bool()
            .then_some(info)
    }
}

fn covers(window: RECT, area: RECT) -> bool {
    window.left <= area.left + 2
        && window.top <= area.top + 2
        && window.right >= area.right - 2
        && window.bottom >= area.bottom - 2
}

fn limits(hwnd: HWND) -> Option<SizeLimits> {
    unsafe {
        let mut info = MINMAXINFO {
            ptMinTrackSize: POINT {
                x: GetSystemMetrics(SM_CXMINTRACK),
                y: GetSystemMetrics(SM_CYMINTRACK),
            },
            ptMaxTrackSize: POINT {
                x: i32::MAX,
                y: i32::MAX,
            },
            ..Default::default()
        };
        let answered = SendMessageTimeoutW(
            hwnd,
            WM_GETMINMAXINFO,
            WPARAM(0),
            LPARAM((&raw mut info) as isize),
            SMTO_ABORTIFHUNG | SMTO_BLOCK,
            80,
            None,
        );
        (answered.0 != 0).then_some(SizeLimits {
            min: [info.ptMinTrackSize.x, info.ptMinTrackSize.y],
            max: [info.ptMaxTrackSize.x, info.ptMaxTrackSize.y],
        })
    }
}

// No layout is applied until every group member is known to fit. This lets
// a frozen, maximized or size-constrained window keep the entire group intact.
pub(super) fn arrange(
    work: RECT,
    members: &[HWND],
    options: Options,
) -> std::result::Result<Vec<RECT>, &'static str> {
    arrange_from(work, members, options, None)
}

pub(super) fn arrange_from(
    work: RECT,
    members: &[HWND],
    options: Options,
    standalone: Option<WINDOWPLACEMENT>,
) -> std::result::Result<Vec<RECT>, &'static str> {
    let single = members.len() == 1;
    if single && options.remember && standalone.is_none() || !single && options.layout == Layout::Preserve {
        return Err("");
    }
    let info = monitor_info(work).ok_or("显示器状态已变化，已保留窗口原位置。")?;
    let slots =
        cells(work, members.len(), options.layout).ok_or("可用空间不足，已保留窗口原位置。")?;
    members
        .iter()
        .zip(slots)
        .map(|(&hwnd, cell)| {
            let current = placement(hwnd).map_err(|_| "窗口状态已变化，已保留窗口原位置。")?;
            let mut old = standalone.unwrap_or(current).rcNormalPosition;
            let style = unsafe { GetWindowLongPtrW(hwnd, GWL_STYLE) } as u32;
            let tool =
                unsafe { GetWindowLongPtrW(hwnd, GWL_EXSTYLE) } as u32 & WS_EX_TOOLWINDOW.0 != 0;
            if !tool {
                let x = info.rcWork.left - info.rcMonitor.left;
                let y = info.rcWork.top - info.rcMonitor.top;
                old = RECT {
                    left: old.left + x,
                    right: old.right + x,
                    top: old.top + y,
                    bottom: old.bottom + y,
                };
            }
            let maximized = current.showCmd == SW_SHOWMAXIMIZED.0 as u32
                || current.showCmd == SW_SHOWMINIMIZED.0 as u32
                    && current.flags.0 & WPF_RESTORETOMAXIMIZED.0 != 0;
            if maximized
                || style & (WS_CAPTION.0 | WS_THICKFRAME.0) == 0 && covers(old, info.rcMonitor)
            {
                return Err(if single {
                    ""
                } else {
                    "组内有最大化或全屏窗口，已保留各窗口状态。"
                });
            }
            let size = if style & WS_THICKFRAME.0 != 0 {
                Some(limits(hwnd).ok_or("窗口暂未响应尺寸查询，已保留窗口原位置。")?)
            } else {
                None
            };
            fit(old, cell, single, options, size)
                .ok_or("窗口最小尺寸超过可用区域，已保留窗口原位置。")
        })
        .collect()
}

#[derive(Default, Clone, Copy)]
pub(crate) struct Coverage {
    pub covered: bool,
    pub edge_eligible: bool,
}

struct CoverageSearch {
    screen: MONITORINFO,
    result: Coverage,
}

// EnumWindows reports Z order. Only the foremost visible application
// intersecting this monitor may suppress its stage strip.
unsafe extern "system" fn first_app(hwnd: HWND, value: LPARAM) -> BOOL {
    unsafe {
        let view = &mut *(value.0 as *mut CoverageSearch);
        let mut pid = 0;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        if pid == std::process::id()
            || !IsWindowVisible(hwnd).as_bool()
            || IsIconic(hwnd).as_bool()
            || GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32
                & (WS_EX_TRANSPARENT.0 | WS_EX_NOACTIVATE.0)
                != 0
            || crate::desktop_icons::is_shell_surface(hwnd)
        {
            return BOOL(1);
        }
        let Ok(bounds) = window_rect(hwnd) else {
            return BOOL(1);
        };
        let display = view.screen.rcMonitor;
        if bounds.right.min(display.right) - bounds.left.max(display.left) <= 8
            || bounds.bottom.min(display.bottom) - bounds.top.max(display.top) <= 8
        {
            return BOOL(1);
        }
        let mut cloaked = 0_u32;
        let _ = DwmGetWindowAttribute(hwnd, DWMWA_CLOAKED, (&raw mut cloaked).cast(), 4);
        if cloaked != 0 {
            return BOOL(1);
        }
        let maximized = IsZoomed(hwnd).as_bool() && covers(bounds, view.screen.rcWork);
        view.result = Coverage {
            covered: maximized || covers(bounds, display),
            edge_eligible: maximized
                && GetWindowLongPtrW(hwnd, GWL_STYLE) as u32 & WS_CAPTION.0 == WS_CAPTION.0,
        };
        BOOL(0)
    }
}

pub(crate) fn coverage(work: RECT) -> Coverage {
    let Some(screen) = monitor_info(work) else {
        return Coverage::default();
    };
    let mut view = CoverageSearch {
        screen,
        result: Coverage::default(),
    };
    unsafe {
        let _ = EnumWindows(Some(first_app), LPARAM((&raw mut view) as isize));
    }
    view.result
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn stage_grid_and_columns_follow_the_reference_physical_gap() {
        let work = RECT {
            left: -1024,
            top: 36,
            right: 0,
            bottom: 848,
        };
        let grid = cells(work, 3, Layout::Grid).unwrap();
        assert_eq!(grid, cells(work, 3, Layout::Auto).unwrap());
        assert_eq!(grid[0].right, -518);
        assert_eq!(grid[2].top, 448);
        assert_eq!(grid[1].left - grid[0].right, 12);
        let columns = cells(work, 3, Layout::Columns).unwrap();
        assert_eq!(columns[2].top, 36);
        assert_eq!(columns[2].left - columns[1].right, 12);
        assert!(cells(work, 0, Layout::Auto).is_none());
    }

    #[test]
    fn stage_keeps_original_positions_or_centers_fixed_windows_as_requested() {
        let work = RECT {
            left: 40,
            top: 12,
            right: 1040,
            bottom: 812,
        };
        let old = RECT {
            left: 350,
            top: -16,
            right: 1350,
            bottom: 720,
        };
        let limits = Some(SizeLimits {
            min: [120, 80],
            max: [1800, 1200],
        });
        let fit_options = Options::read(
            &json!({"stageMaxWidth":75,"stageMaxHeight":46,"stageHideCovered":false,"layoutLocked":true}),
        );
        assert!(fit_options.locked && !fit_options.hide_covered);
        let single = fit(old, work, true, fit_options, limits).unwrap();
        assert_eq!(
            single,
            RECT {
                left: 290,
                top: 12,
                right: 1040,
                bottom: 412
            }
        );
        let fixed = fit(old, work, false, Options::default(), None).unwrap();
        assert_eq!(
            fixed,
            RECT {
                left: 40,
                top: 44,
                right: 1040,
                bottom: 780
            }
        );
        assert!(
            fit(
                old,
                RECT { right: 310, ..work },
                false,
                Options::default(),
                None
            )
            .is_none()
        );
        let preserve =
            Options::read(&json!({"stageGroupLayout":"preserve","stageSingleSize":"remember"}));
        assert_eq!(arrange(work, &[HWND::default(); 2], preserve), Err(""));
        assert_eq!(arrange(work, &[HWND::default()], preserve), Err(""));
    }
}
