use super::*;

use crate::msgs;

mod media;
mod mic;
mod motion;
mod plates;
mod slider;
mod slots;
mod status;
mod tray;
mod wallpaper;

#[test]
fn the_click_table() {
    use Button::{Left, Right};
    assert_eq!(action(Left, Item::Logo), Some(Action::Start));
    assert_eq!(action(Right, Item::Logo), Some(Action::DbbMenu));
    assert_eq!(action(Left, Item::AppName), Some(Action::AppMenu));
    assert_eq!(action(Right, Item::AppName), None);
    assert_eq!(action(Left, Item::Clock), Some(Action::Calendar));
    assert_eq!(action(Right, Item::Clock), None);
    assert_eq!(action(Left, Item::Bell), Some(Action::Notifications));
    assert_eq!(action(Right, Item::Bell), None);
    assert_eq!(action(Left, Item::Volume), Some(Action::VolumePopover));
    assert_eq!(action(Right, Item::Volume), None);
    // The sun opens the display popover with a left click; a right click does nothing (as the other status items).
    assert_eq!(action(Left, Item::Display), Some(Action::DisplayPopover));
    assert_eq!(action(Right, Item::Display), None);
    assert_eq!(action(Left, Item::Network), Some(Action::NetworkPopover));
    assert_eq!(action(Right, Item::Network), None);
    // The keyboard language, the Bluetooth rune and the stats open their popovers with a left click; a right click does nothing.
    assert_eq!(action(Left, Item::Keyboard), Some(Action::KeyboardPopover));
    assert_eq!(action(Right, Item::Keyboard), None);
    assert_eq!(
        action(Left, Item::Bluetooth),
        Some(Action::BluetoothPopover)
    );
    assert_eq!(action(Right, Item::Bluetooth), None);
    assert_eq!(action(Left, Item::Stats), Some(Action::StatsPopover));
    assert_eq!(action(Right, Item::Stats), None);
    assert_eq!(action(Left, Item::Battery), Some(Action::BatteryPopover));
    assert_eq!(action(Right, Item::Battery), None);
    // The microphone: left mutes, right opens its popover (the tray chevron's split).
    assert_eq!(action(Left, Item::Microphone), Some(Action::MicMute));
    assert_eq!(action(Right, Item::Microphone), Some(Action::MicPopover));
    // The chevron shows or hides the icons; the popover with all of them is behind a right click and the "more" item.
    assert_eq!(action(Left, Item::Tray), Some(Action::TrayToggle));
    assert_eq!(action(Right, Item::Tray), Some(Action::TrayPopover));
    assert_eq!(action(Left, Item::TrayMore), Some(Action::TrayPopover));
    assert_eq!(action(Right, Item::TrayMore), None);
    // An icon's clicks are the app's: they are not in the table.
    assert_eq!(action(Left, Item::TrayIcon(0)), None);
    assert_eq!(action(Right, Item::TrayIcon(0)), None);
    // The slider's presses and drags are not clicks: they set the volume, and a click on it does nothing else.
    assert_eq!(action(Left, Item::MediaVolume), None);
    assert_eq!(action(Right, Item::MediaVolume), None);
}

#[test]
fn the_status_items_start_hidden() {
    let s = Status::default();
    assert!(s.volume.is_none() && s.network.is_none() && s.battery.is_none() && s.tray.is_none());
    assert!(!s.display && s.microphone.is_none());
    assert!(s.bluetooth.is_none() && s.keyboard.is_none() && s.stats.is_none());
    assert!(TopBars::new().status == s);
}

