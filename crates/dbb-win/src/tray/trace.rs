//! What the host writes to the log about the calls it receives, so that one click of the owner shows what each app asks for.
//! Pure: the text of a call and the rate limit that keeps a chatty app from filling the log.

use std::collections::HashMap;

use super::payload::{flag_names, nim_name, Packet, NIM_MODIFY};
use super::rect::{Op, Request};

/// A token bucket on a millisecond clock: `burst` lines at once, then one more every `refill_ms`.
#[derive(Clone, Copy, Debug)]
struct Bucket {
    burst: u32,
    refill_ms: u64,
    tokens: u32,
    last_ms: u64,
}

impl Bucket {
    fn new(burst: u32, refill_ms: u64, now_ms: u64) -> Self {
        Self {
            burst,
            refill_ms,
            tokens: burst,
            last_ms: now_ms,
        }
    }

    fn allow(&mut self, now_ms: u64) -> bool {
        let gained = now_ms.saturating_sub(self.last_ms) / self.refill_ms;
        if gained > 0 {
            self.tokens = (u64::from(self.tokens) + gained).min(u64::from(self.burst)) as u32;
            self.last_ms += gained * self.refill_ms;
        }
        match self.tokens.checked_sub(1) {
            Some(t) => {
                self.tokens = t;
                true
            }
            None => false,
        }
    }
}

/// How often a call happens, as far as the log is concerned.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// An icon came, went, got a version, a focus, or a rectangle was asked: a few per app, always worth a line.
    Structural,
    /// A `NIM_MODIFY` (a tip or a picture changes as often as the app likes) and the messages nobody understands.
    Chatter,
}

impl Kind {
    /// The kind of a `Shell_NotifyIcon` call.
    pub fn of_message(message: u32) -> Self {
        if message == NIM_MODIFY {
            Self::Chatter
        } else {
            Self::Structural
        }
    }
}

/// Programs tracked at most; the others share one entry.
const MAX_SENDERS: usize = 64;
/// The key the programs beyond [`MAX_SENDERS`] share (and the senders we cannot name).
const OTHERS: u32 = u32::MAX;

/// A sender that has not called for this long is forgotten (its buckets would be full again anyway), so the table does not
/// fill with processes that ended.
const IDLE_MS: u64 = 5 * 60_000;
/// The idle senders are looked for at most this often (one pass over [`MAX_SENDERS`] entries).
const SWEEP_EVERY_MS: u64 = 60_000;

/// One sending process: its two buckets and when it last called.
#[derive(Clone, Copy, Debug)]
struct Sender {
    structural: Bucket,
    chatter: Bucket,
    last_ms: u64,
}

/// The rate limit of the call log, per sending process: structural calls 24 at once and one more every 2 s, chatter 3 at
/// once and one more every 30 s. A sender idle for [`IDLE_MS`] is dropped.
#[derive(Debug, Default)]
pub struct CallLog {
    senders: HashMap<u32, Sender>,
    last_sweep_ms: u64,
}

impl CallLog {
    /// Whether a call of `kind` from process `pid` (0: unknown) gets a line at `now_ms`.
    pub fn allow(&mut self, pid: u32, kind: Kind, now_ms: u64) -> bool {
        self.sweep(now_ms);
        let key = if pid == 0
            || (!self.senders.contains_key(&pid) && self.senders.len() >= MAX_SENDERS)
        {
            OTHERS
        } else {
            pid
        };
        let sender = self.senders.entry(key).or_insert_with(|| Sender {
            structural: Bucket::new(24, 2_000, now_ms),
            chatter: Bucket::new(3, 30_000, now_ms),
            last_ms: now_ms,
        });
        sender.last_ms = now_ms;
        match kind {
            Kind::Structural => sender.structural.allow(now_ms),
            Kind::Chatter => sender.chatter.allow(now_ms),
        }
    }

    /// Drops the senders idle for [`IDLE_MS`] (at most once per [`SWEEP_EVERY_MS`]).
    fn sweep(&mut self, now_ms: u64) {
        if now_ms.saturating_sub(self.last_sweep_ms) < SWEEP_EVERY_MS {
            return;
        }
        self.last_sweep_ms = now_ms;
        self.senders
            .retain(|_, s| now_ms.saturating_sub(s.last_ms) <= IDLE_MS);
    }
}

fn guid_text(g: &[u8; 16]) -> String {
    if *g == [0; 16] {
        "-".into()
    } else {
        g.iter().map(|b| format!("{b:02x}")).collect()
    }
}

/// One `Shell_NotifyIcon` call for the log: what the app sent, as parsed. `tip` is left out (it can hold a user's text).
pub fn describe_packet(p: &Packet) -> String {
    let n = &p.nid;
    format!(
        "{} {} {} cb {} hwnd {:#x} uid {} flags {} callback {:#x} state {:#x}/{:#x} u {} guid {}{}",
        nim_name(p.message),
        n.layout,
        n.tier,
        n.cb_size,
        n.hwnd,
        n.uid,
        flag_names(n.flags),
        n.callback_msg,
        n.state,
        n.state_mask,
        n.version_or_timeout,
        n.guid.as_ref().map_or_else(|| "-".into(), guid_text),
        if p.ambiguous { " (layout guessed)" } else { "" },
    )
}

/// One `Shell_NotifyIconGetRect` call for the log.
pub fn describe_request(r: &Request) -> String {
    format!(
        "GetRect {} hwnd {:#x} uid {} guid {}",
        match r.op {
            Op::Position => "position",
            Op::Size => "size",
        },
        r.hwnd,
        r.uid,
        guid_text(&r.guid)
    )
}

/// The reply to a `GetRect` call for the log: the two signed lanes of the low 32 bits (`x, y` for the position, `w, h` for
/// the size), or `0 (unknown icon)`.
pub fn describe_reply(reply: isize) -> String {
    if reply == 0 {
        return "0 (unknown icon)".into();
    }
    let low = reply as u32;
    format!("({}, {})", low as u16 as i16, (low >> 16) as u16 as i16)
}

#[cfg(test)]
mod tests;
