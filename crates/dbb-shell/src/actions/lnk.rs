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

    // Extra data blocks until the terminal block (size below 4).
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
    Some(out)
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
pub(crate) mod tests {
    use super::*;

    /// Builds a link the way Windows lays it out; every part is optional.
    #[derive(Default)]
    pub struct LinkBuilder {
        pub id_list: bool,
        pub local_path: Option<&'static str>,
        pub unicode_info: bool,
        pub name: Option<&'static str>,
        pub args: Option<&'static str>,
        pub env_target: Option<&'static str>,
        pub aumid: Option<&'static str>,
        /// A file name written into the ID list as UTF-16 text, at an odd offset (as shell items have it).
        pub id_file: Option<&'static str>,
    }

    fn utf16z_bytes(s: &str) -> Vec<u8> {
        s.encode_utf16()
            .chain([0])
            .flat_map(|u| u.to_le_bytes())
            .collect()
    }

    fn string_data(s: &str, out: &mut Vec<u8>) {
        out.extend((s.encode_utf16().count() as u16).to_le_bytes());
        out.extend(s.encode_utf16().flat_map(|u| u.to_le_bytes()));
    }

    impl LinkBuilder {
        pub fn build(&self) -> Vec<u8> {
            let mut flags = FLAG_UNICODE;
            let mut body = Vec::new();
            if self.id_list {
                flags |= FLAG_ID_LIST;
                let mut list = vec![0u8; 20];
                if let Some(f) = self.id_file {
                    list.push(0x91); // a stray byte: the text starts at an odd offset
                    list.extend(utf16z_bytes(f));
                    list.extend([0xdb, 0xdc, 0x91, 0x00]); // junk after it
                }
                body.extend((list.len() as u16).to_le_bytes());
                body.extend(list);
            }
            if let Some(path) = self.local_path {
                flags |= FLAG_LINK_INFO;
                let (dir, file) = path.rsplit_once('\\').unwrap();
                let base = format!("{dir}\\");
                let header = if self.unicode_info { 0x24u32 } else { 0x1C };
                let mut info = Vec::new();
                info.extend(0u32.to_le_bytes()); // size, patched below
                info.extend(header.to_le_bytes());
                info.extend(1u32.to_le_bytes()); // VolumeIDAndLocalBasePath
                info.extend(0u32.to_le_bytes()); // VolumeIDOffset (unused by the reader)
                let mut tail = Vec::new();
                let base_at = header as usize;
                tail.extend(base.bytes());
                tail.push(0);
                let suffix_at = base_at + tail.len();
                tail.extend(file.bytes());
                tail.push(0);
                info.extend((base_at as u32).to_le_bytes());
                info.extend(0u32.to_le_bytes()); // CommonNetworkRelativeLinkOffset
                info.extend((suffix_at as u32).to_le_bytes());
                if self.unicode_info {
                    let base_u = base_at + tail.len();
                    let bu = utf16z_bytes(&base);
                    let su_at = base_u + bu.len();
                    info.extend((base_u as u32).to_le_bytes());
                    info.extend((su_at as u32).to_le_bytes());
                    info.extend(&tail);
                    info.extend(bu);
                    info.extend(utf16z_bytes(file));
                } else {
                    info.extend(&tail);
                }
                let len = info.len() as u32;
                info[0..4].copy_from_slice(&len.to_le_bytes());
                body.extend(info);
            }
            if let Some(n) = self.name {
                flags |= FLAG_NAME;
                string_data(n, &mut body);
            }
            if let Some(a) = self.args {
                flags |= FLAG_ARGUMENTS;
                string_data(a, &mut body);
            }
            if let Some(t) = self.env_target {
                let mut block = vec![0u8; 0x314];
                block[0..4].copy_from_slice(&0x314u32.to_le_bytes());
                block[4..8].copy_from_slice(&BLOCK_ENVIRONMENT.to_le_bytes());
                let u = utf16z_bytes(t);
                block[268..268 + u.len()].copy_from_slice(&u);
                body.extend(block);
            }
            if let Some(id) = self.aumid {
                let value = {
                    let mut v = Vec::new();
                    v.extend(VT_LPWSTR.to_le_bytes());
                    v.extend(0u16.to_le_bytes());
                    v.extend((id.encode_utf16().count() as u32 + 1).to_le_bytes());
                    v.extend(utf16z_bytes(id));
                    v
                };
                let mut props = Vec::new();
                // A first, unrelated property (id 2) the reader must skip.
                props.extend((9u32 + 4 + 4).to_le_bytes());
                props.extend(2u32.to_le_bytes());
                props.push(0);
                props.extend([VT_LPSTR as u8, 0, 0, 0]);
                props.extend(0u32.to_le_bytes());
                props.extend((9 + value.len() as u32).to_le_bytes());
                props.extend(AUMID_PID.to_le_bytes());
                props.push(0);
                props.extend(value);
                props.extend(0u32.to_le_bytes());
                let mut storage = Vec::new();
                storage.extend(((24 + props.len()) as u32).to_le_bytes());
                storage.extend(PROPERTY_STORE_VERSION.to_le_bytes());
                storage.extend(AUMID_FMTID);
                storage.extend(props);
                let mut store = storage;
                store.extend(0u32.to_le_bytes());
                let mut block = Vec::new();
                block.extend(((8 + store.len()) as u32).to_le_bytes());
                block.extend(BLOCK_PROPERTY_STORE.to_le_bytes());
                block.extend(store);
                body.extend(block);
            }
            body.extend(0u32.to_le_bytes()); // terminal block
            let mut out = vec![0u8; HEADER_SIZE as usize];
            out[0..4].copy_from_slice(&HEADER_SIZE.to_le_bytes());
            out[4..8].copy_from_slice(&[0x01, 0x14, 0x02, 0x00]);
            out[20..24].copy_from_slice(&flags.to_le_bytes());
            out.extend(body);
            out
        }
    }

