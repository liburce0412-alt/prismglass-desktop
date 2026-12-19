use std::{
    cell::RefCell,
    fs::File,
    io::Read,
    path::{Path, PathBuf},
    sync::mpsc::{self, Receiver, TryRecvError},
    thread,
    time::{Duration, Instant},
};

use chrono::DateTime;
#[cfg(test)]
use prismglass_weather::Source;
use prismglass_display::chrome;
use prismglass_weather::{
    Forecast, Icon, Place, Reading, State, WeatherClient, now_ms, read_cached,
};
use prismglass_widgets::{Daylight, WeatherSky, WeatherTile};
use windows::{
    Win32::{
        Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM},
        Graphics::Gdi::*,
        System::{LibraryLoader::GetModuleHandleW, SystemServices::SS_OWNERDRAW},
        UI::{
            Controls::{DRAWITEMSTRUCT, ODS_DISABLED, ODS_FOCUS, ODS_SELECTED},
            HiDpi::{GetDpiForMonitor, GetDpiForWindow, MDT_EFFECTIVE_DPI},
            Input::Ime::{GCS_COMPSTR, ImmGetCompositionStringW, ImmGetContext, ImmReleaseContext},
            Input::KeyboardAndMouse::{EnableWindow, VK_RETURN},
            WindowsAndMessaging::*,
        },
    },
    core::{PCWSTR, w},
};

use crate::{
    Result,
    addons::{empty_display_scope, fit_tool_rect},
    app_center::paint::{self, Face, Font, GlassBackdrop, Palette},
    desktop::save_json,
    startup::Theme,
};

#[path = "weather_scene.rs"]
mod scene;
const CLASS: PCWSTR = w!("PrismGlassRustWeather");
const TIMER: usize = 1;
const SEARCH: usize = 2;
const USE_CITY: usize = 3;
const REFRESH: usize = 4;
const FORECAST: usize = 5;
const STATUS: usize = 6;
const CITY_LABEL: usize = 7;
const RESULTS: usize = 8;
pub const WEATHER_UPDATED: u32 = WM_APP + 33;
pub const WEATHER_VISIBILITY: u32 = WM_APP + 34;
const RETRY_MS: i64 = 15 * 60_000;

pub struct WeatherWindow {
    hwnd: HWND,
    _state: Box<RefCell<View>>,
}

type Search = std::result::Result<Vec<Place>, prismglass_weather::Error>;

struct View {
    owner: HWND,
    root: PathBuf,
    city: Option<Place>,
    candidates: Vec<Place>,
    search: Option<Receiver<Search>>,
    refresh: Option<(Place, Receiver<Reading>)>,
    next_refresh: Option<i64>,
    latest: Option<Reading>,
    background: bool,
    display_scope: Option<RECT>,
    presented: bool,
    placed_on_open: bool,
    theme: Theme,
    control_font: Font,
    scale: f64,
    backdrop: Option<GlassBackdrop>,
    backdrop_sample: Option<(RECT, u64, Theme, Instant)>,
    city_label: HWND,
    query: HWND,
    search_button: HWND,
    list: HWND,
    use_button: HWND,
    status: HWND,
    data: HWND,
    refresh_button: HWND,
}

fn text(hwnd: HWND, value: &str) -> Result<()> {
    let wide: Vec<_> = value.encode_utf16().chain([0]).collect();
    unsafe {
        SetWindowTextW(hwnd, PCWSTR(wide.as_ptr()))?;
        // An owner-drawn Static can update its accessible name without repainting.
        // Queue painting after the city and forecast transaction releases View.
        let _ = InvalidateRect(Some(hwnd), None, false);
    }
    Ok(())
}

fn read_text(hwnd: HWND) -> String {
    let mut wide = [0u16; 256];
    let count = unsafe { GetWindowTextW(hwnd, &mut wide) };
    String::from_utf16_lossy(&wide[..count.max(0) as usize])
}

pub(crate) fn load_place(root: &Path) -> Result<Option<Place>> {
    let file = match File::open(root.join("weather-location.json")) {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.into()),
    };
    if file.metadata()?.len() > 4096 {
        return Err("天气城市设置过大".into());
    }
    let saved: serde_json::Value = serde_json::from_reader(file.take(4096))?;
    Ok(Some(Place::new(
        saved["name"].as_str().ok_or("天气城市设置缺少名称")?,
        saved["latitude"].as_f64().ok_or("天气城市设置缺少纬度")?,
        saved["longitude"].as_f64().ok_or("天气城市设置缺少经度")?,
    )?))
}

pub fn cached_widget_weather(root: &Path) -> Result<(Option<Daylight>, Option<WeatherTile>)> {
    let Some(city) = load_place(root)? else {
        return Ok((None, None));
    };
    let reading = read_cached(&city, &root.join("weather-cache"));
    Ok((daylight(&city, &reading), Some(tile(&city, &reading))))
}

pub(crate) fn sidebar_weather(root: &Path) -> Result<Option<serde_json::Value>> {
    let Some(city) = load_place(root)? else {
        return Ok(None);
    };
    let reading = read_cached(&city, &root.join("weather-cache"));
    Ok(Some(reading.sidebar_payload(&city)))
}

fn daylight(city: &Place, reading: &Reading) -> Option<Daylight> {
    if !reading.ready {
        return None;
    }
    let sample = reading.forecast.as_ref()?;
    let to_millis = |value: &str| {
        let local = chrono::NaiveDateTime::parse_from_str(value, "%Y-%m-%dT%H:%M").ok()?;
        local
            .and_utc()
            .timestamp_millis()
            .checked_sub(i64::from(sample.utc_offset_seconds) * 1000)
    };
    let sunrise_ms = sample.sunrise.as_deref().and_then(to_millis)?;
    let sunset_ms = sample.sunset.as_deref().and_then(to_millis)?;
    let expires_ms = reading.expires_at?;
    Some(Daylight {
        city: city.name().to_owned(),
        sunrise_ms,
        sunset_ms,
        expires_ms,
        utc_offset_seconds: sample.utc_offset_seconds,
    })
}

fn kind(icon: Icon) -> (WeatherSky, &'static str) {
    match icon {
        Icon::Clear => (WeatherSky::Clear, "晴"),
        Icon::PartlyCloudy => (WeatherSky::Cloud, "晴间多云"),
        Icon::Cloudy => (WeatherSky::Cloud, "多云"),
        Icon::Overcast => (WeatherSky::Cloud, "阴"),
        Icon::Fog => (WeatherSky::Fog, "雾"),
        Icon::Rain => (WeatherSky::Rain, "雨"),
        Icon::Snow => (WeatherSky::Snow, "雪"),
        Icon::Showers => (WeatherSky::Rain, "阵雨"),
        Icon::Thunderstorm => (WeatherSky::Rain, "雷雨"),
        Icon::Unknown => (WeatherSky::Unknown, "天气状况未知"),
    }
}

