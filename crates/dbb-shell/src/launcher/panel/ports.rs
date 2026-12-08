//! What the panel asks of the system, as plain function pointers, so its decisions run in tests without a window, a
//! keyboard or a clipboard.

use std::sync::{Arc, Mutex};
use std::time::Instant;

use windows::Win32::UI::{
    Input::KeyboardAndMouse::{GetDoubleClickTime, GetKeyState, VK_CONTROL},
    WindowsAndMessaging::{
        GetCaretBlinkTime, SystemParametersInfoW, SPI_GETCLIENTAREAANIMATION,
        SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS,
    },
};

use crate::launcher::WM_APP_LAUNCHER_DATA;

/// The caret blink time Windows reports for "never blink" (`INFINITE`).
const BLINK_INFINITE: u32 = u32::MAX;
/// The longest clipboard text the field takes (the field's own limit).
const PASTE_CHARS: usize = 256;

/// The slot a paste worker leaves its text in; the UI thread takes it when the app syncs the panel.
pub(super) type PasteSlot = Arc<Mutex<Option<String>>>;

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
    /// `switcher::hook::flush_typeahead`.
    pub flush_typeahead: fn(u32),
    /// `apps::launch::allow_foreground`: what a pick starts may take the foreground the panel is about to give up.
    pub allow_foreground: fn(),
    /// `nls::decompose` of one character.
    pub decompose: fn(char) -> String,
    /// The width in pixels of a piece of query text at the given pixel size (GDI).
    pub text_width: fn(&str, u32) -> i32,
    /// Windows' "animation effects" are on (`SPI_GETCLIENTAREAANIMATION`).
    pub client_animations: fn() -> bool,
    /// Reads the clipboard on a worker and leaves the text in the slot.
    pub paste: fn(PasteSlot),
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
                // SAFETY: a plain call.
                unsafe { GetKeyState(i32::from(VK_CONTROL.0)) < 0 }
            },
            shift_down: crate::popup::shift_down,
            panel_open: crate::switcher::hook::set_launcher_panel_open,
            flush_typeahead: crate::switcher::hook::flush_typeahead,
            allow_foreground: crate::apps::launch::allow_foreground,
            decompose: |c| dbb_win::nls::decompose(&c.to_string()),
            text_width: |s, px| super::texts::width(s, dbb_win::text::TextStyle::regular(px)),
            client_animations: client_animations,
            paste: read_clipboard,
        }
    }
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
    let spawned = std::thread::Builder::new()
        .name("dbb-launcher-paste".into())
        .spawn(move || {
            let text = dbb_win::clipboard::get_text(PASTE_CHARS);
            if let Ok(mut s) = slot.lock() {
                *s = text;
            }
            crate::msgs::post(WM_APP_LAUNCHER_DATA, 0, 0);
        });
    if let Err(e) = spawned {
        log::warn!("launcher: no thread to read the clipboard: {e}");
    }
}
