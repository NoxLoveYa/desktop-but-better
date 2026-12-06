use super::*;

#[test]
fn changed_keys_name_the_difference() {
    let a = Settings::default();
    let mut b = a.clone();
    assert!(changed_keys(&a, &b).is_empty());
    b.dock.icon_px = 60;
    b.glass.scheme = Scheme::Dark;
    b.dock.pinned.push(pin(None, Some("a.exe")));
    assert_eq!(
        changed_keys(&a, &b),
        ["dock.icon_px", "dock.pinned", "glass.scheme"]
    );
}

#[test]
fn apply_changes_writes_the_difference_and_keeps_everything_else() {
    let mut existing =
        serde_json::from_str::<Value>(r#"{"extra": 1, "dock": {"icon_px": 1, "sparkle": true}}"#)
            .unwrap();
    let old = Settings::default();
    let mut new = old.clone();
    new.dock.icon_px = 60;
    new.glass.scheme = Scheme::Dark;
    let Value::Object(e) = &mut existing else {
        panic!()
    };
    apply_changes(e, &old, &new, &[]);
    assert_eq!(
        *e,
        serde_json::from_str::<Obj>(
            r#"{"extra": 1, "dock": {"icon_px": 60, "sparkle": true}, "glass": {"scheme": "dark"}}"#
        )
        .unwrap()
    );
    // Nothing changed: nothing written.
    let mut empty = Obj::new();
    apply_changes(&mut empty, &old, &old, &[]);
    assert!(empty.is_empty());
}
