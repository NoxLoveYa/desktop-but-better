//! The content each [`Request`] makes: one arm per widget, each wrapped in its pin button except the ones that are not
//! pinnable (the windows list) or pin themselves (the display confirmation).

use std::path::PathBuf;

use dbb_win::backdrop::Rect;

use super::{
    about, battery, bluetooth, calendar, display, keyboard, media, microphone, network, pin, stack,
    stats, tray, volume, window_list, Anchor, Request,
};
use crate::popup;

/// The content of `request` for the monitor with work area `work` at `dpi`. `pinned`: opened pinned. `about`: the version
/// and the installed `CREDITS.md`, which only the About popover shows.
pub(super) fn content(
    request: Request,
    anchor: Anchor,
    (work, dpi): (Rect, u32),
    pinned: bool,
    info: (&str, Option<PathBuf>),
) -> Box<dyn popup::Content> {
    match request {
        Request::Calendar { .. } => Box::new(pin::Pin::new(
            calendar::Calendar::new(anchor, work, dpi),
            pinned,
        )),
        Request::About { .. } => Box::new(pin::Pin::new(
            about::About::new(anchor, work, dpi, info.0, info.1),
            pinned,
        )),
        Request::Volume { .. } => Box::new(pin::Pin::new(
            volume::Volume::new(anchor, work, dpi),
            pinned,
        )),
        Request::Microphone { .. } => Box::new(pin::Pin::new(
            microphone::Microphone::new(anchor, work, dpi),
            pinned,
        )),
        Request::Network { .. } => Box::new(pin::Pin::new(
            network::Network::new(anchor, work, dpi),
            pinned,
        )),
        Request::Battery { .. } => Box::new(pin::Pin::new(
            battery::Battery::new(anchor, work, dpi),
            pinned,
        )),
        Request::Tray { .. } => Box::new(pin::Pin::new(tray::Tray::new(anchor, work, dpi), pinned)),
        Request::Media { .. } => {
            Box::new(pin::Pin::new(media::Media::new(anchor, work, dpi), pinned))
        }
        Request::Display { .. } => Box::new(pin::Pin::new(
            display::Display::new(anchor, work, dpi),
            pinned,
        )),
        Request::Keyboard { .. } => Box::new(pin::Pin::new(
            keyboard::Keyboard::new(anchor, work, dpi),
            pinned,
        )),
        Request::Bluetooth { .. } => Box::new(pin::Pin::new(
            bluetooth::Bluetooth::new(anchor, work, dpi),
            pinned,
        )),
        Request::Stats { .. } => {
            Box::new(pin::Pin::new(stats::Stats::new(anchor, work, dpi), pinned))
        }
        // Not wrapped in the pin button: the app pins it itself after an outside click.
        Request::DisplayConfirm { .. } => Box::new(display::Confirm::new(work, dpi)),
        // Never pinned: a pick or a click elsewhere ends it, like a menu.
        Request::Windows { .. } => Box::new(window_list::WindowList::new(anchor, work, dpi)),
        Request::Preview { .. } => {
            Box::new(window_list::WindowList::new_preview(anchor, work, dpi))
        }
        // Never pinned either: a pick or a click elsewhere ends it, like a menu.
        Request::Stack { .. } => Box::new(stack::Stack::new(anchor, work, dpi)),
    }
}
