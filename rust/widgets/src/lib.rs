mod model;
#[cfg(windows)]
mod native;
mod personal;

pub use model::{
    Countdown, Daylight, SidebarSummary, Theme, WeatherSky, WeatherTile, WidgetKind,
    WidgetSettings, sidebar_summary, widget_settings,
};
#[cfg(windows)]
pub use native::{
    FocusAction, PersonalPage, SidebarAction, WidgetHandle, WidgetOptions, open_clipboard_history,
    start,
};
