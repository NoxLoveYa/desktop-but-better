//! The microphone item's logic that is not drawing (`docs/audio-items.md` 5): whether the glyph shows and which one, the
//! tip's text, the names of the apps that capture, the service's start and stop with the settings, and the mute hotkey.
//!
//! The Core Audio work is `dbb_win::audio::mic` (one worker thread that blocks until the system reports a change). Here
//! [`start`] hands it the settings it reads (the ignore list, the switch kill switch) and the function that posts
//! [`crate::msgs::WM_APP_MIC`]; nothing runs in between. The orange dot is drawn by the bar from [`MicView::dot`].
//!
//! # The hotkey
//!
//! `top_bar.microphone_hotkey` (`dbb_config::hotkey::parse`) is registered with `RegisterHotKey` on the app window, with
//! `MOD_NOREPEAT`; `WM_HOTKEY` (`msgs::MIC_HOTKEY_ID`) toggles the mute as a left click does. [`sync_hotkey`] decides
//! with the pure [`hotkey_step`] and registers on the UI thread only; there is no hook and nothing runs between presses.

use std::cell::RefCell;

use dbb_config::{
    hotkey::{self, Hotkey},
    MicShow, Settings,
};
use dbb_win::audio::mic::{self, MicState, MicUser};
use dbb_win::glyph::Glyph;
use windows::Win32::{
    Foundation::HWND,
    UI::Input::KeyboardAndMouse::{
        RegisterHotKey, UnregisterHotKey, HOT_KEY_MODIFIERS, MOD_NOREPEAT,
    },
};

use crate::apps::identity;
use crate::dock::items::name_of;

/// What the bar draws of the microphone item.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MicView {
    /// `Mic`, or `MicMuted` while every target endpoint is muted.
    pub glyph: Glyph,
    /// An app that is not ignored captures now (muted or not): the orange dot.
    pub dot: bool,
}

/// The item for `state`: `None` when it is not shown. Never shown without an active capture endpoint; with
/// [`MicShow::Active`] shown while an app captures **or** the microphone is muted (a mute is never invisible); with
/// [`MicShow::Always`] whenever a capture endpoint exists.
pub fn view(show: MicShow, state: &MicState) -> Option<MicView> {
    if !state.available {
        return None;
    }
    let dot = mic::in_use(state);
    let shown = match show {
        MicShow::Active => dot || state.muted,
        MicShow::Always => true,
    };
    shown.then_some(MicView {
        glyph: if state.muted {
            Glyph::MicMuted
        } else {
            Glyph::Mic
        },
        dot,
    })
}

/// "Microphone · Muted" or "Microphone · 80 %", then " · in use by Discord, OBS Studio" while apps capture.
pub fn tip_text(muted: bool, percent: u32, apps: &[String]) -> String {
    let mut text = if muted {
        "Microphone · Muted".to_string()
    } else {
        format!("Microphone · {percent} %")
    };
    if !apps.is_empty() {
        text.push_str(" · in use by ");
        text.push_str(&apps.join(", "));
    }
    text
}

/// The tip of the item now.
pub fn tip_line(state: &MicState) -> String {
    let apps: Vec<String> = unique_users(state)
        .into_iter()
        .filter(|u| !u.ignored)
        .map(user_name)
        .collect();
    tip_text(state.muted, state.percent(), &apps)
}

/// One user per app: the same app on two endpoints is one row (`MicUser::group`). The order of the state (ignored last).
pub fn unique_users(state: &MicState) -> Vec<&MicUser> {
    let mut seen: Vec<&str> = Vec::new();
    let mut out = Vec::new();
    for u in &state.users {
        if !seen.contains(&u.group.as_str()) {
            seen.push(&u.group);
            out.push(u);
        }
    }
    out
}

/// The name of an app that captures: the name the dock would give it (the image's file name, or the AUMID's last part).
pub fn user_name(u: &MicUser) -> String {
    let image = u.image.as_deref().filter(|s| !s.trim().is_empty());
    let id = identity::resolve(u.aumid.as_deref(), image, u.pid, "");
    let name = name_of(None, Some(&id), image);
    if name.is_empty() {
        "App".to_string()
    } else {
        name
    }
}

