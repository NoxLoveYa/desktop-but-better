use super::*;
use crate::intent::PinList;
use crate::view::{FooterItem, Menu};

fn labels(m: &Menu) -> Vec<&str> {
    m.items.iter().map(|i| i.label.as_str()).collect()
}

fn open_power_menu(s: &mut Session) {
    s.click(Focus::Footer(FooterItem::Power), false, T0);
}

#[test]
fn the_power_menu_lists_the_update_rows_only_when_pending() {
    let mut s = session();
    open_power_menu(&mut s);
    let menu = s.view().menu.clone().expect("menu");
    assert_eq!(menu.anchor, Focus::Footer(FooterItem::Power));
    assert_eq!(
        labels(&menu),
        ["Sleep", "Restart", "Shut down", "Sign out", "Lock"]
    );
    s.set_facts(Facts {
        updates_pending: true,
        ..facts()
    });
    assert!(s.view().menu.is_none(), "a changed fact closes the menu");
    open_power_menu(&mut s);
    let menu = s.view().menu.clone().expect("menu");
    assert_eq!(
        labels(&menu),
        [
            "Sleep",
            "Update and restart",
            "Update and shut down",
            "Restart",
            "Shut down",
            "Sign out",
            "Lock"
        ]
    );
}

#[test]
fn new_catalog_pins_or_facts_close_an_open_menu() {
    let mut s = session();
    type_text(&mut s, "notepad");
    let reopen = |s: &mut Session| {
        s.click(Focus::Row(0), true, T0);
        assert!(s.view().menu.is_some());
    };
    reopen(&mut s);
    assert!(s.set_catalog(catalog()).redraw && s.view().menu.is_none());
    reopen(&mut s);
    s.set_pins(vec![tile("app:notepad")]);
    assert!(s.view().menu.is_none());
    reopen(&mut s);
    s.set_facts(facts());
    assert!(s.view().menu.is_none());
}

#[test]
fn one_pick_in_the_power_menu_acts_and_closes() {
    let mut s = session();
    press(&mut s, VK_TAB);
    press(&mut s, VK_TAB);
    press(&mut s, VK_TAB);
    press(&mut s, VK_RETURN);
    assert!(s.view().menu.is_some());
    press(&mut s, VK_DOWN);
    press(&mut s, VK_DOWN);
    assert_eq!(s.view().menu.as_ref().unwrap().selected, Some(2));
    let o = press(&mut s, VK_RETURN);
    assert_eq!(o.intents, vec![power_intent(Power::ShutDown)]);
    assert!(o.close && s.view().menu.is_none());
}

#[test]
fn escape_closes_the_menu_and_not_the_panel() {
    let mut s = session();
    open_power_menu(&mut s);
    let o = press(&mut s, VK_ESCAPE);
    assert!(!o.close && o.redraw && s.view().menu.is_none());
    assert!(press(&mut s, VK_ESCAPE).close);
}

#[test]
fn menu_hover_and_click_pick_items() {
    let mut s = session();
    open_power_menu(&mut s);
    s.menu_hover(Some(4));
    assert_eq!(s.view().menu.as_ref().unwrap().selected, Some(4));
    let o = s.menu_click(0);
    assert_eq!(o.intents, vec![power_intent(Power::Sleep)]);
    assert!(o.close);
}

#[test]
fn a_click_outside_the_menu_closes_only_the_menu() {
    let mut s = session();
    open_power_menu(&mut s);
    let o = s.click(Focus::Field, false, T0);
    assert!(o.redraw && !o.close && s.view().menu.is_none());
}

#[test]
fn the_account_menu_has_settings_lock_and_sign_out() {
    let mut s = session();
    s.click(Focus::Footer(FooterItem::Account), false, T0);
    let menu = s.view().menu.clone().unwrap();
    assert_eq!(labels(&menu), ["Account settings", "Lock", "Sign out"]);
    assert_eq!(s.menu_click(0).intents, vec![Intent::AccountSettings]);
}

#[test]
fn an_app_row_menu_opens_runs_as_admin_locates_and_pins() {
    let mut s = session();
    s.set_pins(vec![tile("app:other")]);
    type_text(&mut s, "notepad");
    s.click(Focus::Row(0), true, T0);
    let menu = s.view().menu.clone().expect("menu");
    assert_eq!(
        labels(&menu),
        [
            "Open",
            "Run as administrator",
            "Open file location",
            "Pin to launcher",
            "Pin to dock"
        ]
    );
    assert!(menu.items.iter().all(|i| i.enabled));
    assert_eq!(
        menu.items[1].intent,
        Intent::RunAsAdmin {
            path: "C:\\Windows\\notepad.exe".to_owned()
        }
    );
    let Intent::SetPin { list, tile, on } = &menu.items[3].intent else {
        panic!("{:?}", menu.items[3].intent)
    };
    assert_eq!(
        (*list, *on, tile.key.as_str()),
        (PinList::Launcher, true, "app:notepad")
    );
}

