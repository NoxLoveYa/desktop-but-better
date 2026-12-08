//! The launcher's half of the hook thread (`docs/start-launcher.md` 2.2 to 2.9): the Win key machine for each key event
//! the switcher's procedure reads, the posts to the app, the one-shot type-ahead timer and the replay of held keys.
//! Everything that is not a Windows call is in [`WinState`] and the pure helpers; this file is the glue.
//!
//! In the procedure nothing allocates, locks, logs or waits: a key costs the machine, at most one `PostMessageW`, the
//! `SendInput` call of the mask or of the replaced Win up (plus one that releases a lone key down, when the system took
//! only that), the one of the replay, and thread messages to itself. Whatever needs a log line or a hook (the scoped mouse
//! hook, the timer, the count of lost keys) goes through thread messages the loop handles.

use std::cell::{Cell, RefCell};
use std::ffi::c_void;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use dbb_launcher::winkey::{Cmd, MouseHook, Verdict, TYPEAHEAD_MS};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::WindowsAndMessaging::{KillTimer, PostMessageW, SetTimer};

use super::cmd::encode;
use super::decide::Part;
use super::keyio::{read_physical, send_counted, send_inputs};
use super::replay::{Batch, Held};
use super::ui::{
    front_fullscreen, launcher_active, launcher_facts, launcher_in_fullscreen, press_masked,
    set_press_masked, COUNTERS, LAST_OPEN,
};
use super::winmask::{self, WinKey};
use super::winstate::{Stepped, TimerAct, WinState};
use super::{mouse, post_thread, MSG_ARM_MOUSE, MSG_DISARM_MOUSE, MSG_LOST};
use crate::switcher::rules::{needs_physical, win_key_in, Physical};
use crate::switcher::WM_APP_LAUNCHER;

thread_local! {
    /// The machine and its buffer: only this thread's procedure and loop touch them. Borrowed for one call at a time, never
    /// across a `SendInput` or a post, so a re-entrant event finds it free (and passes if it does not).
    static STATE: RefCell<WinState> = const { RefCell::new(WinState::new(0)) };
    /// The id of the one-shot type-ahead timer (0: none).
    static TIMER: Cell<usize> = const { Cell::new(0) };
}

/// Runs `f` on the state; `None` when it is borrowed (a re-entrant event) or the thread's locals are gone (the end).
pub(super) fn with_state<R>(f: impl FnOnce(&mut WinState) -> R) -> Option<R> {
    STATE
        .try_with(|s| s.try_borrow_mut().ok().map(|mut s| f(&mut s)))
        .ok()
        .flatten()
}

/// A fresh machine for a thread that starts: its numbers continue above the last open any earlier thread produced.
pub(super) fn reset() {
    with_state(|s| *s = WinState::new(LAST_OPEN.load(Ordering::Acquire)));
    // Reads `DBB_WIN_MASK` and logs the strategy now, so the procedure never reads the environment.
    winmask::strategy();
}

/// Runs the Win machine for one raw event and does what its verdict says (post, mask request, timer, mouse hook, replay).
/// A launcher that is not active, and was never, costs nothing: no machine, no syscall.
pub(super) fn key_part(app: isize, vk: u32, scan: u32, flags: u32, time: u32) -> Part {
    let active = launcher_active();
    let stepped = with_state(|s| {
        if !s.runs(active) {
            return None;
        }
        // Before the event is processed, and only for a down: an up's are not read.
        let physical = if needs_physical(flags) {
            read_physical(vk)
        } else {
            Physical::default()
        };
        Some(s.key(
            win_key_in(vk, scan, flags, time, physical),
            launcher_facts(),
        ))
    })
    .flatten();
    stepped.map_or_else(Part::default, |st| {
        carry_out(app, WinKey { vk, scan, flags }, time, st)
    })
}

/// Sends what the strategy (`winmask`) wants for this Win event (`winmask::send_win_mask`). `true`: the real up was
/// replaced (all three injected events were taken) and the caller swallows it. When the system takes less, or the
/// launcher is not in charge any more at the up, nothing is swallowed and the real up passes: no Win key is left down.
fn send_win_mask(key: WinKey, v: Verdict) -> bool {
    let sent = winmask::send_win_mask(
        winmask::strategy(),
        key,
        v,
        press_masked(),
        up_allowed,
        send_counted,
    );
    set_press_masked(sent.press_masked);
    sent.swallow
}

