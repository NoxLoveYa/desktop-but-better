//! A reader for the `.lnk` files of the taskbar pins ([MS-SHLLINK], Microsoft's open specification of the shell link
//! binary format). Pure: bytes in, `ParsedLink` out, so the import is unit-tested with synthetic links and needs no
//! COM (`IShellLinkW` would need the `Win32_System_Com` feature, which the workspace does not enable).
//!
//! What it reads: the string data (name, arguments), the local target path of the link info (the Unicode variant
//! when present), the environment-variable block as a fallback target, and `System.AppUserModel.ID` from the
//! serialized property store. It does not walk the target ID list, so a link whose target is only a shell item (File
//! Explorer, packaged apps) has no `target`; packaged apps carry their AUMID in the property store.

/// `System.AppUserModel.ID`: format id {9F4C2855-9F79-4B39-A8D0-E1D42DE1D5F3}, property 5.
const AUMID_FMTID: [u8; 16] = [
    0x55, 0x28, 0x4C, 0x9F, 0x79, 0x9F, 0x39, 0x4B, 0xA8, 0xD0, 0xE1, 0xD4, 0x2D, 0xE1, 0xD5, 0xF3,
];
const AUMID_PID: u32 = 5;
const PROPERTY_STORE_VERSION: u32 = 0x5350_5331; // "1SPS"
const VT_LPWSTR: u16 = 0x1F;
const VT_LPSTR: u16 = 0x1E;

const HEADER_SIZE: u32 = 0x4C;
const FLAG_ID_LIST: u32 = 0x1;
const FLAG_LINK_INFO: u32 = 0x2;
const FLAG_NAME: u32 = 0x4;
const FLAG_RELATIVE_PATH: u32 = 0x8;
const FLAG_WORKING_DIR: u32 = 0x10;
const FLAG_ARGUMENTS: u32 = 0x20;
const FLAG_ICON_LOCATION: u32 = 0x40;
const FLAG_UNICODE: u32 = 0x80;
const FLAG_FORCE_NO_LINK_INFO: u32 = 0x100;

const BLOCK_ENVIRONMENT: u32 = 0xA000_0001;
const BLOCK_PROPERTY_STORE: u32 = 0xA000_0009;

/// What the import needs from one link.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ParsedLink {
    /// The target file, as written in the link (may hold `%VAR%`; see `expand_env`). `None` when the target is only
    /// a shell item.
    pub target: Option<String>,
    pub args: Option<String>,
    /// The link's own description (`NAME_STRING`); rarely set for taskbar pins.
    pub name: Option<String>,
    pub aumid: Option<String>,
    /// The `.lnk` file name the target ID list ends in (the pin's file in the taskbar folders), found as text in the
    /// list [U: the item layout is not documented, so the list is scanned for a string ending in `.lnk`]. `None` for
    /// a packaged app, whose list names no file.
    pub list_file: Option<String>,
    /// The AUMID of a packaged app, found as text in the ID list the same way (such a record has no property store).
    pub list_aumid: Option<String>,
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

/// A zero-terminated UTF-16 string starting at `at` and ending before `end`.
fn utf16z(b: &[u8], at: usize, end: usize) -> Option<String> {
    let bytes = b.get(at..end.min(b.len()))?;
    let units: Vec<u16> = bytes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|c| u16::from_le_bytes(*c))
        .take_while(|&u| u != 0)
        .collect();
    Some(String::from_utf16_lossy(&units))
}

/// A zero-terminated single-byte string (the ANSI code page; ASCII is exact, other bytes map as Latin-1).
fn ansiz(b: &[u8], at: usize) -> Option<String> {
    let tail = b.get(at..)?;
    let n = tail.iter().position(|&c| c == 0).unwrap_or(tail.len());
    Some(tail[..n].iter().map(|&c| c as char).collect())
}

fn non_empty(s: Option<String>) -> Option<String> {
    s.filter(|s| !s.is_empty())
}

