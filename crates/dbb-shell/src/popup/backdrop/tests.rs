use super::*;

fn monitor(handle: isize, x: i32) -> MonitorInfo {
    MonitorInfo {
        handle,
        x,
        y: 0,
        w: 2560,
        h: 1440,
        refresh_hz: 144,
    }
}

fn facts() -> Facts {
    Facts {
        setting: true,
        env_ok: true,
        monitors: vec![
            (r"\\.\DISPLAY1".into(), monitor(1, 0)),
            (r"\\.\DISPLAY2".into(), monitor(2, 2560)),
        ],
        fullscreen: vec![r"\\.\DISPLAY2".into()],
    }
}

#[test]
fn nothing_is_asked_by_default() {
    let f = Facts::default();
    assert!(!f.setting, "option B until the app says refraction");
    assert_eq!(
        f.place(Some(r"\\.\DISPLAY1")),
        Place {
            monitor: None,
            fullscreen: false
        }
    );
}

#[test]
fn a_window_gets_the_monitor_and_the_fullscreen_state_of_its_own_device() {
    let f = facts();
    assert_eq!(
        f.place(Some(r"\\.\DISPLAY1")),
        Place {
            monitor: Some(monitor(1, 0)),
            fullscreen: false
        }
    );
    assert_eq!(
        f.place(Some(r"\\.\DISPLAY2")),
        Place {
            monitor: Some(monitor(2, 2560)),
            fullscreen: true
        }
    );
}

#[test]
fn a_window_on_no_known_monitor_has_none_and_so_stays_option_b() {
    let f = facts();
    assert_eq!(f.place(None).monitor, None);
    assert_eq!(f.place(Some(r"\\.\DISPLAY9")).monitor, None);
}

#[test]
fn the_pool_survives_a_fullscreen_change_and_nothing_that_could_end_its_sessions() {
    let f = facts();
    assert!(f.keeps_pool(&f.clone()));
    assert!(
        f.keeps_pool(&Facts {
            fullscreen: vec![],
            ..f.clone()
        }),
        "a fullscreen app pauses a source, it does not end it"
    );
    assert!(
        !f.keeps_pool(&Facts {
            setting: false,
            ..f.clone()
        }),
        "refraction off: no popup will want a session"
    );
    assert!(
        !f.keeps_pool(&Facts {
            env_ok: false,
            ..f.clone()
        }),
        "transparency off, high contrast or energy saver"
    );
    let moved = vec![(r"\\.\DISPLAY1".into(), monitor(1, 0))];
    assert!(
        !f.keeps_pool(&Facts {
            monitors: moved,
            ..f.clone()
        }),
        "a monitor left: a session may be for it"
    );
}
