use super::deliver::{describe, Act};
use super::*;
use dbb_win::tray::table::{
    callback_params, click_events, key_events, Button, NIN_KEYSELECT, NIN_POPUPCLOSE,
    NIN_POPUPOPEN, NIN_SELECT, WM_CONTEXTMENU, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE,
    WM_RBUTTONDOWN, WM_RBUTTONUP,
};

fn start(gen: u64, skip: &[u32]) -> Cmd {
    Cmd::Start {
        gen,
        skip: skip.to_vec(),
    }
}

#[test]
fn turning_the_setting_on_starts_the_host_once_and_off_closes_it_once_and_nothing_waits() {
    let mut life = Lifecycle::new();
    assert_eq!(
        life.sync(false, &[]),
        Step::default(),
        "off stays off: no thread, no broadcast"
    );
    assert_eq!(life.sync(true, &[77]).cmds, [start(1, &[77])]);
    assert_eq!(
        life.sync(true, &[77]),
        Step::default(),
        "on twice is one start"
    );
    assert!(
        life.running() && !life.hosting(),
        "the thread exists, its window not yet"
    );
    assert_eq!(
        life.on_ready(1),
        Step {
            cmds: vec![],
            guard: Some(true)
        }
    );
    assert!(life.hosting());
    assert_eq!(
        life.on_ready(1),
        Step::default(),
        "a second ready says nothing new"
    );
    assert_eq!(life.sync(false, &[]).cmds, [Cmd::Close { gen: 1 }]);
    assert!(
        !life.hosting(),
        "a host that is closing is not one the UI offers"
    );
    assert_eq!(
        life.sync(false, &[]),
        Step::default(),
        "off twice is one close"
    );
    // The guard hears about the window going when it is gone, not when it was asked to.
    assert_eq!(
        life.on_ended(1),
        Step {
            cmds: vec![],
            guard: Some(false)
        }
    );
    assert!(!life.running());
    assert_eq!(
        life.sync(true, &[]).cmds,
        [start(2, &[])],
        "on again: a new thread, a new broadcast"
    );
}

#[test]
fn off_and_on_again_while_the_old_thread_closes_starts_the_new_one_when_the_old_one_ended() {
    let mut life = Lifecycle::new();
    life.sync(true, &[5]);
    life.on_ready(1);
    life.sync(false, &[5]);
    // On again before the old thread is gone: nothing starts (the class is taken), the wish is kept.
    assert_eq!(life.sync(true, &[6]), Step::default());
    assert!(!life.hosting());
    // Off, on, off, on: still one thread and one wish.
    life.sync(false, &[6]);
    assert_eq!(life.sync(true, &[7]), Step::default());
    let ended = life.on_ended(1);
    assert_eq!(ended.guard, Some(false));
    assert_eq!(
        ended.cmds,
        [start(2, &[7])],
        "the newest wish and its skip list"
    );
    life.on_ready(2);
    assert!(life.hosting());
    // The old thread's late events are not the new one's.
    assert_eq!(life.on_ended(1), Step::default());
    assert_eq!(life.on_ready(1), Step::default());
    assert!(life.hosting());
}

#[test]
fn a_wish_that_went_away_again_while_the_old_thread_closes_starts_nothing() {
    let mut life = Lifecycle::new();
    life.sync(true, &[]);
    life.on_ready(1);
    life.sync(false, &[]);
    life.sync(true, &[]);
    life.sync(false, &[]);
    assert_eq!(
        life.on_ended(1),
        Step {
            cmds: vec![],
            guard: Some(false)
        }
    );
    assert!(!life.running());
}

#[test]
fn a_host_stopped_while_it_starts_is_closed_and_the_guard_hears_of_a_window_that_came_and_went() {
    let mut life = Lifecycle::new();
    life.sync(true, &[]);
    assert_eq!(
        life.sync(false, &[]).cmds,
        [Cmd::Close { gen: 1 }],
        "asked before the window exists: the thread carries it out"
    );
    // The thread may announce its window before it sees the stop: the guard knows it, then that it is gone.
    assert_eq!(life.on_ready(1).guard, Some(true));
    assert!(!life.hosting());
    assert_eq!(life.on_ended(1).guard, Some(false));
    // Or it ends without ever announcing: the guard was never told of a window.
    life.sync(true, &[]);
    life.sync(false, &[]);
    assert_eq!(life.on_ended(2), Step::default());
}

