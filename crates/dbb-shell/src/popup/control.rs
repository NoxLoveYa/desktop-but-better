//! The public entry points of the popup host: open, close, and the app's notifications.

use std::time::Instant;

use super::{
    backdrop,
    dispatch::{
        any_open, dispatch, foreground_now, held, is_open, pinned_previous, restore_foreground,
        take_handover,
    },
    pin::{self, Fate, Mode},
    window::wake_parked,
    CloseReason, Content, Context, Event, Host, Raw, FACTS, HOSTS, POOL,
};
use crate::glass_window::{GlassWindow, Look};

/// Opens `content` as the active popup: windows made, shown, the foreground and the mouse taken. Closes the active popup
/// that is open; pinned popups stay.
pub fn open(ctx: &Context<'_>, content: Box<dyn Content>) -> Result<(), String> {
    // First, before anything can fail: the handover is used once, by this open, whatever comes of it.
    let handover = take_handover();
    dismiss();
    // The foreground may be a pinned popup the user clicked: what to go back to is the window it took it from.
    let handover = handover.or_else(|| pinned_previous(foreground_now()));
    let result = held(|| {
        Host::build(ctx, content, handover, Mode::Active, &[]).map(|host| {
            let displaced = HOSTS.with(|h| h.borrow_mut().open_active(host));
            debug_assert!(displaced.is_none(), "dismiss left an active popup");
        })
    });
    if result.is_err() {
        // No popup will give the foreground back: do it here.
        if let Some(window) = handover {
            restore_foreground(window);
        }
    }
    result
}

/// Opens `content` already pinned: shown where it is, never activated. Nothing happens when its widget is pinned already.
/// `fullscreen`: the devices with a fullscreen app (as in [`sync_pinned`]): on one of them it starts hidden.
pub fn open_pinned(
    ctx: &Context<'_>,
    content: Box<dyn Content>,
    fullscreen: &[String],
) -> Result<(), String> {
    if let Some(id) = content.pin_id() {
        // Before any window is made.
        if HOSTS
            .try_with(|h| h.try_borrow().is_ok_and(|h| h.has_pinned(id)))
            .unwrap_or(false)
        {
            return Ok(());
        }
    }
    held(|| {
        let host = Host::build(
            ctx,
            content,
            None,
            Mode::Pinned { engaged: false },
            fullscreen,
        )?;
        if let Some(duplicate) = HOSTS.with(|h| h.borrow_mut().add_pinned(host)) {
            duplicate.close(CloseReason::Dismissed);
        }
        Ok(())
    })
}

/// Delivers `Event::Key(vk)` to the active popup, if any (pinned popups never hear it): the keys of a keyboard hook, which
/// the popup's window never receives. Not from inside a message of a popup window: post it to the app and call this from
/// there.
pub fn send_key(vk: u32) {
    if is_open() {
        dispatch(Raw::ToActive(Event::Key(vk)));
    }
}

/// Closes the active popup, if any, without a pick (a bar was clicked, another popup is asked for). Pinned popups stay.
pub fn dismiss() {
    if is_open() {
        dispatch(Raw::DismissActive);
    }
}

/// A press landed on a window of another program (the mouse hook saw it before that window took the foreground): closes
/// the active popup, and never gives the foreground back to the window the user had: the user is on their way to the
/// window they clicked, and a restore now would put the one they left (a game) back in front of it. Pinned popups stay.
pub fn dismiss_away() {
    if is_open() {
        dispatch(Raw::DismissAway);
    }
}

/// A press landed on a bar (the top bar, the dock): closes the active popup when it does not hold the mouse
/// (`Content::holds_mouse`; the launcher's panel), which would otherwise stay open under a click it never heard. `true`
/// when it did, so the bar knows its click is the one that closed the popup. A popup that holds the mouse closes by the
/// press it hears itself (its capture delivers it), so nothing happens for it. Not from inside a message of a popup window.
pub fn dismiss_unheld() -> bool {
    let closes = HOSTS
        .try_with(|h| {
            h.try_borrow().is_ok_and(|hosts| {
                pin::press_on_bar_closes(hosts.active.as_ref().map(Host::holds_mouse))
            })
        })
        .unwrap_or(false);
    if closes {
        dispatch(Raw::DismissActive);
    }
    closes
}

