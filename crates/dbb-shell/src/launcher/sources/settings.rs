//! Extra search words for the built-in Settings pages, from the Settings app's own index (`docs/start-launcher.md`
//! 4.3).
//!
//! The index never creates a row and never decides what opens: a page of it joins a built-in page only when
//! `settings_match::match_page` knows the id, and then its resolved title and keywords become extra words of that
//! row, in the user's display language. The files are read, parsed and resolved on one worker at background priority,
//! once the app list is in, and the result is kept for the session.

use std::io::Read;
use std::path::Path;
use std::sync::Arc;
use std::time::Instant;

use dbb_launcher::catalog::Folded;
use dbb_launcher::settings_index::{self, RawPage};
use dbb_win::settings_pages;
use windows::Win32::System::Threading::{
    GetCurrentThread, SetThreadPriority, THREAD_MODE_BACKGROUND_BEGIN, THREAD_MODE_BACKGROUND_END,
};

use super::settings_match::match_page;
use super::{Mailbox, Msg, RawWords, Words};
use crate::launcher::catalog::fold_text;

/// An index file larger than this is skipped (the three on the build PC hold about 2 MB each).
const MAX_FILE_BYTES: u64 = 32 << 20;
/// Extra words kept for one page.
const MAX_WORDS_PER_PAGE: usize = 40;
/// A word longer than this is a sentence, not a search word.
const MAX_WORD_CHARS: usize = 64;

/// The indirect strings of a title or keywords value, one reference each: `@{pkg?ms-resource://...}` whole, `@file,-id`
/// up to the next `@`, a multi-reference string (`@@a.dll,-1@b.dll,-2`) as its parts, anything else as one plain
/// string. `settings_pages::resolve` takes one reference at a time.
pub(super) fn split_refs(value: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut rest = value.trim();
    while !rest.is_empty() {
        let end = if rest.starts_with("@{") {
            rest.find('}').map_or(rest.len(), |i| i + 1)
        } else if let Some(tail) = rest.strip_prefix('@') {
            tail.find('@').map_or(rest.len(), |i| i + 1)
        } else {
            out.push(rest);
            break;
        };
        let token = rest[..end].trim();
        if token.len() > 1 {
            out.push(token);
        }
        rest = rest[end..].trim_start();
    }
    out
}

/// The words of one resolved text: keyword lists are separated by `;` [U: the format of the Settings resources], so
/// the text is cut there; empty and over-long parts go.
fn words_of(text: &str) -> impl Iterator<Item = &str> {
    text.split(';')
        .map(str::trim)
        .filter(|w| !w.is_empty() && w.chars().count() <= MAX_WORD_CHARS)
}

/// Adds the resolved title and keywords of every page of `pages` that belongs to a built-in page to `out`.
/// `resolve` turns one indirect string into text (`settings_pages::resolve`; a fake in the tests). A page that fills
/// its row's cap is not resolved any further.
pub(super) fn collect(
    out: &mut RawWords,
    pages: &[RawPage],
    resolve: &dyn Fn(&str) -> Option<String>,
) {
    for page in pages {
        let Some(row) = match_page(&page.uri) else {
            continue;
        };
        let words = out.entry(row).or_default();
        let sources = std::iter::once(&page.title).chain(&page.keywords);
        for token in sources.flat_map(|s| split_refs(s)) {
            if words.len() >= MAX_WORDS_PER_PAGE {
                break;
            }
            let Some(text) = resolve(token) else {
                continue;
            };
            for word in words_of(&text) {
                let known = words.iter().any(|w| w.eq_ignore_ascii_case(word));
                if !known && words.len() < MAX_WORDS_PER_PAGE {
                    words.push(word.to_owned());
                }
            }
        }
    }
}

/// The file's text, or `None` when it cannot be read or is too large.
fn read_capped(path: &Path) -> Option<String> {
    let mut bytes = Vec::new();
    std::fs::File::open(path)
        .ok()?
        .take(MAX_FILE_BYTES + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    (bytes.len() as u64 <= MAX_FILE_BYTES).then(|| String::from_utf8_lossy(&bytes).into_owned())
}

/// The words of `raw` folded with `fold`; a word that folds to nothing goes.
pub(super) fn fold_words(raw: RawWords, fold: &dyn Fn(&str) -> Folded) -> Words {
    raw.into_iter()
        .map(|(uri, words)| {
            let folded = words
                .iter()
                .map(|w| fold(w))
                .filter(|f| !f.text.is_empty())
                .collect();
            (uri, folded)
        })
        .collect()
}

/// Reads every index file of this PC. Blocking.
fn load() -> RawWords {
    let mut words = RawWords::new();
    for file in settings_pages::files() {
        match read_capped(&file) {
            Some(xml) => collect(&mut words, &settings_index::parse(&xml), &|s| {
                settings_pages::resolve(s)
            }),
            None => log::debug!("settings index: {} skipped", file.display()),
        }
    }
    words
}

/// Thread background mode for the life of the guard (the I/O and CPU of a worker that nobody waits for).
struct Background(bool);

impl Background {
    fn enter() -> Self {
        // SAFETY: plain calls on the current thread; a refusal only leaves the normal priority.
        Self(unsafe { SetThreadPriority(GetCurrentThread(), THREAD_MODE_BACKGROUND_BEGIN) }.is_ok())
    }
}

impl Drop for Background {
    fn drop(&mut self) {
        if self.0 {
            // SAFETY: pairs with the successful `THREAD_MODE_BACKGROUND_BEGIN` of `enter`, on the same thread.
            let _ = unsafe { SetThreadPriority(GetCurrentThread(), THREAD_MODE_BACKGROUND_END) };
        }
    }
}

/// Starts the reader (`dbb-launcher-settings`); its result is one [`Msg::Words`]. A thread that cannot start is
/// logged and the rows keep their built-in words.
pub(super) fn spawn(mail: Arc<Mailbox>, epoch: u64) {
    let spawned = std::thread::Builder::new()
        .name("dbb-launcher-settings".into())
        .spawn(move || {
            let started = Instant::now();
            // Folded here, once, so a catalog rebuild on the UI thread never folds these words again.
            let words = {
                let _background = Background::enter();
                fold_words(load(), &fold_text)
            };
            log::debug!(
                "settings index: words for {} page(s) in {} ms",
                words.len(),
                started.elapsed().as_millis()
            );
            mail.push(Msg::Words {
                epoch,
                words: Arc::new(words),
            });
        });
    if let Err(e) = spawned {
        log::warn!("settings index thread: {e}");
    }
}

#[cfg(test)]
mod tests;
