//! The rows of the window in display order, with the option lists of the choice rows.

use dbb_config::range;

use super::{opt, px, row, when, when_either, when_label, ChoiceOpt, Control, Gate, Row};
use crate::page::Page;

const SCHEMES: &[ChoiceOpt] = &[
    opt("auto", "Automatic"),
    opt("light", "Light"),
    opt("dark", "Dark"),
];
const MODES: &[ChoiceOpt] = &[opt("dwm", "Windows glass"), opt("refraction", "Refraction")];
const MONITORS: &[ChoiceOpt] = &[
    opt("all", "All monitors"),
    opt("primary", "Primary monitor only"),
];
const SPACES: &[ChoiceOpt] = &[
    opt("reserve", "Reserve the strip"),
    opt("overlay", "Float over windows"),
    opt("autohide", "Hide automatically"),
];
const DOCK_MONITORS: &[ChoiceOpt] = &[
    opt("primary", "Primary monitor"),
    opt("follow", "Follows the cursor"),
    opt("all", "Every monitor"),
];
const HOVERS: &[ChoiceOpt] = &[
    opt("magnify", "Magnify"),
    opt("lift", "Lift"),
    opt("grow", "Grow"),
    opt("none", "None"),
];
const LABEL_WEIGHTS: &[ChoiceOpt] = &[
    opt("regular", "Regular"),
    opt("semibold", "Semibold"),
    opt("bold", "Bold"),
];
const LABEL_STYLES: &[ChoiceOpt] = &[opt("plain", "Plain"), opt("pill", "Pill")];
const INDICATOR_STYLES: &[ChoiceOpt] = &[opt("bar", "Bar"), opt("dot", "Dot"), opt("none", "None")];
const INDICATOR_COLORS: &[ChoiceOpt] = &[opt("ink", "Text colour"), opt("accent", "Accent")];
const MULTI_WINDOW_CLICKS: &[ChoiceOpt] = &[
    opt("list", "Shows its windows"),
    opt("recent", "Brings the last one forward"),
];
const CORNER_ACTIONS: &[ChoiceOpt] = &[
    opt("none", "Nothing"),
    opt("launcher", "Open the launcher"),
    opt("task_view", "Task View"),
    opt("show_desktop", "Show the desktop"),
    opt("lock", "Lock the PC"),
    opt("screensaver", "Start the screen saver"),
    opt("action_center", "Notification centre"),
];
const KEYBOARD_LABELS: &[ChoiceOpt] = &[opt("code", "Code (FR)"), opt("name", "Layout name")];
const STATS_STYLES: &[ChoiceOpt] = &[opt("text", "Numbers"), opt("graph", "Graphs")];
const MIC_SHOWS: &[ChoiceOpt] = &[
    opt("active", "While in use or muted"),
    opt("always", "Always"),
];
const MIC_HOTKEYS: &[(&str, &str)] = &[
    ("", "None"),
    ("Pause", "Pause"),
    ("ScrollLock", "Scroll Lock"),
    ("F13", "F13"),
    ("Ctrl+Alt+M", "Ctrl+Alt+M"),
];
const WEB_ENGINES: &[ChoiceOpt] = &[
    opt("duckduckgo", "DuckDuckGo"),
    opt("google", "Google"),
    opt("bing", "Bing"),
    opt("brave", "Brave Search"),
    opt("startpage", "Startpage"),
];
const ACCENT_COLORS: &[(&str, &str)] = &[("default", "dbb blue"), ("system", "Windows accent")];
const DATE_FORMATS: &[(&str, &str)] = &[
    ("ddd d MMM", "Fri 4 Dec"),
    ("dddd d MMMM", "Friday 4 December"),
    ("d MMM", "4 Dec"),
    ("ddd", "Fri"),
    ("none", "No date"),
];
const CLOCK_FORMATS: &[(&str, &str)] = &[
    ("system", "System default"),
    ("HH:mm", "24-hour"),
    ("h:mm tt", "12-hour"),
];