#[test]
fn pinning_keeps_the_panel_open_and_a_pinned_app_offers_unpin() {
    let mut s = session();
    s.set_dock_keys(vec!["app:notepad".to_owned()]);
    type_text(&mut s, "notepad");
    s.click(Focus::Row(0), true, T0);
    let o = s.menu_click(3);
    assert!(!o.close && matches!(&o.intents[..], [Intent::SetPin { on: true, .. }]));
    s.set_pins(vec![tile("app:notepad")]);
    s.click(Focus::Row(0), true, T0);
    let menu = s.view().menu.clone().unwrap();
    assert_eq!(
        labels(&menu)[3..],
        ["Unpin from launcher", "Unpin from dock"]
    );
    assert!(matches!(
        &menu.items[4].intent,
        Intent::SetPin {
            list: PinList::Dock,
            on: false,
            ..
        }
    ));
}

#[test]
fn an_app_without_a_path_has_the_path_rows_disabled() {
    let mut s = session();
    type_text(&mut s, "cafe");
    s.key(VK_F10, false, true, false, T0);
    let menu = s.view().menu.clone().expect("Shift+F10 opens the menu");
    let enabled: Vec<bool> = menu.items.iter().map(|i| i.enabled).collect();
    assert_eq!(enabled, [true, false, false, true, true]);
    assert_eq!(menu.selected, Some(0));
    press(&mut s, VK_ESCAPE);
    s.key(VK_APPS, false, false, false, T0);
    assert!(s.view().menu.is_some());
}

#[test]
fn settings_files_and_the_calculator_have_their_own_menus() {
    let mut s = session();
    type_text(&mut s, "display");
    s.click(Focus::Row(0), true, T0);
    assert_eq!(labels(s.view().menu.as_ref().unwrap()), ["Open"]);
    let mut s = session();
    type_text(&mut s, "2+3*4");
    s.click(Focus::Row(0), true, T0);
    assert_eq!(labels(s.view().menu.as_ref().unwrap()), ["Copy"]);
    let mut s = Session::new(
        catalog(),
        Vec::new(),
        vec![doc("C:\\d\\a.txt")],
        String::new(),
        facts(),
    );
    s.click(Focus::Row(0), true, T0);
    assert_eq!(
        labels(s.view().menu.as_ref().unwrap()),
        ["Open", "Open file location"]
    );
    let o = s.menu_click(1);
    assert_eq!(
        o.intents,
        vec![Intent::Locate {
            path: "C:\\d\\a.txt".to_owned()
        }]
    );
}

#[test]
fn a_context_menu_open_is_picked_like_enter() {
    let mut s = session();
    type_text(&mut s, "notepad");
    s.click(Focus::Row(0), true, T0);
    let o = s.menu_click(0);
    assert!(matches!(
        &o.intents[..],
        [Intent::Picked { .. }, Intent::Open { .. }]
    ));
    assert!(o.close);
}

#[test]
fn typing_with_a_menu_open_closes_it_and_edits_the_query() {
    let mut s = session();
    type_text(&mut s, "note");
    s.click(Focus::Row(0), true, T0);
    type_text(&mut s, "p");
    assert!(s.view().menu.is_none());
    assert_eq!(s.view().query, "notep");
}

#[test]
fn run_as_admin_and_locate_keys_need_an_app_path_and_skip_control_panel_items() {
    let mut s = session();
    type_text(&mut s, "notepad");
    let o = s.key(VK_RETURN, true, true, false, T0);
    assert_eq!(
        o.intents,
        vec![Intent::RunAsAdmin {
            path: "C:\\Windows\\notepad.exe".to_owned()
        }]
    );
    assert!(o.close);
    let o = s.key(VK_RETURN, true, false, false, T0);
    assert_eq!(
        o.intents,
        vec![Intent::Locate {
            path: "C:\\Windows\\notepad.exe".to_owned()
        }]
    );
    let mut s = session();
    type_text(&mut s, "devmgmt");
    assert!(s.key(VK_RETURN, true, true, false, T0).intents.is_empty());
    assert!(s.key(VK_RETURN, true, false, false, T0).intents.is_empty());
}

#[test]
fn a_tile_with_a_path_runs_as_admin() {
    let mut s = Session::new(
        catalog(),
        vec![tile("app:notepad")],
        Vec::new(),
        String::new(),
        facts(),
    );
    press(&mut s, VK_DOWN);
    let o = s.key(VK_RETURN, true, true, false, T0);
    assert_eq!(
        o.intents,
        vec![Intent::RunAsAdmin {
            path: "C:\\app:notepad.exe".to_owned()
        }]
    );
}
