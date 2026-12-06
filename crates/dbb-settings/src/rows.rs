//! The row table: which settings key each control of the window edits, how, and in which card of which page. The window
//! draws from this table and nothing else, so a key cannot have a control that writes the wrong field, and the ranges
//! are the ones of `dbb_config::range` (the shell clamps to the same numbers).
//!
//! Pages without rows (Pinned apps, Advanced, About) are drawn by hand.

use dbb_config::{
    range, Choice, DockMonitor, DockSpace, GlassMode, HoverEffect, LabelStyle, LabelWeight,
    Monitors, Num, Pin, Scheme, Settings,
};

use crate::page::Page;

/// What a control reads and writes.
#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    Bool(bool),
    Num(f64),
    /// A choice name (`"magnify"`) or a free text.
    Name(String),
    /// `dock.pinned`.
    Pins(Vec<Pin>),
}

/// One option of a choice row. `note` is set while the option cannot be used yet: it is shown greyed with that note.
#[derive(Clone, Copy, Debug)]
pub struct ChoiceOpt {
    pub name: &'static str,
    pub label: &'static str,
    pub note: Option<&'static str>,
}

const fn opt(name: &'static str, label: &'static str) -> ChoiceOpt {
    ChoiceOpt {
        name,
        label,
        note: None,
    }
}

/// The control of a row.
#[derive(Clone, Copy, Debug)]
pub enum Control {
    Toggle,
    Slider {
        num: Num,
        /// Whole numbers (pixel sizes).
        integer: bool,
        /// Shown after the value (`" px"`).
        unit: &'static str,
        decimals: usize,
        /// Words at the two ends of the track.
        ends: Option<(&'static str, &'static str)>,
    },
    Choice(&'static [ChoiceOpt]),
    /// A text with ready-made values (`(value, label)`); a value that is none of them shows as "Custom".
    Text {
        presets: &'static [(&'static str, &'static str)],
    },
}

/// The row is usable only while the choice `key` has the value `name` (`"true"` or `"false"` for a toggle).
#[derive(Clone, Copy, Debug)]
pub struct Gate {
    pub key: &'static str,
    pub name: &'static str,
}

#[derive(Clone, Copy, Debug)]
pub struct Row {
    pub page: Page,
    /// The card (a titled group of rows) on the page.
    pub card: &'static str,
    /// Dotted key of `settings.json` (`dock.icon_px`).
    pub key: &'static str,
    pub label: &'static str,
    pub hint: &'static str,
    pub control: Control,
    pub gate: Option<Gate>,
}

const fn row(
    page: Page,
    card: &'static str,
    key: &'static str,
    label: &'static str,
    hint: &'static str,
    control: Control,
) -> Row {
    Row {
        page,
        card,
        key,
        label,
        hint,
        control,
        gate: None,
    }
}

const fn px(num: Num) -> Control {
    Control::Slider {
        num,
        integer: true,
        unit: " px",
        decimals: 0,
        ends: None,
    }
}

/// The row is usable only while `dock.label` is on.
const fn when_label(r: Row) -> Row {
    Row {
        gate: Some(Gate {
            key: "dock.label",
            name: "true",
        }),
        ..r
    }
}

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
    row(Page::TopBar, "Backgrounds", "top_bar.item_background.volume", "Volume", "A plate behind the speaker.", Control::Toggle),
    row(Page::TopBar, "Backgrounds", "top_bar.item_background.network", "Network", "A plate behind the network icon.", Control::Toggle),
    row(Page::TopBar, "Backgrounds", "top_bar.item_background.battery", "Battery", "A plate behind the battery icon and percentage.", Control::Toggle),
    row(Page::TopBar, "Backgrounds", "top_bar.item_background.bell", "Notification icon", "A plate behind the bell.", Control::Toggle),
    row(Page::TopBar, "Items", "top_bar.window_title", "Window title", "Show the title of the front window after the app name.", Control::Toggle),
    row(Page::TopBar, "Items", "top_bar.notification_icon", "Notification icon", "The icon right of the clock that opens the notification centre.", Control::Toggle),
    row(Page::TopBar, "Items", "top_bar.volume", "Volume", "The speaker icon left of the clock: the mouse wheel changes the volume, a click opens the volume popover.", Control::Toggle),
    row(Page::TopBar, "Items", "top_bar.network", "Network", "The Wi-Fi or Ethernet icon left of the clock: a click opens the connection and the Wi-Fi networks in range.", Control::Toggle),
    row(Page::TopBar, "Items", "top_bar.battery", "Battery", "The battery icon and percentage left of the clock, on a PC that has a battery: a click opens the time left and the power mode.", Control::Toggle),
    row(
        Page::TopBar,
        "Items",
        "top_bar.tray",
        "Tray icons",
        "Experimental: dbb hosts the tray; turn off if tray icons misbehave. A chevron left of the speaker shows or hides the icons of the background apps in the bar. Third-party docks and bars don't reserve space while this is on.",
        Control::Toggle,
    ),
    row(
        Page::TopBar,
        "Clock",
        "clock.format",
        "Format",
        "A time picture such as HH:mm, or the system format.",
        Control::Text { presets: CLOCK_FORMATS },
    ),
    row(Page::TopBar, "Clock", "clock.seconds", "Show seconds", "", Control::Toggle),
    // Dock
    row(Page::Dock, "Dock", "dock.enabled", "Show the dock", "", Control::Toggle),
    row(Page::Dock, "Dock", "dock.height_px", "Height", "", px(range::DOCK_HEIGHT_PX)),
    row(Page::Dock, "Dock", "dock.icon_px", "Icon size", "", px(range::DOCK_ICON_PX)),
    row(Page::Dock, "Dock", "dock.space", "Screen space", "What the dock does to the room windows get.", Control::Choice(SPACES)),
    row(Page::Dock, "Dock", "dock.monitor", "Show the dock on", "", Control::Choice(DOCK_MONITORS)),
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
    row(Page::Dock, "Icons", "dock.show_running", "Unpinned running apps", "Show running apps that are not pinned.", Control::Toggle),
    row(Page::Dock, "Icons", "dock.start_button", "Start button", "Show a Start button first in the dock, like the Windows taskbar's.", Control::Toggle),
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
];

