//! An `*.customDestinations-ms` file (`docs/dock-extras.md` 3.3, undocumented container [U]; the links inside are
//! standard shell links, [MS-SHLLINK]).
//!
//! A pure, read-only parser with strict checks. It finds the categories and, for each entry, the byte range of the link's
//! data (the bytes `IPersistStream::Load` of a shell link takes, after the entry's class id); loading the links is the
//! caller's job (`read`). A wrong version, a missing footer, a count past the end or an entry that is not a shell link
//! ends the parse at the last whole category (`Parsed::whole` is then false).
//!
//! Layout: header (version u32 = 2, category count u32, a reserved u32); each category starts with a type u32:
//! 0 = custom (u16 name length in UTF-16 units, the name, u32 entry count, entries), 1 = known (u32 id: 1 Frequent,
//! 2 Recent, 0xFFFFFFFF none), 2 = tasks (u32 entry count, entries); every category ends with the footer u32
//! `0xBABFFBAB`. An entry is the 16 byte class id of `CLSID_ShellLink` and the link, which has no length of its own:
//! [`link_len`] walks the link's own structure to find its end. The id `0xFFFFFFFF` is what this PC's files hold in
//! every file that has no known category (found by the machine test).

use std::ops::Range;

use super::{destlist::utf16le_lossy, Known};

/// The end mark of a category.
pub const FOOTER: u32 = 0xBABF_FBAB;

/// `CLSID_ShellLink` {00021401-0000-0000-C000-000000000046} as COM writes it in front of a link.
pub const SHELL_LINK_CLSID: [u8; 16] = [
    0x01, 0x14, 0x02, 0x00, 0x00, 0x00, 0x00, 0x00, 0xC0, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x46,
];

/// A category's kind.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Kind {
    /// The app's own category with its title as stored (maybe an indirect string).
    Custom(String),
    /// Recent or Frequent: the items come from the documented API, the file only names the kind.
    Known(Known),
    /// The app's tasks.
    Tasks,
    /// A known category with id 0xFFFFFFFF: what Windows writes when the app picked none. It lists nothing.
    Empty,
}

/// One category and the data ranges of its links.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Category {
    pub kind: Kind,
    /// For each link the range of its data in the file's bytes (after the class id). Empty for a known category.
    pub links: Vec<Range<usize>>,
}

/// The result of [`parse`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Parsed {
    /// The whole categories, in file order.
    pub categories: Vec<Category>,
    /// Every category the header counts was whole. False: the list ends at the fault.
    pub whole: bool,
}

/// A sequential reader that never goes past the end.
struct Cursor<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl<'a> Cursor<'a> {
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let end = self.at.checked_add(n)?;
        let out = self.bytes.get(self.at..end)?;
        self.at = end;
        Some(out)
    }

    fn u16(&mut self) -> Option<u16> {
        Some(u16::from_le_bytes(self.take(2)?.try_into().ok()?))
    }

    fn u32(&mut self) -> Option<u32> {
        Some(u32::from_le_bytes(self.take(4)?.try_into().ok()?))
    }

    /// The count of an entry list: it cannot be larger than the bytes left (an entry is more than one byte).
    fn count(&mut self) -> Option<u32> {
        let n = self.u32()?;
        (n as usize <= self.bytes.len().saturating_sub(self.at)).then_some(n)
    }
}

/// The size of the shell link that starts at the start of `data`, from its own structure: the 0x4C byte header, the
/// optional ID list, link info and five string fields, then the extra data blocks up to the terminal block. `None` when
/// the data is not a link or runs out.
pub fn link_len(data: &[u8]) -> Option<usize> {
    let mut c = Cursor { bytes: data, at: 0 };
    if c.u32()? != 0x4C || c.take(16)? != SHELL_LINK_CLSID {
        return None;
    }
    let flags = c.u32()?;
    c.at = 0x4C;
    if flags & 0x01 != 0 {
        let n = usize::from(c.u16()?);
        c.take(n)?;
    }
    if flags & 0x02 != 0 {
        let size = c.u32()? as usize;
        c.take(size.checked_sub(4)?)?;
    }
    let unit = if flags & 0x80 != 0 { 2 } else { 1 };
    // Name, relative path, working directory, arguments, icon location: a u16 character count, then the characters.
    for bit in [0x04, 0x08, 0x10, 0x20, 0x40] {
        if flags & bit != 0 {
            let chars = usize::from(c.u16()?);
            c.take(chars * unit)?;
        }
    }
    loop {
        let size = c.u32()? as usize;
        if size < 4 {
            return Some(c.at);
        }
        c.take(size - 4)?;
    }
}

/// One category, from its type word on; `None` when it is not whole.
fn category(c: &mut Cursor<'_>) -> Option<Category> {
    let kind = match c.u32()? {
        0 => {
            let units = usize::from(c.u16()?);
            Kind::Custom(utf16le_lossy(c.take(units * 2)?))
        }
        1 => match c.u32()? {
            1 => Kind::Known(Known::Frequent),
            2 => Kind::Known(Known::Recent),
            u32::MAX => Kind::Empty,
            _ => return None,
        },
        2 => Kind::Tasks,
        _ => return None,
    };
    let mut links = Vec::new();
    if !matches!(kind, Kind::Known(_) | Kind::Empty) {
        for _ in 0..c.count()? {
            if c.take(16)? != SHELL_LINK_CLSID {
                return None;
            }
            let from = c.at;
            let len = link_len(c.bytes.get(from..)?)?;
            c.take(len)?;
            links.push(from..from + len);
        }
    }
    (c.u32()? == FOOTER).then_some(Category { kind, links })
}

/// Parses the file. Pure; never panics on any input.
pub fn parse(bytes: &[u8]) -> Parsed {
    let mut c = Cursor { bytes, at: 0 };
    let mut categories = Vec::new();
    let header = (|| {
        let version = c.u32()?;
        let count = c.u32()?;
        c.u32()?;
        (version == 2).then_some(count)
    })();
    let Some(count) = header else {
        return Parsed {
            categories,
            whole: false,
        };
    };
    for _ in 0..count {
        match category(&mut c) {
            Some(cat) => categories.push(cat),
            None => {
                return Parsed {
                    categories,
                    whole: false,
                }
            }
        }
    }
    Parsed {
        categories,
        whole: true,
    }
}

/// The fallback when no category is whole: the data range of every shell link found by its class id, all of them one
/// list of tasks with no names. The link header repeats the class id (right after the 0x4C header size), so that one is
/// part of a link's data and not the start of an entry. A link runs up to the next entry (or the end).
pub fn scan(bytes: &[u8]) -> Vec<Range<usize>> {
    let mut starts = Vec::new();
    let mut at = 0;
    while let Some(i) = bytes
        .get(at..)
        .and_then(|rest| rest.windows(16).position(|w| w == SHELL_LINK_CLSID))
    {
        let p = at + i;
        if !bytes[..p].ends_with(&[0x4C, 0, 0, 0]) {
            starts.push(p);
        }
        at = p + 16;
    }
    starts
        .iter()
        .enumerate()
        .map(|(n, &s)| s + 16..starts.get(n + 1).copied().unwrap_or(bytes.len()))
        .collect()
}

#[cfg(test)]
mod tests;