#[test]
fn a_thread_that_ends_on_its_own_clears_the_lifecycle_without_starting_again() {
    let mut life = Lifecycle::new();
    life.sync(true, &[]);
    life.on_ready(1);
    assert!(life.hosting());
    // A foreign WM_QUIT, a panic, whatever: nobody asked.
    assert_eq!(
        life.on_ended(1),
        Step {
            cmds: vec![],
            guard: Some(false)
        },
        "the guard is told the window is gone"
    );
    assert!(
        !life.hosting() && !life.running(),
        "the UI stops offering it"
    );
    // The setting is still on, but nothing restarts by itself (a host that cannot start would spin).
    assert_eq!(life.on_ended(1), Step::default());
    // The next sync with the setting on starts a new one.
    assert_eq!(life.sync(true, &[]).cmds, [start(2, &[])]);
}

#[test]
fn a_thread_that_could_not_be_made_or_made_no_window_leaves_the_lifecycle_off() {
    let mut life = Lifecycle::new();
    life.sync(true, &[]);
    // The window class or the window failed: the thread ended before it announced anything.
    assert_eq!(
        life.on_ended(1),
        Step::default(),
        "the guard was never told of a window, so there is nothing to take back"
    );
    assert!(!life.running());
    assert_eq!(
        life.sync(true, &[]).cmds,
        [start(2, &[])],
        "a later try may work"
    );
}

#[test]
fn the_end_of_the_process_closes_the_host_once_and_starts_nothing() {
    let mut life = Lifecycle::new();
    assert_eq!(
        life.shutdown(),
        Step::default(),
        "no host: nothing to wait for"
    );
    life.sync(true, &[]);
    life.on_ready(1);
    assert_eq!(life.shutdown().cmds, [Cmd::Close { gen: 1 }]);
    assert_eq!(life.shutdown(), Step::default());
    // Even a wish that came back (a setting event in the same turn) does not restart it afterwards.
    assert_eq!(life.on_ended(1).cmds, []);
    assert!(!life.running());
}

#[test]
fn a_finished_thread_whose_end_was_never_posted_is_taken_as_ended_so_the_setting_can_start_a_new_one(
) {
    assert_eq!(unseen_end(None), None, "no thread");
    assert_eq!(
        unseen_end(Some((3, false))),
        None,
        "it still runs: its end is announced when it comes"
    );
    assert_eq!(
        unseen_end(Some((3, true))),
        Some(3),
        "it is over and nobody heard"
    );

    let mut life = Lifecycle::new();
    life.sync(true, &[]);
    life.on_ready(1);
    // The thread ended on its own and its EV_ENDED post was lost: the next sync reaps it, tells the guard the window is
    // gone and starts a new host (the setting is still on).
    let gen = unseen_end(Some((1, true))).unwrap();
    assert_eq!(
        life.on_ended(gen),
        Step {
            cmds: vec![],
            guard: Some(false)
        }
    );
    assert_eq!(life.sync(true, &[]).cmds, [start(2, &[])]);
    // The late EV_ENDED of the first one, if it comes after all, changes nothing.
    assert_eq!(life.on_ended(1), Step::default());
    assert!(life.running());

    // The same while it was being closed and wanted again: the new one starts as the end is seen.
    let mut closing = Lifecycle::new();
    closing.sync(true, &[]);
    closing.on_ready(1);
    closing.sync(false, &[]);
    closing.sync(true, &[]);
    assert_eq!(closing.on_ended(1).cmds, [start(2, &[])]);
}

fn delivery(version: u32, events: Vec<u32>, anchor: (i32, i32)) -> Delivery {
    Delivery {
        hwnd: 0x1234,
        pid: 99,
        callback_msg: 0x0401,
        uid: 7,
        version,
        events,
        anchor,
    }
}

#[test]
fn a_version_0_to_3_callback_carries_the_id_and_the_event() {
    let d = delivery(0, vec![WM_LBUTTONDOWN, WM_LBUTTONUP], (100, 20));
    assert_eq!(
        d.messages(),
        [
            (0x401, 7, WM_LBUTTONDOWN as isize),
            (0x401, 7, WM_LBUTTONUP as isize)
        ]
    );
    let d3 = delivery(3, vec![WM_RBUTTONDOWN, WM_RBUTTONUP], (-5, -5));
    assert_eq!(
        d3.messages(),
        [
            (0x401, 7, WM_RBUTTONDOWN as isize),
            (0x401, 7, WM_RBUTTONUP as isize)
        ],
        "the anchor is not sent before version 4"
    );
}