#[test]
fn the_keyboard_bluetooth_and_stats_items_have_slots_of_their_own() {
    // None of the three has a wheel, and none has a plate among the first eight (`ITEMS` is full).
    for item in [Item::Keyboard, Item::Bluetooth, Item::Stats] {
        assert!(!ITEMS.contains(&item), "{item:?}");
    }
    use crate::top_bar::compose::SPARK_BARS;
    let plates = [QUAD_KEYBOARD_PLATE, QUAD_BLUETOOTH_PLATE, QUAD_STATS_PLATE];
    let quads = plates
        .into_iter()
        .chain([QUAD_BLUETOOTH, QUAD_BLUETOOTH_SHADOW]);
    let sparks = (0..MAX_SPARKS * SPARK_BARS).map(|n| QUAD_SPARK + n);
    let mut all: Vec<usize> = quads.chain(sparks).collect();
    for slot in &all {
        assert!(
            *slot > QUAD_DISPLAY_SHADOW && *slot < QUAD_TRAY_PLATE,
            "quad {slot} is free"
        );
    }
    all.sort_unstable();
    all.dedup();
    assert_eq!(
        all.len(),
        5 + MAX_SPARKS * SPARK_BARS,
        "no slot is used twice"
    );
    const { assert!(IMAGE_BLUETOOTH > IMAGE_DISPLAY && IMAGE_BLUETOOTH < IMAGE_TRAY_ICON) };
    // The texts: the keyboard's, then the stats' labels and values, after the bar's own six.
    const { assert!(TEXT_KEYBOARD > TEXT_MEDIA_ARTIST && TEXT_STATS > TEXT_KEYBOARD) };
    const {
        assert!(
            MAX_STATS_TEXTS >= 2 * 5,
            "five values, each a label and a text"
        )
    };
}

#[test]
fn the_display_item_has_no_wheel_and_its_own_slots() {
    // No wheel on the sun (owner decision D6): only the speaker's wheel is wired, `pointer` matches `Item::Volume` alone.
    assert!(
        !ITEMS.contains(&Item::Display),
        "its plate has a slot of its own"
    );
    let slots = [QUAD_DISPLAY_PLATE, QUAD_DISPLAY, QUAD_DISPLAY_SHADOW];
    for slot in slots {
        assert!(
            slot > QUAD_MEDIA_DIVIDER && slot < QUAD_TRAY_PLATE,
            "slot {slot} is free"
        );
    }
    const { assert!(IMAGE_DISPLAY > IMAGE_MEDIA_NEXT && IMAGE_DISPLAY < IMAGE_TRAY_ICON) };
}

#[test]
fn the_messages_of_the_top_bar_are_recognised() {
    assert!(owns_message(WM_APP_CLOCK, 0) && owns_message(WM_APP_WALLPAPER, WALLPAPER_READ));
    assert!(
        owns_message(WM_TIMER, TIMER_CLOCK)
            && owns_message(WM_TIMER, TIMER_START)
            && owns_message(WM_TIMER, TIMER_WALLPAPER)
    );
    assert!(owns_message(WM_TIMER, TIMER_TRAY_DWELL));
    assert!(owns_message(WM_APP_TRAY_FRAME, 0));
    assert!(!owns_message(WM_TIMER, 1) && !owns_message(WM_TIMER, 2));
    assert!(!owns_message(msgs::WM_APP_SYSTEM, TIMER_CLOCK));
}

#[test]
fn the_ids_do_not_clash_with_the_skeleton_or_the_dock() {
    for taken in [
        msgs::WM_APP_ABN,
        msgs::WM_APP_APPBAR,
        msgs::WM_APP_MONITORS,
        msgs::WM_APP_FULLSCREEN,
        msgs::WM_APP_QUIT,
        msgs::WM_APP_SYSTEM,
        msgs::WM_APP_TASKBAR,
        msgs::WM_APP_RESTART,
    ] {
        assert!(taken != WM_APP_CLOCK && taken != WM_APP_WALLPAPER && taken != WM_APP_TRAY_FRAME);
    }
    let own = [
        WM_APP_CLOCK,
        WM_APP_WALLPAPER,
        WM_APP_TRAY_FRAME,
        crate::apps::names::WM_APP_NAMES,
    ];
    for (i, a) in own.iter().enumerate() {
        assert!(own[i + 1..].iter().all(|b| a != b));
        assert!(!crate::dock::wm::owns(*a));
    }
    for taken in [
        msgs::TIMER_RELAYOUT,
        msgs::TIMER_FULLSCREEN_RESTORE,
        crate::dock::wm::TIMER_STARTING,
    ] {
        assert!(![TIMER_CLOCK, TIMER_START, TIMER_WALLPAPER, TIMER_TRAY_DWELL].contains(&taken));
    }
}

#[test]
fn forgetting_a_bar_that_never_existed_is_harmless() {
    let mut t = TopBars::new();
    t.forget("\\\\.\\DISPLAY9");
    assert!(t.states.is_empty());
}
