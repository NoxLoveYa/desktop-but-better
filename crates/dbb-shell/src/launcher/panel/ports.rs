//! What the panel asks of the system, as plain function pointers, so its decisions run in tests without a window, a
//! keyboard or a clipboard.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use windows::Win32::UI::{
    Input::KeyboardAndMouse::{
        GetDoubleClickTime, GetKeyState, VK_CONTROL, VK_LBUTTON, VK_MBUTTON, VK_MENU, VK_RBUTTON,
    },
    WindowsAndMessaging::{
        GetCaretBlinkTime, GetMessageExtraInfo, SystemParametersInfoW, SPI_GETCLIENTAREAANIMATION,
        SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS,
    },
};

use dbb_launcher::winkey::REPLAY_TAG;
use dbb_win::backdrop::Rect;

use crate::apps::focus::{self, Entitlement, Way};
use crate::launcher::WM_APP_LAUNCHER_DATA;

/// The caret blink time Windows reports for "never blink" (`INFINITE`).
const BLINK_INFINITE: u32 = u32::MAX;
/// The longest clipboard text the field takes (the field's own limit).
const PASTE_CHARS: usize = 256;

/// The slot a paste worker leaves its text in; the UI thread takes it when the app syncs the panel. Each open of the panel
/// has a slot of its own (`link::baseline`): a worker that outlives its open fills a slot nobody reads.
pub(super) type PasteSlot = Arc<Paste>;

/// One open's paste: the text a worker left, and whether a worker is on its way.
#[derive(Default)]
pub(super) struct Paste {
    text: Mutex<Option<String>>,
    reading: AtomicBool,
}

impl Paste {
    /// A worker is to start. `false`: one is on its way already (a held Ctrl+V starts no more threads).
    pub(super) fn begin(&self) -> bool {
        !self.reading.swap(true, Ordering::AcqRel)
    }

    /// The worker is done, with `text` (`None`: the clipboard has no text, and what waits stays).
    pub(super) fn finish(&self, text: Option<String>) {
        if let (Some(text), Ok(mut slot)) = (text, self.text.lock()) {
            *slot = Some(text);
        }
        self.reading.store(false, Ordering::Release);
    }

    pub(super) fn take(&self) -> Option<String> {
        self.text.lock().ok()?.take()
    }

    pub(super) fn has_text(&self) -> bool {
        self.text.lock().is_ok_and(|t| t.is_some())
    }
}

/// Held by a paste worker: when the worker ends, panicking or not, no worker is on its way any more, so a later Ctrl+V
/// starts a new one.
pub(super) struct Worker(pub(super) PasteSlot);

impl Drop for Worker {
    fn drop(&mut self) {
        self.0.finish(None);
    }
}

/// Ctrl counts only without Alt: AltGr reports Ctrl and Alt down together, and Ctrl+Alt+V is not a paste.
pub(super) fn ctrl_without_alt(ctrl: bool, alt: bool) -> bool {
    ctrl && !alt
}

fn key_down(vk: i32) -> bool {
    // SAFETY: a plain call.
    unsafe { GetKeyState(vk) < 0 }
}

pub(super) struct Ports {
    /// Milliseconds since the panel opened (the session's clock).
    pub now_ms: Box<dyn Fn() -> u64>,
    /// `GetDoubleClickTime()`, asked at every open.
    pub double_click_ms: fn() -> u32,
    /// `GetCaretBlinkTime()`: `None` when the caret does not blink.
    pub caret_blink_ms: fn() -> Option<u32>,
    pub ctrl_down: fn() -> bool,
    pub shift_down: fn() -> bool,
    /// `switcher::hook::set_launcher_panel_open`.
    pub panel_open: fn(bool),
    /// `switcher::hook::flush_typeahead`: the open number, and whether the panel took the foreground.
    pub flush_typeahead: fn(u32, bool),
    /// `apps::launch::allow_foreground`: what a pick starts may take the foreground the panel is about to give up.
    pub allow_foreground: fn(),
    /// The key being handled is one the type-ahead replayed (`GetMessageExtraInfo` is `REPLAY_TAG`, §3.7 rule 4).
    pub replayed: fn() -> bool,
    /// Brings a window to the front before the panel closes (`focus::bring_to_front_as`, the panel holding the
    /// foreground). `false` when the ladder failed: the panel then gives the foreground to nobody.
    pub switch_to: fn(i64) -> bool,
    /// `nls::decompose` of one character.
    pub decompose: fn(char) -> String,
    /// The width in pixels of a piece of query text at the given pixel size (GDI).
    pub text_width: fn(&str, u32) -> i32,
    /// Windows' "animation effects" are on (`SPI_GETCLIENTAREAANIMATION`).
    pub client_animations: fn() -> bool,
    /// Reads the clipboard on a worker and leaves the text in the slot.
    pub paste: fn(PasteSlot),
    /// A mouse button is down over one of our own windows: the click that dismissed the panel landed on a bar.
    pub press_on_ours: fn() -> bool,
    /// The work area and DPI of the monitor at a screen point (`popup::screen::work_area_at`): where the panel goes
    /// when the cursor crosses to another monitor.
    pub work_area_at: fn(i32, i32) -> Option<(Rect, u32)>,
    /// The monitor (its handle) nearest to a screen point (`popup::screen::monitor_at`): the panel is on another monitor
    /// than the cursor when the two differ.
    pub monitor_at: fn(i32, i32) -> Option<isize>,
}

