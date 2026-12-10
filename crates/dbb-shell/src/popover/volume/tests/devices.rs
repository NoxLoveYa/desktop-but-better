use super::super::devices::*;
use super::*;

fn others(names: &[(&str, DeviceKind)], default: &str) -> Vec<Device> {
    names
        .iter()
        .map(|(n, k)| device(n, *k, *n == default))
        .collect()
}

fn ids(es: &[Entry]) -> Vec<&str> {
    es.iter().map(|e| e.id.as_str()).collect()
}

fn opts(can_switch: bool, reveal: bool, fit: usize) -> Opts<'static> {
    Opts {
        failed: None,
        can_switch,
        reveal,
        fit,
    }
}

fn kinds(rows: &[ListRow]) -> Vec<RowKind> {
    rows.iter().map(|r| r.kind).collect()
}

#[test]
fn the_other_outputs_sort_by_kind_then_name() {
    let d = others(
        &[
            ("Voicemeeter", DeviceKind::Virtual),
            ("Zed speakers", DeviceKind::Speakers),
            ("LG Ultragear", DeviceKind::Display),
            ("Arctis", DeviceKind::Headset),
            ("Beats", DeviceKind::Headphones),
            ("Alpha speakers", DeviceKind::Speakers),
            ("Steam", DeviceKind::Virtual),
            ("Now", DeviceKind::Speakers),
        ],
        "Now",
    );
    let l = list_of(&d, &[]);
    assert_eq!(
        ids(&l.shown),
        [
            "id-Arctis",
            "id-Beats",
            "id-Alpha speakers",
            "id-Zed speakers",
            "id-LG Ultragear",
            "id-Steam",
        ]
    );
    assert_eq!(l.more, 1, "the seventh goes behind More");
    assert_eq!(l.current.as_ref().map(|e| e.id.as_str()), Some("id-Now"));
}

#[test]
fn the_default_is_never_dropped_by_the_cap() {
    let names: Vec<String> = (0..12).map(|i| format!("Out {i:02}")).collect();
    let pairs: Vec<(&str, DeviceKind)> = names
        .iter()
        .map(|n| (n.as_str(), DeviceKind::Speakers))
        .collect();
    // The default is the last in the system's order, the one a cap on the first rows would cut off.
    let d = others(&pairs, "Out 11");
    let l = list_of(&d, &[]);
    assert_eq!(l.current.as_ref().map(|e| e.main.as_str()), Some("Out 11"));
    assert_eq!((l.shown.len(), l.more), (MAX_LISTED, 11 - MAX_LISTED));
    assert!(l.shown.iter().all(|e| e.main != "Out 11"));
}

#[test]
fn a_hidden_output_leaves_the_list_and_counts_in_hidden() {
    let d = others(
        &[
            ("Speakers", DeviceKind::Speakers),
            ("Steam", DeviceKind::Virtual),
            ("Broadcast", DeviceKind::Virtual),
        ],
        "Speakers",
    );
    let hidden = vec!["id-Steam".to_string(), "id-Gone".to_string()];
    let l = list_of(&d, &hidden);
    assert_eq!(ids(&l.shown), ["id-Broadcast"]);
    assert_eq!(
        ids(&l.hidden),
        ["id-Steam"],
        "an id nobody enumerates is ignored"
    );

    let rows = expanded_rows(&l, opts(true, false, 6));
    assert_eq!(kinds(&rows), [RowKind::Device, RowKind::HiddenToggle]);
    assert_eq!(rows[1].text, "Hidden (1)");
    let rows = expanded_rows(&l, opts(true, true, 6));
    assert_eq!(
        kinds(&rows),
        [
            RowKind::Device,
            RowKind::HiddenToggle,
            RowKind::HiddenDevice
        ]
    );
    assert_eq!(
        rows[2].entry.as_ref().map(|e| e.id.as_str()),
        Some("id-Steam")
    );
    // Nothing hidden: no such row.
    let l = list_of(&d, &[]);
    assert!(!kinds(&expanded_rows(&l, opts(true, true, 6))).contains(&RowKind::HiddenToggle));
}

#[test]
fn a_hidden_output_that_is_the_default_is_the_current_row_as_usual() {
    let d = others(
        &[
            ("Speakers", DeviceKind::Speakers),
            ("Steam", DeviceKind::Virtual),
        ],
        "Steam",
    );
    let l = list_of(&d, &["id-Steam".to_string()]);
    assert_eq!(l.current.as_ref().map(|e| e.id.as_str()), Some("id-Steam"));
    assert!(l.hidden.is_empty(), "not counted in Hidden (n)");
    assert_eq!(ids(&l.shown), ["id-Speakers"]);
}

