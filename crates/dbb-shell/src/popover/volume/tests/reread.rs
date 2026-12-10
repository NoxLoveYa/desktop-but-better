use super::super::devices::RowKind;
use super::*;

fn five_apps() {
    mixer(vec![
        row("spotify", "Speakers", 0.7, true),
        row("chrome", "Speakers", 0.5, true),
        row("game", "Speakers", 0.6, true),
        row("steam", "Speakers", 0.3, false),
        row("system", "Speakers", 0.4, false),
    ]);
}

fn groups(v: &Volume) -> Vec<String> {
    v.view
        .apps
        .iter()
        .flatten()
        .map(|r| r.key.group.clone())
        .collect()
}

#[test]
fn a_change_outside_is_read_and_drawn() {
    let mut v = popover(0.4, false);
    assert_eq!(v.external_changed(), Reply::IDLE, "nothing changed");
    system(0.8, true, &DEFAULTS);
    usual_mixer();
    let size = (v.layout.w, v.layout.h);
    let r = v.external_changed();
    assert!(r.redraw && !r.close);
    assert_eq!((v.state.percent(), v.state.muted), (80, true));
    assert_eq!(
        (v.layout.w, v.layout.h),
        size,
        "the same rows: the same size"
    );
}

#[test]
fn a_drag_ignores_the_echo_of_its_own_changes() {
    let mut v = popover(0.4, false);
    let (x, y) = at_track(&v, 75);
    press(&mut v, x, y);
    system(0.2, false, &DEFAULTS[..1]);
    assert_eq!(v.external_changed(), Reply::IDLE);
    assert_eq!(v.state.percent(), 75);
    // The same for a drag on an app.
    let mut v = popover(0.4, false);
    let (x, y) = at_app_track(&v, 0, 50);
    press(&mut v, x, y);
    mixer(Vec::new());
    assert_eq!(v.external_changed(), Reply::IDLE);
    assert_eq!(app_names(&v).len(), 3);
}

#[test]
fn an_output_that_comes_or_goes_changes_the_size_of_the_open_list() {
    let mut v = popover(0.4, false);
    click(&mut v, Target::Current);
    let before = v.layout.h;
    let mut more = DEFAULTS.to_vec();
    more.push(("Beats", DeviceKind::Headphones, false));
    system(0.4, false, &more);
    usual_mixer();
    let r = v.external_changed();
    assert!(r.redraw);
    assert_eq!(v.layout.h, before + style::ROW_H);
    assert_eq!(
        (v.glass.width(), v.glass.height()),
        (v.layout.w, v.layout.h),
        "placed again at the new size"
    );
    assert_eq!(v.glass.top, 32 + style::ANCHOR_GAP);
    // And back: the list closes up.
    system(0.4, false, &DEFAULTS);
    usual_mixer();
    v.external_changed();
    assert_eq!(v.layout.h, before);
}

#[test]
fn the_focus_goes_to_the_current_output_when_its_row_is_unplugged() {
    let mut v = popover(0.4, false);
    click(&mut v, Target::Current);
    tab_to(&mut v, Target::List(1));
    system(0.4, false, &DEFAULTS[..2]);
    usual_mixer();
    v.external_changed();
    assert_eq!(v.focus, Some(Target::Current));
    // A focus that is still there stays.
    tab_to(&mut v, Target::AppTrack(0));
    assert_eq!(v.external_changed(), Reply::IDLE);
    assert_eq!(v.focus, Some(Target::AppTrack(0)));
}

#[test]
fn more_than_six_other_outputs_go_behind_more_in_sound_settings() {
    let names: Vec<String> = (0..9).map(|i| format!("Out {i}")).collect();
    let mut devs: Vec<(&str, DeviceKind, bool)> = names
        .iter()
        .map(|n| (n.as_str(), DeviceKind::Speakers, false))
        .collect();
    devs.push(("Now", DeviceKind::Speakers, true));
    system(0.4, false, &devs);
    let mut v = open();
    click(&mut v, Target::Current);
    assert_eq!(listed_ids(&v).len(), 6);
    let kinds: Vec<_> = v.view.list.iter().map(|r| r.kind).collect();
    assert_eq!(kinds.last(), Some(&RowKind::More));
    let more = v.view.list.len() - 1;
    assert!(click(&mut v, Target::List(more)).close);
    assert_eq!(calls(), ["settings"]);
}

#[test]
fn the_default_output_is_the_current_row_even_when_it_is_last_in_the_systems_order() {
    let names: Vec<String> = (0..11).map(|i| format!("Out {i:02}")).collect();
    let mut devs: Vec<(&str, DeviceKind, bool)> = names
        .iter()
        .map(|n| (n.as_str(), DeviceKind::Speakers, false))
        .collect();
    devs.push(("Last", DeviceKind::Virtual, true));
    system(0.4, false, &devs);
    let v = open();
    assert_eq!(
        v.view.current.as_ref().map(|e| e.main.as_str()),
        Some("Last")
    );
}

