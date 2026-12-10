use super::super::devices::RowKind;
use super::*;

fn current(v: &Volume) -> &str {
    v.view.current.as_ref().map_or("", |e| e.id.as_str())
}

fn row_of(v: &Volume, id: &str) -> usize {
    v.view
        .list
        .iter()
        .position(|r| r.entry.as_ref().is_some_and(|e| e.id == id))
        .unwrap()
}

/// The popover with the list open, then a click on the headset.
fn switched() -> Volume {
    let mut v = popover(0.4, false);
    click(&mut v, Target::Current);
    let row = row_of(&v, "id-Headset");
    click(&mut v, Target::List(row));
    assert_eq!(calls(), ["default id-Headset"]);
    v
}

fn make_default(id: &str) {
    edit_system(|s| s.devices.iter_mut().for_each(|d| d.is_default = d.id == id));
}

fn set_switch(status: SwitchStatus) {
    edit_system(|s| s.switch = status);
}

#[test]
fn the_clicked_output_is_current_at_once_and_stays_through_the_pending_state() {
    let mut v = switched();
    assert_eq!(current(&v), "id-Headset");
    assert!(!v.view.expanded);
    set_switch(SwitchStatus::Pending {
        id: "id-Headset".into(),
    });
    v.external_changed();
    assert_eq!(current(&v), "id-Headset", "the system has not answered yet");
    assert!(v.optimistic.is_some());
    // The system's default moves: done.
    make_default("id-Headset");
    set_switch(SwitchStatus::Idle);
    assert!(v.external_changed().redraw);
    assert_eq!(current(&v), "id-Headset");
    assert!(v.optimistic.is_none() && v.failed.is_none());
    assert_eq!(
        v.state
            .devices
            .iter()
            .find(|d| d.is_default)
            .map(|d| d.id.as_str()),
        Some("id-Headset")
    );
}

#[test]
fn a_failed_switch_puts_the_old_output_back_and_says_so() {
    let mut v = switched();
    set_switch(SwitchStatus::Failed {
        id: "id-Headset".into(),
        hr: -2147467259,
    });
    assert!(v.external_changed().redraw);
    assert_eq!(current(&v), "id-Speakers", "back to the old one");
    assert!(v.optimistic.is_none());
    let m = &v.view.list[0];
    assert_eq!(m.kind, RowKind::Message);
    assert_eq!(m.text, "Couldn't switch to Headset. Sound settings…");
    assert!(!v.view.expanded, "the message shows with the list folded");
    // The tags follow the old output again.
    let discord = v
        .view
        .apps
        .iter()
        .flatten()
        .find(|r| r.key.group == "discord")
        .unwrap();
    assert_eq!(discord.on.as_deref(), Some("on Headset"));
    // A click on it opens the Sound settings.
    assert!(click(&mut v, Target::List(0)).close);
    assert_eq!(calls(), ["settings"]);
}

#[test]
fn the_same_failure_again_is_not_taken_for_the_answer_to_a_new_try() {
    let mut v = switched();
    let failed = || SwitchStatus::Failed {
        id: "id-Headset".into(),
        hr: -1,
    };
    set_switch(failed());
    v.external_changed();
    assert!(v.failed.is_some());
    // Try again with the old failure still in the state: the message goes, the optimistic switch stays.
    click(&mut v, Target::Current);
    let row = row_of(&v, "id-Headset");
    click(&mut v, Target::List(row));
    assert_eq!(calls(), ["default id-Headset"]);
    assert!(v.failed.is_none());
    assert_eq!(current(&v), "id-Headset");
    v.external_changed();
    assert_eq!(
        current(&v),
        "id-Headset",
        "that failure is from the first try"
    );
    // The worker goes pending and fails again: now it counts.
    set_switch(SwitchStatus::Pending {
        id: "id-Headset".into(),
    });
    v.external_changed();
    set_switch(failed());
    v.external_changed();
    assert_eq!(current(&v), "id-Speakers");
    assert!(v.failed.is_some());
}

#[test]
fn the_message_goes_when_the_default_changes_by_other_means() {
    let mut v = switched();
    set_switch(SwitchStatus::Failed {
        id: "id-Headset".into(),
        hr: -1,
    });
    v.external_changed();
    assert!(v.failed.is_some());
    make_default("id-Monitor");
    assert!(v.external_changed().redraw);
    assert!(v.failed.is_none());
    assert_eq!(current(&v), "id-Monitor");
    assert!(
        v.view.list.is_empty(),
        "the folded list holds no message now"
    );
}

#[test]
fn an_output_that_goes_while_the_switch_is_pending_drops_it() {
    let mut v = switched();
    edit_system(|s| s.devices.retain(|d| d.id != "id-Headset"));
    v.external_changed();
    assert!(v.optimistic.is_none());
    assert_eq!(current(&v), "id-Speakers");
    assert!(
        v.failed.is_none(),
        "nothing failed: it is not there any more"
    );
}

#[test]
fn switching_going_off_while_open_makes_the_list_read_only() {
    let mut v = popover(0.4, false);
    click(&mut v, Target::Current);
    assert!(v.view.list.iter().all(|r| r.kind != RowKind::Note));
    edit_system(|s| s.can_switch = false);
    assert!(v.external_changed().redraw);
    assert_eq!(v.view.list[0].kind, RowKind::Note);
    assert_eq!(v.view.list[0].text, "Switch in Sound settings");
    let row = row_of(&v, "id-Headset");
    click(&mut v, Target::List(row));
    assert!(calls().is_empty());
}

#[test]
fn the_last_output_going_closes_the_popover() {
    let mut v = popover(0.4, false);
    SYSTEM.with(|s| *s.borrow_mut() = State::default());
    assert!(v.external_changed().close);
}

#[test]
fn a_failed_switch_does_not_survive_a_new_popover() {
    let mut v = switched();
    set_switch(SwitchStatus::Failed {
        id: "id-Headset".into(),
        hr: -1,
    });
    v.external_changed();
    // The state keeps the failure; a popover opened later does not show it as its own.
    let fresh = open();
    assert!(fresh.failed.is_none());
    assert!(fresh.view.list.is_empty());
    assert_eq!(current(&fresh), "id-Speakers");
}