fn tile(city: &Place, reading: &Reading) -> WeatherTile {
    let forecast = reading.forecast.as_ref();
    let (sky, condition) = forecast.map_or((WeatherSky::Unknown, ""), |value| kind(value.icon));
    WeatherTile {
        city: city.name().to_owned(),
        sky,
        condition: forecast
            .and_then(|value| value.condition_text.as_deref())
            .unwrap_or(condition)
            .to_owned(),
        status: match reading.state {
            State::Fresh => "刚更新",
            State::Aged => "较早样本",
            State::Cached => "本机缓存",
            State::Expired => "缓存已过期",
            State::Unavailable => "暂无天气数据",
        },
        source: forecast.map(Forecast::source_label).unwrap_or_default(),
        sample_local: forecast.and_then(Forecast::sample_local_label),
        temperature: forecast.map(|sample| sample.temp),
        high: forecast.and_then(|sample| sample.high),
        low: forecast.and_then(|sample| sample.low),
        humidity: forecast.and_then(|sample| sample.humidity_percent),
        night: forecast.and_then(|sample| sample.is_day).map(|day| !day),
        expires_ms: reading.expires_at.and_then(|time| u64::try_from(time).ok()),
        ready: reading.ready,
        expired: reading.state == State::Expired,
    }
}

fn status(reading: &Reading) -> &'static str {
    reading.status_label()
}

fn timestamp(ms: i64, offset: i32) -> String {
    DateTime::from_timestamp_millis(ms)
        .and_then(|time| {
            chrono::FixedOffset::east_opt(offset).map(|zone| time.with_timezone(&zone))
        })
        .map_or_else(
            || "—".into(),
            |time| time.format("%Y-%m-%d %H:%M %:z").to_string(),
        )
}

fn summary(city: &Place, reading: &Reading) -> String {
    let state = status(reading);
    let Some(sample) = &reading.forecast else {
        return format!("{}\r\n{}", city.name(), state);
    };
    let source = sample.source_label();
    let (_, conditions) = kind(sample.icon);
    let conditions = sample.condition_text.as_deref().unwrap_or(conditions);
    let humidity = sample
        .humidity_percent
        .map_or_else(|| "—".into(), |value| format!("{value:.0}%"));
    let degree = |value: Option<f64>| value.map_or_else(|| "—".into(), |v| format!("{v:.1} °C"));
    let heading = if reading.state == State::Expired {
        "最近样本"
    } else {
        "气温"
    };
    format!(
        "{}\r\n{heading} {}    高 {}    低 {}    {conditions}    湿度 {humidity}\r\n来源 {source}    {state}\r\n数据 {}    抓取 {}\r\n有效期 {}",
        city.name(),
        degree(Some(sample.temp)),
        degree(sample.high),
        degree(sample.low),
        timestamp(sample.updated_at, sample.utc_offset_seconds),
        timestamp(sample.fetched_at, sample.utc_offset_seconds),
        reading.expires_at.map_or_else(
            || "—".into(),
            |expiry| timestamp(expiry, sample.utc_offset_seconds)
        ),
    )
}

fn pause(hwnd: HWND) {
    unsafe {
        let _ = KillTimer(Some(hwnd), TIMER);
    }
}

unsafe extern "system" fn procedure(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        if msg == WM_NCCREATE {
            let create = &*(lp.0 as *const CREATESTRUCTW);
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, create.lpCreateParams as isize);
        }
        let pointer = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const RefCell<View>;
        let Some(cell) = pointer.as_ref() else {
            return DefWindowProcW(hwnd, msg, wp, lp);
        };
        if msg == WM_ERASEBKGND {
            return LRESULT(1);
        }
        if let Ok(view) = cell.try_borrow() {
            match msg {
                WM_PAINT | WM_PRINTCLIENT => {
                    let mut ps = PAINTSTRUCT::default();
                    let dc = if msg == WM_PAINT {
                        BeginPaint(hwnd, &mut ps)
                    } else {
                        HDC(wp.0 as _)
                    };
                    let mut area = RECT::default();
                    let _ = GetClientRect(hwnd, &mut area);
                    view.paint_background(dc, area, 0, 0);
                    let px = |v: i32| (view.scale * v as f64).round() as i32;
                    let color = Palette::new(view.theme);
                    let title = view.city.as_ref().map_or("天气", |c| c.name());
                    let (inset, _) = chrome::header_insets(hwnd);
                    let x = (inset + px(10)).max(px(24));
                    paint::label(
                        dc,
                        paint::rect(x, 0, (px(301) - x).max(1), px(44)),
                        title,
                        [251, 253, 255],
                        px(17),
                        true,
                        DT_LEFT,
                    );
                    let field = view.search_field();
                    paint::round(
                        dc,
                        field,
                        px(12),
                        color.field(view.backdrop.as_ref(), field),
                        Some(
                            if windows::Win32::UI::Input::KeyboardAndMouse::GetFocus() == view.query
                            {
                                color.accent
                            } else {
                                color.line
                            },
                        ),
                    );
                    if msg == WM_PAINT {
                        let _ = EndPaint(hwnd, &ps);
                    }
                    return LRESULT(0);
                }
                WM_DRAWITEM if lp.0 != 0 => {
                    view.draw_control(hwnd, &*(lp.0 as *const DRAWITEMSTRUCT));
                    return LRESULT(1);
                }
                WM_CTLCOLOREDIT => {
                    let dc = HDC(wp.0 as _);
                    let colors = Palette::new(view.theme);
                    let field = colors.field(view.backdrop.as_ref(), view.search_field());
                    return LRESULT(colors.edit_brush(dc, field));
                }
                WM_CTLCOLORLISTBOX => {
                    let dc = HDC(wp.0 as _);
                    let mut area = RECT::default();
                    let mut origin = POINT::default();
                    let _ = GetClientRect(view.list, &mut area);
                    MapWindowPoints(
                        Some(view.list),
                        Some(hwnd),
                        std::slice::from_mut(&mut origin),
                    );
                    view.paint_background(dc, area, origin.x, origin.y);
                    SetBkMode(dc, TRANSPARENT);
                    return LRESULT(GetStockObject(NULL_BRUSH).0 as isize);
                }
                WM_COMMAND
                    if HWND(lp.0 as _) == view.query
                        && matches!((wp.0 >> 16) as u32, EN_SETFOCUS | EN_KILLFOCUS) =>
                {
                    let _ = InvalidateRect(Some(hwnd), Some(&view.search_field()), false);
                    return LRESULT(0);
                }
                _ => {}
            }
        }
        if msg == WM_CLOSE {
            let _ = ShowWindow(hwnd, SW_HIDE);
            if let Ok(mut view) = cell.try_borrow_mut() {
                view.presented = false;
                view.schedule(hwnd);
            }
            return LRESULT(0);
        }
        // DefWindowProc can repaint the client and children synchronously
        // (WM_PRINT, show, activation). These callbacks need a shared View.
        if !matches!(
            msg,
            WM_MOVING | WM_SIZING | WM_DPICHANGED | WM_COMMAND | WM_TIMER | WM_NCDESTROY
        ) {
            return DefWindowProcW(hwnd, msg, wp, lp);
        }
        if let Ok(mut view) = cell.try_borrow_mut() {
            let result = match msg {
                WM_MOVING | WM_SIZING
                    if view
                        .display_scope
                        .is_some_and(|rect| !empty_display_scope(rect)) =>
                {
                    fit_tool_rect(view.display_scope.unwrap(), &mut *(lp.0 as *mut RECT));
                    return LRESULT(1);
                }
                WM_DPICHANGED if !view.suspended() => {
                    view.position(hwnd, Some(*(lp.0 as *const RECT)))
                }
                WM_COMMAND | WM_TIMER if view.suspended() => return LRESULT(0),
                WM_COMMAND => match wp.0 & 0xffff {
                    0 if wp.0 >> 16 == EN_CHANGE as usize && HWND(lp.0 as _) == view.query => {
                        view.query_changed(hwnd)
                    }
                    SEARCH => view.search(hwnd),
                    USE_CITY => view.use_city(hwnd),
                    REFRESH => view.refresh(hwnd),
                    RESULTS if wp.0 >> 16 == LBN_DBLCLK as usize => view.use_city(hwnd),
                    _ => return DefWindowProcW(hwnd, msg, wp, lp),
                },
                WM_TIMER if wp.0 == TIMER => view.poll(hwnd),
                WM_NCDESTROY => {
                    SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                    return DefWindowProcW(hwnd, msg, wp, lp);
                }
                _ => {
                    drop(view);
                    return DefWindowProcW(hwnd, msg, wp, lp);
                }
            };
            if let Err(error) = result {
                let _ = text(view.status, &format!("天气操作失败：{error}"));
            }
            return LRESULT(0);
        }
        DefWindowProcW(hwnd, msg, wp, lp)
    }
}

