//! The recent files for the panel (`docs/start-launcher.md` 5).
//!
//! `dbb_win::recent::read(12)` lists the newest links of the Recent folder with their bytes; each goes through the
//! shell's own `.lnk` reader (`actions::lnk::parse`: no COM, no access to the target). A link that does not parse, has
//! no file target, or names a file already listed is skipped, and the first five that remain are shown, which is why
//! twelve are read. Targets are never checked for existence (a network path could hang); whether a target is a folder
//! is what the link's header recorded (`FileAttributes`), not a guess from the name.

use std::collections::HashSet;
use std::sync::Arc;

use dbb_launcher::catalog::Doc;
use dbb_win::recent::{self, RecentLink};

use super::{Mailbox, Msg};
use crate::actions::lnk::{self, ParsedLink};
use crate::launcher::path::{extension_of, folder_of, is_file_path};

/// Links read from the folder.
pub(super) const READ: usize = 12;
/// Documents the panel shows.
pub(super) const SHOWN: usize = 5;

/// Where the header of a shell link keeps `FileAttributes`, a little-endian u32 (HeaderSize 4 bytes, LinkCLSID 16,
/// LinkFlags 4 [MS-SHLLINK 2.1]).
const ATTRIBUTES_AT: usize = 0x18;
/// `FILE_ATTRIBUTE_DIRECTORY`: the attributes of the target when the link was made.
const ATTRIBUTE_DIRECTORY: u32 = 0x10;

/// Whether the link's header says its target is a folder. A link too short to have the field is not one.
fn targets_folder(bytes: &[u8]) -> bool {
    bytes
        .get(ATTRIBUTES_AT..ATTRIBUTES_AT + 4)
        .and_then(|b| <[u8; 4]>::try_from(b).ok())
        .is_some_and(|b| u32::from_le_bytes(b) & ATTRIBUTE_DIRECTORY != 0)
}

/// The documents of `links` (newest first, as `recent::read` gives them). `parse` reads one link's bytes (the
/// `.lnk` reader; a fake in the tests) and `env` expands `%VAR%` in a target.
pub(super) fn docs_from(
    links: &[RecentLink],
    parse: impl Fn(&[u8]) -> Option<ParsedLink>,
    env: &dyn Fn(&str) -> Option<String>,
) -> Vec<Doc> {
    let mut seen = HashSet::new();
    let mut docs = Vec::new();
    for link in links {
        if docs.len() >= SHOWN {
            break;
        }
        let Some(target) = parse(&link.bytes).and_then(|l| l.target) else {
            continue;
        };
        let path = lnk::expand_env(&target, env);
        if !is_file_path(&path) || !seen.insert(path.to_lowercase()) {
            continue;
        }
        let ext = extension_of(&path);
        docs.push(Doc {
            name: link.file_name.clone(),
            folder: folder_of(&path),
            type_text: ext
                .as_deref()
                .map_or_else(String::new, |e| format!("{} file", e.to_uppercase())),
            modified: link.modified,
            is_folder: targets_folder(&link.bytes),
            path,
        });
    }
    docs
}

/// Reads the folder on a worker (`dbb-launcher-recent`); its result is one [`Msg::Recent`] for `token`.
pub(super) fn spawn(mail: Arc<Mailbox>, token: u64) {
    let spawned = std::thread::Builder::new()
        .name("dbb-launcher-recent".into())
        .spawn(move || {
            let links = recent::read(READ);
            let docs = docs_from(&links, lnk::parse, &|name| std::env::var(name).ok());
            log::debug!("recent: {} of {} link(s) shown", docs.len(), links.len());
            mail.push(Msg::Recent { token, docs });
        });
    if let Err(e) = spawned {
        log::warn!("recent files thread: {e}");
    }
}

#[cfg(test)]
mod tests;
