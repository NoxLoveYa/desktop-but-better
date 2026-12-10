use super::*;
use dbb_config::{atomic_write, load, Pin};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};

/// A fresh folder under the system temp dir, removed on drop.
struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Self {
        static N: AtomicU32 = AtomicU32::new(0);
        let dir = std::env::temp_dir().join(format!(
            "dbb-settings-test-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    fn file(&self) -> PathBuf {
        self.0.join("settings.json")
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn the_window_is_dark_by_choice_and_by_the_windows_theme_when_automatic() {
    use dbb_config::Scheme::{Auto, Dark, Light};
    assert!(is_dark(Dark, false) && !is_dark(Light, true));
    assert!(is_dark(Auto, true) && !is_dark(Auto, false));
}

#[test]
fn reset_restores_the_release_defaults_but_keeps_the_pins_and_the_signin_mirror() {
    let mut s = Settings::default();
    s.dock.icon_px = 90;
    s.glass.scheme = dbb_config::Scheme::Dark;
    s.clock.format = "HH:mm".into();
    s.dock.pinned = vec![Pin {
        path: Some("a.exe".into()),
        ..Pin::default()
    }];
    s.dock.pins_imported = true;
    s.dock.windows_pins = vec!["path:a.exe".into()];
    s.dock.unpinned = vec!["path:b.exe".into()];
    s.start_at_signin = true;
    s.launcher.pinned = Some(vec![Pin {
        path: Some("c.exe".into()),
        ..Pin::default()
    }]);
    reset(&mut s);
    let mut want = dbb_config::release_defaults();
    want.launcher.pinned = Some(vec![Pin {
        path: Some("c.exe".into()),
        ..Pin::default()
    }]);
    assert!(want.dock.start_button && want.top_bar.tray);
    want.dock.pinned = vec![Pin {
        path: Some("a.exe".into()),
        ..Pin::default()
    }];
    want.dock.pins_imported = true;
    want.dock.windows_pins = vec!["path:a.exe".into()];
    want.dock.unpinned = vec!["path:b.exe".into()];
    want.start_at_signin = true;
    assert_eq!(s, want);
}

#[test]
fn reset_keeps_the_folder_stacks_of_the_dock() {
    let mut s = Settings::default();
    let mine = vec![
        dbb_config::Stack {
            known: Some(dbb_config::KnownFolder::Pictures),
            path: None,
            sort: dbb_config::StackSort::Name,
            name: Some("Pics".into()),
        },
        dbb_config::Stack {
            known: None,
            path: Some(r"D:\Work\Inbox".into()),
            sort: dbb_config::StackSort::Modified,
            name: None,
        },
    ];
    s.dock.stacks = mine.clone();
    s.dock.stack_items = 40;
    reset(&mut s);
    assert_eq!(s.dock.stacks, mine, "the stacks are the user's folders");
    // The other stack settings go back to their release defaults.
    assert_eq!(
        s.dock.stack_items,
        dbb_config::release_defaults().dock.stack_items
    );
    // A dock with no stack at all stays that way (the user removed them).
    s.dock.stacks.clear();
    reset(&mut s);
    assert!(s.dock.stacks.is_empty());
}

#[test]
fn reset_keeps_the_lists_the_user_curated_in_the_audio_popovers() {
    let mut s = Settings::default();
    s.top_bar.volume_hidden = vec!["{0.0.0.00000000}.{out}".into()];
    s.top_bar.microphone_hidden = vec!["{0.0.1.00000000}.{in}".into()];
    s.top_bar.microphone_ignore = vec!["better-mic.exe".into()];
    s.top_bar.microphone = false;
    s.top_bar.microphone_show = dbb_config::MicShow::Always;
    reset(&mut s);
    assert_eq!(s.top_bar.volume_hidden, ["{0.0.0.00000000}.{out}"]);
    assert_eq!(s.top_bar.microphone_hidden, ["{0.0.1.00000000}.{in}"]);
    assert_eq!(s.top_bar.microphone_ignore, ["better-mic.exe"]);
    // Everything else of the audio keys is a preference and goes back.
    assert!(s.top_bar.microphone);
    assert_eq!(s.top_bar.microphone_show, dbb_config::MicShow::Active);
    // A list that was empty is empty again, not the code default of the ignore list.
    let mut s = Settings::default();
    s.top_bar.microphone_ignore = Vec::new();
    reset(&mut s);
    assert!(s.top_bar.microphone_ignore.is_empty());
}

#[test]
fn a_change_updates_the_working_copy_and_queues_the_clamped_value() {
    let mut m = Model::default();
    assert!(m.change("dock.icon_px", Value::Num(5000.0)));
    assert_eq!(m.settings.dock.icon_px, 112);
    assert_eq!(
        m.queue.take(),
        [Edit {
            key: "dock.icon_px",
            value: Value::Num(112.0)
        }]
    );
}

#[test]
fn a_change_that_changes_nothing_queues_nothing() {
    let mut m = Model::default();
    assert!(!m.change("dock.label", Value::Bool(true)), "already true");
    assert!(!m.change("dock.label", Value::Num(1.0)), "wrong kind");
    assert!(!m.change("nope", Value::Bool(true)));
    // The slider re-reports the same value every frame: it must not queue again.
    assert!(m.change("dock.icon_px", Value::Num(70.0)));
    assert!(
        !m.change("dock.icon_px", Value::Num(70.2)),
        "rounds to the same pixel"
    );
    assert!(m.queue.take().len() == 1);
}

#[test]
fn the_queue_keeps_one_edit_per_key_and_the_newest_value() {
    let mut q = EditQueue::default();
    q.push("dock.icon_px", Value::Num(60.0));
    q.push("dock.label", Value::Bool(false));
    q.push("dock.icon_px", Value::Num(64.0));
    let e = q.take();
    assert_eq!(
        e.iter().map(|e| e.key).collect::<Vec<_>>(),
        ["dock.icon_px", "dock.label"]
    );
    assert_eq!(e[0].value, Value::Num(64.0));
    assert!(q.is_empty());
}

#[test]
fn restored_edits_go_in_front_and_lose_to_newer_ones() {
    let mut q = EditQueue::default();
    q.push("dock.icon_px", Value::Num(60.0));
    q.push("dock.label", Value::Bool(false));
    let failed = q.take();
    q.push("dock.icon_px", Value::Num(70.0));
    q.push("monitors", Value::Name("primary".into()));
    q.restore(failed);
    let e = q.take();
    assert_eq!(
        e.iter().map(|e| e.key).collect::<Vec<_>>(),
        ["dock.icon_px", "dock.label", "monitors"]
    );
    assert_eq!(e[0].value, Value::Num(70.0));
}

#[test]
fn flush_writes_only_the_queued_keys_and_keeps_what_the_shell_wrote_meanwhile() {
    let s = Scratch::new();
    let path = s.file();
    atomic_write(&path, r#"{"future": 1, "dock": {"icon_px": 70}}"#).unwrap();
    let mut m = Model::new(load(&path).unwrap().settings);
    // The shell pins an app after the window loaded the file.
    atomic_write(
        &path,
        r#"{"future": 1, "dock": {"icon_px": 70, "pinned": [{"path": "a.exe"}]}}"#,
    )
    .unwrap();

    assert!(m.change("dock.label", Value::Bool(false)));
    m.flush(&path).unwrap();
    assert!(m.queue.is_empty());

    let on_disk = load(&path).unwrap().settings;
    assert!(!on_disk.dock.label);
    assert_eq!(on_disk.dock.icon_px, 70);
    assert_eq!(
        on_disk.dock.pinned,
        [Pin {
            path: Some("a.exe".into()),
            ..Pin::default()
        }]
    );
    assert!(
        std::fs::read_to_string(&path)
            .unwrap()
            .contains("\"future\""),
        "unknown keys stay"
    );
    assert_eq!(
        m.settings, on_disk,
        "the working copy shows what was read back"
    );
}

#[test]
fn a_failed_flush_keeps_the_edits_for_the_next_try() {
    let s = Scratch::new();
    let path = s.file();
    atomic_write(&path, "{ \"dock\": ").unwrap();
    let mut m = Model::default();
    assert!(m.change("dock.label", Value::Bool(false)));
    assert!(m.flush(&path).is_err());
    assert!(!m.queue.is_empty());
    assert!(
        !m.settings.dock.label,
        "the window still shows the user's choice"
    );
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        "{ \"dock\": ",
        "a broken file is never overwritten"
    );

    atomic_write(&path, "{}").unwrap();
    m.flush(&path).unwrap();
    assert!(!load(&path).unwrap().settings.dock.label);
}

#[test]
fn a_failing_write_backs_off_1_2_4_8_then_10_seconds_and_a_good_write_resets_it() {
    let secs: Vec<u64> = (1..=7).map(|n| write_retry_delay(n).as_secs()).collect();
    assert_eq!(secs, [1, 2, 4, 8, 10, 10, 10]);
    assert_eq!(write_retry_delay(u32::MAX).as_secs(), 10, "capped");

    let s = Scratch::new();
    let path = s.file();
    // A folder in the place of the file: every write fails.
    std::fs::create_dir_all(&path).unwrap();
    let mut m = Model::default();
    assert_eq!(m.retry_delay(), None);
    assert!(m.change("dock.label", Value::Bool(false)));
    for want in [1, 2, 4, 8, 10] {
        assert!(m.flush(&path).is_err());
        assert_eq!(m.retry_delay(), Some(Duration::from_secs(want)));
        assert!(!m.queue.is_empty(), "the edit is kept");
    }
    std::fs::remove_dir_all(&path).unwrap();
    m.flush(&path).unwrap();
    assert_eq!(m.retry_delay(), None);
    assert!(!load(&path).unwrap().settings.dock.label);
}

#[test]
fn setting_a_bad_value_to_the_value_it_reads_as_writes_the_good_value() {
    let s = Scratch::new();
    let path = s.file();
    // 5000 reads as the largest icon size, 112.
    atomic_write(&path, r#"{"dock": {"icon_px": 5000}}"#).unwrap();
    let parsed = load(&path).unwrap();
    assert_eq!(parsed.settings.dock.icon_px, 112);
    let mut m = Model::with_warnings(parsed.settings, &parsed.warnings);
    assert!(
        m.change("dock.icon_px", Value::Num(112.0)),
        "the file holds something else"
    );
    m.flush(&path).unwrap();
    assert!(std::fs::read_to_string(&path).unwrap().contains("112"));
    assert!(load(&path).unwrap().warnings.is_empty());
    assert!(
        !m.change("dock.icon_px", Value::Num(112.0)),
        "repaired: the same value is nothing again"
    );
}

#[test]
fn reload_takes_in_a_change_of_the_file_unless_edits_are_waiting() {
    let s = Scratch::new();
    let path = s.file();
    let mut m = Model::default();
    assert!(
        !m.reload(&path).unwrap(),
        "no file: the defaults, no change"
    );
    atomic_write(&path, r#"{"glass": {"scheme": "dark"}}"#).unwrap();
    assert!(m.reload(&path).unwrap());
    assert_eq!(m.settings.glass.scheme, dbb_config::Scheme::Dark);
    assert!(!m.reload(&path).unwrap(), "same file again");

    assert!(m.change("dock.label", Value::Bool(false)));
    atomic_write(&path, r#"{"glass": {"scheme": "light"}}"#).unwrap();
    assert!(!m.reload(&path).unwrap(), "held back while an edit waits");
    assert_eq!(m.settings.glass.scheme, dbb_config::Scheme::Dark);
    m.flush(&path).unwrap();
    assert_eq!(
        m.settings.glass.scheme,
        dbb_config::Scheme::Light,
        "the flush read the file back"
    );
}