impl View {
    fn search_field(&self) -> RECT {
        let px = |v: i32| (self.scale * v as f64).round() as i32;
        paint::rect(px(340), px(58), px(198), px(40))
    }

    fn paint_background(&self, dc: HDC, area: RECT, x: i32, y: i32) {
        if let Some(glass) = &self.backdrop {
            glass.paint(dc, area, x, y);
        } else {
            let colors = Palette::new(self.theme);
            let height = (404. * self.scale).max(1.) as f32;
            let tint = |row| {
                paint::mix(
                    colors.top,
                    colors.bottom,
                    (row as f32 / height).clamp(0., 1.),
                )
            };
            paint::gradient(dc, area, tint(y), tint(y + area.bottom - area.top));
        }
        scene::paint(self, dc, area, x, y);
    }

    fn draw_control(&self, parent: HWND, item: &DRAWITEMSTRUCT) {
        let bounds = item.rcItem;
        let dc = item.hDC;
        let mut origin = POINT::default();
        unsafe {
            MapWindowPoints(
                Some(item.hwndItem),
                Some(parent),
                std::slice::from_mut(&mut origin),
            );
        }
        self.paint_background(dc, bounds, origin.x + bounds.left, origin.y + bounds.top);
        let colors = Palette::new(self.theme);
        let px = |dip: i32| (f64::from(dip) * self.scale).round() as i32;
        let label = |y, h, content: &str, size, color, bold| {
            paint::label(
                dc,
                paint::rect(
                    0,
                    px(if item.CtlID as usize == FORECAST {
                        y - 43
                    } else {
                        y
                    }),
                    bounds.right,
                    px(h),
                ),
                content,
                color,
                px(size),
                bold,
                DT_LEFT,
            );
        };
        match item.CtlID as usize {
            FORECAST => {
                let white = [251, 253, 255];
                let mist = [219, 233, 249];
                let Some((reading, sample)) = self
                    .latest
                    .as_ref()
                    .and_then(|r| r.forecast.as_ref().map(|s| (r, s)))
                else {
                    label(
                        129,
                        44,
                        if self.city.is_some() {
                            "暂无天气数据"
                        } else {
                            "尚未选择城市"
                        },
                        25,
                        white,
                        true,
                    );
                    label(
                        177,
                        28,
                        if self.city.is_some() {
                            "检查网络连接后再刷新"
                        } else {
                            "搜索城市，查看当地天气"
                        },
                        15,
                        mist,
                        false,
                    );
                    return;
                };
                let (_, fallback) = kind(sample.icon);
                let condition = sample.condition_text.as_deref().unwrap_or(fallback);
                label(43, 88, &format!("{:.0}°", sample.temp), 76, white, false);
                label(
                    134,
                    30,
                    &format!("{condition} · {}", status(reading)),
                    17,
                    white,
                    true,
                );
                let degree =
                    |t: Option<f64>| t.map_or_else(|| "—".to_string(), |v| format!("{v:.0}°"));
                let humidity = sample
                    .humidity_percent
                    .map_or_else(|| "—".into(), |v| format!("{v:.0}%"));
                label(
                    171,
                    24,
                    &format!(
                        "高 {}   低 {}   湿度 {humidity}",
                        degree(sample.high),
                        degree(sample.low)
                    ),
                    15,
                    white,
                    false,
                );
                label(217, 28, &sample.source_label(), 15, white, true);
                let time = |ms| timestamp(ms, sample.utc_offset_seconds);
                label(
                    250,
                    23,
                    &format!("数据时间  {}", time(sample.updated_at)),
                    14,
                    mist,
                    false,
                );
                label(
                    274,
                    23,
                    &format!("抓取  {}", time(sample.fetched_at)),
                    14,
                    mist,
                    false,
                );
                if let Some(expires) = reading.expires_at {
                    label(
                        298,
                        23,
                        &format!("有效至  {}", time(expires)),
                        14,
                        mist,
                        false,
                    );
                }
            }
            CITY_LABEL => label(0, 36, "选择城市", 20, colors.ink, true),
            RESULTS => {
                if let Some(city) = self.candidates.get(item.itemID as usize) {
                    let selected = item.itemState.0 & ODS_SELECTED.0 != 0;
                    let focused = item.itemState.0 & ODS_FOCUS.0 != 0;
                    if selected || focused {
                        colors.face(
                            dc,
                            paint::inset(bounds, px(1)),
                            px(9),
                            if selected {
                                Face::Selected
                            } else {
                                Face::Hover
                            },
                            focused,
                        );
                    }
                    let mut line = bounds;
                    line.left += px(10);
                    line.right -= px(8);
                    paint::label(dc, line, city.name(), colors.ink, px(15), selected, DT_LEFT);
                }
            }
            STATUS => {
                let mut r = bounds;
                let mut chars: Vec<_> = read_text(item.hwndItem).encode_utf16().collect();
                unsafe {
                    let old = SelectObject(dc, self.control_font.0.into());
                    SetBkMode(dc, TRANSPARENT);
                    SetTextColor(dc, paint::rgb(colors.soft));
                    DrawTextW(
                        dc,
                        &mut chars,
                        &mut r,
                        DT_WORDBREAK | DT_END_ELLIPSIS | DT_NOPREFIX,
                    );
                    SelectObject(dc, old);
                }
            }
            _ => {
                let flags = item.itemState;
                let disabled = flags.0 & ODS_DISABLED.0 != 0;
                let selected = flags.0 & ODS_SELECTED.0 != 0;
                let focus = flags.0 & ODS_FOCUS.0 != 0;
                let id = item.CtlID as usize;
                let primary = id == USE_CITY || (id == SEARCH && self.candidates.is_empty());
                // The forecast art has its own dark sky in both appearances.
                let colors = if id == REFRESH {
                    Palette::new(Theme::Astro)
                } else {
                    colors
                };
                let ink = colors.face(
                    dc,
                    paint::inset(bounds, px(1).max(1)),
                    px(12),
                    Face::button(disabled, selected, primary),
                    focus,
                );
                paint::label(
                    dc,
                    bounds,
                    &read_text(item.hwndItem),
                    ink,
                    px(15),
                    true,
                    DT_CENTER,
                );
            }
        }
    }