/// Parses one link. `None` when the bytes are not a shell link at all; a link that is damaged after the header keeps
/// what was read before the damage.
pub fn parse(b: &[u8]) -> Option<ParsedLink> {
    if u32_at(b, 0)? != HEADER_SIZE || b.get(4..8)? != [0x01, 0x14, 0x02, 0x00] {
        return None;
    }
    let flags = u32_at(b, 20)?;
    let unicode = flags & FLAG_UNICODE != 0;
    let mut out = ParsedLink::default();
    let mut pos = HEADER_SIZE as usize;

    if flags & FLAG_ID_LIST != 0 {
        let len = u16_at(b, pos)? as usize;
        let runs = b
            .get(pos + 2..pos + 2 + len)
            .map(text_runs)
            .unwrap_or_default();
        out.list_file = last_lnk_name(&runs);
        out.list_aumid = packaged_aumid(&runs);
        pos += 2 + len;
    }
    if flags & FLAG_LINK_INFO != 0 {
        let size = u32_at(b, pos)? as usize;
        if flags & FLAG_FORCE_NO_LINK_INFO == 0 {
            out.target = non_empty(link_info_path(b.get(pos..pos.checked_add(size)?)?));
        }
        pos = pos.checked_add(size)?;
    }

    // String data, in this order; each is a u16 character count and then the characters.
    let mut strings: [Option<String>; 5] = Default::default();
    for (i, flag) in [
        FLAG_NAME,
        FLAG_RELATIVE_PATH,
        FLAG_WORKING_DIR,
        FLAG_ARGUMENTS,
        FLAG_ICON_LOCATION,
    ]
    .into_iter()
    .enumerate()
    {
        if flags & flag == 0 {
            continue;
        }
        let Some(count) = u16_at(b, pos) else {
            return Some(out);
        };
        let count = count as usize;
        pos += 2;
        let text = if unicode {
            let end = pos + count * 2;
            let t = utf16z(b, pos, end);
            pos = end;
            t
        } else {
            let t = b
                .get(pos..pos + count)
                .map(|s| s.iter().map(|&c| c as char).collect::<String>());
            pos += count;
            t
        };
        strings[i] = text;
    }
    let [name, _relative, _dir, args, _icon] = strings;
    out.name = non_empty(name);
    out.args = non_empty(args);

    read_blocks(b, pos, &mut out);
    Some(out)
}

/// The extra data blocks from `pos` until the terminal block (size below 4): the environment block's target when the
/// link has none, and the AUMID of the property store.
fn read_blocks(b: &[u8], mut pos: usize, out: &mut ParsedLink) {
    while let Some(size) = u32_at(b, pos) {
        let size = size as usize;
        if size < 4 {
            break;
        }
        let Some(block) = b.get(pos..pos + size) else {
            break;
        };
        match u32_at(block, 4) {
            Some(BLOCK_ENVIRONMENT) if out.target.is_none() => {
                // TargetUnicode: 260 UTF-16 units at offset 268 (TargetAnsi: 260 bytes at 8).
                out.target = non_empty(utf16z(block, 268, 268 + 520))
                    .or_else(|| non_empty(ansiz(block.get(..268)?, 8)));
            }
            Some(BLOCK_PROPERTY_STORE) => {
                if let Some(id) = block.get(8..).and_then(aumid_of_store) {
                    out.aumid = Some(id);
                }
            }
            _ => {}
        }
        pos += size;
    }
}

/// The UTF-16 text runs of `list` with the byte offset each starts at, at either byte parity (the shell items are not
/// aligned), of at least 5 units. A unit counts as text when it is printable ASCII or Latin (U+00A0 to U+024F). Runs of
/// one parity can be junk, and a stray unit can sit in front of a name; callers check the shape of what they look for.
fn text_runs(list: &[u8]) -> Vec<(usize, String)> {
    let mut out = Vec::new();
    for parity in 0..2 {
        let Some(bytes) = list.get(parity..) else {
            continue;
        };
        let mut run: Vec<u16> = Vec::new();
        let mut start = 0usize;
        let mut flush = |run: &mut Vec<u16>, start: usize| {
            if run.len() >= 5 {
                out.push((start, String::from_utf16_lossy(run)));
            }
            run.clear();
        };
        for (i, c) in bytes.as_chunks::<2>().0.iter().enumerate() {
            let u = u16::from_le_bytes(*c);
            if (0x20..0x7f).contains(&u) || (0xa0..0x250).contains(&u) {
                if run.is_empty() {
                    start = i * 2 + parity;
                }
                run.push(u);
            } else {
                flush(&mut run, start);
            }
        }
        flush(&mut run, start);
    }
    out.sort_by_key(|(at, _)| *at);
    out
}

