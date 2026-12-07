//! The host's side of what the explorer observer queued (`observe::apply`): a real host window of a private class, a queue
//! the test fills as the observer's thread would, and `WM_APP_OBSERVED` sent to the window (it returns when the batch is
//! applied). No hook and no DLL: the observer's own thread is covered by `observe::thread::tests` and the live test.

use std::sync::mpsc::{sync_channel, SyncSender};

use super::restore::{app, held_uids, rig, Rig};
use super::*;

use dbb_win::tray::payload::synth::{build, Spec};
use dbb_win::tray::payload::{self, NIM_ADD, NIM_DELETE, NIM_MODIFY, NIM_SETVERSION};
use windows::Win32::UI::WindowsAndMessaging::SendMessageW;

use crate::tray::host::messages::WM_APP_TEST_OBSERVED_RX;
use crate::tray::host::observe::{next_stamp, take_batch, Observed, TEST_RX, WM_APP_OBSERVED};
use crate::tray::model::Image;

/// A host with a queue the test fills, and the window of an app whose icons the calls name.
struct Observing {
    rig: Rig,
    tx: SyncSender<Observed>,
}

fn observing(tag: &str) -> Observing {
    // No saved icons, but a host that restores announces: `tell_once` is live, as in the real host.
    let rig = rig(tag, None, |_| Vec::new());
    let (tx, rx) = sync_channel(1024);
    *TEST_RX.lock().unwrap_or_else(|p| p.into_inner()) = Some(rx);
    // SAFETY: a plain send to the host's window; it returns once the host took the queue.
    unsafe { SendMessageW(rig.ours, WM_APP_TEST_OBSERVED_RX, None, None) };
    Observing { rig, tx }
}

fn packet(app: isize, message: u32, uid: u32, tip: &str) -> Box<payload::Packet> {
    let spec = Spec {
        message,
        hwnd: app,
        uid,
        hicon: 1,
        tip: tip.to_owned(),
        ..Spec::default()
    };
    Box::new(payload::parse(&build(&spec)).expect("a parseable call"))
}

fn picture() -> Option<Image> {
    Some(Image::new(1, 1, vec![9, 9, 9, 255]))
}

impl Observing {
    /// Queues one reported call (`stamp`: when it arrived) and has the host apply it.
    fn report(&self, stamp: u64, p: Box<payload::Packet>, explorer_held: bool) {
        self.tx
            .send(Observed::Call {
                stamp,
                packet: p,
                image: picture(),
                explorer_held,
            })
            .expect("the host's queue");
        self.apply();
    }

    fn apply(&self) {
        // SAFETY: a plain send to the host's window; it returns once the batch is applied.
        unsafe { SendMessageW(self.rig.ours, WM_APP_OBSERVED, None, None) };
    }

    fn tip(&self, uid: u32) -> Option<String> {
        crate::tray::snapshot()
            .into_iter()
            .find(|i| i.uid == uid)
            .map(|i| i.tip)
    }

    fn app(&self) -> isize {
        self.rig.app.hwnd
    }

    fn counter(&self, f: impl Fn(&Counters) -> &AtomicU32) -> u32 {
        f(self.rig.host.counters()).load(Ordering::SeqCst)
    }
}

#[test]
fn an_observed_add_and_delete_are_applied_like_direct_calls() {
    let _one = one_host();
    let o = observing("observed_add");
    o.report(next_stamp(), packet(o.app(), NIM_ADD, 1, "seen"), true);
    assert_eq!(held_uids(), [1]);
    assert_eq!(o.tip(1).as_deref(), Some("seen"));
    assert_eq!(o.counter(|c| &c.observed), 1);

    o.report(next_stamp(), packet(o.app(), NIM_MODIFY, 1, "newer"), true);
    assert_eq!(o.tip(1).as_deref(), Some("newer"));

    o.report(next_stamp(), packet(o.app(), NIM_DELETE, 1, ""), true);
    assert_eq!(
        held_uids(),
        Vec::<u32>::new(),
        "the observed delete removed it"
    );
    assert_eq!(o.counter(|c| &c.observed), 3);
}