    fn suspended(&self) -> bool {
        self.display_scope.is_some_and(empty_display_scope)
    }

    fn place_for_open(&mut self, hwnd: HWND, work: Option<RECT>) -> Result<()> {
        let Some(work) = work
            .or(self.display_scope)
            .filter(|area| !empty_display_scope(*area))
        else {
            return self.position(hwnd, None);
        };
        let mut rect = RECT::default();
        unsafe {
            GetWindowRect(hwnd, &mut rect)?;
        }
        if !self.placed_on_open
            || !(work.left..work.right).contains(&(rect.left + (rect.right - rect.left) / 2))
            || !(work.top..work.bottom).contains(&(rect.top + (rect.bottom - rect.top) / 2))
        {
            let mut dpi = 96;
            let mut dpi_y = 96;
            unsafe {
                let _ = GetDpiForMonitor(
                    MonitorFromRect(&work, MONITOR_DEFAULTTONEAREST),
                    MDT_EFFECTIVE_DPI,
                    &mut dpi,
                    &mut dpi_y,
                );
            }
            let width = ((666 * dpi.max(96) + 48) / 96) as i32;
            let height = ((404 * dpi_y.max(96) + 48) / 96) as i32;
            rect.left = work.left + (work.right - work.left - width) / 2;
            rect.top = work.top + (work.bottom - work.top - height) / 2;
            rect.right = rect.left + width;
            rect.bottom = rect.top + height;
        }
        fit_tool_rect(work, &mut rect);
        self.position(hwnd, Some(rect))?;
        self.placed_on_open = true;
        Ok(())
    }

    fn position(&mut self, hwnd: HWND, suggested: Option<RECT>) -> Result<()> {
        if self.suspended() || (self.display_scope.is_none() && suggested.is_none()) {
            return Ok(());
        }
        let mut rect = suggested.unwrap_or_default();
        unsafe {
            if suggested.is_none() {
                GetWindowRect(hwnd, &mut rect)?;
            }
            if let Some(scope) = self.display_scope {
                fit_tool_rect(scope, &mut rect);
            }
            SetWindowPos(
                hwnd,
                None,
                rect.left,
                rect.top,
                rect.right - rect.left,
                rect.bottom - rect.top,
                SWP_NOZORDER | SWP_NOACTIVATE,
            )?;
        }
        self.layout_controls(hwnd)
    }

    fn layout_controls(&mut self, hwnd: HWND) -> Result<()> {
        unsafe {
            let mut area = RECT::default();
            GetClientRect(hwnd, &mut area)?;
            let scale = (f64::from(GetDpiForWindow(hwnd).max(96)) / 96.0)
                .min(f64::from(area.right.max(1)) / 666.0)
                .min(f64::from(area.bottom.max(1)) / 404.0);
            let px = |units| (f64::from(units) * scale).round() as i32;
            let font = (self.scale != scale).then(|| Font::new(px(15), false));
            for (control, [x, y, width, height]) in self.controls() {
                MoveWindow(control, px(x), px(y), px(width), px(height), false)?;
                if let Some(font) = &font {
                    SendMessageW(
                        control,
                        WM_SETFONT,
                        Some(WPARAM(font.0.0 as usize)),
                        Some(LPARAM(0)),
                    );
                }
            }
            if let Some(font) = font {
                self.control_font = font;
                self.scale = scale;
            }
            SendMessageW(
                self.query,
                0x00d3,
                Some(WPARAM(3)),
                Some(LPARAM((px(8) * 0x10001) as isize)),
            );
            SendMessageW(
                self.list,
                LB_SETITEMHEIGHT,
                Some(WPARAM(0)),
                Some(LPARAM((px(36).max(1)) as isize)),
            );
            let show = if self.candidates.is_empty() {
                SW_HIDE
            } else {
                SW_SHOWNA
            };
            let _ = ShowWindow(self.list, show);
            let _ = ShowWindow(self.use_button, show);
            let _ = RedrawWindow(Some(hwnd), None, None, RDW_INVALIDATE | RDW_ALLCHILDREN);
        }
        Ok(())
    }

    fn controls(&self) -> [(HWND, [i32; 4]); 8] {
        let list_height = self.candidates.len().min(4) as i32 * 36;
        let button_y = 124 + list_height;
        let message_y = if self.candidates.is_empty() {
            116
        } else {
            button_y + 51
        };
        [
            (self.city_label, [341, 10, 218, 36]),
            (self.query, [344, 67, 190, 25]),
            (self.search_button, [546, 57, 98, 42]),
            (self.list, [340, 110, 304, list_height.max(1)]),
            (self.use_button, [340, button_y, 304, 40]),
            (self.refresh_button, [24, 344, 116, 38]),
            (self.status, [341, message_y, 302, 64]),
            (self.data, [24, 44, 269, 283]),
        ]
    }

    fn query_changed(&mut self, hwnd: HWND) -> Result<()> {
        // Dropping the old receiver prevents a slow lookup from repopulating a different query.
        if self.search.take().is_none() && self.candidates.is_empty() {
            return Ok(());
        }
        self.candidates.clear();
        unsafe {
            SendMessageW(self.list, LB_RESETCONTENT, None, None);
        }
        text(self.status, "")?;
        self.layout_controls(hwnd)?;
        self.schedule(hwnd);
        Ok(())
    }

    fn search(&mut self, hwnd: HWND) -> Result<()> {
        if self.search.is_some() {
            return Ok(());
        }
        let name = read_text(self.query);
        let (send, receive) = mpsc::sync_channel(1);
        thread::Builder::new()
            .name("PrismGlass city search".into())
            .spawn(move || {
                let _ = send.send(WeatherClient.search(&name, false));
            })?;
        self.search = Some(receive);
        self.candidates.clear();
        unsafe {
            SendMessageW(self.list, LB_RESETCONTENT, None, None);
        }
        text(self.status, "正在查找城市…")?;
        self.layout_controls(hwnd)?;
        self.schedule(hwnd);
        Ok(())
    }

    fn use_city(&mut self, hwnd: HWND) -> Result<()> {
        self.choose_city()?;
        self.refresh(hwnd)
    }

    fn choose_city(&mut self) -> Result<()> {
        let selected = unsafe { SendMessageW(self.list, LB_GETCURSEL, None, None) }.0 as usize;
        let place = self
            .candidates
            .get(selected)
            .ok_or("请先从列表中选择城市")?
            .clone();
        self.save_place(place)
    }

