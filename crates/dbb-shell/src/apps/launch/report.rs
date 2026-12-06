//! The log line of a click action that acts on windows: one `info` line per click, so a slow or refused raise can be read
//! from the log (docs/window-switching.md 2.5). Pure; [`super::activate`] and [`super::minimize_all`] fill it in.

use crate::apps::{focus::Activated, Hwnd};

/// How long after the click the call was made, as the line says it.
fn after(ms: Option<u32>) -> String {
    match ms {
        Some(ms) => format!("{ms} ms after the click"),
        None => "click time unknown".to_string(),
    }
}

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
    fn label(self) -> &'static str {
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

/// `<source>: activate 0x..: <way>; <n> ms after the click; call took <m> ms; <raise steps>`.
pub fn activated(
    source: Source,
    h: Hwnd,
    a: &Activated,
    after_click: Option<u32>,
    took_ms: u32,
) -> String {
    let detail = if a.detail.is_empty() {
        "nothing called (not in the way of a raise)"
    } else {
        &a.detail
    };
    format!(
        "{}: activate {h:#x}: {:?}; {}; call took {took_ms} ms; {detail}",
        source.label(),
        a.way,
        after(after_click)
    )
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