#[test]
fn a_report_older_than_a_direct_call_of_the_same_icon_is_dropped() {
    let _one = one_host();
    let o = observing("observed_stale");
    let early = next_stamp();
    // The direct call comes after the report was made, but is handled first (the report waits for the host's thread).
    assert_eq!(o.rig.call(NIM_ADD, 2, "direct"), 1);
    o.report(early, packet(o.app(), NIM_DELETE, 2, ""), true);
    assert_eq!(
        held_uids(),
        [2],
        "the late delete did not remove the fresh icon"
    );
    assert_eq!(o.counter(|c| &c.stale_dropped), 1);
    assert_eq!(
        o.counter(|c| &c.observed),
        0,
        "dropped before it counted as applied"
    );

    o.report(next_stamp(), packet(o.app(), NIM_MODIFY, 2, "after"), true);
    assert_eq!(
        o.tip(2).as_deref(),
        Some("after"),
        "a newer report is applied"
    );
}

#[test]
fn an_unknown_icon_is_adopted_only_when_explorer_answered_non_zero_and_the_app_is_told_once() {
    let _one = one_host();
    let o = observing("observed_adopt");
    // Explorer answered 0: it holds no such icon (an update after the app's delete, say): no ghost.
    o.report(next_stamp(), packet(o.app(), NIM_MODIFY, 7, "ghost"), false);
    assert_eq!(held_uids(), Vec::<u32>::new());
    o.rig.app.settled();
    assert_eq!(app::TOLD.load(Ordering::SeqCst), 0, "nobody was told");

    // Explorer answered non-zero: it holds the icon, so it is taken as an add and its app is asked to add it again.
    o.report(
        next_stamp(),
        packet(o.app(), NIM_MODIFY, 7, "adopted"),
        true,
    );
    assert_eq!(held_uids(), [7]);
    assert_eq!(o.tip(7).as_deref(), Some("adopted"));
    o.rig.app.settled();
    assert_eq!(app::TOLD.load(Ordering::SeqCst), 1, "told once (tell_once)");

    // A second adopted icon of the same process is not told again.
    o.report(next_stamp(), packet(o.app(), NIM_MODIFY, 8, "second"), true);
    assert_eq!(held_uids(), [7, 8]);
    o.rig.app.settled();
    assert_eq!(app::TOLD.load(Ordering::SeqCst), 1, "once per process");

    // An observed set-version of an unknown icon is remembered, not adopted (it carries no picture or callback).
    o.report(next_stamp(), packet(o.app(), NIM_SETVERSION, 9, ""), true);
    assert_eq!(held_uids(), [7, 8]);
}

#[test]
fn a_payload_that_did_not_parse_is_survived_and_the_calls_after_it_are_applied() {
    let _one = one_host();
    let o = observing("observed_bad");
    o.tx.send(Observed::Bad {
        why: "short".into(),
        size: 3,
    })
    .expect("the host's queue");
    o.report(next_stamp(), packet(o.app(), NIM_ADD, 4, "after bad"), true);
    assert_eq!(held_uids(), [4]);
}

#[test]
fn a_long_queue_is_applied_in_batches_and_the_host_wakes_itself_for_the_rest() {
    let _one = one_host();
    let o = observing("observed_batch");
    // More than one batch; the test sends one `WM_APP_OBSERVED` and the host posts the next ones to itself.
    for uid in 1..=70u32 {
        o.tx.send(Observed::Call {
            stamp: next_stamp(),
            packet: packet(o.app(), NIM_ADD, uid, "bulk"),
            image: picture(),
            explorer_held: true,
        })
        .expect("the host's queue");
    }
    o.apply();
    let until = Instant::now() + Duration::from_secs(5);
    while held_uids().len() < 70 {
        assert!(
            Instant::now() < until,
            "only {} of 70 applied",
            held_uids().len()
        );
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(o.counter(|c| &c.observed), 70);
}

#[test]
fn a_batch_takes_at_most_64_and_says_when_more_may_wait() {
    for (queued, taken, full) in [
        (0usize, 0usize, false),
        (3, 3, false),
        (64, 64, true),
        (65, 64, true),
    ] {
        let (tx, rx) = sync_channel(128);
        for i in 0..queued {
            tx.send(Observed::Bad {
                why: String::new(),
                size: i,
            })
            .expect("room");
        }
        let (batch, more) = take_batch(&rx);
        assert_eq!((batch.len(), more), (taken, full), "{queued} queued");
        assert_eq!(
            rx.try_iter().count(),
            queued - taken,
            "the rest stays queued"
        );
    }
}
