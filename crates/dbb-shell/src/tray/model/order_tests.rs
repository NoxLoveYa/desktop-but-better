//! The remembered order across restarts: a second `Model` stands for the next run of dbb, loaded from the text the first
//! one saved. The stub resolver names the executable from the process id (`pid % 100` is the app), so a restart that gives
//! every app a new process id and window changes nothing about identity.

use super::*;
use dbb_win::tray::payload::{
    parse,
    synth::{build, Spec},
    NIF_GUID, NIM_ADD, NIM_DELETE,
};

fn exe_stub(pid: u32) -> Option<String> {
    (pid != 0).then(|| format!("C:\\Apps\\App{}.EXE", pid % 100))
}

fn model(saved: Option<&str>) -> Model {
    let mut m = Model::with_order(
        saved.map_or_else(OrderBook::default, |t| OrderBook::from_json(t).unwrap()),
    );
    m.set_exe_resolver(exe_stub);
    m
}

fn packet(message: u32, hwnd: isize, f: impl FnOnce(&mut Spec)) -> Packet {
    let mut s = Spec {
        message,
        hwnd,
        ..Spec::default()
    };
    f(&mut s);
    parse(&build(&s)).unwrap()
}

/// Adds the icon `n` (tip `app n`) of process `pid`, window `hwnd`, `uID` 7.
fn add(m: &mut Model, n: u32, pid: u32, hwnd: isize) {
    let p = packet(NIM_ADD, hwnd, |s| s.tip = format!("app {n}"));
    m.apply(&p, None, pid, &|_| true);
}

fn row(m: &Model) -> Vec<String> {
    m.views().into_iter().map(|v| v.tip).collect()
}

/// What the first run saves for icons added in the order `ns` (process ids `100 + n`).
fn first_run(ns: &[u32]) -> String {
    let mut m = model(None);
    for &n in ns {
        add(&mut m, n, 100 + n, 0x1000 + n as isize);
    }
    m.take_order_text().unwrap()
}

#[test]
fn two_arrival_orders_of_the_same_icons_give_the_same_row_once_remembered() {
    let saved = first_run(&[1, 2, 3]);
    let want = ["app 1", "app 2", "app 3"];
    for (order, base) in [([3, 1, 2], 300), ([2, 3, 1], 500), ([1, 2, 3], 700)] {
        let mut m = model(Some(&saved));
        // New process ids and new windows each time: neither is part of the identity.
        for n in order {
            add(&mut m, n, base + n, 0x9000 + (base + n) as isize);
        }
        assert_eq!(row(&m), want, "arrival {order:?}");
        assert!(!m.order_dirty(), "nothing new: nothing to save");
    }
    // Before anything is remembered the row is the order of arrival, as it was.
    let mut fresh = model(None);
    for n in [3, 1, 2] {
        add(&mut fresh, n, 100 + n, 0x10 + n as isize);
    }
    assert_eq!(row(&fresh), ["app 3", "app 1", "app 2"]);
}

#[test]
fn an_unknown_icon_goes_after_the_known_ones_and_is_remembered() {
    let saved = first_run(&[1, 2, 3]);
    let mut m = model(Some(&saved));
    add(&mut m, 4, 104, 0x44);
    add(&mut m, 3, 103, 0x33);
    add(&mut m, 5, 105, 0x55);
    add(&mut m, 1, 101, 0x11);
    assert_eq!(row(&m), ["app 1", "app 3", "app 4", "app 5"]);
    assert!(m.order_dirty());

    let saved = m.take_order_text().unwrap();
    assert!(!m.order_dirty());
    let mut next = model(Some(&saved));
    for n in [5, 3, 4, 1, 2] {
        add(&mut next, n, 200 + n, 0x70 + n as isize);
    }
    assert_eq!(row(&next), ["app 1", "app 2", "app 3", "app 4", "app 5"]);
}

#[test]
fn an_icon_that_leaves_and_returns_keeps_its_rank() {
    let mut m = model(None);
    for n in [1, 2, 3] {
        add(&mut m, n, 100 + n, 0x10 + n as isize);
    }
    let gone = packet(NIM_DELETE, 0x11, |_| {});
    assert_eq!(
        m.apply(&gone, None, 101, &|_| true).outcome,
        Outcome::Deleted
    );
    assert_eq!(row(&m), ["app 2", "app 3"]);
    add(&mut m, 1, 201, 0x99);
    assert_eq!(
        row(&m),
        ["app 1", "app 2", "app 3"],
        "back in place, not last"
    );
    // The same when its process ended and the whole host stopped meanwhile.
    m.remove_pid(201);
    m.clear();
    for n in [3, 2, 1] {
        add(&mut m, n, 600 + n, 0x60 + n as isize);
    }
    assert_eq!(row(&m), ["app 1", "app 2", "app 3"]);
}

#[test]
fn the_guid_is_the_identity_when_there_is_one() {
    let guid_add = |m: &mut Model, tip: &str, pid: u32, hwnd: isize| {
        let p = packet(NIM_ADD, hwnd, |s| {
            s.flags |= NIF_GUID;
            s.guid = [5; 16];
            s.tip = tip.into();
        });
        m.apply(&p, None, pid, &|_| true);
    };
    let mut first = model(None);
    add(&mut first, 1, 101, 0x11);
    guid_add(&mut first, "guid", 102, 0x12);
    add(&mut first, 3, 103, 0x13);
    assert_eq!(row(&first), ["app 1", "guid", "app 3"]);
    let saved = first.take_order_text().unwrap();

    // The app with the GUID now runs from another executable and window: still the same place.
    let mut next = model(Some(&saved));
    add(&mut next, 3, 203, 0x23);
    guid_add(&mut next, "guid", 250, 0x99);
    add(&mut next, 1, 201, 0x21);
    assert_eq!(row(&next), ["app 1", "guid", "app 3"]);
    assert!(!next.order_dirty());
}

#[test]
fn an_icon_whose_executable_is_unknown_is_not_remembered_and_goes_last() {
    let saved = first_run(&[1, 2]);
    let mut m = model(Some(&saved));
    add(&mut m, 9, 0, 0x90);
    add(&mut m, 2, 102, 0x22);
    add(&mut m, 1, 101, 0x21);
    assert_eq!(row(&m), ["app 1", "app 2", "app 9"]);
    assert!(!m.order_dirty(), "no identity, nothing to remember");
}

#[test]
fn the_order_survives_the_host_stopping() {
    let mut m = model(None);
    for n in [2, 1] {
        add(&mut m, n, 100 + n, 0x10 + n as isize);
    }
    m.clear();
    assert!(row(&m).is_empty());
    assert!(m.order_dirty(), "what was learnt is still to be saved");
    for n in [1, 2] {
        add(&mut m, n, 100 + n, 0x10 + n as isize);
    }
    assert_eq!(row(&m), ["app 2", "app 1"]);
}
