//! The ids of every `WM_APP + n` message and timer of the app window (test only): a test checks that no two are equal.

use super::*;

/// Every `WM_APP + n` message of the app window and its bars, by block: this file `1..=0x1D` (room up to `0x27`),
/// `menu` `0x28`, the dock (`dock::wm`) `0x40..=0x4C`, `apps::icons` `0x42`, the top bars, `apps::names` and `apps::tab_title` `0x60..=0x64`,
/// `menus` and `popover` `0x70..=0x73`, the switcher `0x80..=0x81`, the launcher `0x82..=0x83` (`0x82` the Win key machine's
/// command, `0x83` a worker's data; its Start click is `WM_APP_LAUNCHER_START` in this file), the dock extras `0x84..=0x8A`
/// (room up to `0x8F`; `dock_extras`, which has its own tables, chained by the test). A new id is added here and to the test
/// that compares them (it fails when two are equal).
///
/// Not in the list: the popup host's `WM_FRAME = WM_APP + 0x50` (`popup::frame`), the frame clock's message to the **input
/// windows of the popups** (not the app window), so it never reaches `app_proc`. No other window of ours may use `0x50`.
#[cfg(test)]
pub(crate) const APP_MESSAGES: &[(&str, u32)] = &[
    ("WM_APP_ABN", WM_APP_ABN),
    ("WM_APP_APPBAR", WM_APP_APPBAR),
    ("WM_APP_MONITORS", WM_APP_MONITORS),
    ("WM_APP_FULLSCREEN", WM_APP_FULLSCREEN),
    ("WM_APP_QUIT", WM_APP_QUIT),
    ("WM_APP_SYSTEM", WM_APP_SYSTEM),
    ("WM_APP_TASKBAR", WM_APP_TASKBAR),
    ("WM_APP_RESTART", WM_APP_RESTART),
    ("WM_APP_CURSOR", WM_APP_CURSOR),
    ("WM_APP_WAKE", WM_APP_WAKE),
    ("WM_APP_REVEAL", WM_APP_REVEAL),
    ("WM_APP_BOOT", WM_APP_BOOT),
    ("WM_APP_BACKDROP", WM_APP_BACKDROP),
    ("WM_APP_RETRY_REFRACTION", WM_APP_RETRY_REFRACTION),
    ("WM_APP_AUDIO", WM_APP_AUDIO),
    ("WM_APP_NETWORK", WM_APP_NETWORK),
    ("WM_APP_BATTERY", WM_APP_BATTERY),
    ("WM_APP_FOREGROUND", WM_APP_FOREGROUND),
    ("WM_APP_TRAY", WM_APP_TRAY),
    ("WM_APP_TRAY_HOST", WM_APP_TRAY_HOST),
    ("WM_APP_EXPLORER_ANSWERED", WM_APP_EXPLORER_ANSWERED),
    ("WM_APP_MEDIA", WM_APP_MEDIA),
    ("WM_APP_DISPLAY", WM_APP_DISPLAY),
    ("WM_APP_MIC", WM_APP_MIC),
    ("WM_APP_KEYBOARD", WM_APP_KEYBOARD),
    ("WM_APP_BLUETOOTH", WM_APP_BLUETOOTH),
    ("WM_APP_STATS", WM_APP_STATS),
    ("menu::WM_APP_MENU", crate::menu::WM_APP_MENU),
    ("dock::wm::FRAME", crate::dock::wm::FRAME),
    ("dock::wm::APPS", crate::dock::wm::APPS),
    ("dock::wm::LAUNCHED", crate::dock::wm::LAUNCHED),
    ("dock::wm::INPUT", crate::dock::wm::INPUT),
    ("dock::wm::TIMER", crate::dock::wm::TIMER),
    ("dock::wm::TASKBAR", crate::dock::wm::TASKBAR),
    ("dock::wm::TRIGGER", crate::dock::wm::TRIGGER),
    ("dock::wm::AUTOHIDE", crate::dock::wm::AUTOHIDE),
    ("dock::wm::POPUP_CLOSED", crate::dock::wm::POPUP_CLOSED),
    ("dock::wm::PREVIEW", crate::dock::wm::PREVIEW),
    ("dock::wm::PREVIEW_TIMER", crate::dock::wm::PREVIEW_TIMER),
    ("dock::wm::TRIGGER_BUTTON", crate::dock::wm::TRIGGER_BUTTON),
    (
        "apps::icons::WM_APP_ICONS",
        crate::apps::icons::WM_APP_ICONS,
    ),
    (
        "apps::names::WM_APP_NAMES",
        crate::apps::names::WM_APP_NAMES,
    ),
    (
        "apps::tab_title::WM_APP_TAB_TITLE",
        crate::apps::tab_title::WM_APP_TAB_TITLE,
    ),
    ("bars::WM_APP_CLOCK", crate::top_bar::WM_APP_CLOCK),
    ("bars::WM_APP_WALLPAPER", crate::top_bar::WM_APP_WALLPAPER),
    ("bars::WM_APP_TRAY_FRAME", crate::top_bar::WM_APP_TRAY_FRAME),
    ("menus::WM_APP_MENU_OPEN", crate::menus::WM_APP_MENU_OPEN),
    (
        "dock::menus::WM_APP_DOCK_ACTIVATE",
        crate::dock::menus::WM_APP_DOCK_ACTIVATE,
    ),
    (
        "popover::WM_APP_POPOVER_OPEN",
        crate::popover::WM_APP_POPOVER_OPEN,
    ),
    (
        "popover::WM_APP_POPOVER_TIME",
        crate::popover::WM_APP_POPOVER_TIME,
    ),
    ("switcher::WM_APP_SWITCH", crate::switcher::WM_APP_SWITCH),
    (
        "switcher::WM_APP_SWITCH_HOOK",
        crate::switcher::WM_APP_SWITCH_HOOK,
    ),
    (
        "switcher::WM_APP_LAUNCHER",
        crate::switcher::WM_APP_LAUNCHER,
    ),
    (
        "launcher::WM_APP_LAUNCHER_DATA",
        crate::launcher::WM_APP_LAUNCHER_DATA,
    ),
    ("WM_APP_LAUNCHER_START", WM_APP_LAUNCHER_START),
    ("WM_APP_STICKY_KEYS", WM_APP_STICKY_KEYS),
];