#[test]
fn the_list_makes_room_by_trimming_outputs_and_says_so() {
    let d = others(
        &[
            ("A", DeviceKind::Speakers),
            ("B", DeviceKind::Speakers),
            ("C", DeviceKind::Speakers),
            ("Now", DeviceKind::Speakers),
        ],
        "Now",
    );
    let l = list_of(&d, &[]);
    let rows = expanded_rows(&l, opts(true, false, 2));
    assert_eq!(
        kinds(&rows),
        [RowKind::Device, RowKind::Device, RowKind::More]
    );
    let rows = expanded_rows(&l, opts(true, false, 3));
    assert_eq!(kinds(&rows), [RowKind::Device; 3]);
}

#[test]
fn a_read_only_list_starts_with_the_note_when_there_is_something_to_look_at() {
    let d = others(
        &[
            ("Speakers", DeviceKind::Speakers),
            ("Headset", DeviceKind::Headset),
        ],
        "Speakers",
    );
    let l = list_of(&d, &[]);
    let rows = expanded_rows(&l, opts(false, false, 6));
    assert_eq!(kinds(&rows), [RowKind::Note, RowKind::Device]);
    assert_eq!(rows[0].text, NOTE);
    assert_eq!(
        kinds(&expanded_rows(&l, opts(true, false, 6))),
        [RowKind::Device]
    );
    // Alone: nothing to switch to, nothing to note.
    let alone = list_of(
        &others(&[("Speakers", DeviceKind::Speakers)], "Speakers"),
        &[],
    );
    assert!(expanded_rows(&alone, opts(false, false, 6)).is_empty());
}

#[test]
fn a_failed_switch_has_a_row_that_stays_with_the_list_folded() {
    let o = Opts {
        failed: Some("Couldn't switch to Headset. Sound settings…"),
        ..opts(true, false, 6)
    };
    let rows = standing_rows(o);
    assert_eq!(kinds(&rows), [RowKind::Message]);
    assert!(rows[0].text.starts_with("Couldn't switch to Headset"));
    assert!(standing_rows(opts(true, false, 6)).is_empty());
    assert_eq!(
        failed_text(Some("Headset")),
        "Couldn't switch to Headset. Sound settings…"
    );
    assert!(failed_text(None).starts_with("Couldn't switch the output"));
}

#[test]
fn the_shown_default_follows_the_optimistic_switch() {
    let d = others(
        &[("A", DeviceKind::Speakers), ("B", DeviceKind::Headset)],
        "A",
    );
    let shown = show_default(&d, Some("id-B"));
    assert_eq!(
        shown.iter().map(|d| d.is_default).collect::<Vec<_>>(),
        [false, true]
    );
    assert_eq!(
        show_default(&d, Some("id-Gone")),
        d,
        "an output that is not there changes nothing"
    );
    assert_eq!(show_default(&d, None), d);
}

fn state_with(default: &str, switch: SwitchStatus, can_switch: bool) -> State {
    State {
        available: true,
        devices: vec![
            device("A", DeviceKind::Speakers, default == "A"),
            device("B", DeviceKind::Headset, default == "B"),
        ],
        can_switch,
        switch,
        ..State::default()
    }
}

#[test]
fn a_switch_settles_when_the_default_is_the_output() {
    let mut p = Some(Optimistic::new(
        "id-B",
        &state_with("A", SwitchStatus::Idle, true),
    ));
    assert_eq!(
        settle(&mut p, &state_with("A", SwitchStatus::Idle, true)),
        Outcome::Waiting
    );
    let pending = SwitchStatus::Pending { id: "id-B".into() };
    assert_eq!(
        settle(&mut p, &state_with("A", pending, true)),
        Outcome::Waiting
    );
    assert_eq!(
        settle(&mut p, &state_with("B", SwitchStatus::Idle, true)),
        Outcome::Done
    );
    assert_eq!(p, None);
    assert_eq!(
        settle(&mut p, &state_with("B", SwitchStatus::Idle, true)),
        Outcome::None
    );
}

