use super::*;

#[test]
fn only_the_wallpaper_setting_and_display_changes_count() {
    assert_eq!(classify(WM_SETTINGCHANGE, 0x14), Some(Change::Wallpaper));
    assert_eq!(classify(WM_SETTINGCHANGE, 0x2A), None);
    assert_eq!(classify(WM_DISPLAYCHANGE, 32), Some(Change::Display));
    assert_eq!(classify(0x0001, 0x14), None);
}

#[test]
fn the_watcher_starts_and_stops() {
    let w = spawn(|_| {}).expect("a watcher");
    drop(w);
}