impl Ports {
    pub(super) fn system() -> Self {
        let start = Instant::now();
        Self {
            now_ms: Box::new(move || start.elapsed().as_millis() as u64),
            double_click_ms: || {
                // SAFETY: a plain call.
                unsafe { GetDoubleClickTime() }
            },
            caret_blink_ms: || {
                // SAFETY: a plain call.
                let ms = unsafe { GetCaretBlinkTime() };
                (ms != BLINK_INFINITE && ms > 0).then_some(ms)
            },
            ctrl_down: || {
                ctrl_without_alt(
                    key_down(i32::from(VK_CONTROL.0)),
                    key_down(i32::from(VK_MENU.0)),
                )
            },
            shift_down: crate::popup::shift_down,
            panel_open: crate::switcher::hook::set_launcher_panel_open,
            flush_typeahead: crate::switcher::hook::flush_typeahead,
            allow_foreground: crate::apps::launch::allow_foreground,
            replayed,
            switch_to,
            decompose: |c| dbb_win::nls::decompose(&c.to_string()),
            text_width: |s, px| super::texts::width(s, dbb_win::text::TextStyle::regular(px)),
            client_animations,
            paste: read_clipboard,
            press_on_ours,
            work_area_at: crate::popup::screen::work_area_at,
            monitor_at: crate::popup::screen::monitor_at,
        }
    }
}

/// The key message being handled was made by the type-ahead's replay: its `dwExtraInfo` is [`REPLAY_TAG`]. Only
/// meaningful while the window procedure handles the `WM_KEYDOWN`, which is where the panel's key events come from.
fn replayed() -> bool {
    // SAFETY: a plain call that reads the calling thread's message state.
    let extra = unsafe { GetMessageExtraInfo() };
    extra.0 as usize == REPLAY_TAG
}

/// The window comes to the front by the shared ladder, the panel's foreground entitling the plain call (§2.4).
fn switch_to(hwnd: i64) -> bool {
    let done = focus::bring_to_front_as(hwnd as isize, Entitlement::Foreground, "launcher");
    done.way != Way::Failed
}

/// A button is down (`GetKeyState`, as of the message being handled) and the window under the cursor is ours.
fn press_on_ours() -> bool {
    let down = [VK_LBUTTON, VK_RBUTTON, VK_MBUTTON]
        .into_iter()
        .any(|vk| key_down(i32::from(vk.0)));
    down && dbb_win::input::cursor_pos()
        .is_some_and(|(x, y)| crate::fullscreen::mouse::ours_at(x, y))
}

/// Windows' "Animation effects" setting; on when it cannot be read.
fn client_animations() -> bool {
    let mut on = windows::core::BOOL(1);
    // SAFETY: the call writes one `BOOL` through the pointer, which points at a live local.
    let read = unsafe {
        SystemParametersInfoW(
            SPI_GETCLIENTAREAANIMATION,
            0,
            Some((&raw mut on).cast()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
    };
    read.is_err() || on.as_bool()
}

/// The clipboard's owner can hang, so it is read on a worker; the app is woken to hand the text to the panel.
fn read_clipboard(slot: PasteSlot) {
    if !slot.begin() {
        return;
    }
    let worker = Worker(Arc::clone(&slot));
    let spawned = std::thread::Builder::new()
        .name("dbb-launcher-paste".into())
        .spawn(move || {
            worker.0.finish(dbb_win::clipboard::get_text(PASTE_CHARS));
            crate::msgs::post(WM_APP_LAUNCHER_DATA, 0, 0);
        });
    if let Err(e) = spawned {
        slot.finish(None);
        log::warn!("launcher: no thread to read the clipboard: {e}");
    }
}

#[cfg(test)]
mod tests;