    #[test]
    fn reads_target_arguments_and_aumid() {
        let bytes = LinkBuilder {
            id_list: true,
            local_path: Some(r"C:\Program Files\Spotify\Spotify.exe"),
            unicode_info: true,
            args: Some("--profile Work"),
            aumid: Some("Spotify.Desktop"),
            ..Default::default()
        }
        .build();
        let link = parse(&bytes).unwrap();
        assert_eq!(
            link.target.as_deref(),
            Some(r"C:\Program Files\Spotify\Spotify.exe")
        );
        assert_eq!(link.args.as_deref(), Some("--profile Work"));
        assert_eq!(link.aumid.as_deref(), Some("Spotify.Desktop"));
    }

    #[test]
    fn the_file_name_in_the_id_list_is_found_at_any_alignment() {
        // Stray text units in front of a name stay (a name that ends the text is what callers compare).
        for file in [
            "Steam.lnk",
            r"UserPinned\TaskBar\Spotify.LNK",
            "Discord Canary.lnk",
        ] {
            let bytes = LinkBuilder {
                id_list: true,
                id_file: Some(file),
                ..Default::default()
            }
            .build();
            let want = file.rsplit('\\').next().unwrap();
            assert_eq!(
                parse(&bytes).unwrap().list_file.as_deref(),
                Some(want),
                "{file}"
            );
        }
        // A packaged app's AUMID is text in the list too; a stray printable unit before it is cut off by the name rules.
        for (text, want) in [
            (
                "TheBrowserCompany.Arc_ttt1ap7aakyb4!Arc",
                Some("TheBrowserCompany.Arc_ttt1ap7aakyb4!Arc"),
            ),
            (
                "Microsoft.WindowsTerminal_8wekyb3d8bbwe!App",
                Some("Microsoft.WindowsTerminal_8wekyb3d8bbwe!App"),
            ),
            ("Valve.Steam.Client", None),
            ("Pkg_short!App", None),
            ("C:\\Program Files\\WindowsApps\\x", None),
        ] {
            let bytes = LinkBuilder {
                id_list: true,
                id_file: Some(text),
                ..Default::default()
            }
            .build();
            assert_eq!(parse(&bytes).unwrap().list_aumid.as_deref(), want, "{text}");
        }
        // No text, or text that is no link: none.
        assert_eq!(
            parse(
                &LinkBuilder {
                    id_list: true,
                    ..Default::default()
                }
                .build()
            )
            .unwrap()
            .list_file,
            None
        );
        let bytes = LinkBuilder {
            id_list: true,
            id_file: Some("readme.txt"),
            ..Default::default()
        }
        .build();
        assert_eq!(parse(&bytes).unwrap().list_file, None);
    }

    #[test]
    fn ansi_link_info_without_unicode_variant() {
        let bytes = LinkBuilder {
            local_path: Some(r"C:\Tools\a.exe"),
            ..Default::default()
        }
        .build();
        assert_eq!(
            parse(&bytes).unwrap().target.as_deref(),
            Some(r"C:\Tools\a.exe")
        );
    }

    #[test]
    fn packaged_app_has_an_aumid_and_no_target() {
        let bytes = LinkBuilder {
            id_list: true,
            aumid: Some("Microsoft.WindowsTerminal_8wekyb3d8bbwe!App"),
            ..Default::default()
        }
        .build();
        let link = parse(&bytes).unwrap();
        assert_eq!(link.target, None);
        assert_eq!(
            link.aumid.as_deref(),
            Some("Microsoft.WindowsTerminal_8wekyb3d8bbwe!App")
        );
    }

    #[test]
    fn environment_block_is_the_fallback_target() {
        let bytes = LinkBuilder {
            env_target: Some(r"%WINDIR%\explorer.exe"),
            name: Some("Files"),
            ..Default::default()
        }
        .build();
        let link = parse(&bytes).unwrap();
        assert_eq!(link.target.as_deref(), Some(r"%WINDIR%\explorer.exe"));
        assert_eq!(link.name.as_deref(), Some("Files"));
    }

    #[test]
    fn rubbish_and_truncated_input_do_not_panic() {
        assert_eq!(parse(&[]), None);
        assert_eq!(
            parse(
                b"not a link at all, nothing to see here, move along please, thank you very much"
            ),
            None
        );
        let full = LinkBuilder {
            id_list: true,
            local_path: Some(r"C:\a\b.exe"),
            unicode_info: true,
            args: Some("x"),
            aumid: Some("id"),
            ..Default::default()
        }
        .build();
        for n in 0..full.len() {
            let _ = parse(&full[..n]);
        }
    }

    #[test]
    fn expand_env_replaces_known_names_only() {
        let look = |n: &str| (n == "WINDIR").then(|| r"C:\Windows".to_string());
        assert_eq!(
            expand_env(r"%WINDIR%\explorer.exe", look),
            r"C:\Windows\explorer.exe"
        );
        assert_eq!(expand_env(r"%NOPE%\x 100%", look), r"%NOPE%\x 100%");
        assert_eq!(expand_env("%%", look), "%%");
    }
}