/// The launcher may replace a Win up: it is still active (the machine saw the down, but the launcher may have been
/// turned off or a fullscreen app may have come up since), and over a fullscreen app only with `launcher.in_fullscreen`.
fn up_allowed() -> bool {
    launcher_active() && (!front_fullscreen() || launcher_in_fullscreen())
}
/// What the verdict asks of the thread, in the order the spec gives: the mask key (before the post, so the UI's line of
/// an open reads the final state), the post and its result, the timer, the mouse hook, the type-ahead. `event` is the
/// raw key and `tick` its time. The machine never swallows a Win key; only a replaced Win up is swallowed, here.
fn carry_out(app: isize, key: WinKey, tick: u32, st: Stepped) -> Part {
    let v = st.verdict;
    let replaced = send_win_mask(key, v);
    if let Some(cmd) = v.post {
        if let Cmd::Open { seq, .. } = cmd {
            LAST_OPEN.store(seq, Ordering::Release);
        }
        let ok = post(app, cmd, tick);
        if matches!(cmd, Cmd::Open { .. }) {
            with_state(|s| s.posted(ok));
        }
    }
    sync_timer();
    match v.mouse {
        MouseHook::Arm => post_self(MSG_ARM_MOUSE, 0),
        MouseHook::Disarm => post_self(MSG_DISARM_MOUSE, 0),
        MouseHook::Keep => {}
    }
    send_held(st.held, false);
    Part {
        swallow: v.swallow || replaced,
        mask: false, // sent above, with the strategy's key
    }
}

fn post(app: isize, cmd: Cmd, tick: u32) -> bool {
    let (w, l) = encode(cmd, tick);
    // SAFETY: a plain call; a window that is gone makes it fail.
    let ok = unsafe {
        PostMessageW(
            Some(HWND(app as *mut c_void)),
            WM_APP_LAUNCHER,
            WPARAM(w),
            LPARAM(l),
        )
    }
    .is_ok();
    let counter = if ok {
        &COUNTERS.launcher_posts
    } else {
        &COUNTERS.launcher_post_failures
    };
    counter.fetch_add(1, Ordering::Relaxed);
    ok
}

/// A thread message to this thread (its loop runs it after the procedure returns).
pub(super) fn post_self(msg: u32, wparam: usize) {
    // SAFETY: a plain call.
    post_thread(unsafe { GetCurrentThreadId() }, msg, wparam);
}

/// Whether a replay is dropped (`docs/start-launcher.md` 2.7). `fullscreen`: a fullscreen app is in front.
/// `giving_back`: the launcher lets go of the keyboard (it went inactive or the hook goes), so the keys would land in
/// whatever is in front: over a fullscreen app they are dropped, `launcher.in_fullscreen` or not. Any other replay (the
/// panel took the foreground, or the type-ahead timer ran out) belongs to a Win machine that is active, so over a
/// fullscreen app it only happens with `launcher_in_fullscreen`, and then the keys are the user's own and go to the
/// panel; they are not dropped.
fn replay_drops(fullscreen: bool, giving_back: bool, launcher_in_fullscreen: bool) -> bool {
    fullscreen && (giving_back || !launcher_in_fullscreen)
}

/// What a replay is when it is `drop`ped or not: the batch to send, and the events lost already. A dropped batch's
/// events are lost.
fn plan_replay(held: Held, drop: bool) -> (Option<Batch>, usize) {
    match held.replay {
        Some(batch) if drop => (None, held.lost + batch.inputs().len()),
        replay => (replay, held.lost),
    }
}

/// Replays the held keys with one `SendInput` (unless [`replay_drops`]) and counts what was lost (the loop logs it).
/// `giving_back`: see [`replay_drops`].
fn send_held(held: Held, giving_back: bool) {
    let drop = replay_drops(front_fullscreen(), giving_back, launcher_in_fullscreen());
    let (replay, mut lost) = plan_replay(held, drop);
    if let Some(batch) = replay {
        let sent = send_inputs(batch.inputs()) as usize;
        COUNTERS.replayed.fetch_add(sent as u32, Ordering::Relaxed);
        lost += batch.inputs().len().saturating_sub(sent);
    }
    if lost > 0 {
        COUNTERS.lost.fetch_add(lost as u32, Ordering::Relaxed);
        post_self(MSG_LOST, lost);
    }
}

