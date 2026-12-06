//! Fast Alt+Tab sequences replayed through the key machine and the UI's side of a session (tests only): the machine's
//! verdicts and posts, then what the app does with each post (the age check, the model's list, the overlay).
//! Nothing here calls Windows; the clock is the tick numbers the test writes.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use super::keys::{Cmd, Key, Machine, Post, UiState, Verdict, VK_TAB};
use super::overlay::{self, Hooks, Overlay, Params};
use super::session::{admit, Opening};
use crate::apps::icons::{IconCache, Notify};
use crate::apps::model::{Event as ModelEvent, Facts, Model};
use crate::apps::{
    focus::{Activated, Way},
    AppId, Hwnd,
};
use crate::popup::{CloseReason, Content, Event};
use dbb_win::backdrop::Rect;

const VK_LMENU: u32 = 0xA4;

thread_local! {
    /// The windows the overlay activated, in order.
    static ACTIVATED: RefCell<Vec<Hwnd>> = const { RefCell::new(Vec::new()) };
    static ENDED: Cell<u32> = const { Cell::new(0) };
}

fn hooks() -> Hooks {
    Hooks {
        activate: |h, _, _| {
            ACTIVATED.with(|a| a.borrow_mut().push(h));
            Activated::of(Way::Plain)
        },
        keys_allowed: || false,
        open_key: |_| false,
        close: |_| {},
        end: |id| ENDED.with(|e| e.set(id)),
        shift_down: || false,
        take_list: || None,
    }
}

fn activated() -> Vec<Hwnd> {
    ACTIVATED.with(|a| a.borrow().clone())
}

fn key(vk: u32, up: bool, now: u32) -> Key {
    Key {
        vk,
        up,
        alt: vk != VK_LMENU,
        now,
        ..Key::default()
    }
}

fn alt_down(now: u32) -> Key {
    Key {
        alt: false,
        ..key(VK_LMENU, false, now)
    }
}
fn alt_up(now: u32) -> Key {
    Key {
        alt: false,
        ..key(VK_LMENU, true, now)
    }
}
fn tab_down(now: u32) -> Key {
    key(VK_TAB, false, now)
}
fn tab_up(now: u32) -> Key {
    key(VK_TAB, true, now)
}

/// The hook's machine and the app's side of it, with the real model and overlay.
struct Rig {
    machine: Machine,
    ui: UiState,
    queue: Vec<Post>,
    overlay: Option<Overlay>,
    model: Model,
    /// The window in front (what `GetForegroundWindow` says).
    front: Hwnd,
    /// The app catches the model up with the front window when a session opens (`Tracker::sync_foreground`).
    sync: bool,
    /// The foreground event of a switch reaches the model at once (else it is late for the whole test).
    events_on_time: bool,
}

impl Rig {
    /// Windows 10, 20, 30 in the model, 10 in front, most recent first: [10, 20, 30].
    fn new(sync: bool, events_on_time: bool) -> Rig {
        ACTIVATED.with(|a| a.borrow_mut().clear());
        ENDED.with(|e| e.set(0));
        let mut model = Model::new();
        for h in [10, 20, 30] {
            model.apply(
                ModelEvent::Seen {
                    hwnd: h,
                    facts: Some(Facts {
                        id: AppId::Process(h as u32),
                        title: format!("window {h}"),
                        monitor: Some("D1".into()),
                        minimized: false,
                    }),
                },
                0,
            );
        }
        for h in [30, 20, 10] {
            model.apply(ModelEvent::Activated(h), 0);
        }
        Rig {
            machine: Machine::new(0),
            ui: UiState::default(),
            queue: Vec::new(),
            overlay: None,
            model,
            front: 10,
            sync,
            events_on_time,
        }
    }

    /// One key event through the machine; its post waits for the next `pump`.
    fn key(&mut self, k: Key) -> Verdict {
        let v = self.machine.step(k, self.ui);
        self.queue.extend(v.post);
        v
    }

    /// The app handles every waiting post at tick `now`, in order.
    fn pump(&mut self, now: u32) {
        for post in std::mem::take(&mut self.queue) {
            self.handle(post, now);
        }
    }

    fn handle(&mut self, post: Post, now: u32) {
        match post.cmd {
            Cmd::Open { reverse } => self.open(post, reverse, now),
            cmd => {
                if overlay::active_session() != Some(post.session) {
                    return;
                }
                let vk = overlay::key_of(cmd).expect("a key");
                let before = activated().len();
                let reply = self.overlay.as_mut().expect("open").event(Event::Key(vk));
                if reply.close {
                    self.close(post.session, before);
                }
            }
        }
    }

    fn open(&mut self, post: Post, reverse: bool, now: u32) {
        self.ui.acked = post.session;
        let age = now.wrapping_sub(post.tick);
        if self.sync && self.model.lags_behind(self.front) {
            self.model.apply(ModelEvent::Activated(self.front), 0);
        }
        let entries = if super::session::is_stale(age) {
            Vec::new()
        } else {
            self.model.switch_list()
        };
        if admit(age, entries.len()) != Opening::Go {
            self.ui.ended = post.session;
            return;
        }
        let icons = Rc::new(RefCell::new(IconCache::new(Notify { hwnd: 0, msg: 0 })));
        let mut o = Overlay::new(
            Params {
                entries,
                front: self.front,
                reverse,
                id: post.session,
                work: Rect {
                    left: 0,
                    top: 0,
                    right: 1920,
                    bottom: 1040,
                },
                dpi: 96,
                cursor: (-1, -1),
                open_tick: post.tick,
                age_ms: age,
            },
            icons,
            hooks(),
        )
        .expect("an overlay");
        o.opened();
        self.overlay = Some(o);
    }