#[test]
fn only_a_right_click_or_a_context_menu_event_starts_the_menu_watch() {
    for (version, events) in [
        (0, click_events(0, Button::Right, false)),
        (4, click_events(4, Button::Right, false)),
        (4, vec![WM_CONTEXTMENU]),
        (3, vec![WM_RBUTTONUP]),
    ] {
        assert!(
            delivery(version, events.clone(), (9, 9)).opens_menu(),
            "{events:?}"
        );
    }
    for (version, events) in [
        (0, click_events(0, Button::Left, false)),
        (4, click_events(4, Button::Left, false)),
        (4, vec![NIN_SELECT]),
        (3, vec![WM_MOUSEMOVE]),
        (3, vec![WM_RBUTTONDOWN]),
    ] {
        assert!(
            !delivery(version, events.clone(), (9, 9)).opens_menu(),
            "{events:?}"
        );
    }
}

#[test]
fn a_version_4_callback_packs_the_anchor_and_the_id() {
    let d = delivery(4, vec![NIN_SELECT], (1500, 40));
    let (msg, wp, lp) = d.messages()[0];
    assert_eq!(msg, 0x401);
    assert_eq!((wp & 0xFFFF, wp >> 16), (1500, 40), "wParam = the anchor");
    assert_eq!(
        (lp & 0xFFFF, (lp >> 16) & 0xFFFF),
        (NIN_SELECT as isize, 7),
        "lParam = the event and the id"
    );
    // A monitor left of and above the primary: negative coordinates, 16-bit two's complement.
    let neg = delivery(4, vec![WM_CONTEXTMENU], (-1920, -30));
    let (_, wp, _) = neg.messages()[0];
    assert_eq!(wp & 0xFFFF, (-1920i16) as u16 as usize);
    assert_eq!(wp >> 16, (-30i16) as u16 as usize);
}

#[test]
fn a_version_4_click_sends_the_mouse_messages_in_the_version_4_encoding_then_the_documented_event()
{
    let left = delivery(4, click_events(4, Button::Left, false), (1500, 40));
    let m = left.messages();
    assert_eq!(m.len(), 3);
    for (msg, wp, _) in &m {
        assert_eq!(
            (*msg, wp & 0xFFFF, wp >> 16),
            (0x401, 1500, 40),
            "every message carries the anchor"
        );
    }
    let events: Vec<(isize, isize)> = m
        .iter()
        .map(|(_, _, lp)| (lp & 0xFFFF, (lp >> 16) & 0xFFFF))
        .collect();
    assert_eq!(
        events,
        [
            (WM_LBUTTONDOWN as isize, 7),
            (WM_LBUTTONUP as isize, 7),
            (NIN_SELECT as isize, 7)
        ]
    );
    let right = delivery(4, click_events(4, Button::Right, false), (10, 20));
    let ev: Vec<isize> = right
        .messages()
        .iter()
        .map(|(_, _, lp)| lp & 0xFFFF)
        .collect();
    assert_eq!(
        ev,
        [
            WM_RBUTTONDOWN as isize,
            WM_RBUTTONUP as isize,
            WM_CONTEXTMENU as isize
        ]
    );
    // A key sends no mouse message.
    assert_eq!(key_events(4, Button::Right), [WM_CONTEXTMENU]);
    assert_eq!(key_events(4, Button::Left), [NIN_KEYSELECT]);
}

#[test]
fn a_hover_is_a_mouse_move() {
    let d = delivery(4, vec![WM_MOUSEMOVE], (10, 10));
    assert_eq!(d.messages()[0].2 & 0xFFFF, WM_MOUSEMOVE as isize);
    let old = delivery(0, vec![WM_MOUSEMOVE], (10, 10));
    assert_eq!(old.messages(), [(0x401, 7, WM_MOUSEMOVE as isize)]);
}