    fn save_place(&mut self, place: Place) -> Result<()> {
        load_place(&self.root)?;
        save_json(
            &self.root.join("weather-location.json"),
            &serde_json::to_value(&place)?,
        )?;
        self.city = Some(place);
        self.next_refresh = None;
        self.latest = None;
        // An older response may still finish its own cache write. It has a separate file.
        self.refresh = None;
        self.cached()?;
        self.notify_widgets();
        Ok(())
    }

    fn notify_widgets(&self) {
        if !self.owner.is_invalid() {
            unsafe {
                let _ = PostMessageW(Some(self.owner), WEATHER_UPDATED, WPARAM(0), LPARAM(0));
            }
        }
    }

    fn cache(&self) -> PathBuf {
        self.root.join("weather-cache")
    }

    fn redraw_scene(&self) {
        // WS_CLIPCHILDREN excludes the forecast and refresh button from
        // parent painting. Both controls draw their part of the same sky.
        if let Ok(parent) = unsafe { GetParent(self.data) } {
            let _ =
                unsafe { RedrawWindow(Some(parent), None, None, RDW_INVALIDATE | RDW_ALLCHILDREN) };
        }
    }

    fn cached(&mut self) -> Result<()> {
        self.latest = self
            .city
            .as_ref()
            .map(|city| read_cached(city, &self.cache()));
        let result = match (&self.city, &self.latest) {
            (Some(city), Some(reading)) => text(self.data, &summary(city, reading)),
            _ => text(self.data, "尚未选择城市\r\n选择城市后开始查询天气。"),
        };
        self.redraw_scene();
        result
    }

    fn refresh(&mut self, hwnd: HWND) -> Result<()> {
        if self.refresh.is_some() {
            return Ok(());
        }
        let city = self.city.clone().ok_or("请先选择城市")?;
        let cache = self.cache();
        let request_city = city.clone();
        let (send, receive) = mpsc::sync_channel(1);
        thread::Builder::new()
            .name("PrismGlass weather".into())
            .spawn(move || {
                let _ = send.send(WeatherClient.refresh(&request_city, &cache));
            })?;
        self.refresh = Some((city, receive));
        text(self.status, "正在刷新天气…")?;
        self.schedule(hwnd);
        Ok(())
    }

    fn schedule(&self, hwnd: HWND) {
        pause(hwnd);
        if self.suspended() {
            return;
        }
        unsafe {
            let _ = EnableWindow(self.search_button, self.search.is_none());
            let _ = EnableWindow(self.use_button, !self.candidates.is_empty());
            let _ = EnableWindow(
                self.refresh_button,
                self.city.is_some() && self.refresh.is_none(),
            );
        }
        let timeout = if self.search.is_some() || self.refresh.is_some() {
            Some(100)
        } else if self.background || unsafe { IsWindowVisible(hwnd) }.as_bool() {
            self.next_refresh
                .map(|time| (time - now_ms()).clamp(100, 3_600_000) as u32)
        } else {
            None
        };
        if let Some(timeout) = timeout {
            unsafe {
                SetTimer(Some(hwnd), TIMER, timeout, None);
            }
        }
    }

    fn poll(&mut self, hwnd: HWND) -> Result<()> {
        match self.search.as_ref().map(Receiver::try_recv) {
            Some(Ok(result)) => {
                self.search = None;
                match result {
                    Ok(candidates) => {
                        self.candidates = candidates;
                        for city in &self.candidates {
                            let name: Vec<_> = city.name().encode_utf16().chain([0]).collect();
                            unsafe {
                                SendMessageW(
                                    self.list,
                                    LB_ADDSTRING,
                                    None,
                                    Some(LPARAM(name.as_ptr() as isize)),
                                );
                            }
                        }
                        let status = if self.candidates.is_empty() {
                            "未找到匹配城市"
                        } else {
                            unsafe {
                                SendMessageW(self.list, LB_SETCURSEL, Some(WPARAM(0)), None);
                            }
                            "请选择城市"
                        };
                        text(self.status, status)?;
                    }
                    Err(error) => text(self.status, &format!("城市搜索失败：{error}"))?,
                }
                self.layout_controls(hwnd)?;
            }
            Some(Err(TryRecvError::Disconnected)) => {
                self.search = None;
                text(self.status, "城市搜索中断")?;
            }
            _ => {}
        }
        match self.refresh.as_ref().map(|(_, reply)| reply.try_recv()) {
            Some(Ok(reading)) => {
                if let Some((city, _)) = self.refresh.take() {
                    if self.city.as_ref() == Some(&city) {
                        text(self.data, &summary(&city, &reading))?;
                        text(self.status, status(&reading))?;
                        self.next_refresh = reading
                            .next_refresh_at
                            .or_else(|| Some(now_ms() + RETRY_MS));
                        self.latest = Some(reading);
                        self.redraw_scene();
                        self.notify_widgets();
                    }
                }
            }
            Some(Err(TryRecvError::Disconnected)) => {
                self.refresh = None;
                self.next_refresh = Some(now_ms() + RETRY_MS);
                text(self.status, "天气刷新中断")?;
            }
            _ => {}
        }
        if (self.background || unsafe { IsWindowVisible(hwnd) }.as_bool())
            && self.next_refresh.is_some_and(|time| time <= now_ms())
        {
            self.next_refresh = None;
            self.refresh(hwnd)?;
        }
        self.schedule(hwnd);
        Ok(())
    }
}