/// Every timer id of the app window and the bars' windows (the tray host's and the popups' timers belong to windows of
/// their own). A new id is added here, to the test that compares them.
#[cfg(test)]
pub(crate) const APP_TIMERS: &[(&str, usize)] = &[
    ("TIMER_RELAYOUT", TIMER_RELAYOUT),
    ("TIMER_FULLSCREEN_RESTORE", TIMER_FULLSCREEN_RESTORE),
    ("TIMER_RUN_END", TIMER_RUN_END),
    ("TIMER_FOLLOW", TIMER_FOLLOW),
    ("TIMER_SIM_CURSOR", TIMER_SIM_CURSOR),
    ("TIMER_WARM_DEADLINE", TIMER_WARM_DEADLINE),
    ("TIMER_FOREGROUND_SETTLE", TIMER_FOREGROUND_SETTLE),
    ("TIMER_MENU_START", TIMER_MENU_START),
    ("TIMER_WORK_AREA", TIMER_WORK_AREA),
    ("TIMER_MEDIA_GRACE", TIMER_MEDIA_GRACE),
    ("TIMER_SIM_REMOVAL", TIMER_SIM_REMOVAL),
    ("TIMER_REPLACE_RETRY", TIMER_REPLACE_RETRY),
    ("TIMER_LAUNCHER", TIMER_LAUNCHER),
    ("TIMER_DISPLAY_REVERT", TIMER_DISPLAY_REVERT),
    ("dock::wm::TIMER_STARTING", crate::dock::wm::TIMER_STARTING),
    ("dock::wm::TIMER_AUTOHIDE", crate::dock::wm::TIMER_AUTOHIDE),
    ("dock::wm::TIMER_PREVIEW", crate::dock::wm::TIMER_PREVIEW),
    ("bars::TIMER_CLOCK", crate::top_bar::TIMER_CLOCK),
    ("bars::TIMER_START", crate::top_bar::TIMER_START),
    ("bars::TIMER_WALLPAPER", crate::top_bar::TIMER_WALLPAPER),
    ("bars::TIMER_TRAY_DWELL", crate::top_bar::TIMER_TRAY_DWELL),
    ("appbar::notice::TIMER_POS", crate::appbar::TIMER_POS),
];