#[test]
fn four_apps_folded_make_the_popover_331_high() {
    system(0.4, false, &DEFAULTS);
    mixer(vec![
        row("spotify", "Speakers", 0.7, true),
        row("chrome", "Speakers", 0.5, true),
        row("game", "Speakers", 0.6, true),
        row("system", "Speakers", 0.4, false),
    ]);
    let v = open();
    assert_eq!(app_names(&v).len(), 4);
    assert_eq!(v.layout.h, 331);
}

#[test]
fn a_new_app_is_added_at_the_end_and_the_others_keep_their_rows() {
    let mut v = popover(0.4, false);
    assert_eq!(groups(&v), ["spotify", "discord", "system"]);
    mixer(vec![
        row("zzz", "Speakers", 0.5, true),
        row("spotify", "Speakers", 0.7, true),
        row("discord", "Headset", 0.9, true),
        row("system", "Speakers", 0.4, false),
    ]);
    assert!(v.external_changed().redraw);
    assert_eq!(
        groups(&v),
        ["spotify", "discord", "zzz", "system"],
        "last, before the system sounds"
    );
    // The apps change between active and inactive: nobody moves.
    mixer(vec![
        row("zzz", "Speakers", 0.5, true),
        row("spotify", "Speakers", 0.7, false),
        row("discord", "Headset", 0.9, false),
        row("system", "Speakers", 0.4, false),
    ]);
    v.external_changed();
    assert_eq!(groups(&v), ["spotify", "discord", "zzz", "system"]);
}

#[test]
fn a_level_changed_by_another_program_is_drawn_in_place() {
    let mut v = popover(0.4, false);
    mixer(vec![
        row("spotify", "Speakers", 0.2, true),
        row("discord", "Headset", 0.9, true),
        row("system", "Speakers", 0.4, false),
    ]);
    assert!(v.external_changed().redraw);
    assert_eq!(v.view.apps.as_ref().unwrap()[0].percent(), 20);
    assert_eq!(v.external_changed(), Reply::IDLE);
}

#[test]
fn an_app_that_ends_keeps_its_row_while_the_pointer_is_on_the_section_and_closes_up_after() {
    let mut v = popover(0.4, false);
    let height = v.layout.h;
    hover(&mut v, Target::AppMute(1));
    assert!(v.in_apps);
    mixer(vec![
        row("spotify", "Speakers", 0.7, true),
        row("system", "Speakers", 0.4, false),
    ]);
    v.external_changed();
    assert_eq!(
        groups(&v),
        ["spotify", "discord", "system"],
        "no row moves under the pointer"
    );
    assert!(v.view.apps.as_ref().unwrap()[1].gone);
    assert_eq!(v.layout.h, height);
    // Still on the section: moving inside it changes nothing.
    hover(&mut v, Target::AppMute(0));
    assert_eq!(groups(&v).len(), 3);
    // The pointer leaves: the rows close up.
    let r = v.event(Event::MouseMove {
        x: v.glass.left + 2,
        y: v.glass.top + 2,
    });
    assert!(r.redraw);
    assert!(!v.in_apps);
    assert_eq!(groups(&v), ["spotify", "system"]);
    assert!(v.layout.h < height);
}

#[test]
fn a_gone_row_closes_up_at_the_next_read_when_the_pointer_is_away() {
    let mut v = popover(0.4, false);
    mixer(vec![
        row("spotify", "Speakers", 0.7, true),
        row("system", "Speakers", 0.4, false),
    ]);
    v.external_changed();
    assert_eq!(groups(&v), ["spotify", "system"]);
}

#[test]
fn the_system_sounds_row_follows_the_current_output() {
    let mut v = popover(0.4, false);
    mixer(vec![
        row("spotify", "Speakers", 0.7, true),
        row("discord", "Headset", 0.9, true),
        row("system", "Speakers", 0.4, false),
        row("system", "Headset", 0.6, false),
    ]);
    v.external_changed();
    assert_eq!(
        groups(&v).iter().filter(|g| *g == "system").count(),
        1,
        "one row"
    );
    click(&mut v, Target::Current);
    let row = v
        .view
        .list
        .iter()
        .position(|r| r.entry.as_ref().is_some_and(|e| e.id == "id-Headset"))
        .unwrap();
    click(&mut v, Target::List(row));
    let sys = v.view.apps.as_ref().unwrap().last().unwrap().clone();
    assert!(sys.system);
    assert_eq!(sys.key.device_id, "id-Headset");
    assert_eq!(sys.percent(), 60);
}

