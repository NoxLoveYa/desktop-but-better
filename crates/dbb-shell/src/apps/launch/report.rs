//! The log lines of a click action that does not activate a window (a minimise, a launch) and the names of who asked, which
//! an activation's line starts with (`apps::focus::line`; docs/window-switching.md 2.5). Pure.

use crate::apps::{focus::after_click as after, Hwnd};

/// Who asked for an activation, as the line names it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    /// A click on a dock item.
    DockClick,
    /// A window row of one of our menus.
    Menu,
    /// The "Open <app>" row of the media popover.
    Media,
}

impl Source {
    /// The name the activation's line starts with.
    pub fn label(self) -> &'static str {
        match self {
            Source::DockClick => "dock click",
            Source::Menu => "menu",
            Source::Media => "media",
        }
    }
}

/// `<source>: <what>`: the line of an action that touches no window (a launch, or nothing to do).
pub fn noted(source: Source, what: &str) -> String {
    format!("{}: {what}", source.label())
}

/// `minimize 0x.., 0x..: <n> queued, <m> refused; <n> ms after the click; call took <m> ms`. `queued` is the answer of
/// `ShowWindowAsync` for each window, in the order of `hwnds`.
pub fn minimized(
    hwnds: &[Hwnd],
    queued: &[bool],
    after_click: Option<u32>,
    took_ms: u32,
) -> String {
    let list: Vec<String> = hwnds.iter().map(|h| format!("{h:#x}")).collect();
    let ok = queued.iter().filter(|q| **q).count();
    format!(
        "dock click: minimize {}: {ok} queued, {} refused; {}; call took {took_ms} ms",
        list.join(", "),
        queued.len() - ok,
        after(after_click)
    )
}

#[cfg(test)]
mod tests;
