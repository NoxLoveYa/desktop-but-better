//! The top bar: one per monitor, in the style of the macOS menu bar (`docs/visual-design.md` Overall): a full-width
//! strip with no glass by default, only glyphs and text over the wallpaper (an optional glass strip behind them:
//! `top_bar.background`).
//!
//! * `mod.rs`: the geometry of the strip and the window.
//! * `compose`: what the strip holds and where, as pure layout from text metrics (W7b).
//! * `bars`: the state of every top bar (front app, clock, hover, wallpaper ink) and what it draws and does; the app
//!   forwards its messages here.
//! * `input`: the mouse (hover, press, click) of the input windows; `system`: Start and the notification centre;
//!   `menus`: the menu requests (W14 fills them); `style`: colours.
//! * `stats_item`: the segments of the stats item from the settings and the last samples (`docs/status-items-extra.md` 6.4).
//! * `media_row`: what the media item holds and what of it fits on a narrow bar (`docs/media-player.md` 5);
//!   `media_volume`: the value mapping of its volume slider.
//! * `tray_row`: the tray icons in the bar (fit, pointer gestures); `tray_motion`: how the row moves when an icon comes
//!   or goes and when it is shown or hidden; `tip`: the label under an icon; `tray_write`: the chevron's settings write,
//!   off the UI thread.
//!
//! The window is exactly the reserved strip, `top_bar.height_px` (37) times `top_bar.scale` high. Only the plates of
//! the items take the mouse; everywhere else it goes through to what is under the bar.

mod bars;
pub mod compose;
mod input;
pub(crate) mod media_row;
mod media_volume;
pub mod menus;
pub(crate) mod stats_item;
pub(crate) mod style;
mod system;
mod tip;
mod tray_motion;
pub(crate) mod tray_row;
mod tray_write;

/// The frame clock the bars' motion over a fullscreen app shares (`app::bars_anim`).
pub(crate) use bars::TrayClock;
pub use bars::{
    close_start, open_power_menu, open_start, open_windows_start, owns_message, set_launcher_start,
    set_press_through, start_is_front, start_monitor, TopBars, WALLPAPER_CHANGED, WM_APP_CLOCK,
    WM_APP_WALLPAPER,
};
/// The ids `msgs::APP_MESSAGES` and `APP_TIMERS` list.
#[cfg(test)]
pub(crate) use bars::{
    TIMER_CLOCK, TIMER_START, TIMER_TRAY_DWELL, TIMER_WALLPAPER, WM_APP_TRAY_FRAME,
};
/// What the dock's start gate tests read Start's state from (the pure classifier of the foreground window).
#[cfg(test)]
pub(crate) use system::{start_front_of, StartFront};

use crate::bar::scale;

/// Thickness of the reserved strip in device pixels.
pub fn strip_thickness(height_px: u32, dpi: u32) -> i32 {
    scale(height_px as i32, dpi)
}

#[cfg(test)]
mod tests;
