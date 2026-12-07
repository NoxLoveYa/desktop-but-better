//! The host's side of a call explorer received: the same path as a call that reached our window, without a forward and
//! without a reply (explorer has the call already, and the app got its answer from explorer).

use std::sync::mpsc::Receiver;

use dbb_win::tray::payload::Packet;
use dbb_win::tray::table::{key_of, Outcome};

use crate::tray::host::forward::{calls, handle_packet_with, note_parse_error, settled, tell_once};
use crate::tray::host::{bump, pid_of, with_state};
use crate::tray::model::Image;

/// Most reports applied in one turn of the host's loop: the messages of the apps wait behind them, so a flood is spread.
const MAX_BATCH: usize = 64;

/// What the observer hands to the host.
pub enum Observed {
    /// A parsed call, with the picture it carries (read while its sender waited), its stamp ([`super::stamps`]) and
    /// whether explorer **answered it non-zero** (took it: the hook reports the call after explorer handled it).
    Call {
        stamp: u64,
        packet: Box<Packet>,
        image: Option<Image>,
        explorer_held: bool,
    },
    /// A payload that did not parse.
    Bad { why: String, size: usize },
}

/// Takes at most [`MAX_BATCH`] reports off the queue: the batch, and whether it is full (more may wait: announce again).
pub fn take_batch(rx: &Receiver<Observed>) -> (Vec<Observed>, bool) {
    let batch: Vec<Observed> = rx.try_iter().take(MAX_BATCH).collect();
    let full = batch.len() == MAX_BATCH;
    (batch, full)
}

/// `WM_APP_OBSERVED`: applies what the observer queued, a batch at a time (the rest is announced again).
pub fn on_observed() {
    super::disarm_wake();
    let (batch, full) = with_state(|s| s.observed_rx.as_ref().map(take_batch))
        .flatten()
        .unwrap_or_default();
    for o in batch {
        match o {
            Observed::Call {
                stamp,
                packet,
                image,
                explorer_held,
            } => apply_call(stamp, &packet, image, explorer_held),
            Observed::Bad { why, size } => note_parse_error(&why, size),
        }
    }
    if full {
        super::wake();
    }
}

/// One reported call: dropped when a call of the same icon reached us after it, else applied like a direct one. An update of
/// an icon we do not hold that carries enough to show it is taken as an add **only when explorer answered the call
/// non-zero** (`explorer_held`: it holds the icon, as for a forwarded call, `forward::adopt_after_forward`); the hook reports
/// a call after explorer handled it, so the answer is known. The deleted-keys block of the table still keeps a late update
/// of a deleted icon out.
fn apply_call(stamp: u64, p: &Packet, image: Option<Image>, explorer_held: bool) {
    let key = key_of(&p.nid);
    if with_state(|s| s.stamps.is_stale(&key, stamp)) == Some(true) {
        bump(|c| &c.stale_dropped);
        log::debug!(
            "tray observer: call {stamp} for hwnd {:#x} uid {} is older than a call that reached us; dropped",
            p.nid.hwnd,
            p.nid.uid
        );
        return;
    }
    bump(|c| &c.observed);
    let image = image.and_then(|img| with_state(|s| s.cache.intern(img)));
    let pid = pid_of(p.nid.hwnd);
    let (_, mut outcome) = handle_packet_with(p, image.clone());
    if outcome == Outcome::Adoptable && explorer_held {
        let applied = crate::tray::adopt(p, image, pid);
        settled(pid, &applied);
        outcome = applied.outcome;
        if outcome == Outcome::Added {
            // At version 0: the process adds its icon again, to us, and sets its version.
            tell_once(pid, p.nid.hwnd);
        }
    }
    calls::log_observed(pid, p, outcome);
}
