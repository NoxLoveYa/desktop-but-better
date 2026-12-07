//! One activation, from the plan to the ladder (docs/window-switching.md 2.5): the grant, the first half of the ladder on
//! the UI thread, and the hand-off of the second half to a thread of its own when the first was refused. A window of an
//! elevated program goes to the admin helper (`apps::admin`, 2.8) instead, or after the shell's own plain call was refused
//! when the elevated window is only the one in front.

use std::{
    sync::atomic::{AtomicU64, Ordering},
    time::Instant,
};

use dbb_activate::{ladder, Report, Req, WinOs};

use super::{grant, line, plan, read_facts, tick_now, Activated, Entitlement, Plan, Way};
use crate::apps::{
    admin::{self, Elevated},
    hook::last_input_tick,
    Hwnd,
};

/// The number of the latest activation. A thread of an older one stops at its next entitlement check: a newer activation
/// (another click, the switcher's pick, a popup) has taken over, and the old one must not pull its window up behind it.
static LATEST: AtomicU64 = AtomicU64::new(0);

/// The input measured from `anchor` is still the last one (pure; `last_input` is `GetLastInputInfo`'s tick).
pub fn entitled_since(anchor: u32, last_input: Option<u32>) -> bool {
    Entitlement::Click { at: anchor }.is_last_input(last_input)
}

/// [`entitled_since`] for the system's last input now, from any thread (`GetLastInputInfo`).
fn still_entitled_at(anchor: u32) -> bool {
    entitled_since(anchor, last_input_tick())
}

/// Whether the activation numbered `mine` is still the latest of `latest`.
fn is_current(mine: u64, latest: u64) -> bool {
    mine == latest
}

/// The entitlement check of one new activation, to give to [`WinOs::entitled_while`]: true while no newer activation has
/// started and the user typed nothing since `anchor` ([`Entitlement::anchor`]).
pub fn activation_guard(anchor: u32) -> impl Fn() -> bool + Send + 'static {
    let mine = LATEST.fetch_add(1, Ordering::SeqCst) + 1;
    move || is_current(mine, LATEST.load(Ordering::SeqCst)) && still_entitled_at(anchor)
}

/// What the thread of a queued activation needs.
struct Handoff {
    who: &'static str,
    hwnd: Hwnd,
    after_click: Option<u32>,
    ui_ms: u32,
    os: WinOs,
    req: Req,
    first: Report,
}

impl Handoff {
    /// The rest of the ladder, then the activation's line.
    fn run(mut self) {
        let began = Instant::now();
        let report = ladder::finish(&mut self.os, &self.req, self.first);
        let done = Activated {
            way: report.way.into(),
            detail: report.describe(),
        };
        let ladder_ms = began.elapsed().as_millis() as u32;
        log::info!(
            "{}",
            line::activated(
                self.who,
                self.hwnd,
                &done,
                self.after_click,
                self.ui_ms,
                Some(ladder_ms)
            )
        );
    }
}

/// The ladder's request on the UI thread: the plain call, no waits, the steps beyond it only when entitled.
fn ui_req(h: Hwnd, plan: &Plan) -> Req {
    Req {
        hwnd: h,
        foreground_to: plan.foreground_to,
        plain: true,
        entitled: plan.grant,
        z_order: plan.grant,
        waits: 0,
    }
}

/// The request of the activation's own thread: the same, with the bounded waits.
fn thread_req(req: Req) -> Req {
    Req {
        waits: ladder::WAIT_TICKS,
        ..req
    }
}

/// Where the second half of the ladder runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Next {
    /// On the UI thread, with no wait: the first half took the foreground, or nothing beyond it is allowed.
    Here,
    /// On a thread of its own, with the waits.
    Thread,
}

fn next_half(took_foreground: bool, entitled: bool) -> Next {
    if took_foreground || !entitled {
        Next::Here
    } else {
        Next::Thread
    }
}

fn delegated(detail: String) -> Activated {
    Activated {
        detail,
        ..Activated::of(Way::Delegated)
    }
}

/// The part of [`start`] after the helper's turn: grant, first half, and the second half here or on its thread.
fn run_shell(
    h: Hwnd,
    plan: Plan,
    who: &'static str,
    after_click: Option<u32>,
    started: Instant,
    anchor: u32,
    party: Option<Elevated>,
) -> Activated {
    if plan.grant {
        grant(plan.foreground_to);
        if plan.foreground_to != h {
            grant(h);
        }
    }
    let req = ui_req(h, &plan);
    let mut os = WinOs::entitled_while(activation_guard(anchor));
    let first = ladder::first(&mut os, &req);
    // An elevated window only in front: our own plain call works when the process got the input, and then the helper is not
    // needed. Only a refusal is handed over (the attach and the keys cannot reach an elevated thread).
    if let (Some(party @ Elevated::Front(_)), false) = (party, first.way.took_foreground()) {
        let handed = admin::hand_over(&admin_activation(h, &plan, anchor), party);
        if let Some(detail) = handed {
            return delegated(format!("{detail}; {}", first.describe()));
        }
    }
    if next_half(first.way.took_foreground(), plan.grant) == Next::Here {
        let report = ladder::finish(&mut os, &req, first);
        return Activated {
            way: report.way.into(),
            detail: report.describe(),
        };
    }
    let detail = format!("{}; the rest runs on its thread", first.describe());
    let handoff = Handoff {
        who,
        hwnd: h,
        after_click,
        ui_ms: started.elapsed().as_millis() as u32,
        os,
        req: thread_req(req),
        first,
    };
    queue(handoff, detail)
}

fn admin_activation(h: Hwnd, plan: &Plan, anchor: u32) -> admin::Activation {
    admin::Activation {
        hwnd: h,
        grant: plan.grant,
        escalate: plan.grant,
        anchor,
    }
}

pub(super) fn start(
    h: Hwnd,
    e: Entitlement,
    who: &'static str,
    after_click: Option<u32>,
    started: Instant,
) -> Activated {
    let facts = read_facts(h, e);
    let Some(plan) = plan(&facts) else {
        let way = if facts.live.usable() {
            Way::Plain
        } else {
            Way::Failed
        };
        log::debug!("activate {h:#x}: nothing to do ({:?}): {way:?}", facts.live);
        return Activated::of(way);
    };
    let anchor = e.anchor(tick_now());
    // A window of an elevated program (Task Manager): Windows refuses every call of ours on it (UIPI), so the admin helper
    // makes them (docs/window-switching.md 2.8). Every other window, and every case where the helper cannot take it, goes on.
    let party = admin::party_of(h);
    if let Some(party @ Elevated::Target(_)) = party {
        if let Some(detail) = admin::hand_over(&admin_activation(h, &plan, anchor), party) {
            log::debug!("activate {h:#x}: {detail} ({plan:?}, {e:?})");
            return delegated(detail);
        }
    }
    run_shell(h, plan, who, after_click, started, anchor, party)
}

/// Runs the rest of the ladder on a thread of its own; `detail` is what the UI thread knows so far.
fn queue(handoff: Handoff, detail: String) -> Activated {
    match std::thread::Builder::new()
        .name("dbb-activate".into())
        .spawn(move || handoff.run())
    {
        Ok(_) => Activated {
            way: Way::Queued,
            detail,
        },
        Err(err) => {
            log::error!("activation thread: {err}");
            Activated {
                way: Way::Failed,
                detail: format!("{detail}; the thread could not start: {err}"),
            }
        }
    }
}

#[cfg(test)]
mod tests;