/// The rows of one page, in display order.
pub fn rows_of(page: Page) -> impl Iterator<Item = &'static Row> {
    ROWS.iter().filter(move |r| r.page == page)
}

/// The row of a key.
pub fn row_of(key: &str) -> Option<&'static Row> {
    ROWS.iter().find(|r| r.key == key)
}

/// Rounds and clamps a number to a row's range. NaN gives the default.
pub fn clamp_num(num: &Num, v: f64, integer: bool) -> f64 {
    if v.is_nan() {
        return num.default;
    }
    let v = v.clamp(num.min, num.max);
    if integer {
        v.round()
    } else {
        v
    }
}

/// True while the row's gate (if any) is open in `s`.
pub fn is_enabled(row: &Row, s: &Settings) -> bool {
    match row.gate {
        None => true,
        Some(g) => match get(s, g.key) {
            Some(Value::Name(n)) => n == g.name,
            Some(Value::Bool(b)) => g.name == if b { "true" } else { "false" },
            _ => false,
        },
    }
}

fn name<C: Choice>(c: C) -> Value {
    Value::Name(c.name().to_string())
}

/// The value of a key in `s`; `None` for a key this window does not know.
pub fn get(s: &Settings, key: &str) -> Option<Value> {
    Some(match key {
        "start_at_signin" => Value::Bool(s.start_at_signin),
        "monitors" => name(s.monitors),
        "glass.mode" => name(s.glass.mode),
        "glass.scheme" => name(s.glass.scheme),
        "glass.appearance" => Value::Num(f64::from(s.glass.appearance)),
        "glass.opacity" => Value::Num(f64::from(s.glass.opacity)),
        "glass.edge_dark" => Value::Num(f64::from(s.glass.edge_dark)),
        "top_bar.enabled" => Value::Bool(s.top_bar.enabled),
        "top_bar.scale" => Value::Num(f64::from(s.top_bar.scale)),
        "dock.scale" => Value::Num(f64::from(s.dock.scale)),
        "top_bar.height_px" => Value::Num(f64::from(s.top_bar.height_px)),
        "top_bar.window_title" => Value::Bool(s.top_bar.window_title),
        "top_bar.notification_icon" => Value::Bool(s.top_bar.notification_icon),
        "top_bar.volume" => Value::Bool(s.top_bar.volume),
        "top_bar.network" => Value::Bool(s.top_bar.network),
        "top_bar.battery" => Value::Bool(s.top_bar.battery),
        "top_bar.tray" => Value::Bool(s.top_bar.tray),
        "top_bar.background" => Value::Bool(s.top_bar.background),
        "top_bar.background_opacity" => Value::Num(f64::from(s.top_bar.background_opacity)),
        "top_bar.item_background.windows" => Value::Bool(s.top_bar.item_background.windows),
        "top_bar.item_background.app" => Value::Bool(s.top_bar.item_background.app),
        "top_bar.item_background.clock" => Value::Bool(s.top_bar.item_background.clock),
        "top_bar.item_background.tray" => Value::Bool(s.top_bar.item_background.tray),
        "top_bar.item_background.volume" => Value::Bool(s.top_bar.item_background.volume),
        "top_bar.item_background.network" => Value::Bool(s.top_bar.item_background.network),
        "top_bar.item_background.battery" => Value::Bool(s.top_bar.item_background.battery),
        "top_bar.item_background.bell" => Value::Bool(s.top_bar.item_background.bell),
        "clock.format" => Value::Name(s.clock.format.clone()),
        "clock.seconds" => Value::Bool(s.clock.seconds),
        "dock.enabled" => Value::Bool(s.dock.enabled),
        "dock.height_px" => Value::Num(f64::from(s.dock.height_px)),
        "dock.icon_px" => Value::Num(f64::from(s.dock.icon_px)),
        "dock.space" => name(s.dock.space),
        "dock.monitor" => name(s.dock.monitor),
        "dock.hover_effect" => name(s.dock.hover_effect),
        "dock.magnification" => Value::Num(f64::from(s.dock.magnification)),
        "dock.label" => Value::Bool(s.dock.label),
        "dock.label_weight" => name(s.dock.label_weight),
        "dock.label_px" => Value::Num(f64::from(s.dock.label_px)),
        "dock.label_shadow" => Value::Bool(s.dock.label_shadow),
        "dock.label_style" => name(s.dock.label_style),
        "dock.label_offset_px" => Value::Num(f64::from(s.dock.label_offset_px)),
        "dock.show_running" => Value::Bool(s.dock.show_running),
        "dock.start_button" => Value::Bool(s.dock.start_button),
        "dock.pinned" => Value::Pins(s.dock.pinned.clone()),
        _ => return None,
    })
}

