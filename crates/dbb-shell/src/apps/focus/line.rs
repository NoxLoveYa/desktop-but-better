//! The one `info` line of an activation (docs/window-switching.md 2.5 step 6). Pure.

use super::Activated;
use crate::apps::Hwnd;

/// How long after the click the call was made, as the line says it.
pub fn after_click(ms: Option<u32>) -> String {
    match ms {
        Some(ms) => format!("{ms} ms after the click"),
        None => "click time unknown".to_string(),
    }
}

/// `<who>: activate 0x..: <way>; <n> ms after the click; call took <m> ms[, ladder thread took <k> ms]; <steps>`.
/// `ui_ms`: what the UI thread spent (the grant, the restore, the plain call); `ladder_ms`: what the thread of a queued
/// activation spent on the rest (the attach, the keys, their waits), `None` when nothing was queued.
pub fn activated(
    who: &str,
    h: Hwnd,
    a: &Activated,
    after: Option<u32>,
    ui_ms: u32,
    ladder_ms: Option<u32>,
) -> String {
    let detail = if a.detail.is_empty() {
        "nothing called (not in the way of a raise)"
    } else {
        &a.detail
    };
    let ladder = ladder_ms.map_or(String::new(), |ms| format!(", ladder thread took {ms} ms"));
    format!(
        "{who}: activate {h:#x}: {:?}; {}; call took {ui_ms} ms{ladder}; {detail}",
        a.way,
        after_click(after)
    )
}

#[cfg(test)]
mod tests;
