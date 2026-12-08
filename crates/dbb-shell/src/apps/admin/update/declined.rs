//! The record of an automatic update the user turned down: `%LOCALAPPDATA%\desktop-but-better\admin-helper-declined.txt`,
//! next to `settings.json` but not part of it (the settings watch and the presets never see it). Two lines:
//!
//! ```text
//! helper=<64 lowercase hex digits: the SHA-256 of the dbb-admin-helper.exe that was turned down>
//! reason=<one line: why it was not installed>
//! ```
//!
//! The shell asks again only when the helper file next to it has another hash (the next version). A missing or unreadable
//! file means "nothing was turned down".

use std::path::{Path, PathBuf};

/// A SHA-256 digest.
pub type Hash = [u8; 32];

const FILE_NAME: &str = "admin-helper-declined.txt";

/// The longest file read, in bytes.
const MAX_LEN: u64 = 4096;

/// The longest reason kept, in characters.
const MAX_REASON: usize = 200;

/// A helper file that was turned down, and why.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Declined {
    pub hash: Hash,
    pub reason: String,
}

/// The digest as 64 lowercase hex digits.
pub fn to_hex(hash: &Hash) -> String {
    hash.iter().map(|b| format!("{b:02x}")).collect()
}

fn from_hex(text: &str) -> Option<Hash> {
    if text.len() != 64 || !text.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) {
        return None;
    }
    let mut out = [0u8; 32];
    for (byte, pair) in out.iter_mut().zip(text.as_bytes().chunks(2)) {
        *byte = u8::from_str_radix(std::str::from_utf8(pair).ok()?, 16).ok()?;
    }
    Some(out)
}

/// One line of at most [`MAX_REASON`] characters: control characters (a line break above all) become spaces.
fn one_line(reason: &str) -> String {
    reason
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .take(MAX_REASON)
        .collect::<String>()
        .trim()
        .to_string()
}

impl Declined {
    /// The file text.
    pub fn to_text(&self) -> String {
        format!(
            "helper={}\nreason={}\n",
            to_hex(&self.hash),
            one_line(&self.reason)
        )
    }

    /// Reads the file text; `None` for anything but exactly the two keys once each (in either order) with a hash of 64 hex
    /// digits.
    pub fn parse(text: &str) -> Option<Declined> {
        if text.len() as u64 > MAX_LEN {
            return None;
        }
        let (mut hash, mut reason) = (None, None);
        for line in text.lines().filter(|l| !l.trim().is_empty()) {
            let (key, value) = line.split_once('=')?;
            match key {
                "helper" if hash.is_none() => hash = Some(from_hex(value)?),
                "reason" if reason.is_none() => reason = Some(value.to_string()),
                _ => return None,
            }
        }
        Some(Declined {
            hash: hash?,
            reason: reason?,
        })
    }
}

/// Where the file is. Tests never touch the real one.
fn path() -> Option<PathBuf> {
    if cfg!(test) {
        return None;
    }
    dbb_config::settings_dir().map(|d| d.join(FILE_NAME))
}

/// The record of an earlier run; `None` when there is none, when `LOCALAPPDATA` is not set, or when the file cannot be read
/// or understood (one warning; the next record replaces it).
pub fn load() -> Option<Declined> {
    path().and_then(|p| load_from(&p))
}

fn load_from(path: &Path) -> Option<Declined> {
    let meta = match std::fs::metadata(path) {
        Ok(meta) => meta,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return None,
        Err(e) => {
            log::warn!("{}: {e}; no update counts as turned down", path.display());
            return None;
        }
    };
    // The size is asked before the text is read: a huge file is never loaded.
    let text = (meta.len() <= MAX_LEN)
        .then(|| std::fs::read_to_string(path).ok())
        .flatten();
    let record = text.as_deref().and_then(Declined::parse);
    if record.is_none() {
        log::warn!(
            "{}: not a record of a turned-down update; ignored",
            path.display()
        );
    }
    record
}

/// Writes the record (atomically). `false` when there is nowhere to write or the write failed (logged).
pub fn save(record: &Declined) -> bool {
    path().is_some_and(|p| save_to(&p, record))
}

fn save_to(path: &Path, record: &Declined) -> bool {
    match dbb_config::atomic_write(path, &record.to_text()) {
        Ok(()) => true,
        Err(e) => {
            log::warn!("admin helper update: the turned-down record is not saved: {e}");
            false
        }
    }
}

/// Removes the record (the helper was installed after all).
pub fn clear() {
    if let Some(p) = path() {
        let _ = std::fs::remove_file(p);
    }
}

#[cfg(test)]
mod tests;