/// Every row of the window, in display order.
pub const ROWS: &[Row] = &[
    // General
    row(Page::General, "Startup", "start_at_signin", "Start at sign-in", "Start dbb when you sign in to Windows.", Control::Toggle),
    row(Page::General, "Monitors", "monitors", "Top bars on", "Which monitors get a top bar. The dock has its own setting on the Dock page.", Control::Choice(MONITORS)),
    row(
        Page::General,
        "Alt+Tab",
        "switcher.enabled",
        "Use the dbb window switcher for Alt+Tab",
        "Experimental: this installs a keyboard hook. It shows your open windows on glass while you hold Alt and press Tab. Windows' own switcher still opens over admin windows, the sign-in and lock screens, and full-screen games.",
        Control::Toggle,
    ),
    when(
        "switcher.enabled",
        "true",
        row(
            Page::General,
            "Alt+Tab",
            "switcher.in_fullscreen",
            "Also over full-screen games",
            "Off is the default and recommended (no keyboard hook while a full-screen app (a game) runs, so Windows' own switcher opens there, which is safest with anti-cheat software); on, the dbb switcher also opens over a full-screen app (a game) and keeps its keyboard hook there, with one unassigned key press (0xE8) per Alt+Tab, and the game's anti-cheat sees both, so it is not recommended with anti-cheat games. A dock click or window-list pick brings its window over a game whatever this says.",
            Control::Toggle,
        ),
    ),
    row(
        Page::General,
        "Admin windows",
        "apps.admin_windows",
        "Control admin windows (such as Task Manager)",
        "Windows stops a normal program from bringing the window of an administrator program to the front or minimising it, so the dock and Alt+Tab cannot toggle Task Manager. This installs a small helper that runs as administrator (it asks for your approval once when you switch this on, and once when you switch it off). The helper only brings those windows to the front (when Windows refuses, it joins the input of the window in front or sends a short Alt key tap), minimises and restores them, only when dbb asks, and it ends when dbb ends. While it is on, any program that runs as you can also bring an administrator window, such as an admin console, to the front while you type.",
        Control::Toggle,
    ),
    // Hot corners (docs/dock-extras.md 6, 7.1). The corner windows exist only for the corners that have an action.
    row(Page::General, "Hot corners", "hot_corners.top_left", "Top left", "What the cursor does when it rests in this corner of a monitor. Each corner fires once per visit.", Control::Choice(CORNER_ACTIONS)),
    row(Page::General, "Hot corners", "hot_corners.top_right", "Top right", "", Control::Choice(CORNER_ACTIONS)),
    row(Page::General, "Hot corners", "hot_corners.bottom_left", "Bottom left", "", Control::Choice(CORNER_ACTIONS)),
    row(Page::General, "Hot corners", "hot_corners.bottom_right", "Bottom right", "", Control::Choice(CORNER_ACTIONS)),
    row(
        Page::General,
        "Hot corners",
        "hot_corners.delay_ms",
        "Delay",
        "How long the cursor rests in a corner before it fires. 0 fires on arrival. Nothing fires while a mouse button is held or a full-screen app is in front.",
        Control::Slider { num: range::HOT_CORNER_DELAY_MS, integer: true, unit: " ms", decimals: 0, ends: None },
    ),
    // Appearance (the live preview strip is W15b)
    row(Page::Appearance, "Glass", "glass.mode", "Glass", "How the glass is made.", Control::Choice(MODES)),
    row(Page::Appearance, "Glass", "glass.scheme", "Light or dark", "The colour of the glass and its text. Automatic follows the Windows app theme.", Control::Choice(SCHEMES)),
    row(
        Page::Appearance,
        "Glass",
        "glass.appearance",
        "Frosting",
        "How much the glass blurs and veils what is behind it.",
        Control::Slider { num: range::GLASS_APPEARANCE, integer: false, unit: "", decimals: 2, ends: Some(("Clear", "Frosted")) },
    ),
    row(
        Page::Appearance,
        "Glass",
        "glass.opacity",
        "Opacity",
        "Fade the whole glass out.",
        Control::Slider { num: range::GLASS_OPACITY, integer: false, unit: "", decimals: 2, ends: None },
    ),
    row(
        Page::Appearance,
        "Glass",
        "glass.edge_dark",
        "Darkened edge",
        "The thin dark line outside the glass edge. 0 turns it off.",
        Control::Slider { num: range::GLASS_EDGE_DARK, integer: false, unit: "", decimals: 2, ends: None },
    ),
    row(
        Page::Appearance,
        "Glass",
        "glass.blur",
        "Blur",
        "How much the glass blurs what is behind it, on top of Frosting. Windows glass cannot blur less than Windows itself.",
        Control::Slider { num: range::GLASS_BLUR, integer: false, unit: "\u{d7}", decimals: 2, ends: Some(("None", "Strong")) },
    ),
    when(
        "glass.mode",
        "refraction",
        row(
            Page::Appearance,
            "Glass",
            "glass.refraction",
            "Lens",
            "How strongly the edge of the glass bends what is behind it.",
            Control::Slider { num: range::GLASS_REFRACTION, integer: false, unit: "\u{d7}", decimals: 2, ends: Some(("Flat", "Strong")) },
        ),
    ),
    row(
        Page::Appearance,
        "Size",
        "top_bar.scale",
        "Top bar size",
        "The size of the text and icons of the top bar.",
        Control::Slider { num: range::TOP_BAR_SCALE, integer: false, unit: "\u{d7}", decimals: 2, ends: Some(("Small", "Large")) },
    ),
    row(
        Page::Appearance,
        "Size",
        "dock.scale",
        "Dock size",
        "The size of the dock and its icons.",
        Control::Slider { num: range::DOCK_SCALE, integer: false, unit: "\u{d7}", decimals: 2, ends: Some(("Small", "Large")) },
    ),
    row(
        Page::Appearance,
        "Accent",
        "accent.color",
        "Accent colour",
        "Used by the calendar, the volume slider, and the indicators and highlights below when they ask for it. Type a colour such as #ff8800.",
        Control::Text { presets: ACCENT_COLORS },
    ),
    row(Page::Appearance, "Accent", "accent.highlights", "Accent highlights", "Menus and the plates under top bar items take the accent colour.", Control::Toggle),
    row(
        Page::Appearance,
        "Motion",
        "motion.animations",
        "Animations",
        "Dock and menu animations. When Windows' Animation effects are off, they are off here too.",
        Control::Toggle,
    ),
    when(
        "motion.animations",
        "true",
        row(
            Page::Appearance,
            "Motion",
            "motion.speed",
            "Speed",
            "How fast the animations play.",
            Control::Slider { num: range::MOTION_SPEED, integer: false, unit: "\u{d7}", decimals: 2, ends: Some(("Slow", "Fast")) },
        ),
    ),
    // Top bar
    row(Page::TopBar, "Bar", "top_bar.enabled", "Show the top bar", "", Control::Toggle),
    row(Page::TopBar, "Bar", "top_bar.height_px", "Height", "", px(range::TOP_BAR_HEIGHT_PX)),
    row(
        Page::TopBar,
        "Backgrounds",
        "top_bar.background",
        "Whole bar",
        "One square glass strip behind the whole bar with a line at its bottom, made the way Appearance > Glass says (Windows glass or refraction). Off: the text sits on the wallpaper.",
        Control::Toggle,
    ),
    row(
        Page::TopBar,
        "Backgrounds",
        "top_bar.background_opacity",
        "Opacity",
        "How strong the glass of the bar and of the plates below is: 0 shows nothing, 100 is the look of the dock.",
        Control::Slider { num: range::TOP_BAR_BACKGROUND_OPACITY, integer: true, unit: " %", decimals: 0, ends: None },
    ),
    row(Page::TopBar, "Backgrounds", "top_bar.item_background.windows", "Windows button", "A rounded glass plate behind the Windows glyph.", Control::Toggle),
    row(Page::TopBar, "Backgrounds", "top_bar.item_background.app", "App name and title", "One plate behind the app name and the window title.", Control::Toggle),
    row(Page::TopBar, "Backgrounds", "top_bar.item_background.clock", "Clock", "A plate behind the date and time.", Control::Toggle),
    row(Page::TopBar, "Backgrounds", "top_bar.item_background.tray", "Tray chevron", "A plate behind the chevron that opens the tray icons.", Control::Toggle),
    row(Page::TopBar, "Backgrounds", "top_bar.item_background.display", "Display", "A plate behind the display icon.", Control::Toggle),
    row(Page::TopBar, "Backgrounds", "top_bar.item_background.volume", "Volume", "A plate behind the speaker.", Control::Toggle),
    row(Page::TopBar, "Backgrounds", "top_bar.item_background.network", "Network", "A plate behind the network icon.", Control::Toggle),
    row(Page::TopBar, "Backgrounds", "top_bar.item_background.battery", "Battery", "A plate behind the battery icon and percentage.", Control::Toggle),
    row(Page::TopBar, "Backgrounds", "top_bar.item_background.bell", "Notification icon", "A plate behind the bell.", Control::Toggle),
    row(Page::TopBar, "Backgrounds", "top_bar.item_background.media", "Media", "A plate behind the media item.", Control::Toggle),
    row(Page::TopBar, "Backgrounds", "top_bar.item_background.keyboard", "Keyboard layout", "A plate behind the input language.", Control::Toggle),
    row(Page::TopBar, "Backgrounds", "top_bar.item_background.bluetooth", "Bluetooth", "A plate behind the Bluetooth icon.", Control::Toggle),
    row(Page::TopBar, "Backgrounds", "top_bar.item_background.stats", "System stats", "A plate behind the CPU, GPU and temperature figures.", Control::Toggle),
    row(Page::TopBar, "Backgrounds", "top_bar.item_background.microphone", "Microphone", "A plate behind the microphone icon.", Control::Toggle),
    row(Page::TopBar, "Items", "top_bar.window_title", "Window title", "Show the title of the front window after the app name.", Control::Toggle),
    row(Page::TopBar, "Items", "top_bar.notification_icon", "Notification icon", "The icon right of the clock that opens the notification centre.", Control::Toggle),
    row(Page::TopBar, "Items", "top_bar.display", "Display", "The display icon left of the speaker: a click opens brightness, HDR and the display mode.", Control::Toggle),
    row(Page::TopBar, "Items", "top_bar.volume", "Volume", "The speaker icon left of the clock: the mouse wheel changes the volume, a click opens the volume popover.", Control::Toggle),
    row(Page::TopBar, "Items", "top_bar.microphone", "Microphone", "A microphone icon left of the speaker while an app uses the microphone or it is muted: a left click mutes, a right click opens the popover with the input devices and the apps that listen.", Control::Toggle),
    row(Page::TopBar, "Items", "top_bar.network", "Network", "The Wi-Fi or Ethernet icon left of the clock: a click opens the connection and the Wi-Fi networks in range.", Control::Toggle),
    row(Page::TopBar, "Items", "top_bar.battery", "Battery", "The battery icon and percentage left of the clock, on a PC that has a battery: a click opens the time left and the power mode.", Control::Toggle),
    row(Page::TopBar, "Items", "top_bar.keyboard", "Keyboard layout", "The input language right of the battery (FR, EN\u{2026}), shown when more than one keyboard or input method is installed. A click lists them and switches the app you were using.", Control::Toggle),
    when("top_bar.keyboard", "true", row(Page::TopBar, "Items", "top_bar.keyboard_label", "Keyboard: label", "Code (FR) or the layout's name.", Control::Choice(KEYBOARD_LABELS))),
    row(Page::TopBar, "Items", "top_bar.bluetooth", "Bluetooth", "The Bluetooth icon, on a PC with Bluetooth. A click turns Bluetooth on or off, lists your paired devices with their battery, and connects or disconnects headphones.", Control::Toggle),
    row(Page::TopBar, "Items", "top_bar.stats", "System stats", "CPU, GPU and temperature in the bar. dbb reads them every few seconds while the item is on screen; it stops while a full-screen game covers every bar that shows it, the screen is off or the PC is locked.", Control::Toggle),
    when("top_bar.stats", "true", row(Page::TopBar, "Items", "top_bar.stats_cpu", "Stats: CPU", "The processor load.", Control::Toggle)),
    when("top_bar.stats", "true", row(Page::TopBar, "Items", "top_bar.stats_ram", "Stats: memory", "The share of memory in use.", Control::Toggle)),
    when("top_bar.stats", "true", row(Page::TopBar, "Items", "top_bar.stats_gpu", "Stats: GPU", "The load of the busiest part of the graphics card.", Control::Toggle)),
    when("top_bar.stats", "true", row(Page::TopBar, "Items", "top_bar.stats_gpu_temp", "Stats: GPU temperature", "Left out when the graphics driver does not report it.", Control::Toggle)),
    when("top_bar.stats", "true", row(Page::TopBar, "Items", "top_bar.stats_net", "Stats: network speed", "Download and upload speed.", Control::Toggle)),
    when("top_bar.stats", "true", row(Page::TopBar, "Items", "top_bar.stats_style", "Stats: show as", "Numbers, or small graphs of the last 20 seconds.", Control::Choice(STATS_STYLES))),
    when(
        "top_bar.stats",
        "true",
        row(
            Page::TopBar,
            "Items",
            "top_bar.stats_interval",
            "Stats: update every",
            "How often dbb reads the values while the item is on screen.",
            Control::Slider { num: range::TOP_BAR_STATS_INTERVAL, integer: true, unit: " s", decimals: 0, ends: None },
        ),
    ),
    row(
        Page::TopBar,
        "Items",
        "top_bar.media",
        "Media",
        "What is playing in Spotify, browsers and other players that report to Windows, with previous, play/pause and next. A click on the title opens the player. VLC 3 needs the vlc-win10smtc plugin.",
        Control::Toggle,
    ),
    when("top_bar.media", "true", row(Page::TopBar, "Items", "top_bar.media_artist", "Media: artist", "Show the artist after the title.", Control::Toggle)),
    when("top_bar.media", "true", row(Page::TopBar, "Items", "top_bar.media_cover", "Media: cover", "Show the cover art left of the title.", Control::Toggle)),
    when("top_bar.media", "true", row(Page::TopBar, "Items", "top_bar.media_volume", "Media: volume", "A slider after the buttons for the playing app's own volume, when the bar has room and the app has an audio session.", Control::Toggle)),
    row(
        Page::TopBar,
        "Items",
        "top_bar.tray",
        "Tray icons",
        "dbb hosts the tray. A chevron left of the speaker shows or hides the icons of the background apps in the bar. Third-party docks and bars don't reserve space while this is on.",
        Control::Toggle,
    ),
    when("top_bar.volume", "true", row(Page::TopBar, "Sound", "top_bar.volume_apps", "Apps in the sound popover", "A volume slider for each app that plays sound, under the output devices.", Control::Toggle)),
    // The switch also covers the microphone popover's input switching, so either item opens it.
    when_either("top_bar.volume", "top_bar.microphone", row(Page::TopBar, "Sound", "top_bar.volume_switch", "Switch the output from the popover", "Uses an undocumented part of Windows; turn off if switching misbehaves.", Control::Toggle)),
    when("top_bar.microphone", "true", row(Page::TopBar, "Microphone", "top_bar.microphone_show", "Show the microphone icon", "While in use or muted: the icon shows only while an app uses the microphone or it is muted. Always: it stays in the bar.", Control::Choice(MIC_SHOWS))),
    when(
        "top_bar.microphone",
        "true",
        row(
            Page::TopBar,
            "Microphone",
            "top_bar.microphone_hotkey",
            "Mute shortcut",
            "Mutes and unmutes the microphone from anywhere, also in a game. Type Ctrl, Alt, Shift or Win with a key, such as Ctrl+Alt+M (keys: A to Z, 0 to 9, F1 to F24, Insert, Home, End, PageUp, PageDown). Pause, ScrollLock and F13 to F24 also work alone. Empty means none. If nothing happens, another program uses this shortcut.",
            Control::Text { presets: MIC_HOTKEYS },
        ),
    ),
    row(
        Page::TopBar,
        "Clock",
        "clock.format",
        "Format",
        "A time picture such as HH:mm, or the system format.",
        Control::Text { presets: CLOCK_FORMATS },
    ),
    row(
        Page::TopBar,
        "Clock",
        "clock.date_format",
        "Date",
        "A date picture such as ddd d MMM, or No date.",
        Control::Text { presets: DATE_FORMATS },
    ),
    row(Page::TopBar, "Clock", "clock.seconds", "Show seconds", "", Control::Toggle),
    // Dock
    row(Page::Dock, "Dock", "dock.enabled", "Show the dock", "", Control::Toggle),
    row(Page::Dock, "Dock", "dock.height_px", "Height", "", px(range::DOCK_HEIGHT_PX)),
    row(Page::Dock, "Dock", "dock.icon_px", "Icon size", "", px(range::DOCK_ICON_PX)),
    row(Page::Dock, "Dock", "dock.space", "Screen space", "What the dock does to the room windows get.", Control::Choice(SPACES)),
    when(
        "dock.space",
        "autohide",
        row(
            Page::Dock,
            "Dock",
            "dock.reveal_zone_px",
            "Reveal zone",
            "How tall the band along the bottom edge is where the cursor brings a hidden dock up. Used by Auto-hide.",
            px(range::DOCK_REVEAL_ZONE_PX),
        ),
    ),
    row(Page::Dock, "Dock", "dock.monitor", "Show the dock on", "", Control::Choice(DOCK_MONITORS)),
    row(
        Page::Dock,
        "Dock",
        "dock.corner_radius",
        "Corner roundness",
        "How round the corners of the dock are.",
        Control::Slider { num: range::DOCK_CORNER_RADIUS, integer: false, unit: "", decimals: 2, ends: Some(("Rounded", "Pill")) },
    ),
    row(Page::Dock, "Dock", "dock.gap_px", "Gap between icons", "", px(range::DOCK_GAP_PX)),
    row(Page::Dock, "Dock", "dock.padding_px", "Side padding", "The room left and right of the icons inside the glass.", px(range::DOCK_PADDING_PX)),
    row(Page::Dock, "Dock", "dock.bottom_gap_px", "Distance from the edge", "The gap between the dock and the bottom of the screen.", px(range::DOCK_BOTTOM_GAP_PX)),
    row(Page::Dock, "Icons", "dock.hover_effect", "Hover effect", "What the icon under the cursor does.", Control::Choice(HOVERS)),
    Row {
        gate: Some(Gate { key: "dock.hover_effect", name: "magnify" }),
        ..row(
            Page::Dock,
            "Icons",
            "dock.magnification",
            "Magnification",
            "How large the icon under the cursor gets, at most. Used by the Magnify effect.",
            Control::Slider { num: range::DOCK_MAGNIFICATION, integer: false, unit: "\u{d7}", decimals: 2, ends: None },
        )
    },
    when(
        "dock.hover_effect",
        "magnify",
        row(
            Page::Dock,
            "Icons",
            "dock.magnify_spread",
            "Magnification spread",
            "How many neighbours grow with the icon under the cursor.",
            Control::Slider { num: range::DOCK_MAGNIFY_SPREAD, integer: false, unit: " icons", decimals: 1, ends: Some(("Narrow", "Wide")) },
        ),
    ),
    row(Page::Dock, "Icons", "dock.hover_previews", "Window previews on hover", "Rest the pointer on a running app to see its windows as live thumbnails above the icon.", Control::Toggle),
    row(Page::Dock, "Icons", "dock.show_running", "Unpinned running apps", "Show running apps that are not pinned.", Control::Toggle),
    row(Page::Dock, "Icons", "dock.start_button", "Start button", "Show a Start button first in the dock, like the Windows taskbar's.", Control::Toggle),
    row(Page::Dock, "Icons", "dock.recycle_bin", "Recycle Bin", "Show the Recycle Bin after the stacks: drop files on it to recycle them, click to open it.", Control::Toggle),
    row(Page::Dock, "Icons", "dock.bounce", "Bounce on launch", "Starting apps bounce until their window appears.", Control::Toggle),
    row(Page::Dock, "Menus", "dock.jump_lists", "Recent files and tasks in icon menus", "The right-click menu of an app also lists its pinned and recent items and its tasks, as Windows' jump list does.", Control::Toggle),
    when(
        "dock.jump_lists",
        "true",
        row(
            Page::Dock,
            "Menus",
            "dock.jump_list_items",
            "Items per section",
            "How many rows each section of an icon menu shows at most.",
            Control::Slider { num: range::DOCK_JUMP_LIST_ITEMS, integer: true, unit: "", decimals: 0, ends: None },
        ),
    ),
    row(
        Page::Dock,
        "Stacks",
        "dock.stack_items",
        "Items shown",
        "How many of the newest items a folder stack's popover lists. The rest is behind its Open in Explorer link.",
        Control::Slider { num: range::DOCK_STACK_ITEMS, integer: true, unit: "", decimals: 0, ends: None },
    ),
    row(Page::Dock, "Indicators", "dock.indicator_style", "Style", "The mark under apps that are running.", Control::Choice(INDICATOR_STYLES)),
    row(Page::Dock, "Indicators", "dock.indicator_color", "Colour", "Apps that need attention stay orange.", Control::Choice(INDICATOR_COLORS)),
    row(Page::Dock, "Name label", "dock.label", "Show", "Show the app name above the icon under the cursor.", Control::Toggle),
    when_label(row(Page::Dock, "Name label", "dock.label_weight", "Weight", "How heavy the letters are.", Control::Choice(LABEL_WEIGHTS))),
    when_label(row(
        Page::Dock,
        "Name label",
        "dock.label_px",
        "Size",
        "The text size, before the dock size is applied.",
        px(range::DOCK_LABEL_PX),
    )),
    when_label(row(Page::Dock, "Name label", "dock.label_shadow", "Shadow", "A soft shadow under the text.", Control::Toggle)),
    when_label(row(Page::Dock, "Name label", "dock.label_style", "Style", "Plain text, or a small pill behind it.", Control::Choice(LABEL_STYLES))),
    when_label(row(
        Page::Dock,
        "Name label",
        "dock.label_offset_px",
        "Distance",
        "The gap between the name and the icon.",
        px(range::DOCK_LABEL_OFFSET_PX),
    )),
    row(Page::Dock, "Clicks", "dock.multi_window_click", "Clicking an app with several windows", "", Control::Choice(MULTI_WINDOW_CLICKS)),
    // Launcher (docs/start-launcher.md 9)
    row(
        Page::Launcher,
        "Start",
        "launcher.enabled",
        "Use the dbb launcher instead of Start",
        "A glass search panel for apps, files, settings and power. Windows' Start stays one click away in its footer.",
        Control::Toggle,
    ),
    when(
        "launcher.enabled",
        "true",
        row(
            Page::Launcher,
            "Start",
            "launcher.win_key",
            "Open it with the Windows key",
            "Windows key shortcuts such as Win+E keep working. Win+Space opens the launcher too, so it no longer switches the keyboard layout (except over administrator windows or with Sticky Keys on). It also works over full-screen games. Windows' own Start still opens over administrator windows and the lock screen. This uses a keyboard hook and, on each Windows key press, sends one unassigned key (0xE8).",
            Control::Toggle,
        ),
    ),
    row(Page::Launcher, "Search", "launcher.file_search", "Search files", "Uses the Windows Search index on this PC; nothing leaves it.", Control::Toggle),
    row(Page::Launcher, "Search", "launcher.recent_files", "Show recent files", "Also hidden when Windows does not keep recent items.", Control::Toggle),
    row(Page::Launcher, "Search", "launcher.history", "Learn from what I open", "Kept on this PC, with the command lines you run. Switching it off deletes what was learned.", Control::Toggle),
    row(Page::Launcher, "Search", "launcher.windows", "Search open windows", "Find a window by its title or its app, and switch to it.", Control::Toggle),
    row(Page::Launcher, "Commands", "launcher.commands", "Commands", "Type > to run a command line, kill to end a program, ? to search the web in your browser, = to calculate. dbb itself sends nothing over the network.", Control::Toggle),
    when(
        "launcher.commands",
        "true",
        row(Page::Launcher, "Commands", "launcher.web_engine", "Web search engine", "The engine ? opens in your browser.", Control::Choice(WEB_ENGINES)),
    ),
];
