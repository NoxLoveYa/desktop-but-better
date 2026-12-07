//! `winui <exe>` and `winui-watch <exe> <secs>`: the browser's native (WinUI) UI layer only.
//!
//! Why: reading the web document's Name (`Document[RootWebArea]` under `webContentsHost`) made Chromium switch its
//! renderer accessibility on, and Arc crashed on a YouTube tab switch with a video playing elsewhere. These modes never
//! read, descend into or subscribe inside the web contents: the walk stops at `webContentsHost` and
//! `Chrome_RenderWidgetHostHWND` (`walk.rs`), and the watch scopes are chosen so none contains them (`pick.rs`).
//!
//! Names are printed as length plus a 4-hex hash (`31#a1b2`), the same hash as `sweep`/`docs` print. `--title-hash <hex>`
//! marks every element whose Name, ItemStatus or HelpText has that hash; `--title <text>` computes the hash of `text`.
//! No input, no focus, no clicks.

mod pick;
mod print;
mod walk;
mod watch;

#[cfg(test)]
mod tests;

use std::time::Instant;

use crate::sweep_run::Sig;
use crate::uia::Ctx;
use crate::win::top_windows;

pub use watch::run as run_watch;

/// The title hash from `--title-hash <hex>` or `--title <text>`; `Ok(None)` when neither is given.
pub fn title_hash(args: &[String]) -> Result<Option<u16>, String> {
    let value = |flag: &str| {
        args.iter()
            .position(|a| a == flag)
            .map(|i| args.get(i + 1).ok_or(format!("{flag} needs a value")))
    };
    if let Some(v) = value("--title-hash") {
        let v = v?;
        let hex = v.trim_start_matches("0x");
        return u16::from_str_radix(hex, 16)
            .map(Some)
            .map_err(|_| format!("--title-hash {v:?}: expected up to 4 hex digits, e.g. a1b2"));
    }
    match value("--title") {
        Some(t) => Ok(Some(Sig::of(t?).hash)),
        None => Ok(None),
    }
}

/// `winui <exe>`: walk, print every node, then the summary. Read only.
pub fn run(exe: &str, title: Option<u16>) -> Result<(), String> {
    let top = top_windows(exe)
        .into_iter()
        .next()
        .ok_or_else(|| format!("{exe}: no visible top-level window"))?;
    println!(
        "{exe}: pid {} window class {}; walking the control view, stopping at {} and {}",
        top.pid,
        top.class,
        walk::STOP_ID,
        walk::STOP_CLASS
    );
    let ctx = Ctx::new().map_err(|e| e.to_string())?;
    let t = Instant::now();
    let tree = walk::collect(&ctx, top.hwnd).map_err(|e| e.to_string())?;
    println!("walk {:?}", t.elapsed());
    for (i, n) in tree.nodes.iter().enumerate() {
        println!("{}", print::line(i, n, title));
    }
    print::summary(&tree.nodes, title);
    Ok(())
}
