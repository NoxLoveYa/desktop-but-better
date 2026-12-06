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
        parse(b"not a link at all, nothing to see here, move along please, thank you very much"),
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