/// The last `Name.lnk` among `runs`, without any folder part.
fn last_lnk_name(runs: &[(usize, String)]) -> Option<String> {
    runs.iter()
        .rev()
        .find(|(_, t)| t.to_ascii_lowercase().ends_with(".lnk"))
        .map(|(_, t)| t.rsplit(['\\', '/']).next().unwrap_or(t).to_string())
}

/// The first packaged-app AUMID among `runs`: `<name>_<13 characters>!<app id>`, the name and the app id made of
/// letters, digits, `.`, `-` and `_`. Stray characters in front of it (a size field read as text) are not told from the
/// name; the caller checks the AUMID against the apps folder [U].
fn packaged_aumid(runs: &[(usize, String)]) -> Option<String> {
    let word = |c: char| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_');
    runs.iter().find_map(|(_, t)| {
        let bang = t.find('!')?;
        let head: String = t[..bang]
            .chars()
            .rev()
            .take_while(|&c| word(c))
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect();
        let tail: String = t[bang + 1..].chars().take_while(|&c| word(c)).collect();
        let (name, hash) = head.rsplit_once('_')?;
        (!name.is_empty()
            && hash.len() == 13
            && hash.chars().all(|c| c.is_ascii_alphanumeric())
            && !tail.is_empty())
        .then(|| format!("{head}!{tail}"))
    })
}

/// The local path of a link-info structure: `LocalBasePath` + `CommonPathSuffix`. A link to a network share has none.
fn link_info_path(info: &[u8]) -> Option<String> {
    let header_size = u32_at(info, 4)?;
    let info_flags = u32_at(info, 8)?;
    if info_flags & 1 == 0 {
        return None;
    }
    let base_at = u32_at(info, 16)? as usize;
    let suffix_at = u32_at(info, 24)? as usize;
    let (base, suffix) = if header_size >= 0x24 {
        let base_u = u32_at(info, 28)? as usize;
        let suffix_u = u32_at(info, 32)? as usize;
        (
            utf16z(info, base_u, info.len())?,
            if suffix_u == 0 {
                String::new()
            } else {
                utf16z(info, suffix_u, info.len())?
            },
        )
    } else {
        (
            ansiz(info, base_at)?,
            if suffix_at == 0 {
                String::new()
            } else {
                ansiz(info, suffix_at)?
            },
        )
    };
    Some(format!("{base}{suffix}"))
}

/// The AUMID in a serialized property store (a list of storages, each `size, version, format id, properties`).
fn aumid_of_store(store: &[u8]) -> Option<String> {
    let mut pos = 0usize;
    loop {
        let size = u32_at(store, pos)? as usize;
        if size == 0 {
            return None;
        }
        let storage = store.get(pos..pos.checked_add(size)?)?;
        pos += size;
        if u32_at(storage, 4) != Some(PROPERTY_STORE_VERSION)
            || storage.get(8..24) != Some(&AUMID_FMTID[..])
        {
            // Other storages, including the named-property one (entries laid out differently), hold no AUMID.
            continue;
        }
        let mut at = 24usize;
        loop {
            let value_size = u32_at(storage, at)? as usize;
            if value_size == 0 {
                break;
            }
            let id = u32_at(storage, at + 4)?;
            // value: u32 size, u32 id, u8 reserved, then the typed value (u16 type, u16 pad, data).
            if id == AUMID_PID {
                let value = storage.get(at + 9..at.checked_add(value_size)?)?;
                let ty = u16_at(value, 0)?;
                let data = value.get(4..)?;
                return match ty {
                    VT_LPWSTR => {
                        let chars = u32_at(data, 0)? as usize;
                        non_empty(utf16z(data, 4, 4 + chars * 2))
                    }
                    VT_LPSTR => {
                        let bytes = u32_at(data, 0)? as usize;
                        non_empty(ansiz(data.get(4..4 + bytes)?, 0))
                    }
                    _ => None,
                };
            }
            at = at.checked_add(value_size)?;
        }
        return None;
    }
}

/// Expands `%NAME%` with `lookup`; an unknown name or a lone `%` stays as written.
pub fn expand_env(s: &str, lookup: impl Fn(&str) -> Option<String>) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(start) = rest.find('%') {
        out.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        match after.find('%') {
            Some(end) if end > 0 => match lookup(&after[..end]) {
                Some(v) => {
                    out.push_str(&v);
                    rest = &after[end + 1..];
                }
                None => {
                    out.push('%');
                    rest = after;
                }
            },
            _ => {
                out.push('%');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
pub(crate) mod tests;