#[test]
fn rows_that_do_not_fit_the_work_area_are_left_to_the_volume_mixer_link() {
    system(0.4, false, &DEFAULTS);
    five_apps();
    let tall = open();
    assert_eq!(tall.view.apps.as_ref().unwrap().len(), 5);
    assert_eq!(tall.view.apps_more, 0);
    let small = Rect {
        top: 37,
        bottom: 37 + 300,
        ..work()
    };
    let v = open_at(small, 96);
    let shown = v.view.apps.as_ref().unwrap().len();
    assert!((1..5).contains(&shown), "{shown}");
    assert_eq!(v.view.apps_more, 5 - shown);
    assert!(v.layout.h <= 300 - style::ANCHOR_GAP, "{}", v.layout.h);
    assert_eq!(
        view::mixer_text(v.view.apps_more),
        format!("Volume mixer… (+{})", 5 - shown)
    );
    // The system sounds keeps its place at the end of what is shown.
    assert!(v.view.apps.as_ref().unwrap().last().unwrap().system);
}

#[test]
fn outputs_give_way_after_the_apps() {
    let names: Vec<String> = (0..6).map(|i| format!("Out {i}")).collect();
    let mut devs: Vec<(&str, DeviceKind, bool)> = vec![("Now", DeviceKind::Speakers, true)];
    devs.extend(
        names
            .iter()
            .map(|n| (n.as_str(), DeviceKind::Speakers, false)),
    );
    system(0.4, false, &devs);
    five_apps();
    let small = Rect {
        top: 37,
        bottom: 37 + 330,
        ..work()
    };
    let mut v = open_at(small, 96);
    click(&mut v, Target::Current);
    assert!(v.layout.h <= 330 - style::ANCHOR_GAP, "{}", v.layout.h);
    assert_eq!(
        v.view.apps.as_ref().unwrap().len(),
        1,
        "apps first, down to one"
    );
    let devices = listed_ids(&v).len();
    assert!((1..6).contains(&devices), "{devices}");
    assert_eq!(
        v.view.list.last().map(|r| r.kind),
        Some(RowKind::More),
        "the ones left out are behind More"
    );
}

#[test]
fn the_apps_section_is_off_with_its_setting() {
    system(0.4, false, &DEFAULTS);
    PREFS.with(|p| p.borrow_mut().apps = false);
    five_apps();
    let mut v = open();
    assert!(v.view.apps.is_none() && !v.view.mixer);
    assert!(v.layout.mixer.is_none() && v.layout.apps_header.is_none());
    assert_eq!(v.layout.h, 6 + 44 + 11 + 32 + 11 + 28 + 6);
    v.opened();
    v.closed(CloseReason::Content);
    assert!(calls().is_empty(), "no mixer runs");
    assert!(v.mixer.is_empty(), "and its state is not read");
    assert!(!v.layout.ring().contains(&Target::Mixer));
}

#[test]
fn no_app_playing_says_so() {
    system(0.4, false, &DEFAULTS);
    let v = open();
    assert_eq!(v.view.apps.as_ref().map(Vec::len), Some(0));
    assert!(v.layout.apps_empty.is_some());
    assert!(v.view.mixer, "the link is there while the section is");
}

#[test]
fn the_mixer_runs_only_while_the_popover_is_on_screen() {
    let mut v = popover(0.4, false);
    assert!(calls().is_empty(), "making the popover starts nothing");
    v.opened();
    assert_eq!(calls(), ["mixer start"]);
    v.visibility(false);
    assert_eq!(calls(), ["mixer stop"], "pinned and under a fullscreen app");
    v.visibility(true);
    assert_eq!(calls(), ["mixer start"]);
    v.closed(CloseReason::Dismissed);
    assert_eq!(calls(), ["mixer stop"]);
    v.closed(CloseReason::Dismissed);
    assert!(calls().is_empty(), "once");
    let mut never = popover(0.4, false);
    never.visibility(true);
    never.closed(CloseReason::Content);
    assert!(
        calls().is_empty(),
        "a popover that was never shown stops nothing"
    );
}

#[test]
fn icons_that_arrive_are_drawn() {
    let mut v = popover(0.4, false);
    let r = v.time_changed();
    assert!(r.redraw && !r.close);
}

#[test]
fn the_hidden_list_comes_from_the_settings_when_the_popover_opens() {
    system(0.4, false, &DEFAULTS);
    PREFS.with(|p| p.borrow_mut().hidden = vec!["id-Monitor".into()]);
    let mut v = open();
    click(&mut v, Target::Current);
    assert_eq!(listed_ids(&v), ["id-Headset"]);
    let toggle = v
        .view
        .list
        .iter()
        .position(|r| r.kind == RowKind::HiddenToggle)
        .unwrap();
    assert_eq!(v.view.list[toggle].text, "Hidden (1)");
}
