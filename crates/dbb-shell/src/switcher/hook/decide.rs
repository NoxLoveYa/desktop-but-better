//! What the hook procedure does with the machine's verdict once the post to the UI was tried: pure, so the wiring of
//! `on_key` is tested without a hook (`docs/window-switching.md` 3.3).

use crate::switcher::keys::{Cmd, Verdict};

/// What one machine asks of the procedure for the event: swallow it, send the mask key after it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Part {
    pub swallow: bool,
    pub mask: bool,
}

/// The procedure's order for one event (`docs/start-launcher.md` 2.8): an own tagged key passes both machines (neither
/// closure runs); otherwise the Win machine's `win` runs first and the switcher's `switcher` second (only when
/// `switcher_runs`: the hook may be held by the launcher alone); either swallowing swallows, either asking for the mask
/// key sends it once. The second machine still sees an event the first swallowed.
pub(super) fn run_in_order(
    own: bool,
    win: impl FnOnce() -> Part,
    switcher_runs: bool,
    switcher: impl FnOnce() -> Part,
) -> Part {
    if own {
        return Part::default();
    }
    let first = win();
    let second = if switcher_runs {
        switcher()
    } else {
        Part::default()
    };
    Part {
        swallow: first.swallow || second.swallow,
        mask: first.mask || second.mask,
    }
}

/// What the procedure carries out for one event.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Outcome {
    /// Return 1: the event goes no further.
    pub swallow: bool,
    /// The UI could not be told of the session: the machine goes back to idle and the event is Windows'.
    pub reset: bool,
    /// Send the menu mask key now (after the machine is stored).
    pub mask: bool,
}

/// `post_ok`: whether the post `verdict` asked for went through (`None`: it asked for none). `front_fullscreen`: the front
/// window is a fullscreen app, where nothing is injected unless `keys_in_fullscreen` (`switcher.in_fullscreen`, the
/// owner's opt-in: the game's anti-cheat then sees the key; `docs/window-switching.md` 3.3, "Games and anti-cheat").
/// An `Open` that could not be posted is not swallowed, so Windows opens its own switcher, and gets no mask key; the
/// mask key follows only a swallowed Tab.
pub(super) fn settle(
    verdict: Verdict,
    post_ok: Option<bool>,
    front_fullscreen: bool,
    keys_in_fullscreen: bool,
) -> Outcome {
    let open_failed = post_ok == Some(false)
        && verdict
            .post
            .is_some_and(|p| matches!(p.cmd, Cmd::Open { .. }));
    let swallow = verdict.swallow && !open_failed;
    Outcome {
        swallow,
        reset: open_failed,
        mask: swallow && verdict.mask && (!front_fullscreen || keys_in_fullscreen),
    }
}

#[cfg(test)]
mod tests;