impl WeatherWindow {
    pub fn new(owner: HWND, root: PathBuf, display_scope: Option<RECT>) -> Result<Self> {
        let city = load_place(&root)?;
        let theme = crate::appearance::Appearance::load(&root)?.theme();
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
            let mut state = Box::new(RefCell::new(View {
                owner,
                root,
                city,
                candidates: vec![],
                search: None,
                refresh: None,
                next_refresh: None,
                latest: None,
                background: false,
                display_scope,
                presented: false,
                placed_on_open: false,
                theme,
                control_font: Font::new(15, false),
                scale: 0.,
                backdrop: None,
                backdrop_sample: None,
                city_label: HWND::default(),
                query: HWND::default(),
                search_button: HWND::default(),
                list: HWND::default(),
                use_button: HWND::default(),
                status: HWND::default(),
                data: HWND::default(),
                refresh_button: HWND::default(),
            }));
            let scale = GetDpiForWindow(owner).max(96) as f64 / 96.;
            let px = |dip| (f64::from(dip) * scale).round() as i32;
            let hwnd = CreateWindowExW(
                WS_EX_CONTROLPARENT,
                CLASS,
                w!("PrismGlass · 天气"),
                WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX | WS_CLIPCHILDREN,
                CW_USEDEFAULT,
                CW_USEDEFAULT,
                px(666),
                px(404),
                Some(owner),
                None,
                Some(instance),
                Some((&mut *state as *mut RefCell<View>).cast()),
            )?;
            let create =
                |class: PCWSTR, label: PCWSTR, style: WINDOW_STYLE, id: usize| -> Result<HWND> {
                    let control = CreateWindowExW(
                        WINDOW_EX_STYLE(0),
                        class,
                        label,
                        WS_CHILD | WS_VISIBLE | style,
                        0,
                        0,
                        0,
                        0,
                        Some(hwnd),
                        Some(HMENU(id as isize as _)),
                        Some(instance),
                        None,
                    )?;
                    Ok(control)
                };
            let window = Self {
                hwnd,
                _state: state,
            };
            chrome::attach(hwnd, theme == Theme::Astro)?;
            chrome::set_header_height(hwnd, 44);
            chrome::set_drag_height(hwnd, 44);
            let mut view = window._state.borrow_mut();
            let static_draw = WINDOW_STYLE(SS_OWNERDRAW.0);
            let button = WS_TABSTOP | WINDOW_STYLE(BS_OWNERDRAW as u32);
            view.city_label = create(w!("Static"), w!("选择城市"), static_draw, CITY_LABEL)?;
            view.query = create(
                w!("Edit"),
                w!(""),
                WS_TABSTOP | WINDOW_STYLE(ES_AUTOHSCROLL as u32),
                0,
            )?;
            SendMessageW(view.query, 0x00c5, Some(WPARAM(80)), None);
            SendMessageW(
                view.query,
                0x1501,
                Some(WPARAM(1)),
                Some(LPARAM(w!("城市名称").as_ptr() as isize)),
            );
            view.search_button = create(w!("Button"), w!("查找城市"), button, SEARCH)?;
            view.list = create(
                w!("ListBox"),
                w!(""),
                WS_TABSTOP
                    | WS_VSCROLL
                    | WINDOW_STYLE(
                        (LBS_NOTIFY | LBS_NOINTEGRALHEIGHT | LBS_OWNERDRAWFIXED | LBS_HASSTRINGS)
                            as u32,
                    ),
                RESULTS,
            )?;
            view.use_button = create(w!("Button"), w!("选择此城市"), button, USE_CITY)?;
            view.refresh_button = create(w!("Button"), w!("刷新天气"), button, REFRESH)?;
            view.status = create(
                w!("Static"),
                w!("输入城市名称后，按回车查找。"),
                static_draw,
                STATUS,
            )?;
            view.data = create(w!("Static"), w!(""), static_draw, FORECAST)?;
            let mut initial = RECT::default();
            GetWindowRect(hwnd, &mut initial)?;
            view.position(hwnd, Some(initial))?;
            view.cached()?;
            drop(view);
            Ok(window)
        }
    }

    pub(crate) fn select_place(&self, place: Place) -> Result<()> {
        let mut view = self._state.borrow_mut();
        view.save_place(place)?;
        if !view.suspended() {
            view.refresh(self.hwnd)?;
        }
        Ok(())
    }

    pub fn show(&self, work: Option<RECT>) -> Result<()> {
        let mut view = self._state.borrow_mut();
        view.presented = true;
        if view.suspended() {
            return Ok(());
        }
        view.place_for_open(self.hwnd, work)?;
        let query = view.query;
        drop(view);
        unsafe {
            let _ = ShowWindow(self.hwnd, SW_RESTORE);
            let _ = SetForegroundWindow(self.hwnd);
            let _ = InvalidateRect(Some(self.hwnd), None, true);
        }
        let _ = unsafe { windows::Win32::UI::Input::KeyboardAndMouse::SetFocus(Some(query)) };
        let mut view = self._state.borrow_mut();
        if view.city.is_some() && view.next_refresh.is_none() {
            view.refresh(self.hwnd)?;
        }
        view.schedule(self.hwnd);
        Ok(())
    }

    pub fn set_display_scope(&self, scope: Option<RECT>) -> Result<()> {
        let mut view = self._state.borrow_mut();
        if view.display_scope == scope {
            return Ok(());
        }
        let was_suspended = view.suspended();
        view.display_scope = scope;
        if view.suspended() {
            unsafe {
                let _ = ShowWindow(self.hwnd, SW_HIDE);
            }
        } else {
            if view.presented && was_suspended {
                view.place_for_open(self.hwnd, scope)?;
                unsafe {
                    let _ = ShowWindow(self.hwnd, SW_SHOWNA);
                }
                if view.city.is_some() && view.next_refresh.is_none() {
                    view.refresh(self.hwnd)?;
                }
            } else {
                view.position(self.hwnd, None)?;
            }
        }
        view.schedule(self.hwnd);
        Ok(())
    }

    pub fn background(&self, visible: bool) -> Result<()> {
        let mut view = self._state.borrow_mut();
        view.background = visible;
        if visible && !view.suspended() && view.refresh.is_none() {
            if let Some(city) = &view.city {
                let reading = read_cached(city, &view.cache());
                view.next_refresh = view.next_refresh.or_else(|| {
                    reading
                        .forecast
                        .as_ref()
                        .filter(|_| reading.ready)
                        .map(|sample| {
                            (sample.fetched_at + RETRY_MS)
                                .min(reading.expires_at.unwrap_or(i64::MAX))
                        })
                });
                if view.next_refresh.is_none_or(|time| time <= now_ms()) {
                    view.next_refresh = None;
                    view.refresh(self.hwnd)?;
                }
            }
        }
        view.schedule(self.hwnd);
        Ok(())
    }

    pub fn widget_weather(&self) -> (Option<Daylight>, Option<WeatherTile>) {
        let view = self._state.borrow();
        let Some(city) = &view.city else {
            return (None, None);
        };
        let cached;
        let reading = if let Some(latest) = view.latest.as_ref().filter(|reading| {
            !reading.ready || reading.expires_at.is_some_and(|expiry| expiry > now_ms())
        }) {
            latest
        } else {
            cached = read_cached(city, &view.cache());
            &cached
        };
        (daylight(city, reading), Some(tile(city, reading)))
    }

    pub(crate) fn backdrop_bounds(&self) -> Option<RECT> {
        if !unsafe { IsWindowVisible(self.hwnd) }.as_bool()
            || unsafe { IsIconic(self.hwnd) }.as_bool()
        {
            return None;
        }
        let mut client = RECT::default();
        let mut origin = POINT::default();
        unsafe {
            GetClientRect(self.hwnd, &mut client).ok()?;
            ClientToScreen(self.hwnd, &mut origin).ok().ok()?;
        }
        Some(paint::rect(origin.x, origin.y, client.right, client.bottom))
    }

    pub(crate) fn needs_backdrop(
        &self,
        area: RECT,
        generation: u64,
        theme: Theme,
        now: Instant,
    ) -> bool {
        self._state
            .borrow()
            .backdrop_sample
            .is_none_or(|(old, sampled, old_theme, at)| {
                area != old
                    || old_theme != theme
                    || sampled != generation
                        && now.saturating_duration_since(at) >= Duration::from_millis(250)
            })
    }

    pub(crate) fn set_backdrop(
        &self,
        area: RECT,
        generation: u64,
        theme: Theme,
        now: Instant,
        glass: Option<GlassBackdrop>,
    ) {
        self.theme(theme);
        let mut view = self._state.borrow_mut();
        view.backdrop = glass;
        view.backdrop_sample = Some((area, generation, theme, now));
        drop(view);
        let _ = unsafe {
            RedrawWindow(
                Some(self.hwnd),
                None,
                None,
                RDW_INVALIDATE | RDW_ALLCHILDREN,
            )
        };
    }

    pub(crate) fn theme(&self, theme: Theme) {
        let mut view = self._state.borrow_mut();
        if view.theme == theme {
            return;
        }
        view.theme = theme;
        view.backdrop = None;
        view.backdrop_sample = None;
        drop(view);
        chrome::set_dark(self.hwnd, theme == Theme::Astro);
        unsafe {
            let _ = RedrawWindow(
                Some(self.hwnd),
                None,
                None,
                RDW_INVALIDATE | RDW_ALLCHILDREN,
            );
        }
    }

    pub fn handles(&self, message: &MSG) -> bool {
        unsafe {
            if message.message == WM_KEYDOWN
                && message.wParam.0 == VK_RETURN.0 as usize
                && IsWindowVisible(self.hwnd).as_bool()
            {
                let view = self._state.borrow();
                let id = if message.hwnd == view.query {
                    let context = ImmGetContext(view.query);
                    if !context.is_invalid() {
                        let composing = ImmGetCompositionStringW(context, GCS_COMPSTR, None, 0) > 0;
                        let _ = ImmReleaseContext(view.query, context);
                        if composing {
                            return false;
                        }
                    }
                    Some(SEARCH)
                } else if message.hwnd == view.list {
                    Some(USE_CITY)
                } else {
                    None
                };
                drop(view);
                if let Some(id) = id {
                    SendMessageW(self.hwnd, WM_COMMAND, Some(WPARAM(id)), None);
                    return true;
                }
            }
            IsWindowVisible(self.hwnd).as_bool() && IsDialogMessageW(self.hwnd, message).as_bool()
        }
    }
}