/// Closes the active popup when it is the one of widget `id` (a question the app asked, `display-confirm`), and never
/// another one the user opened since. Queued like [`dismiss`]: when a handler is on the stack the close waits for it,
/// and the check is made when the message is taken, not now.
pub fn dismiss_widget(id: &'static str) {
    if is_open() {
        dispatch(Raw::DismissWidget(id));
    }
}

/// Closes every popup, pinned ones too: the app ends. The pool of parked windows goes with them.
pub fn dismiss_all() {
    if any_open() {
        dispatch(Raw::Dismiss);
    }
    clear_pool();
}

/// Releases every parked window (their sources stop, on threads of their own).
fn clear_pool() {
    let gone = POOL
        .try_with(|p| {
            p.try_borrow_mut()
                .map(|mut p| p.drain())
                .unwrap_or_default()
        })
        .unwrap_or_default();
    release(gone);
}

/// Releases the parked windows that have waited out [`pool::KEEP`]. The app's deadline timer calls it (see
/// [`backdrop_deadline`]).
fn sweep_pool() {
    let now = Instant::now();
    let gone = POOL
        .try_with(|p| {
            p.try_borrow_mut()
                .map(|mut p| p.expire(now))
                .unwrap_or_default()
        })
        .unwrap_or_default();
    release(gone);
}

/// Drops windows: their mirrors stop (the capture sessions and hook threads end on a thread of their own, the windows
/// are destroyed here) and the messages that destroying sends are held until the list is whole again.
pub(super) fn release(windows: Vec<GlassWindow>) {
    if !windows.is_empty() {
        log::debug!("popup pool: {} window(s) released", windows.len());
        held(|| drop(windows));
    }
}

/// Closes the pinned popup of widget `id`, if there is one (asking for a pinned widget again closes it). `true` when
/// one was closed.
pub fn close_pinned(id: &str) -> bool {
    let host = HOSTS
        .try_with(|h| h.try_borrow_mut().ok().and_then(|mut h| h.take_pinned(id)))
        .ok()
        .flatten();
    match host {
        Some(host) => {
            held(|| host.close(CloseReason::Dismissed));
            true
        }
        None => false,
    }
}

/// The widgets that are pinned now.
pub fn pinned_ids() -> Vec<&'static str> {
    HOSTS
        .try_with(|h| {
            h.try_borrow()
                .map(|h| h.pinned.iter().filter_map(|p| p.content.pin_id()).collect())
                .unwrap_or_default()
        })
        .unwrap_or_default()
}

/// The monitors changed or a fullscreen app came or went. `present`: the devices that exist now; `fullscreen`: the ones
/// with a fullscreen app. A pinned popup on a monitor that is gone closes; one on a monitor with a fullscreen app is
/// hidden (bars drop out of topmost there, a popup would stay over the app) and comes back with it.
pub fn sync_pinned(present: &[String], fullscreen: &[String]) {
    // Held from the first borrow: hiding a window sends messages (activation, capture) that would reach `pump` while the
    // list is borrowed, and be lost; held, they wait in the queue until the borrow is over.
    held(|| {
        let gone: Vec<Host> = HOSTS
            .try_with(|h| {
                let Ok(mut hosts) = h.try_borrow_mut() else {
                    return Vec::new();
                };
                let mut gone = Vec::new();
                let mut i = 0;
                while i < hosts.pinned.len() {
                    // No device: the popup is on no monitor at all (its monitor was removed).
                    let host = &mut hosts.pinned[i];
                    let device = host.device();
                    let closes_hidden = host.content.closes_when_hidden();
                    match pin::fate(device.as_deref(), present, fullscreen, closes_hidden) {
                        Fate::Keep { hidden } => {
                            host.set_hidden(hidden);
                            i += 1;
                        }
                        Fate::Close => gone.push(hosts.pinned.remove(i)),
                    }
                }
                gone
            })
            .unwrap_or_default();
        for host in gone {
            host.close(CloseReason::Dismissed);
        }
    });
}

/// Tells the open popups, if any, that the system time or time zone changed. Not from inside the message that reports it
/// (the sender may be waiting): post it to the app and call this from there.
pub fn time_changed() {
    if any_open() {
        dispatch(Raw::TimeChanged);
    }
}

/// Tells the open popups, if any, that what they show changed outside them (the volume, from the audio worker's message).
pub fn content_changed() {
    if any_open() {
        dispatch(Raw::External);
    }
}

