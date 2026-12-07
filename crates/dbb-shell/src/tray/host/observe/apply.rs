//! The host's side of a call explorer received: the same path as a call that reached our window, without a forward and
//! without a reply (explorer has the call already, and the app got its answer from explorer).

use dbb_win::tray::payload::Packet;
use dbb_win::tray::table::{key_of, Outcome};

use crate::tray::host::forward::{calls, handle_packet_with, note_parse_error, settled, tell_once};
use crate::tray::host::{bump, pid_of, with_state};
use crate::tray::model::Image;

/// Most reports applied in one turn of the host's loop: the messages of the apps wait behind them, so a flood is spread.
const MAX_BATCH: usize = 64;

/// What the observer hands to the host.
pub enum Observed {
    /// A parsed call, with the picture it carries (read while its sender waited) and its stamp ([`super::stamps`]).
    Call {
        stamp: u64,
        packet: Box<Packet>,
        image: Option<Image>,
    },
    /// A payload that did not parse.
    Bad { why: String, size: usize },
}

/// `WM_APP_OBSERVED`: applies what the observer queued, a batch at a time (the rest is announced again).
pub fn on_observed() {
    super::disarm_wake();
    let batch: Vec<Observed> = with_state(|s| {
        s.observed_rx
            .as_ref()
            .map(|rx| rx.try_iter().take(MAX_BATCH).collect())
    })
    .flatten()
    .unwrap_or_default();
    let full = batch.len() == MAX_BATCH;
    for o in batch {
        match o {
            Observed::Call {
                stamp,
                packet,
                image,
            } => apply_call(stamp, &packet, image),
            Observed::Bad { why, size } => note_parse_error(&why, size),
        }
    }
    if full {
        super::wake();
    }
}

/// One reported call: dropped when a call of the same icon reached us after it, else applied like a direct one. An update of
/// an icon we do not hold that carries enough to show it is taken as an add: explorer is handling that very call, so it
/// holds the icon (the deleted-keys block of the table still keeps a late update of a deleted icon out).
fn apply_call(stamp: u64, p: &Packet, image: Option<Image>) {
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
    if outcome == Outcome::Adoptable {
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