impl Drop for WeatherWindow {
    fn drop(&mut self) {
        unsafe {
            if IsWindow(Some(self.hwnd)).as_bool() {
                let _ = DestroyWindow(self.hwnd);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    #[test]
    #[ignore = "Captures both native weather themes with an offline archived response"]
    fn embedded_weather_search_and_cached_details_fit_both_sides() -> Result<()> {
        let _desktop = crate::addons::IsolatedDesktop::open()?;
        use crate::dock_settings_ui::reviews::record;
        use windows::Win32::UI::HiDpi::{
            DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetThreadDpiAwarenessContext,
        };
        let last =
            unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
        let folder = tempfile::tempdir()?;
        let payload = include_str!("../../weather/validation/fixtures/nanchang-open-meteo.json");
        let city = Place::new("南昌", 28.6875, 115.875)?;
        for (theme, label, right) in [(Theme::Sky, "sky", false), (Theme::Astro, "astro", true)] {
            let weather = WeatherWindow::new(HWND::default(), folder.path().to_path_buf(), None)?;
            chrome::set_right(right);
            weather.theme(theme);
            weather.show(Some(paint::rect(0, 0, 2500, 1500)))?;
            record(weather.hwnd, &format!("{label}-weather-empty"))?;
            {
                let mut view = weather._state.borrow_mut();
                let reading = Reading {
                    state: State::Cached,
                    ready: true,
                    stale: true,
                    forecast: Some(prismglass_weather::parse_open_meteo(
                        payload,
                        &city,
                        1_795_250_200_000,
                        true,
                    )?),
                    expires_at: Some(1_795_257_000_000),
                    next_refresh_at: None,
                    attempts: vec![],
                    cache_error: None,
                };
                text(view.data, &summary(&city, &reading))?;
                text(view.query, "南昌")?;
                view.city = Some(city.clone());
                view.latest = Some(reading);
                let (tx, rx) = mpsc::sync_channel(1);
                tx.send(Ok(vec![
                    city.clone(),
                    Place::new("南昌市 · 江西", 28.68, 115.88)?,
                    Place::new("南昌县 · 江西", 28.54, 115.94)?,
                    Place::new("南昌东", 28.61, 116.01)?,
                ]))?;
                view.search = Some(rx);
                view.poll(weather.hwnd)?;
            }
            record(weather.hwnd, &format!("{label}-weather-results"))?;
            {
                // Public weather-only fields from the archived 2026-11-24 Nanchang reading.
                // Use the actual MSN cache parser, including its expiry rules.
                let mut view = weather._state.borrow_mut();
                let city = Place::new("南昌市 · 江西 · 中国", 28.68396, 115.85306)?;
                let body = serde_json::json!({
                    "latitude":28.68396,"longitude":115.85306,"unit":"°C",
                    "created":"2026-11-24T19:57:56+08:00","temp":12,"feels":10,
                    "rh":63,"cap":"晴朗","daytime":"n","provider":"中国天气网",
                    "day":"2026-11-24T00:00:00+08:00","high":15,"low":8,
                    "sunrise":"2026-11-24T06:46:00+08:00","sunset":"2026-11-24T17:21:00+08:00"
                });
                let snapshot = serde_json::json!({
                    "location":city.name(),"fetched_at":1_795_522_166_837_i64,
                    "source":"MSN 天气","body":body.to_string(),"daily":null
                });
                crate::desktop::save_json(
                    &view.cache().join("forecast-28.68396-115.85306.json"),
                    &snapshot,
                )?;
                let mut reading = read_cached(&city, &view.cache());
                let sample = reading
                    .forecast
                    .as_ref()
                    .ok_or("MSN weather fixture was not parsed")?;
                assert_eq!(sample.source, Source::MsnWeather);
                assert_eq!(sample.humidity_percent, Some(63.));
                let children = [view.data, view.refresh_button];
                let check_repaint = |dirty: bool| {
                    for child in children {
                        unsafe {
                            if !dirty {
                                let _ = ValidateRect(Some(child), None);
                            }
                            assert_eq!(GetUpdateRect(child, None, false).as_bool(), dirty);
                        }
                    }
                };
                view.city = Some(city.clone());
                check_repaint(false);
                view.cached()?;
                check_repaint(true);
                // Deliver the archived response through the real completion
                // path. Do not allow its past timestamp to start a network job.
                reading.next_refresh_at = Some(now_ms() + RETRY_MS);
                let (send, receive) = mpsc::sync_channel(1);
                send.send(reading)?;
                view.refresh = Some((city, receive));
                check_repaint(false);
                view.poll(weather.hwnd)?;
                check_repaint(true);
            }
            record(weather.hwnd, &format!("{label}-weather-msn"))?;
        }
        chrome::set_right(false);
        unsafe {
            SetThreadDpiAwarenessContext(last);
        }
        Ok(())
    }

    #[test]
    #[ignore = "Presents the weather chooser on a non-input Windows desktop"]
    fn weather_dialog_waits_for_the_scoped_display_and_restores_query() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let _desktop = crate::addons::IsolatedDesktop::open()?;
        let weather = WeatherWindow::new(
            HWND::default(),
            directory.path().to_owned(),
            Some(RECT::default()),
        )?;
        let area = RECT {
            left: 188,
            top: 116,
            right: 1118,
            bottom: 839,
        };
        let visible = || unsafe { IsWindowVisible(weather.hwnd) }.as_bool();
        let assert_inside = || -> Result<()> {
            let mut window = RECT::default();
            unsafe {
                GetWindowRect(weather.hwnd, &mut window)?;
            }
            assert!(visible());
            assert!(window.left >= area.left && window.top >= area.top);
            assert!(window.right <= area.right && window.bottom <= area.bottom);
            Ok(())
        };
        weather.show(None)?;
        assert!(!visible());
        weather.set_display_scope(Some(area))?;
        assert_inside()?;
        let query = weather._state.borrow().query;
        text(query, "南昌")?;
        weather.set_display_scope(Some(RECT::default()))?;
        assert!(!visible());
        weather.background(true)?;
        assert!(weather._state.borrow().refresh.is_none());
        weather.set_display_scope(Some(area))?;
        assert_inside()?;
        assert_eq!(read_text(query), "南昌");
        assert!(!directory.path().join("weather-cache").exists());
        eprintln!(
            "scoped weather chooser remained hidden without the display, restored the same window and query, and issued no refresh"
        );
        Ok(())
    }

    /// Pure Windows-host projections reading an isolated normalized MSN cache.
    /// Does not start a window, use a screen/device, or make a network request.
    #[test]
    fn saved_msn_observation_matches_across_desktop_widget_and_sidebar() -> Result<()> {
        use serde_json::json;
        let folder = tempfile::tempdir()?;
        let root = folder.path();
        let name = "南昌市 · 江西 · 中国";
        let where_saved = root.join("weather-location.json");
        std::fs::write(&where_saved, json!({"name":name, "latitude":28.68396, "longitude":115.85306}).to_string())?;
        let cache = root.join("weather-cache");
        std::fs::create_dir(&cache)?;
        let observed = DateTime::parse_from_rfc3339("2026-11-24T19:42:48+08:00")?.timestamp_millis();
        let source = json!({"latitude":28.68396,"longitude":115.85306,"unit":"°C",
            "created":"2026-11-24T19:42:48+08:00","temp":12.0,"feels":10.0,"rh":63.0,
            "cap":"晴朗","daytime":"n","provider":"中国天气网"});
        std::fs::write(cache.join("forecast-28.68396-115.85306.json"), json!({
            "location":name,"fetched_at":observed+132_000,"source":"MSN 天气","body":source.to_string()
        }).to_string())?;
        let city = load_place(root)?.expect("saved place");
        let reading = read_cached(&city, &cache);
        let desktop = summary(&city, &reading);
        let (_, widget) = cached_widget_weather(root)?;
        let widget = widget.expect("saved weather tile");
        let sidebar = sidebar_weather(root)?.expect("saved sidebar state");
        assert_eq!(widget.source, "微软天气 · 中国天气网");
        assert_eq!(widget.sample_local.as_deref(), Some("11-24 19:42"));
        assert!(desktop.contains(&format!("来源 {}",widget.source)));
        assert!(desktop.contains("数据 2026-11-24 19:42 +08:00"));
        assert!(desktop.contains("抓取 2026-11-24 19:45 +08:00"));
        assert_eq!(sidebar["source"].as_str(), Some(widget.source.as_str()));
        assert_eq!(sidebar["updatedAt"], observed);
        assert_eq!(sidebar["ready"], widget.ready);
        assert_eq!(sidebar["condition"].as_str(), Some(widget.condition.as_str()));
        Ok(())
    }

    #[test]
    fn saved_nanchang_response_keeps_source_time_icon_and_missing_humidity_explicit() -> Result<()>
    {
        let city = Place::new("南昌", 28.6875, 115.875)?;
        let payload = include_str!("../../weather/validation/fixtures/nanchang-open-meteo.json");
        // The real archived response uses the provider's 16:30 Asia/Shanghai sample.
        let response =
            prismglass_weather::parse_open_meteo(payload, &city, 1_795_250_200_000, true)?;
        assert_eq!(response.source, Source::CmaGrapes);
        assert_eq!(response.updated_at, 1_795_249_800_000);
        assert_eq!(response.icon, Icon::Clear);
        let mut reading = Reading {
            state: State::Cached,
            ready: true,
            stale: true,
            forecast: Some(response),
            expires_at: Some(1_795_257_000_000),
            next_refresh_at: None,
            attempts: Vec::new(),
            cache_error: None,
        };
        let detailed = summary(&city, &reading);
        let presentation = tile(&city, &reading);
        assert_eq!(presentation.source, "CMA GRAPES · Open-Meteo");
        assert_eq!(presentation.temperature, Some(14.6));
        assert_eq!(presentation.humidity, None);
        assert_eq!(presentation.condition, "晴");
        assert_eq!(presentation.status, "本机缓存");
        assert!(daylight(&city, &reading).is_some());
        for item in [
            "14.6 °C",
            "湿度 —",
            "来自本机缓存",
            "16:30 +08:00",
            "有效期",
        ] {
            assert!(detailed.contains(item), "missing {item}");
        }
        reading.state = State::Expired;
        reading.ready = false;
        assert!(tile(&city, &reading).expired);
        assert!(daylight(&city, &reading).is_none());
        assert!(summary(&city, &reading).contains("最近样本"));
        Ok(())
    }

    #[test]
    fn editing_a_city_discards_previous_choices_and_late_search_replies() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let weather = WeatherWindow::new(HWND::default(), directory.path().to_owned(), None)?;
        let query = weather._state.borrow().query;
        text(query, "南昌")?;
        let (send, receive) = mpsc::sync_channel(1);
        weather._state.borrow_mut().search = Some(receive);
        text(query, "上海")?;
        assert!(
            send.send(Ok(vec![Place::new("南昌", 28.6875, 115.875)?]))
                .is_err()
        );
        weather
            ._state
            .borrow_mut()
            .candidates
            .push(Place::new("上海", 31.23, 121.47)?);
        text(query, "北京")?;
        assert!(weather._state.borrow().candidates.is_empty());
        assert!(weather._state.borrow_mut().choose_city().is_err());
        weather.set_display_scope(Some(RECT::default()))?;
        let city = Place::new("北京", 39.91, 116.41)?;
        weather.select_place(city.clone())?;
        assert_eq!(load_place(directory.path())?, Some(city));
        assert!(weather._state.borrow().refresh.is_none());
        assert_eq!(read_text(query), "北京");
        Ok(())
    }

    #[test]
    fn native_city_search_selects_and_persists_nanchang() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let weather = WeatherWindow::new(HWND::default(), directory.path().to_owned(), None)?;
        text(weather._state.borrow().query, "南昌")?;
        unsafe {
            SendMessageW(weather.hwnd, WM_COMMAND, Some(WPARAM(SEARCH)), None);
        }
        let deadline = Instant::now() + Duration::from_secs(3);
        while weather._state.borrow().search.is_some() && Instant::now() < deadline {
            unsafe {
                SendMessageW(weather.hwnd, WM_TIMER, Some(WPARAM(TIMER)), None);
            }
            thread::sleep(Duration::from_millis(10));
        }
        let mut view = weather._state.borrow_mut();
        assert!(!view.candidates.is_empty());
        assert!(view.candidates[0].name().contains("南昌"));
        view.choose_city()?;
        let saved = load_place(directory.path())?.unwrap();
        assert!(saved.name().contains("南昌"));
        assert!(read_text(view.data).contains("暂无天气数据"));
        Ok(())
    }
}
