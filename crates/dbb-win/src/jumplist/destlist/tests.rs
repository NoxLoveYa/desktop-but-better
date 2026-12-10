use super::*;

fn put_u32(b: &mut [u8], at: usize, v: u32) {
    b[at..at + 4].copy_from_slice(&v.to_le_bytes());
}

/// One entry in the layout of `version`: number, pin state (`-1` = not pinned) and path.
fn entry(version: u32, number: u32, pin: i32, path: &str) -> Vec<u8> {
    let layout = if version == 1 { V1 } else { V3 };
    let units: Vec<u16> = path.encode_utf16().collect();
    let mut e = vec![0u8; layout.path_at + units.len() * 2 + layout.padding];
    put_u32(&mut e, 88, number);
    e[100..108].copy_from_slice(&(0x01D9_0000_0000_0000u64 + u64::from(number)).to_le_bytes());
    put_u32(&mut e, 108, pin as u32);
    e[layout.path_len_at..layout.path_len_at + 2]
        .copy_from_slice(&(units.len() as u16).to_le_bytes());
    for (i, u) in units.iter().enumerate() {
        let at = layout.path_at + i * 2;
        e[at..at + 2].copy_from_slice(&u.to_le_bytes());
    }
    e
}

fn stream(version: u32, entries: &[Vec<u8>]) -> Vec<u8> {
    let mut b = vec![0u8; HEADER_LEN];
    put_u32(&mut b, 0, version);
    put_u32(&mut b, 4, entries.len() as u32);
    put_u32(&mut b, 8, entries.len() as u32);
    for e in entries {
        b.extend_from_slice(e);
    }
    b
}

fn three(version: u32) -> Vec<u8> {
    stream(
        version,
        &[
            entry(version, 1, -1, r"C:\a.txt"),
            entry(version, 0x1f, 1, r"C:\b.txt"),
            entry(version, 2, 0, r"C:\c\é.txt"),
        ],
    )
}

#[test]
fn pinned_entries_come_in_pin_order_for_every_version() {
    for version in [1, 3, 4] {
        let list = parse(&three(version)).unwrap();
        assert_eq!(list.version, version);
        assert_eq!(list.entries.len(), 3);
        let pinned: Vec<(u32, &str)> = list
            .pinned()
            .iter()
            .map(|e| (e.number, e.path.as_str()))
            .collect();
        assert_eq!(
            pinned,
            vec![(2, r"C:\c\é.txt"), (0x1f, r"C:\b.txt")],
            "version {version}"
        );
    }
}

#[test]
fn minus_one_and_other_negative_pin_states_are_not_pinned() {
    let b = stream(3, &[entry(3, 1, -1, "x"), entry(3, 2, -7, "y")]);
    let list = parse(&b).unwrap();
    assert!(list.entries.iter().all(|e| e.pin.is_none()));
    assert!(list.pinned().is_empty());
}

#[test]
fn fields_are_read_from_their_offsets() {
    let list = parse(&three(4)).unwrap();
    let e = &list.entries[1];
    assert_eq!(e.number, 0x1f);
    assert_eq!(e.pin, Some(1));
    assert_eq!(e.filetime, 0x01D9_0000_0000_0000 + 0x1f);
    assert_eq!(e.path, r"C:\b.txt");
}

#[test]
fn an_empty_list_is_fine() {
    let list = parse(&stream(3, &[])).unwrap();
    assert!(list.entries.is_empty());
}

#[test]
fn unknown_versions_are_refused() {
    for version in [0, 2, 5, 0xFFFF_FFFF] {
        assert_eq!(
            parse(&stream(version, &[entry(3, 1, 0, "x")])),
            Err(Error::Version(version))
        );
    }
}

#[test]
fn a_stream_shorter_than_the_header_is_refused() {
    assert_eq!(parse(&[]), Err(Error::Short));
    assert_eq!(parse(&[3, 0, 0]), Err(Error::Short));
    assert_eq!(parse(&three(3)[..HEADER_LEN - 1]), Err(Error::Short));
}

#[test]
fn a_count_past_the_stream_is_refused() {
    let mut b = three(3);
    put_u32(&mut b, 4, 4);
    assert_eq!(parse(&b), Err(Error::Count));
    put_u32(&mut b, 4, 1_000_000);
    assert_eq!(parse(&b), Err(Error::Count));
    put_u32(&mut b, 4, u32::MAX);
    assert_eq!(parse(&b), Err(Error::Count));
}

#[test]
fn a_truncated_entry_is_refused() {
    let full = three(3);
    for cut in [1, 3, 4, 5, 20] {
        assert_eq!(
            parse(&full[..full.len() - cut]),
            Err(Error::Truncated),
            "cut {cut}"
        );
    }
    // Cut inside the first entry's fields.
    assert_eq!(parse(&full[..HEADER_LEN + 100]), Err(Error::Count));
}

#[test]
fn a_path_length_that_runs_past_the_end_is_refused() {
    let mut b = stream(3, &[entry(3, 1, 0, "ab")]);
    b[HEADER_LEN + 128..HEADER_LEN + 130].copy_from_slice(&0xFFFFu16.to_le_bytes());
    assert_eq!(parse(&b), Err(Error::Truncated));
}

#[test]
fn bytes_after_the_last_entry_are_ignored() {
    let mut b = three(3);
    b.extend_from_slice(&[0u8; 7]);
    assert_eq!(parse(&b).unwrap().entries.len(), 3);
}

#[test]
fn version_6_has_the_version_3_layout_and_must_fill_the_stream() {
    let list = parse(&three(6)).unwrap();
    assert_eq!(list.version, 6);
    let pinned: Vec<u32> = list.pinned().iter().map(|e| e.number).collect();
    assert_eq!(pinned, vec![2, 0x1f]);
    let mut longer = three(6);
    longer.push(0);
    assert_eq!(parse(&longer), Err(Error::Truncated));
}

#[test]
fn version_1_has_no_padding_so_a_v3_reading_of_it_fails_or_differs() {
    // The same entries in v1 are 4 bytes shorter each: a v1 stream with its version patched to 3 cannot parse as before.
    let mut b = three(1);
    put_u32(&mut b, 0, 3);
    assert_ne!(parse(&b).ok().map(|l| l.entries.len()), Some(3));
}