/// Starts the service with the settings it reads first (the ignore list, the kill switch of the device switch): the ones
/// the worker reads at its start. Its changes post `WM_APP_MIC`. Harmless when it runs already.
pub fn start(settings: &Settings) {
    mic::set_ignore(settings.top_bar.microphone_ignore.clone());
    dbb_win::audio::set_switch_enabled(settings.top_bar.volume_switch);
    if let Err(e) = mic::start(crate::msgs::post_mic) {
        log::warn!("microphone: {e}");
        return;
    }
    mic::set_switch_enabled(settings.top_bar.volume_switch);
}

/// Stops the service (the setting went off, or the UI leaves).
pub fn stop() {
    mic::stop();
}

/// What a click, or the hotkey, does: mutes every target endpoint unless all are muted, then unmutes them.
pub fn toggle_muted() {
    mic::toggle_muted();
}

/// The `top_bar.microphone_ignore` list with `image` (an image name or path) added or taken out, as it is written back.
pub fn ignore_with(list: &[String], image: &str, ignore: bool) -> Vec<String> {
    let name = mic::normalise_ignore([image.to_string()]);
    let mut next = mic::normalise_ignore(list.iter().cloned());
    next.retain(|n| !name.contains(n));
    if ignore {
        next.extend(name);
    }
    next
}

// --- the hotkey -------------------------------------------------------------------------------------------------------

/// What [`sync_hotkey`] does to get from the text registered now to the text wanted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HotkeyStep {
    /// The same text is registered (or none is wanted and none is registered).
    Keep,
    /// None is wanted (or the text is bad): free the registered one.
    Release,
    /// Register this combination (after freeing the old one).
    Register(Hotkey),
}

/// The step from `registered` (the text a combination is registered for) to `wanted` (the setting). A text that is not
/// the grammar counts as none (`dbb_config` reads such a text as none already: this is the second guard).
pub fn hotkey_step(registered: Option<&str>, wanted: &str) -> HotkeyStep {
    let wanted = wanted.trim();
    let parsed = hotkey::parse(wanted);
    match (registered, parsed) {
        (Some(have), Some(_)) if have == wanted => HotkeyStep::Keep,
        (_, Some(hk)) => HotkeyStep::Register(hk),
        (Some(_), None) => HotkeyStep::Release,
        (None, None) => HotkeyStep::Keep,
    }
}

thread_local! {
    /// The text the registered combination was made from. UI thread only.
    static REGISTERED: RefCell<Option<String>> = const { RefCell::new(None) };
}

/// Brings the registration in line with the setting `wanted` ("" none) on the app window `app`: nothing happens when it
/// is the one registered. A combination another program owns is one `warn` line and no shortcut.
pub fn sync_hotkey(app: isize, wanted: &str) {
    let registered = REGISTERED.with(|r| r.borrow().clone());
    let step = hotkey_step(registered.as_deref(), wanted);
    if step == HotkeyStep::Keep {
        return;
    }
    let hwnd = Some(HWND(app as *mut _));
    if registered.is_some() {
        // SAFETY: plain call with our own window and id; freeing one that is not registered is an error value.
        let _ = unsafe { UnregisterHotKey(hwnd, crate::msgs::MIC_HOTKEY_ID) };
        REGISTERED.with(|r| *r.borrow_mut() = None);
    }
    let HotkeyStep::Register(hk) = step else {
        return;
    };
    // SAFETY: plain call with our own window, a fixed id and the parsed combination.
    let result = unsafe {
        RegisterHotKey(
            hwnd,
            crate::msgs::MIC_HOTKEY_ID,
            HOT_KEY_MODIFIERS(hk.mods) | MOD_NOREPEAT,
            hk.vk,
        )
    };
    match result {
        Ok(()) => REGISTERED.with(|r| *r.borrow_mut() = Some(wanted.trim().to_string())),
        Err(e) => log::warn!(
            "microphone: cannot register {:?} ({e}); another program may use this shortcut",
            wanted.trim()
        ),
    }
}

#[cfg(test)]
mod tests;
