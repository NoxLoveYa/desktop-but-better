//! The "Settings window" row of the Advanced page (`docs/settings-glass.md` 3).

use dbb_config::changed_keys;

use super::*;

#[test]
fn the_row_is_a_classic_or_glass_choice_on_the_advanced_page() {
    let r = row_of("settings_app").expect("a settings window row");
    assert_eq!(
        (r.page, r.card, r.label),
        (Page::Advanced, "Settings window", "Settings window")
    );
    assert_eq!(r.hint, "Used the next time Settings opens.");
    assert!(r.gate.is_none());
    let Control::Choice(opts) = r.control else {
        panic!("a choice")
    };
    assert_eq!(
        opts.iter().map(|o| (o.name, o.label)).collect::<Vec<_>>(),
        [("classic", "Classic"), ("glass", "Glass")]
    );
    assert!(opts.iter().all(|o| o.note.is_none()));
}

#[test]
fn the_row_writes_the_key_and_only_the_key() {
    let base = Settings::default();
    assert_eq!(
        get(&base, "settings_app"),
        Some(Value::Name("classic".into()))
    );
    let mut s = base.clone();
    assert!(set(&mut s, "settings_app", &Value::Name("glass".into())));
    assert_eq!(s.settings_app, SettingsApp::Glass);
    assert_eq!(get(&s, "settings_app"), Some(Value::Name("glass".into())));
    assert_eq!(changed_keys(&base, &s), ["settings_app"]);
}

#[test]
fn the_row_refuses_an_unknown_name_and_a_wrong_kind() {
    let mut s = Settings::default();
    assert!(!set(&mut s, "settings_app", &Value::Name("Glass".into())));
    assert!(!set(&mut s, "settings_app", &Value::Bool(true)));
    assert_eq!(s, Settings::default());
}