#[test]
fn a_failed_switch_reverts_and_names_the_output() {
    let mut p = Some(Optimistic::new(
        "id-B",
        &state_with("A", SwitchStatus::Idle, true),
    ));
    let failed = SwitchStatus::Failed {
        id: "id-B".into(),
        hr: -1,
    };
    assert_eq!(
        settle(&mut p, &state_with("A", failed, true)),
        Outcome::Failed("id-B".into())
    );
    assert_eq!(p, None);
}

#[test]
fn a_failure_from_before_the_ask_is_not_the_answer() {
    let failed = || SwitchStatus::Failed {
        id: "id-B".into(),
        hr: -1,
    };
    // The earlier failure of the same output is still in the state when the user tries again.
    let mut p = Some(Optimistic::new("id-B", &state_with("A", failed(), true)));
    assert!(p.as_ref().is_some_and(|p| p.stale));
    assert_eq!(
        settle(&mut p, &state_with("A", failed(), true)),
        Outcome::Waiting
    );
    // The worker went pending and failed again: now it is the answer.
    let pending = SwitchStatus::Pending { id: "id-B".into() };
    assert_eq!(
        settle(&mut p, &state_with("A", pending, true)),
        Outcome::Waiting
    );
    assert_eq!(
        settle(&mut p, &state_with("A", failed(), true)),
        Outcome::Failed("id-B".into())
    );
}

#[test]
fn a_switch_is_dropped_when_its_output_goes_or_switching_stops() {
    let mut p = Some(Optimistic::new(
        "id-C",
        &state_with("A", SwitchStatus::Idle, true),
    ));
    assert_eq!(
        settle(&mut p, &state_with("A", SwitchStatus::Idle, true)),
        Outcome::None
    );
    assert_eq!(p, None, "id-C is not in the list");
    let mut p = Some(Optimistic::new(
        "id-B",
        &state_with("A", SwitchStatus::Idle, true),
    ));
    assert_eq!(
        settle(&mut p, &state_with("A", SwitchStatus::Idle, false)),
        Outcome::None
    );
    assert_eq!(p, None);
}

#[test]
fn apps_give_way_first_then_outputs_and_neither_below_one() {
    // 100 for the frame, 30 per output, 40 per app.
    let height = |d: usize, a: usize| 100 + 30 * d as i32 + 40 * a as i32;
    assert_eq!(fit_rows(1000, 6, 8, height), (6, 8), "it fits");
    assert_eq!(
        fit_rows(100 + 180 + 40 * 5, 6, 8, height),
        (6, 5),
        "apps first"
    );
    assert_eq!(
        fit_rows(100 + 30 * 4 + 40, 6, 8, height),
        (4, 1),
        "then outputs"
    );
    assert_eq!(
        fit_rows(10, 6, 8, height),
        (1, 1),
        "never below one of each"
    );
    assert_eq!(fit_rows(10, 0, 0, height), (0, 0), "nothing to give up");
    assert_eq!(fit_rows(100 + 30 + 40, 1, 8, height), (1, 1));
}

#[test]
fn every_kind_has_its_glyph() {
    use dbb_win::glyph::Glyph;
    let g = glyph_of;
    assert_eq!(g(DeviceKind::Headset), Glyph::Headset);
    assert_eq!(g(DeviceKind::Headphones), Glyph::Headphones);
    assert_eq!(g(DeviceKind::Speakers), Glyph::SpeakerDevice);
    assert_eq!(g(DeviceKind::Display), Glyph::Monitor);
    assert_eq!(g(DeviceKind::Digital), Glyph::Digital);
    assert_eq!(g(DeviceKind::Virtual), Glyph::Virtual);
    assert_eq!(g(DeviceKind::Remote), Glyph::Remote);
    assert_eq!(g(DeviceKind::Unknown), Glyph::SpeakerDevice);
}

#[test]
fn a_row_shows_the_description_and_dims_the_adapter() {
    let d = Device {
        id: "i".into(),
        name: "Headphones (Arctis Nova 7)".into(),
        desc: "Headphones".into(),
        adapter: Some("Arctis Nova 7".into()),
        ..Device::default()
    };
    let e = Entry::of(&d);
    assert_eq!(
        (e.main.as_str(), e.dim.as_deref()),
        ("Headphones", Some("Arctis Nova 7"))
    );
    // No properties: the friendly name is split at its last pair of brackets.
    let d = Device {
        name: "Speakers (Realtek(R) Audio)".into(),
        ..Device::default()
    };
    let e = Entry::of(&d);
    assert_eq!(
        (e.main.as_str(), e.dim.as_deref()),
        ("Speakers", Some("Realtek(R) Audio"))
    );
}
