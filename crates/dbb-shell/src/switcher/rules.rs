//! The small decisions of the hook thread, pure: what to do to the hook to make it match what is wanted, when a WinEvent
//! means "Windows saw an Alt+Tab we did not take", and how a raw keyboard event becomes a [`Key`].

use dbb_activate::LADDER_TAG;

use super::keys::{Key, VK_TAB};

/// `EVENT_SYSTEM_FOREGROUND`.
pub const EVENT_SYSTEM_FOREGROUND: u32 = 0x0003;
/// `EVENT_SYSTEM_SWITCHSTART`: Windows' own Alt+Tab switcher started.
pub const EVENT_SYSTEM_SWITCHSTART: u32 = 0x0014;

/// Window classes Windows' switcher has had when it takes the foreground. `XamlExplorerHostIslandWindow` is the one of
/// Windows 11 22H2 and later [U: not yet checked on build 26300: the hook thread logs the class of the foreground when
/// `EVENT_SYSTEM_SWITCHSTART` arrives, once, so the list can be corrected from a real Alt+Tab].
pub const SWITCHER_CLASSES: &[&str] = &["XamlExplorerHostIslandWindow"];

/// `LLKHF_ALTDOWN`, `LLKHF_UP` of `KBDLLHOOKSTRUCT::flags`.
const LLKHF_ALTDOWN: u32 = 0x20;
const LLKHF_UP: u32 = 0x80;

/// `LLKHF_INJECTED` of `KBDLLHOOKSTRUCT::flags`.
const LLKHF_INJECTED: u32 = 0x10;
/// `dwExtraInfo` of the keys the hook sends itself ("DBMK"): the machine skips these and only these.
pub const MASK_TAG: usize = 0x4442_4D4B;

/// Whether an event is one of our own injected keys, which the machine skips: injected, and tagged with the hook's mask
/// key tag ([`MASK_TAG`]) or the activation ladder's ([`LADDER_TAG`]: the Alt tap of dbb-shell's ladder and of the admin
/// helper's). Only those keys: another program's injected key is input like any other, even while an activation runs.
pub fn is_own_key(flags: u32, extra: usize) -> bool {
    flags & LLKHF_INJECTED != 0 && (extra == MASK_TAG || extra == LADDER_TAG)
}

/// What the thread does to its keyboard hook.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Nothing,
    Install,
    Uninstall,
    /// Remove, then install again: Windows may have taken the hook away without saying so.
    Reinstall,
}

/// The step that makes the hook as wanted. `have`: a hook handle is held. `force`: re-install even though one is held
/// (a `REINSTALL`, or Windows' switcher appeared). A forced re-install of a hook that is not wanted does nothing: the
/// removal of an unwanted hook is not undone.
pub fn plan(want: bool, have: bool, force: bool) -> Step {
    match (want, have) {
        (true, false) => Step::Install,
        (false, true) => Step::Uninstall,
        (true, true) if force => Step::Reinstall,
        _ => Step::Nothing,
    }
}

/// Whether a WinEvent shows that Windows' switcher ran while our hook was wanted: either its start event, or the
/// foreground going to a window of its class. `class`: the class of the event's window (only asked for the foreground
/// event).
pub fn winevent_reinstalls(event: u32, class: Option<&str>) -> bool {
    match event {
        EVENT_SYSTEM_SWITCHSTART => true,
        EVENT_SYSTEM_FOREGROUND => class.is_some_and(is_switcher_class),
        _ => false,
    }
}

/// Whether `class` is the window class of Windows' switcher.
pub fn is_switcher_class(class: &str) -> bool {
    SWITCHER_CLASSES.contains(&class)
}

/// The machine's input for one raw event. `mods` is `(shift, ctrl, win)`, read by the caller for a Tab press only.
pub fn key_of(vk: u32, flags: u32, time: u32, mods: (bool, bool, bool)) -> Key {
    Key {
        vk,
        up: flags & LLKHF_UP != 0,
        alt: flags & LLKHF_ALTDOWN != 0,
        shift: mods.0,
        ctrl: mods.1,
        win: mods.2,
        now: time,
        injected: false,
    }
}

/// Whether the hook needs the Shift, Ctrl and Windows key states for this event (two syscalls each: only a Tab press
/// uses them).
pub fn needs_modifiers(vk: u32, flags: u32) -> bool {
    vk == VK_TAB && flags & LLKHF_UP == 0
}

#[cfg(test)]
mod tests;