    /// The overlay closed; `before`: how many windows had been activated before its event.
    fn close(&mut self, session: u32, before: usize) {
        self.overlay
            .take()
            .expect("open")
            .closed(CloseReason::Content);
        self.ui.ended = ENDED.with(Cell::get);
        assert_eq!(self.ui.ended, session);
        if let Some(&h) = activated().get(before) {
            // The switch brought `h` to the front.
            self.front = h;
            if self.events_on_time {
                self.model.apply(ModelEvent::Activated(h), 0);
            }
        }
    }

    /// A whole quick tap: Alt down, Tab down, Tab up, Alt up, `gap` ms from the first to the last, and the app takes the
    /// posts `lag` ms after Alt's release. Returns the verdict of Tab's press.
    fn tap(&mut self, start: u32, gap: u32, lag: u32) -> Verdict {
        self.key(alt_down(start));
        let tab = self.key(tab_down(start + 1));
        self.key(tab_up(start + gap / 2));
        self.key(alt_up(start + gap));
        self.pump(start + gap + lag);
        tab
    }
}

#[test]
fn a_tap_of_10_to_40_ms_switches_to_the_second_window_once() {
    for gap in [10, 20, 40] {
        for lag in [0, 5, 60, 150] {
            let mut r = Rig::new(true, true);
            let tab = r.tap(5000, gap, lag);
            assert!(tab.swallow, "gap {gap}");
            assert_eq!(activated(), [20], "gap {gap}, lag {lag}");
            assert_eq!(r.ui.ended, 1);
            assert!(r.overlay.is_none());
            assert!(!r.machine.is_open());
        }
    }
}

#[test]
fn alt_and_tab_almost_together_are_the_same_tap() {
    let mut r = Rig::new(true, true);
    r.key(alt_down(7000));
    // Tab in the same millisecond as Alt, Alt released at once.
    assert!(r.key(tab_down(7000)).swallow);
    r.key(alt_up(7001));
    r.key(tab_up(7001));
    r.pump(7010);
    assert_eq!(activated(), [20]);
}

#[test]
fn alt_released_before_tab_does_not_lose_the_switch_and_lets_the_tab_release_pass() {
    let mut r = Rig::new(true, true);
    r.key(alt_down(100));
    r.key(tab_down(101));
    let up = r.key(alt_up(110));
    assert!(!up.swallow, "Alt's release always reaches the system");
    let tab_up = r.key(tab_up(112));
    assert!(!tab_up.swallow, "the session is over: a plain Tab release");
    r.pump(120);
    assert_eq!(activated(), [20]);
}

#[test]
fn the_open_and_the_alt_release_taken_in_two_turns_switch_the_same() {
    let mut r = Rig::new(true, true);
    r.key(alt_down(100));
    r.key(tab_down(101));
    r.pump(105);
    assert_eq!(overlay::active_session(), Some(1));
    r.key(alt_up(120));
    r.key(tab_up(121));
    r.pump(125);
    assert_eq!(activated(), [20]);
}

#[test]
fn an_open_the_app_takes_after_300_ms_is_dropped_with_its_release() {
    // The one way a quick tap is lost by design: the app was busy for longer than STALE_MS. The session ends at once.
    let mut r = Rig::new(true, true);
    r.tap(100, 30, 300);
    assert!(activated().is_empty());
    assert_eq!(r.ui.ended, 1);
    assert!(r.overlay.is_none());
    // The next tap works (the machine is idle again and the app took the number).
    r.tap(1000, 30, 5);
    assert_eq!(activated(), [20]);
}

#[test]
fn a_tab_press_the_machine_sees_without_alt_is_not_ours() {
    let mut m = Machine::new(0);
    let plain = Key {
        alt: false,
        ..tab_down(1)
    };
    assert!(!m.step(plain, UiState::default()).swallow);
    assert!(!m.is_open());
}

#[test]
fn two_quick_taps_go_back_to_the_first_window() {
    for (sync, on_time) in [(true, true), (true, false), (false, true), (false, false)] {
        let mut r = Rig::new(sync, on_time);
        r.tap(1000, 30, 5);
        assert_eq!(activated(), [20], "sync {sync}, events on time {on_time}");
        // 100 ms after Alt's release.
        r.tap(1130, 30, 5);
        assert_eq!(
            activated(),
            [20, 10],
            "sync {sync}, events on time {on_time}"
        );
        r.tap(1500, 30, 5);
        assert_eq!(
            activated(),
            [20, 10, 20],
            "sync {sync}, events on time {on_time}"
        );
    }
}

#[test]
fn quick_taps_with_a_second_tab_keep_windows_order_only_when_the_model_catches_up() {
    // A to C (two Tabs), back to A, then C again: the old order picks B on the third tap.
    let run = |sync: bool| {
        let mut r = Rig::new(sync, false);
        r.key(alt_down(1000));
        r.key(tab_down(1001));
        r.pump(1004);
        r.key(tab_down(1010));
        r.key(alt_up(1020));
        r.pump(1024);
        r.tap(1300, 30, 5);
        r.tap(1600, 30, 5);
        activated()
    };
    assert_eq!(run(true), [30, 10, 30]);
    assert_eq!(run(false), [30, 10, 20], "the late events: B instead of C");
}

#[test]
fn a_session_the_app_could_not_open_is_ended_so_the_next_tap_is_ours() {
    let mut r = Rig::new(true, true);
    r.model = Model::new();
    r.tap(100, 30, 5);
    assert_eq!(r.ui.ended, 1);
    assert!(!r.machine.is_open());
    let v = r.key(alt_down(500));
    assert!(!v.swallow);
    assert!(r.key(tab_down(501)).swallow, "a new session opens");
}
