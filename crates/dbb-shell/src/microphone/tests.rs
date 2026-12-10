use super::*;

fn user(group: &str, ignored: bool) -> MicUser {
    MicUser {
        device_id: "dev".into(),
        group: group.into(),
        pid: 7,
        image: Some(format!("C:\\Apps\\{group}.exe")),
        aumid: None,
        ignored,
    }
}

fn state(available: bool, muted: bool, users: Vec<MicUser>) -> MicState {
    MicState {
        available,
        muted,
        volume: 0.8,
        users,
        ..MicState::default()
    }
}

#[test]
fn the_view_for_every_combination_of_show_mode_mute_use_and_availability() {
    for show in [MicShow::Active, MicShow::Always] {
        for available in [false, true] {
            for muted in [false, true] {
                for used in [false, true] {
                    let users = if used {
                        vec![user("discord", false)]
                    } else {
                        Vec::new()
                    };
                    let got = view(show, &state(available, muted, users));
                    let want_shown = available
                        && match show {
                            MicShow::Active => used || muted,
                            MicShow::Always => true,
                        };
                    let want = want_shown.then_some(MicView {
                        glyph: if muted { Glyph::MicMuted } else { Glyph::Mic },
                        dot: used,
                    });
                    assert_eq!(
                        got, want,
                        "{show:?} available {available} muted {muted} used {used}"
                    );
                }
            }
        }
    }
}

#[test]
fn a_muted_mic_that_an_app_holds_shows_the_slashed_glyph_with_the_dot() {
    let v = view(
        MicShow::Active,
        &state(true, true, vec![user("discord", false)]),
    )
    .unwrap();
    assert_eq!((v.glyph, v.dot), (Glyph::MicMuted, true));
}

#[test]
fn an_ignored_app_neither_shows_nor_dots_an_idle_mic() {
    let only_ignored = state(true, false, vec![user("nvcontainer", true)]);
    assert_eq!(view(MicShow::Active, &only_ignored), None);
    // "always" shows the glyph, but the ignored app lights no dot.
    let v = view(MicShow::Always, &only_ignored).unwrap();
    assert!(!v.dot);
    // An ignored app next to a real one: the dot is on.
    let both = state(
        true,
        false,
        vec![user("discord", false), user("nvcontainer", true)],
    );
    assert!(view(MicShow::Active, &both).unwrap().dot);
}

#[test]
fn no_capture_endpoint_shows_nothing_whatever_the_mode() {
    for show in [MicShow::Active, MicShow::Always] {
        assert_eq!(view(show, &MicState::default()), None);
        assert_eq!(
            view(show, &state(false, true, vec![user("a", false)])),
            None
        );
    }
}

#[test]
fn the_tip_says_muted_or_the_level_and_who_uses_the_mic() {
    assert_eq!(tip_text(true, Some(80), &[]), "Microphone · Muted");
    assert_eq!(tip_text(false, Some(80), &[]), "Microphone · 80 %");
    let apps = ["Discord".to_string(), "OBS Studio".to_string()];
    assert_eq!(
        tip_text(false, Some(5), &apps),
        "Microphone · 5 % · in use by Discord, OBS Studio"
    );
    assert_eq!(
        tip_text(true, Some(5), &apps[..1]),
        "Microphone · Muted · in use by Discord"
    );
}

#[test]
fn the_tip_leaves_the_level_out_when_it_is_not_live() {
    assert_eq!(tip_text(false, None, &[]), "Microphone");
    assert_eq!(tip_text(true, None, &[]), "Microphone · Muted");
    assert_eq!(
        tip_text(false, None, &["Discord".to_string()]),
        "Microphone · in use by Discord"
    );
}

#[test]
fn the_tip_line_names_each_app_once_and_leaves_the_ignored_out() {
    let mut other_device = user("discord", false);
    other_device.device_id = "dev2".into();
    let s = state(
        true,
        false,
        vec![
            user("discord", false),
            other_device,
            user("obs", false),
            user("nvcontainer", true),
        ],
    );
    assert_eq!(unique_users(&s).len(), 3, "one row per app");
    assert_eq!(
        tip_line(&s, true),
        "Microphone · 80 % · in use by Discord, Obs"
    );
    assert_eq!(
        tip_line(&s, false),
        "Microphone · in use by Discord, Obs",
        "the popover is closed: the level is an old one"
    );
}

#[test]
fn an_app_without_an_image_or_aumid_is_called_app() {
    let u = MicUser {
        image: None,
        ..user("x", false)
    };
    assert_eq!(user_name(&u), "App");
    let packaged = MicUser {
        image: None,
        aumid: Some("Microsoft.Teams_8wekyb3d8bbwe!App".into()),
        ..user("x", false)
    };
    assert_eq!(user_name(&packaged), "Teams");
}

#[test]
fn ignoring_adds_the_image_name_once_and_restoring_takes_it_out() {
    let none: Vec<String> = Vec::new();
    let one = ignore_with(&none, "C:\\Program Files\\Better Mic\\Better-Mic.EXE", true);
    assert_eq!(one, ["better-mic.exe"]);
    assert_eq!(ignore_with(&one, "better-mic.exe", true), one, "once");
    let two = ignore_with(&one, "nvcontainer.exe", true);
    assert_eq!(two, ["better-mic.exe", "nvcontainer.exe"]);
    assert_eq!(
        ignore_with(&two, "C:\\x\\Better-Mic.exe", false),
        ["nvcontainer.exe"]
    );
    assert_eq!(
        ignore_with(&two, "other.exe", false),
        two,
        "not on the list"
    );
    assert!(ignore_with(&none, "", true).is_empty(), "no name, no entry");
}

#[test]
fn a_failed_registration_is_reported_once_for_each_text() {
    let mut reported = None;
    assert!(warn_once(&mut reported, "Ctrl+Alt+M"), "the first failure");
    assert!(
        !warn_once(&mut reported, "Ctrl+Alt+M"),
        "a retry of the same text"
    );
    assert!(!warn_once(&mut reported, "Ctrl+Alt+M"));
    assert!(warn_once(&mut reported, "Pause"), "another text");
    assert!(!warn_once(&mut reported, "Pause"));
    reported = None;
    assert!(
        warn_once(&mut reported, "Pause"),
        "after a text that worked"
    );
}

#[test]
fn the_hotkey_steps_from_the_registered_text_to_the_wanted_one() {
    let ctrl_alt_m = hotkey::parse("Ctrl+Alt+M").unwrap();
    assert_eq!(hotkey_step(None, ""), HotkeyStep::Keep);
    assert_eq!(hotkey_step(None, "  "), HotkeyStep::Keep);
    assert_eq!(
        hotkey_step(None, "Ctrl+Alt+M"),
        HotkeyStep::Register(ctrl_alt_m)
    );
    assert_eq!(
        hotkey_step(Some("Ctrl+Alt+M"), "Ctrl+Alt+M"),
        HotkeyStep::Keep
    );
    assert_eq!(
        hotkey_step(Some("Ctrl+Alt+M"), " Ctrl+Alt+M "),
        HotkeyStep::Keep,
        "the setting is trimmed"
    );
    // Another text, even an equal combination: register again (the old one is freed first).
    assert!(matches!(
        hotkey_step(Some("Pause"), "Ctrl+Alt+M"),
        HotkeyStep::Register(_)
    ));
    assert_eq!(hotkey_step(Some("Pause"), ""), HotkeyStep::Release);
    assert_eq!(hotkey_step(Some("Pause"), "Ctrl+Nope"), HotkeyStep::Release);
    assert_eq!(hotkey_step(None, "Ctrl+Nope"), HotkeyStep::Keep);
}