/// A number for a key of the row table, clamped and rounded to the row's range.
fn num_of(key: &str, v: &Value) -> Option<f64> {
    let Value::Num(n) = v else { return None };
    match row_of(key)?.control {
        Control::Slider { num, integer, .. } => Some(clamp_num(&num, *n, integer)),
        _ => None,
    }
}

fn choice<C: Choice>(v: &Value) -> Option<C> {
    match v {
        Value::Name(n) => C::from_name(n),
        _ => None,
    }
}

/// Stores `v` under `key` in `s`. A number is clamped to its range first. Returns false, and changes nothing, for an
/// unknown key, a value of the wrong kind, an unknown choice name or an empty clock format.
pub fn set(s: &mut Settings, key: &str, v: &Value) -> bool {
    let flag = |v: &Value| match v {
        Value::Bool(b) => Some(*b),
        _ => None,
    };
    match key {
        "start_at_signin" => flag(v).map(|b| s.start_at_signin = b).is_some(),
        "monitors" => choice::<Monitors>(v).map(|c| s.monitors = c).is_some(),
        "glass.mode" => choice::<GlassMode>(v).map(|c| s.glass.mode = c).is_some(),
        "glass.scheme" => choice::<Scheme>(v).map(|c| s.glass.scheme = c).is_some(),
        "glass.appearance" => num_of(key, v)
            .map(|n| s.glass.appearance = n as f32)
            .is_some(),
        "glass.opacity" => num_of(key, v).map(|n| s.glass.opacity = n as f32).is_some(),
        "glass.edge_dark" => num_of(key, v)
            .map(|n| s.glass.edge_dark = n as f32)
            .is_some(),
        "top_bar.enabled" => flag(v).map(|b| s.top_bar.enabled = b).is_some(),
        "top_bar.scale" => num_of(key, v).map(|n| s.top_bar.scale = n as f32).is_some(),
        "dock.scale" => num_of(key, v).map(|n| s.dock.scale = n as f32).is_some(),
        "top_bar.height_px" => num_of(key, v)
            .map(|n| s.top_bar.height_px = n as u32)
            .is_some(),
        "top_bar.window_title" => flag(v).map(|b| s.top_bar.window_title = b).is_some(),
        "top_bar.notification_icon" => flag(v).map(|b| s.top_bar.notification_icon = b).is_some(),
        "top_bar.volume" => flag(v).map(|b| s.top_bar.volume = b).is_some(),
        "top_bar.network" => flag(v).map(|b| s.top_bar.network = b).is_some(),
        "top_bar.battery" => flag(v).map(|b| s.top_bar.battery = b).is_some(),
        "top_bar.tray" => flag(v).map(|b| s.top_bar.tray = b).is_some(),
        "top_bar.background" => flag(v).map(|b| s.top_bar.background = b).is_some(),
        "top_bar.background_opacity" => num_of(key, v)
            .map(|n| s.top_bar.background_opacity = n as u32)
            .is_some(),
        "top_bar.item_background.windows" => flag(v)
            .map(|b| s.top_bar.item_background.windows = b)
            .is_some(),
        "top_bar.item_background.app" => {
            flag(v).map(|b| s.top_bar.item_background.app = b).is_some()
        }
        "top_bar.item_background.clock" => flag(v)
            .map(|b| s.top_bar.item_background.clock = b)
            .is_some(),
        "top_bar.item_background.tray" => flag(v)
            .map(|b| s.top_bar.item_background.tray = b)
            .is_some(),
        "top_bar.item_background.volume" => flag(v)
            .map(|b| s.top_bar.item_background.volume = b)
            .is_some(),
        "top_bar.item_background.network" => flag(v)
            .map(|b| s.top_bar.item_background.network = b)
            .is_some(),
        "top_bar.item_background.battery" => flag(v)
            .map(|b| s.top_bar.item_background.battery = b)
            .is_some(),
        "top_bar.item_background.bell" => flag(v)
            .map(|b| s.top_bar.item_background.bell = b)
            .is_some(),
        "clock.format" => match v {
            Value::Name(n) if !n.trim().is_empty() => {
                s.clock.format = n.trim().to_string();
                true
            }
            _ => false,
        },
        "clock.seconds" => flag(v).map(|b| s.clock.seconds = b).is_some(),
        "dock.enabled" => flag(v).map(|b| s.dock.enabled = b).is_some(),
        "dock.height_px" => num_of(key, v)
            .map(|n| s.dock.height_px = n as u32)
            .is_some(),
        "dock.icon_px" => num_of(key, v).map(|n| s.dock.icon_px = n as u32).is_some(),
        "dock.space" => choice::<DockSpace>(v).map(|c| s.dock.space = c).is_some(),
        "dock.monitor" => choice::<DockMonitor>(v)
            .map(|c| s.dock.monitor = c)
            .is_some(),
        "dock.hover_effect" => choice::<HoverEffect>(v)
            .map(|c| s.dock.hover_effect = c)
            .is_some(),
        "dock.magnification" => num_of(key, v)
            .map(|n| s.dock.magnification = n as f32)
            .is_some(),
        "dock.label" => flag(v).map(|b| s.dock.label = b).is_some(),
        "dock.label_weight" => choice::<LabelWeight>(v)
            .map(|c| s.dock.label_weight = c)
            .is_some(),
        "dock.label_px" => num_of(key, v).map(|n| s.dock.label_px = n as u32).is_some(),
        "dock.label_shadow" => flag(v).map(|b| s.dock.label_shadow = b).is_some(),
        "dock.label_style" => choice::<LabelStyle>(v)
            .map(|c| s.dock.label_style = c)
            .is_some(),
        "dock.label_offset_px" => num_of(key, v)
            .map(|n| s.dock.label_offset_px = n as u32)
            .is_some(),
        "dock.show_running" => flag(v).map(|b| s.dock.show_running = b).is_some(),
        "dock.start_button" => flag(v).map(|b| s.dock.start_button = b).is_some(),
        "dock.pinned" => match v {
            Value::Pins(p) => {
                s.dock.pinned = p.clone();
                true
            }
            _ => false,
        },
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dbb_config::to_value;

    /// True when the dotted key (`dock.icon_px`) is in the settings JSON.
    fn in_json(v: &serde_json::Value, key: &str) -> bool {
        key.split('.').try_fold(v, |v, part| v.get(part)).is_some()
    }

    /// The names a choice key accepts, from the enum itself.
    fn names_of(key: &str) -> &'static [&'static str] {
        match key {
            "monitors" => Monitors::NAMES,
            "glass.mode" => GlassMode::NAMES,
            "glass.scheme" => Scheme::NAMES,
            "dock.space" => DockSpace::NAMES,
            "dock.monitor" => DockMonitor::NAMES,
            "dock.hover_effect" => HoverEffect::NAMES,
            "dock.label_weight" => LabelWeight::NAMES,
            "dock.label_style" => LabelStyle::NAMES,
            other => panic!("no choice enum for {other}"),
        }
    }

    #[test]
    fn keys_are_unique_and_every_key_is_in_the_settings_file() {
        let file = to_value(&Settings::default());
        let mut seen = std::collections::HashSet::new();
        for r in ROWS {
            assert!(seen.insert(r.key), "{} twice", r.key);
            assert!(
                in_json(&file, r.key),
                "{} is not a key of settings.json",
                r.key
            );
            assert!(
                get(&Settings::default(), r.key).is_some(),
                "{} has no getter",
                r.key
            );
        }
    }

    #[test]
    fn pages_with_rows_and_pages_drawn_by_hand() {
        for p in [Page::General, Page::Appearance, Page::TopBar, Page::Dock] {
            assert!(rows_of(p).next().is_some(), "{p:?}");
        }
        for p in [Page::Pinned, Page::Advanced, Page::About] {
            assert!(rows_of(p).next().is_none(), "{p:?}");
        }
        // Rows of one card are next to each other, so the window can draw card after card.
        for p in Page::ALL {
            let mut closed: Vec<&str> = Vec::new();
            let mut last = "";
            for r in rows_of(p) {
                if r.card != last {
                    assert!(!closed.contains(&r.card), "{p:?}: card {} is split", r.card);
                    if !last.is_empty() {
                        closed.push(last);
                    }
                    last = r.card;
                }
            }
        }
    }

    #[test]
    fn choice_options_are_exactly_the_names_the_config_accepts() {
        for r in ROWS {
            if let Control::Choice(opts) = r.control {
                let got: Vec<&str> = opts.iter().map(|o| o.name).collect();
                assert_eq!(got, names_of(r.key), "{}", r.key);
            }
        }
    }

    #[test]
    fn the_glass_row_offers_refraction_as_a_usable_choice() {
        let Control::Choice(opts) = row_of("glass.mode").unwrap().control else {
            panic!("glass.mode is a choice")
        };
        let refraction = opts
            .iter()
            .find(|o| o.name == "refraction")
            .expect("a refraction option");
        assert!(
            refraction.note.is_none(),
            "refraction is no longer marked as coming later"
        );
        let mut s = Settings::default();
        assert_eq!(
            get(&s, "glass.mode"),
            Some(Value::Name("dwm".into())),
            "option B stays the default"
        );
        assert!(set(&mut s, "glass.mode", &Value::Name("refraction".into())));
        assert_eq!(s.glass.mode, GlassMode::Refraction);
    }

    #[test]
    fn the_space_row_offers_all_three_modes_as_usable_choices() {
        let Control::Choice(opts) = row_of("dock.space").unwrap().control else {
            panic!("dock.space is a choice")
        };
        assert_eq!(
            opts.iter().map(|o| o.name).collect::<Vec<_>>(),
            ["reserve", "overlay", "autohide"]
        );
        assert!(
            opts.iter().all(|o| o.note.is_none()),
            "overlay and autohide no longer wait for a later release"
        );
        let mut s = Settings::default();
        assert_eq!(
            get(&s, "dock.space"),
            Some(Value::Name("reserve".into())),
            "the strip is reserved by default"
        );
        for (name, space) in [
            ("overlay", DockSpace::Overlay),
            ("autohide", DockSpace::Autohide),
            ("reserve", DockSpace::Reserve),
        ] {
            assert!(set(&mut s, "dock.space", &Value::Name(name.into())));
            assert_eq!(s.dock.space, space);
            assert_eq!(get(&s, "dock.space"), Some(Value::Name(name.into())));
        }
    }

    #[test]
    fn slider_ranges_are_the_config_ranges_and_hold_the_default() {
        let d = Settings::default();
        for r in ROWS {
            if let Control::Slider { num, .. } = r.control {
                assert!(
                    num.min < num.max && (num.min..=num.max).contains(&num.default),
                    "{}",
                    r.key
                );
                let Some(Value::Num(now)) = get(&d, r.key) else {
                    panic!("{} is not a number", r.key)
                };
                assert!(
                    (now - num.default).abs() < 1e-6,
                    "{}: default {now} vs {}",
                    r.key,
                    num.default
                );
            }
        }
        // The ones written by hand in the table are the ones of dbb-config.
        let Control::Slider { num, .. } = row_of("dock.icon_px").unwrap().control else {
            panic!()
        };
        assert_eq!(
            (num.min, num.max),
            (range::DOCK_ICON_PX.min, range::DOCK_ICON_PX.max)
        );
    }

    #[test]
    fn each_row_writes_what_it_reads() {
        for r in ROWS {
            let mut s = Settings::default();
            let samples: Vec<Value> = match r.control {
                Control::Toggle => vec![Value::Bool(true), Value::Bool(false)],
                Control::Slider { num, integer, .. } => {
                    let mid = clamp_num(&num, (num.min + num.max) / 2.0, integer);
                    vec![Value::Num(num.min), Value::Num(num.max), Value::Num(mid)]
                }
                Control::Choice(opts) => opts.iter().map(|o| Value::Name(o.name.into())).collect(),
                Control::Text { presets } => presets
                    .iter()
                    .map(|(v, _)| Value::Name((*v).into()))
                    .collect(),
            };
            for v in samples {
                assert!(set(&mut s, r.key, &v), "{}: {v:?} refused", r.key);
                let back = get(&s, r.key).unwrap();
                match (&v, &back) {
                    (Value::Num(a), Value::Num(b)) => {
                        assert!((a - b).abs() < 1e-6, "{}: {a} -> {b}", r.key)
                    }
                    _ => assert_eq!(v, back, "{}", r.key),
                }
            }
        }
    }

    #[test]
    fn the_battery_row_is_a_toggle_of_the_top_bar_page_that_starts_on() {
        let r = row_of("top_bar.battery").expect("a battery row");
        assert_eq!((r.page, r.card), (Page::TopBar, "Items"));
        assert!(matches!(r.control, Control::Toggle));
        let mut s = Settings::default();
        assert_eq!(get(&s, "top_bar.battery"), Some(Value::Bool(true)));
        assert!(set(&mut s, "top_bar.battery", &Value::Bool(false)));
        assert!(!s.top_bar.battery && s.top_bar.volume && s.top_bar.network);
        assert!(
            !set(&mut s, "top_bar.battery", &Value::Name("on".into())),
            "a wrong kind changes nothing"
        );
        assert!(!s.top_bar.battery);
    }

    #[test]
    fn the_tray_row_is_an_experimental_toggle_of_the_top_bar_items_card_that_starts_off() {
        let r = row_of("top_bar.tray").expect("a tray row");
        assert_eq!(
            (r.page, r.card, r.label),
            (Page::TopBar, "Items", "Tray icons")
        );
        assert!(matches!(r.control, Control::Toggle) && r.gate.is_none());
        assert!(
            r.hint
                .starts_with("Experimental: dbb hosts the tray; turn off if tray icons misbehave"),
            "{}",
            r.hint
        );
        let mut s = Settings::default();
        assert_eq!(
            get(&s, "top_bar.tray"),
            Some(Value::Bool(false)),
            "off by default"
        );
        assert!(set(&mut s, "top_bar.tray", &Value::Bool(true)));
        assert!(s.top_bar.tray && s.top_bar.battery);
        assert!(
            !set(&mut s, "top_bar.tray", &Value::Name("on".into())),
            "a wrong kind changes nothing"
        );
        assert!(s.top_bar.tray);
    }

    #[test]
    fn the_start_button_row_is_a_toggle_of_the_dock_icons_card_that_starts_off() {
        let r = row_of("dock.start_button").expect("a Start button row");
        assert_eq!(
            (r.page, r.card, r.label),
            (Page::Dock, "Icons", "Start button")
        );
        assert!(matches!(r.control, Control::Toggle) && r.gate.is_none());
        let mut s = Settings::default();
        assert_eq!(
            get(&s, "dock.start_button"),
            Some(Value::Bool(false)),
            "off by default"
        );
        assert!(set(&mut s, "dock.start_button", &Value::Bool(true)));
        assert!(s.dock.start_button);
        assert!(
            !set(&mut s, "dock.start_button", &Value::Name("on".into())),
            "a wrong kind changes nothing"
        );
        assert!(s.dock.start_button);
    }

    #[test]
    fn the_top_bar_background_rows_are_a_toggle_and_a_percent_slider_in_the_backgrounds_card() {
        let (toggle, slider) = (
            row_of("top_bar.background").unwrap(),
            row_of("top_bar.background_opacity").unwrap(),
        );
        assert_eq!(
            (toggle.page, toggle.card, slider.page, slider.card),
            (Page::TopBar, "Backgrounds", Page::TopBar, "Backgrounds")
        );
        assert!(matches!(toggle.control, Control::Toggle));
        let Control::Slider {
            num, integer, unit, ..
        } = slider.control
        else {
            panic!("a slider")
        };
        assert_eq!(
            (num.min, num.max, num.default, integer, unit),
            (0.0, 100.0, 70.0, true, " %")
        );
        let mut s = Settings::default();
        assert_eq!(
            get(&s, "top_bar.background"),
            Some(Value::Bool(false)),
            "off by default"
        );
        // The opacity serves the plates too, so it never waits for the whole-bar switch.
        assert!(is_enabled(toggle, &s) && is_enabled(slider, &s));
        assert!(set(&mut s, "top_bar.background", &Value::Bool(true)));
        assert!(set(
            &mut s,
            "top_bar.background_opacity",
            &Value::Num(250.0)
        ));
        assert_eq!(s.top_bar.background_opacity, 100);
        assert!(set(&mut s, "top_bar.background_opacity", &Value::Num(33.4)));
        assert_eq!(
            get(&s, "top_bar.background_opacity"),
            Some(Value::Num(33.0))
        );
        assert!(!set(
            &mut s,
            "top_bar.background_opacity",
            &Value::Bool(true)
        ));
    }

    #[test]
    fn every_element_has_its_own_background_toggle_that_starts_off() {
        let keys = [
            "windows", "app", "clock", "tray", "volume", "network", "battery", "bell",
        ]
        .map(|k| format!("top_bar.item_background.{k}"));
        let mut s = Settings::default();
        for key in &keys {
            let r = row_of(key).unwrap_or_else(|| panic!("{key} has no row"));
            assert_eq!((r.page, r.card), (Page::TopBar, "Backgrounds"), "{key}");
            assert!(
                matches!(r.control, Control::Toggle) && r.gate.is_none(),
                "{key}"
            );
            assert_eq!(
                get(&s, key),
                Some(Value::Bool(false)),
                "{key} is off by default"
            );
        }
        assert!(!s.top_bar.item_background.any());
        // Each toggle writes its own field and no other.
        for (i, key) in keys.iter().enumerate() {
            assert!(set(&mut s, key, &Value::Bool(true)));
            let on = keys
                .iter()
                .filter(|k| get(&s, k) == Some(Value::Bool(true)))
                .count();
            assert_eq!(on, i + 1, "{key}");
        }
        assert!(
            s.top_bar.item_background.windows
                && s.top_bar.item_background.bell
                && !s.top_bar.background
        );
        assert!(
            !set(&mut s, &keys[0], &Value::Num(1.0)),
            "a wrong kind changes nothing"
        );
    }

    #[test]
    fn a_row_changes_only_its_own_key() {
        let base = Settings::default();
        for r in ROWS {
            let Control::Toggle = r.control else { continue };
            let mut s = base.clone();
            let Some(Value::Bool(now)) = get(&s, r.key) else {
                panic!()
            };
            assert!(set(&mut s, r.key, &Value::Bool(!now)));
            let keys = dbb_config::changed_keys(&base, &s);
            assert_eq!(keys, [r.key], "{}", r.key);
        }
    }

    #[test]
    fn numbers_are_clamped_to_the_range_and_pixels_rounded() {
        let mut s = Settings::default();
        assert!(set(&mut s, "dock.icon_px", &Value::Num(5000.0)));
        assert_eq!(s.dock.icon_px, 112);
        assert!(set(&mut s, "dock.icon_px", &Value::Num(-3.0)));
        assert_eq!(s.dock.icon_px, 24);
        assert!(set(&mut s, "dock.icon_px", &Value::Num(60.6)));
        assert_eq!(s.dock.icon_px, 61);
        assert!(set(&mut s, "glass.opacity", &Value::Num(1.5)));
        assert_eq!(s.glass.opacity, 1.0);
        assert!(set(&mut s, "dock.magnification", &Value::Num(f64::NAN)));
        assert!(
            (s.dock.magnification - 1.6).abs() < 1e-6,
            "NaN gives the default"
        );
        let n = range::GLASS_APPEARANCE;
        assert_eq!(clamp_num(&n, 0.25, false), 0.25);
        assert_eq!(clamp_num(&n, 7.0, false), 1.0);
    }

    #[test]
    fn a_wrong_kind_an_unknown_name_or_an_unknown_key_changes_nothing() {
        let mut s = Settings::default();
        let before = s.clone();
        assert!(!set(&mut s, "dock.icon_px", &Value::Bool(true)));
        assert!(!set(&mut s, "dock.label", &Value::Num(1.0)));
        assert!(!set(
            &mut s,
            "dock.hover_effect",
            &Value::Name("spin".into())
        ));
        assert!(!set(&mut s, "dock.hover_effect", &Value::Bool(true)));
        assert!(!set(&mut s, "clock.format", &Value::Name("  ".into())));
        assert!(!set(&mut s, "glass.sparkle", &Value::Bool(true)));
        assert!(!set(&mut s, "dock.pinned", &Value::Bool(true)));
        assert_eq!(s, before);
        assert_eq!(get(&s, "glass.sparkle"), None);
    }

    #[test]
    fn magnification_is_usable_only_with_the_magnify_effect() {
        let r = row_of("dock.magnification").unwrap();
        let mut s = Settings::default();
        assert!(is_enabled(r, &s));
        for (effect, on) in [
            ("lift", false),
            ("grow", false),
            ("none", false),
            ("magnify", true),
        ] {
            assert!(set(
                &mut s,
                "dock.hover_effect",
                &Value::Name(effect.into())
            ));
            assert_eq!(is_enabled(r, &s), on, "{effect}");
        }
        assert!(is_enabled(row_of("dock.label").unwrap(), &s));
    }

    #[test]
    fn the_name_label_rows_are_usable_only_while_the_label_is_shown() {
        let keys = [
            "dock.label_weight",
            "dock.label_px",
            "dock.label_shadow",
            "dock.label_style",
            "dock.label_offset_px",
        ];
        let mut s = Settings::default();
        for k in keys {
            assert!(is_enabled(row_of(k).unwrap(), &s), "{k}");
            assert_eq!(row_of(k).unwrap().card, "Name label");
        }
        assert!(set(&mut s, "dock.label", &Value::Bool(false)));
        for k in keys {
            assert!(!is_enabled(row_of(k).unwrap(), &s), "{k}");
        }
        assert!(
            is_enabled(row_of("dock.label").unwrap(), &s),
            "the switch itself stays usable"
        );
        // The label sliders hold the config's ranges.
        let Control::Slider { num, .. } = row_of("dock.label_px").unwrap().control else {
            panic!()
        };
        assert_eq!((num.min, num.max, num.default), (9.0, 24.0, 13.0));
        assert!(set(&mut s, "dock.label_px", &Value::Num(99.0)));
        assert_eq!(s.dock.label_px, 24);
    }

    #[test]
    fn the_clock_format_keeps_a_custom_picture_trimmed() {
        let mut s = Settings::default();
        assert!(set(
            &mut s,
            "clock.format",
            &Value::Name(" ddd d MMM HH:mm ".into())
        ));
        assert_eq!(s.clock.format, "ddd d MMM HH:mm");
    }
}