/// Keeps the one-shot 600 ms timer exactly while the machine holds keys.
fn sync_timer() {
    match with_state(|s| s.timer_act()).unwrap_or(TimerAct::Nothing) {
        TimerAct::Nothing => {}
        TimerAct::Start => {
            // SAFETY: a thread timer without a window or a callback: its `WM_TIMER` comes to this thread's loop.
            let id = unsafe { SetTimer(None, 0, TYPEAHEAD_MS, None) };
            TIMER.set(id);
            with_state(|s| s.set_timer(id != 0));
        }
        TimerAct::Stop => {
            kill_timer();
            with_state(|s| s.set_timer(false));
        }
    }
}

fn kill_timer() {
    let id = TIMER.try_with(|t| t.replace(0)).unwrap_or(0);
    if id != 0 {
        // SAFETY: the id came from `SetTimer` on this thread; failing (already gone) is harmless.
        let _ = unsafe { KillTimer(None, id) };
    }
}

// --- the thread's loop -------------------------------------------------------------------------------------------------

/// `WM_TIMER` of the thread timer `id`: replay what is held.
pub(super) fn on_timer(id: usize) {
    if id == 0 || TIMER.get() != id {
        return;
    }
    let held = with_state(|s| s.on_timer()).unwrap_or_default();
    sync_timer();
    send_held(held, false);
}

/// The UI's `FLUSH` for open number `seq`.
pub(super) fn on_flush(seq: u32) {
    COUNTERS.flushes.fetch_add(1, Ordering::Relaxed);
    let held = with_state(|s| s.on_flush(seq)).unwrap_or_default();
    sync_timer();
    send_held(held, false);
}

/// The launcher's `active` changed: one that went inactive gives back what it holds.
pub(super) fn on_sync() {
    if !launcher_active() && with_state(|s| s.runs(false)).unwrap_or(false) {
        give_back();
    }
}

/// The launcher gives the keyboard back (inactive, or the hook goes): the held keys are replayed, the timer and the
/// scoped mouse hook go, the machine starts over. Over a fullscreen app [`send_held`] drops the held keys, with
/// `launcher.in_fullscreen` too: nothing is injected into a game by a launcher that stands down (`docs/start-launcher.md`
/// 2.7).
pub(super) fn give_back() {
    let held = with_state(|s| s.give_back(LAST_OPEN.load(Ordering::Acquire))).unwrap_or_default();
    kill_timer();
    mouse::remove();
    send_held(held, true);
}

/// Keys the machine had held and could not replay (a refused `SendInput`, a full buffer, a fullscreen app in front): at
/// most one line a minute, off the procedure. What a line leaves out is in the `lost` total of the line the thread logs
/// when it ends.
pub(super) fn on_lost(count: usize) {
    let now = Instant::now();
    if let Some(n) = LOST_LOG.with(|l| l.borrow_mut().note(count, now)) {
        log::info!(
            "launcher: {n} typed key event(s) were not replayed (dropped or refused by SendInput)"
        );
    }
}

/// The least time between two `lost` lines.
const LOST_LOG_EVERY: Duration = Duration::from_secs(60);

/// Lost events not yet logged, and when the last line was.
#[derive(Default)]
struct LostLog {
    pending: usize,
    last: Option<Instant>,
}

impl LostLog {
    /// `count` more events were lost at `now`. `Some(n)`: log `n` (all that is pending) now.
    fn note(&mut self, count: usize, now: Instant) -> Option<usize> {
        self.pending += count;
        let due = self
            .last
            .is_none_or(|t| now.saturating_duration_since(t) >= LOST_LOG_EVERY);
        if !due || self.pending == 0 {
            return None;
        }
        self.last = Some(now);
        Some(std::mem::take(&mut self.pending))
    }
}

thread_local! {
    static LOST_LOG: RefCell<LostLog> = const { RefCell::new(LostLog { pending: 0, last: None }) };
}

#[cfg(test)]
mod tests;
