//! The `DestList` stream of an `*.automaticDestinations-ms` file (`docs/dock-extras.md` 3.3, undocumented [U]).
//!
//! A pure, read-only parser with strict checks: an unknown version, an entry count that cannot fit in the stream or an
//! entry that runs past the end is an error and the caller shows no Pinned section. Every field is read with a bounds
//! check; nothing here indexes a slice directly.
//!
//! Layout (versions 3, 4 and 6 as Windows 10 and 11 write them; version 1 is Windows 7): a 32 byte header (version u32,
//! entry count u32, pinned count u32), then the entries back to back. An entry has its number (the compound file's stream
//! name, in hex) at 88, a FILETIME at 100, the pin state (i32, negative = not pinned, 0 or more = pin order) at 108 and
//! the path length in UTF-16 units at 128 with the path from 130, then 4 bytes of padding. Version 1 has the path length
//! at 112, the path from 114 and no padding.

use std::fmt;

/// The header size.
pub const HEADER_LEN: usize = 32;

/// One entry of the stream.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    /// The entry number: the item's stream in the compound file is named `{number:x}`.
    pub number: u32,
    /// The last use as a FILETIME.
    pub filetime: u64,
    /// The pin order (0 first), `None` when the entry is not pinned.
    pub pin: Option<u32>,
    /// The path or parsing name the entry records (not used to open anything; the stream's link is).
    pub path: String,
}

/// The parsed stream.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DestList {
    pub version: u32,
    pub entries: Vec<Entry>,
}

impl DestList {
    /// The pinned entries, in pin order (ties keep the stream's order).
    pub fn pinned(&self) -> Vec<&Entry> {
        let mut pinned: Vec<&Entry> = self.entries.iter().filter(|e| e.pin.is_some()).collect();
        pinned.sort_by_key(|e| e.pin);
        pinned
    }
}

/// Why the stream is not used. No path or item name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// Shorter than the header.
    Short,
    /// A version other than 1, 3, 4 or 6.
    Version(u32),
    /// More entries than the stream can hold.
    Count,
    /// An entry runs past the end of the stream.
    Truncated,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Short => f.write_str("destlist shorter than its header"),
            Self::Version(v) => write!(f, "destlist version {v} unknown"),
            Self::Count => f.write_str("destlist entry count does not fit the stream"),
            Self::Truncated => f.write_str("destlist entry runs past the end"),
        }
    }
}

impl std::error::Error for Error {}

/// Where the fields of an entry are, by version.
#[derive(Clone, Copy)]
struct Layout {
    path_len_at: usize,
    path_at: usize,
    padding: usize,
}

const V1: Layout = Layout {
    path_len_at: 112,
    path_at: 114,
    padding: 0,
};
const V3: Layout = Layout {
    path_len_at: 128,
    path_at: 130,
    padding: 4,
};

impl Layout {
    /// The size of an entry with an empty path.
    const fn min_len(self) -> usize {
        self.path_at + self.padding
    }
}

/// UTF-16 little endian text (an odd last byte is dropped); invalid units become U+FFFD.
pub(super) fn utf16le_lossy(raw: &[u8]) -> String {
    let (pairs, _) = raw.as_chunks::<2>();
    let units: Vec<u16> = pairs.iter().map(|p| u16::from_le_bytes(*p)).collect();
    String::from_utf16_lossy(&units)
}

fn u16_at(b: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(
        b.get(at..at.checked_add(2)?)?.try_into().ok()?,
    ))
}

fn u32_at(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(
        b.get(at..at.checked_add(4)?)?.try_into().ok()?,
    ))
}

fn u64_at(b: &[u8], at: usize) -> Option<u64> {
    Some(u64::from_le_bytes(
        b.get(at..at.checked_add(8)?)?.try_into().ok()?,
    ))
}

/// Reads the entry that starts at `at`: the entry and where the next one starts.
fn entry_at(bytes: &[u8], at: usize, layout: Layout) -> Option<(Entry, usize)> {
    let field = |off: usize| at.checked_add(off);
    let number = u32_at(bytes, field(88)?)?;
    let filetime = u64_at(bytes, field(100)?)?;
    let pin_state = u32_at(bytes, field(108)?)? as i32;
    let units = usize::from(u16_at(bytes, field(layout.path_len_at)?)?);
    let path_from = field(layout.path_at)?;
    let path_to = path_from.checked_add(units.checked_mul(2)?)?;
    let raw = bytes.get(path_from..path_to)?;
    let next = path_to.checked_add(layout.padding)?;
    if next > bytes.len() {
        return None;
    }
    let entry = Entry {
        number,
        filetime,
        pin: u32::try_from(pin_state).ok(),
        path: utf16le_lossy(raw),
    };
    Some((entry, next))
}

/// Parses a `DestList` stream. Pure; never panics on any input.
pub fn parse(bytes: &[u8]) -> Result<DestList, Error> {
    let version = u32_at(bytes, 0).ok_or(Error::Short)?;
    let count = u32_at(bytes, 4).ok_or(Error::Short)?;
    if bytes.len() < HEADER_LEN {
        return Err(Error::Short);
    }
    let layout = match version {
        1 => V1,
        3 | 4 | 6 => V3,
        v => return Err(Error::Version(v)),
    };
    let room = (bytes.len() - HEADER_LEN) / layout.min_len();
    if usize::try_from(count).map_or(true, |c| c > room) {
        return Err(Error::Count);
    }
    let mut entries = Vec::with_capacity(count as usize);
    let mut at = HEADER_LEN;
    for _ in 0..count {
        let (entry, next) = entry_at(bytes, at, layout).ok_or(Error::Truncated)?;
        entries.push(entry);
        at = next;
    }
    if version == 6 && at != bytes.len() {
        // Windows 11 writes version 6 with the version 3 entry layout. It is known from one PC, so the entries must fill
        // the stream to the byte: that is what tells this layout from a different one.
        return Err(Error::Truncated);
    }
    Ok(DestList { version, entries })
}

#[cfg(test)]
mod tests;