#[test]
fn only_a_click_or_a_key_lets_the_app_take_the_foreground_never_a_hover() {
    assert!(!delivery(4, vec![WM_MOUSEMOVE], (0, 0)).wants_foreground());
    assert!(!delivery(4, vec![NIN_POPUPOPEN], (0, 0)).wants_foreground());
    assert!(!delivery(4, vec![NIN_POPUPCLOSE], (0, 0)).wants_foreground());
    assert!(!delivery(0, vec![], (0, 0)).wants_foreground());
    assert!(delivery(0, click_events(0, Button::Left, false), (0, 0)).wants_foreground());
    assert!(delivery(4, click_events(4, Button::Right, false), (0, 0)).wants_foreground());
    assert!(delivery(4, key_events(4, Button::Left), (0, 0)).wants_foreground());
    assert!(delivery(4, key_events(4, Button::Right), (0, 0)).wants_foreground());
}

#[test]
fn the_grant_to_take_the_foreground_comes_before_every_post_of_a_click_and_a_hover_has_none() {
    // A right click of a version 4 icon: the grant, then the three messages in order.
    let d = delivery(4, click_events(4, Button::Right, false), (900, 18));
    let acts = d.acts();
    assert_eq!(acts.len(), 4);
    assert_eq!(
        acts[0],
        Act::Allow(99),
        "the app's process, before anything is posted"
    );
    let events: Vec<isize> = acts[1..]
        .iter()
        .map(|a| match a {
            Act::Post { lp, .. } => lp & 0xFFFF,
            other => panic!("{other:?} after a post"),
        })
        .collect();
    assert_eq!(
        events,
        [
            WM_RBUTTONDOWN as isize,
            WM_RBUTTONUP as isize,
            WM_CONTEXTMENU as isize
        ]
    );
    assert!(
        acts[1..]
            .iter()
            .all(|a| matches!(a, Act::Post { msg: 0x401, .. })),
        "to the icon's callback message"
    );
    // An old icon: the same order, the id in `wParam`.
    let old = delivery(0, click_events(0, Button::Right, false), (900, 18)).acts();
    assert_eq!(old[0], Act::Allow(99));
    assert_eq!(
        old[1],
        Act::Post {
            msg: 0x401,
            wp: 7,
            lp: WM_RBUTTONDOWN as isize
        }
    );
    assert_eq!(
        old[2],
        Act::Post {
            msg: 0x401,
            wp: 7,
            lp: WM_RBUTTONUP as isize
        }
    );
    assert_eq!(old.len(), 3);
    // A key counts as a click; an unknown process gets the wide grant for this click only.
    assert_eq!(
        delivery(4, key_events(4, Button::Right), (1, 1)).acts()[0],
        Act::Allow(99)
    );
    assert_eq!(
        Delivery {
            pid: 0,
            ..delivery(0, click_events(0, Button::Left, false), (1, 1))
        }
        .acts()[0],
        Act::AllowAny
    );
    // A hover posts one message and grants nothing.
    for events in [
        vec![WM_MOUSEMOVE],
        vec![NIN_POPUPOPEN],
        vec![NIN_POPUPCLOSE],
    ] {
        let acts = delivery(4, events, (1, 1)).acts();
        assert!(
            acts.len() == 1 && matches!(acts[0], Act::Post { .. }),
            "{acts:?}"
        );
    }
}

#[test]
fn a_posted_message_is_described_with_its_event_name_for_the_log() {
    assert_eq!(
        describe(0, 7, WM_RBUTTONUP as isize),
        "WM_RBUTTONUP(wp 0x7, lp 0x205)"
    );
    let (wp, lp) = callback_params(4, WM_CONTEXTMENU, 7, 900, 18);
    assert_eq!(
        describe(4, wp, lp),
        format!("WM_CONTEXTMENU(wp {wp:#x}, lp {lp:#x})")
    );
    assert!(
        describe(4, 0, 0x71234).starts_with("?("),
        "an event we do not know"
    );
}

#[test]
fn nothing_is_posted_without_a_window_or_a_callback_message() {
    assert_eq!(
        deliver(&Delivery {
            hwnd: 0,
            ..delivery(0, vec![WM_LBUTTONUP], (0, 0))
        }),
        0
    );
    assert_eq!(
        deliver(&Delivery {
            callback_msg: 0,
            ..delivery(0, vec![WM_LBUTTONUP], (0, 0))
        }),
        0,
        "NIF_MESSAGE was never set"
    );
}
