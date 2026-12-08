//! The small decisions of the hook thread, pure: what to do to the hook to make it match what is wanted, when a WinEvent
//! means "Windows saw an Alt+Tab we did not take", and how a raw keyboard event becomes a [`Key`].

use dbb_activate::LADDER_TAG;
use dbb_launcher::winkey::{KeyIn, Mouse, REPLAY_TAG, SYNTH_TAG};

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
/// `dwExtraInfo` of the keys the hook sends itself ("DBMK"): the machines skip these and only these.
pub const MASK_TAG: usize = 0x4442_4D4B;

/// The tags of our own injected keys (`docs/start-launcher.md` 2.8): the mask key, the activation ladder's Alt tap, the
/// launcher's replayed type-ahead, the top bar's synthetic Win taps.
pub const OWN_TAGS: [usize; 4] = [MASK_TAG, LADDER_TAG, REPLAY_TAG, SYNTH_TAG];

/// Whether an event is one of our own injected keys, which both machines skip: injected, and tagged with one of
/// [`OWN_TAGS`]: the hook's mask key ([`MASK_TAG`]), the activation ladder's Alt tap ([`LADDER_TAG`]: dbb-shell's ladder
/// and the admin helper's), the replayed type-ahead ([`REPLAY_TAG`]) or a synthetic key of the top bar ([`SYNTH_TAG`]).
/// Only those keys: another program's injected key is input like any other, even while an activation runs.
pub fn is_own_key(flags: u32, extra: usize) -> bool {
    flags & LLKHF_INJECTED != 0 && OWN_TAGS.contains(&extra)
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

/// Whether a foreground change is Windows' own Start coming up while the launcher is active: our keyboard hook may have
/// been removed silently, so it is installed again (`start_in_front`: the foreground window is Start's host; the
/// caller asks only for the foreground event of an active launcher).
pub fn start_reinstalls(event: u32, launcher_active: bool, start_in_front: bool) -> bool {
    event == EVENT_SYSTEM_FOREGROUND && launcher_active && start_in_front
}

/// The physical key states the Win machine needs for a key down, read before the event is processed
/// (`GetAsyncKeyState(..) & 0x8000`; inside a low-level hook they are still the states before the event).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Physical {
    /// The key of this event was already down.
    pub repeat: bool,
    /// Bit 1: `VK_LWIN` down, bit 2: `VK_RWIN` down.
    pub wins_down: u8,
    pub ctrl: bool,
    pub shift: bool,
}

/// The Win machine's input for one raw event. `physical` is read by the caller for a down only: an up's are not read
/// and the machine ignores them there.
pub fn win_key_in(vk: u32, scan: u32, flags: u32, time: u32, physical: Physical) -> KeyIn {
    KeyIn {
        vk,
        scan,
        flags,
        up: flags & LLKHF_UP != 0,
        repeat: physical.repeat,
        own: false,
        alt: flags & LLKHF_ALTDOWN != 0,
        ctrl: physical.ctrl,
        shift: physical.shift,
        wins_down: physical.wins_down,
        time,
    }
}

/// Whether the hook reads the [`Physical`] states for this event: every down.
pub fn needs_physical(flags: u32) -> bool {
    flags & LLKHF_UP == 0
}

/// The scoped mouse hook's event: a button down (left, right, middle, X) or a wheel turn (vertical or horizontal).
/// Moves and button releases are not reported.
pub fn mouse_event(message: u32) -> Option<Mouse> {
    match message {
        WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN | WM_XBUTTONDOWN => Some(Mouse::Button),
        WM_MOUSEWHEEL | WM_MOUSEHWHEEL => Some(Mouse::Wheel),
        _ => None,
    }
}

const WM_LBUTTONDOWN: u32 = 0x0201;
const WM_RBUTTONDOWN: u32 = 0x0204;
const WM_MBUTTONDOWN: u32 = 0x0207;
const WM_MOUSEWHEEL: u32 = 0x020A;
const WM_XBUTTONDOWN: u32 = 0x020B;
const WM_MOUSEHWHEEL: u32 = 0x020E;

/// Whether the hook needs the Shift, Ctrl and Windows key states for this event (two syscalls each: only a Tab press
/// uses them).
pub fn needs_modifiers(vk: u32, flags: u32) -> bool {
    vk == VK_TAB && flags & LLKHF_UP == 0
}

#[cfg(test)]
mod tests;