/// The look the open popups, if any, are drawn with changed (a system setting, the scheme their dock follows from the
/// backdrop). Drawn again only when it differs from the one in use.
pub fn set_look(look: Look) {
    if any_open() {
        dispatch(Raw::Look(look));
    }
}

/// The "list in use" warning of [`drop_gpu`] was logged and the list has not been free since.
static BUSY_LOGGED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// The GPU device was lost: every popup window, open or parked, lets go of it (renders, sources) so that the new device
/// can be made. The open popups keep their windows and draw again when the new device is there; the pool of parked
/// windows is released (a popup that opens later makes new ones). Called from the app's `WM_APP_SYSTEM` handler.
/// `false` when the list of popups was in use (their GPU side stays for now): the caller asks again shortly.
pub fn drop_gpu() -> bool {
    let busy = HOSTS
        .try_with(|h| match h.try_borrow_mut() {
            Ok(mut hosts) => {
                let hosts = &mut *hosts;
                for host in hosts.active.iter_mut().chain(hosts.pinned.iter_mut()) {
                    for window in &mut host.windows {
                        window.drop_gpu();
                    }
                }
                false
            }
            Err(_) => true,
        })
        .unwrap_or(false);
    // Once per loss: the retries run until the list is free, and a pass that finds it free ends the streak.
    if !busy {
        BUSY_LOGGED.store(false, std::sync::atomic::Ordering::Relaxed);
    } else if !BUSY_LOGGED.swap(true, std::sync::atomic::Ordering::Relaxed) {
        log::warn!(
            "popups: the list is in use; their GPU side is dropped at the next replacement check"
        );
    }
    clear_pool();
    !busy
}

/// The GPU became ready (or the wait for it was given up): open popups that were drawn without their overlay draw it
/// now. Called from the app's `WM_APP_SYSTEM` handler, not from a window procedure.
pub fn redraw() {
    if any_open() {
        dispatch(Raw::Redraw);
    }
}

/// The facts refraction depends on (the setting, the environment, the monitors, the fullscreen apps, the bars' windows).
/// Remembered for the popups that open later; the open ones follow at once (a source starts, pauses or stops). Called by
/// the app wherever it tells the bars (`App::sync_refraction`). The same facts again change nothing.
pub fn set_backdrop_facts(facts: backdrop::Facts) {
    // `Some(keeps_pool)` when the facts changed.
    let changed = FACTS
        .try_with(|f| {
            let mut f = f.borrow_mut();
            if *f == facts {
                return None;
            }
            let keeps_pool = f.keeps_pool(&facts);
            *f = facts;
            Some(keeps_pool)
        })
        .unwrap_or(None);
    let Some(keeps_pool) = changed else { return };
    if !keeps_pool {
        clear_pool();
    }
    if any_open() {
        dispatch(Raw::Facts);
    }
}

/// A refraction source of a popup has a frame (or its capture closed): the popup windows take the frame of their own
/// source. Called from the app's backdrop wake-up, for every source of the process.
pub fn on_backdrop_wake() {
    wake_parked();
    if any_open() {
        dispatch(Raw::Backdrop);
    }
}

/// The deadline timer fired: a capped frame, a first-frame wait or a fade step of a popup window is due.
pub fn on_backdrop_deadline() {
    sweep_pool();
    if any_open() {
        dispatch(Raw::BackdropDeadline);
    }
}

/// The earliest instant a popup window needs the thread for its refraction (see `GlassWindow::backdrop_deadline`), or
/// the pool needs it to release a parked window; `None` while nothing waits, which is always so without an open popup
/// and a parked window.
pub fn backdrop_deadline() -> Option<Instant> {
    let open = HOSTS
        .try_with(|h| {
            let hosts = h.try_borrow().ok()?;
            hosts
                .active
                .iter()
                .chain(hosts.pinned.iter())
                .filter_map(Host::backdrop_deadline)
                .min()
        })
        .ok()
        .flatten();
    let parked = POOL
        .try_with(|p| p.try_borrow().ok().and_then(|p| p.deadline()))
        .ok()
        .flatten();
    [open, parked].into_iter().flatten().min()
}

/// A retry trigger (unlock, display change): a popup whose source failed starts it again.
pub fn retry_refraction() {
    if any_open() {
        dispatch(Raw::Retry);
    }
}
