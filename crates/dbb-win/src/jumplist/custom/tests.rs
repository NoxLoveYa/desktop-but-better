use super::*;

/// A minimal shell link: the header (flags as given), the optional parts the flags announce, the terminal block. The
/// `tail` is an extra data block (size, then its bytes) placed before the terminal block.
fn link(flags: u32, id_list: &[u8], strings: &[(bool, &str)], tail: &[u8]) -> Vec<u8> {
    let mut b = vec![0u8; 0x4C];
    b[0] = 0x4C;
    b[4..20].copy_from_slice(&SHELL_LINK_CLSID);
    b[20..24].copy_from_slice(&flags.to_le_bytes());
    if flags & 1 != 0 {
        b.extend_from_slice(&(id_list.len() as u16).to_le_bytes());
        b.extend_from_slice(id_list);
    }
    for (unicode, text) in strings {
        if *unicode {
            let u: Vec<u16> = text.encode_utf16().collect();
            b.extend_from_slice(&(u.len() as u16).to_le_bytes());
            u.iter().for_each(|x| b.extend_from_slice(&x.to_le_bytes()));
        } else {
            b.extend_from_slice(&(text.len() as u16).to_le_bytes());
            b.extend_from_slice(text.as_bytes());
        }
    }
    b.extend_from_slice(tail);
    b.extend_from_slice(&[0, 0, 0, 0]);
    b
}

/// A link with an ID list, a name and arguments (unicode strings) and one extra data block.
fn plain_link() -> Vec<u8> {
    let block = [12u8, 0, 0, 0, 1, 2, 3, 4, 5, 6, 7, 8];
    link(
        0x1 | 0x4 | 0x20 | 0x80,
        &[9, 9, 9],
        &[(true, "Title"), (true, "/new")],
        &block,
    )
}

fn entry(link: &[u8]) -> Vec<u8> {
    [SHELL_LINK_CLSID.as_slice(), link].concat()
}

fn u32le(v: u32) -> Vec<u8> {
    v.to_le_bytes().to_vec()
}

fn custom_category(name: &str, links: &[Vec<u8>]) -> Vec<u8> {
    let u: Vec<u16> = name.encode_utf16().collect();
    let mut b = u32le(0);
    b.extend((u.len() as u16).to_le_bytes());
    u.iter().for_each(|x| b.extend(x.to_le_bytes()));
    b.extend(u32le(links.len() as u32));
    links.iter().for_each(|l| b.extend(entry(l)));
    b.extend(u32le(FOOTER));
    b
}

fn known_category(id: u32) -> Vec<u8> {
    [u32le(1), u32le(id), u32le(FOOTER)].concat()
}

fn tasks_category(links: &[Vec<u8>]) -> Vec<u8> {
    let mut b = u32le(2);
    b.extend(u32le(links.len() as u32));
    links.iter().for_each(|l| b.extend(entry(l)));
    b.extend(u32le(FOOTER));
    b
}

fn file(version: u32, count: u32, categories: &[Vec<u8>]) -> Vec<u8> {
    let mut b = [u32le(version), u32le(count), u32le(0)].concat();
    categories.iter().for_each(|c| b.extend_from_slice(c));
    b
}

fn full_file() -> Vec<u8> {
    file(
        2,
        3,
        &[
            custom_category("Most visited", &[plain_link(), plain_link()]),
            known_category(2),
            tasks_category(&[plain_link()]),
        ],
    )
}

#[test]
fn link_len_walks_the_link_to_its_terminal_block() {
    let l = plain_link();
    assert_eq!(link_len(&l), Some(l.len()));
    // More bytes after it do not count.
    let more = [l.clone(), vec![0xAA; 9]].concat();
    assert_eq!(link_len(&more), Some(l.len()));
}

#[test]
fn link_len_counts_ansi_strings_and_link_info() {
    let mut l = link(0x1 | 0x2 | 0x4 | 0x8, &[1, 2], &[], &[]);
    // Link info (size 8: itself and 4 bytes), then an ANSI name and relative path.
    let at = 0x4C + 2 + 2;
    let mut tail = 8u32.to_le_bytes().to_vec();
    tail.extend([0, 0, 0, 0]);
    tail.extend([3, 0]);
    tail.extend(*b"abc");
    tail.extend([2, 0]);
    tail.extend(*b"de");
    tail.extend([0, 0, 0, 0]);
    l.truncate(at);
    l.extend(tail);
    assert_eq!(link_len(&l), Some(l.len()));
}

#[test]
fn link_len_refuses_what_is_not_a_whole_link() {
    let l = plain_link();
    assert_eq!(link_len(&[]), None);
    assert_eq!(link_len(&l[..0x40]), None);
    assert_eq!(link_len(&l[..l.len() - 1]), None);
    let mut wrong_size = l.clone();
    wrong_size[0] = 0x4D;
    assert_eq!(link_len(&wrong_size), None);
    let mut wrong_clsid = l.clone();
    wrong_clsid[10] ^= 0xFF;
    assert_eq!(link_len(&wrong_clsid), None);
    // A block that claims more than the data holds.
    let big = link(0x80, &[], &[], &[0xFF, 0xFF, 0, 0]);
    assert_eq!(link_len(&big), None);
}

#[test]
fn a_whole_file_has_its_categories_in_order() {
    let bytes = full_file();
    let parsed = parse(&bytes);
    assert!(parsed.whole);
    let kinds: Vec<&Kind> = parsed.categories.iter().map(|c| &c.kind).collect();
    assert_eq!(
        kinds,
        vec![
            &Kind::Custom("Most visited".into()),
            &Kind::Known(Known::Recent),
            &Kind::Tasks
        ]
    );
    let counts: Vec<usize> = parsed.categories.iter().map(|c| c.links.len()).collect();
    assert_eq!(counts, vec![2, 0, 1]);
}

#[test]
fn link_ranges_are_the_link_data_after_the_class_id() {
    let bytes = full_file();
    let parsed = parse(&bytes);
    for range in parsed.categories.iter().flat_map(|c| &c.links) {
        assert_eq!(&bytes[range.clone()], plain_link().as_slice());
    }
}

#[test]
fn known_ids_map_to_frequent_and_recent() {
    let one = parse(&file(2, 2, &[known_category(1), known_category(2)]));
    let kinds: Vec<Kind> = one.categories.into_iter().map(|c| c.kind).collect();
    assert_eq!(
        kinds,
        vec![Kind::Known(Known::Frequent), Kind::Known(Known::Recent)]
    );
    assert!(!parse(&file(2, 1, &[known_category(3)])).whole);
}

#[test]
fn the_none_id_is_a_whole_category_that_lists_nothing() {
    let parsed = parse(&file(
        2,
        2,
        &[known_category(u32::MAX), tasks_category(&[plain_link()])],
    ));
    assert!(parsed.whole);
    assert_eq!(parsed.categories[0].kind, Kind::Empty);
    assert!(parsed.categories[0].links.is_empty());
    assert_eq!(parsed.categories[1].kind, Kind::Tasks);
}

#[test]
fn a_wrong_version_gives_nothing() {
    for version in [0, 1, 3] {
        let mut b = full_file();
        b[..4].copy_from_slice(&u32le(version));
        let parsed = parse(&b);
        assert!(!parsed.whole);
        assert!(parsed.categories.is_empty());
    }
    assert!(!parse(&[]).whole);
    assert!(!parse(&[2, 0, 0, 0, 1, 0, 0]).whole);
}

#[test]
fn a_missing_footer_stops_at_the_last_whole_category() {
    let mut cats = vec![
        custom_category("A", &[plain_link()]),
        tasks_category(&[plain_link()]),
    ];
    let broken = cats[1].len() - 4;
    cats[1].truncate(broken);
    let parsed = parse(&file(2, 2, &cats));
    assert!(!parsed.whole);
    assert_eq!(parsed.categories.len(), 1);
    assert_eq!(parsed.categories[0].kind, Kind::Custom("A".into()));
}

#[test]
fn a_wrong_footer_stops_at_the_last_whole_category() {
    let mut cats = vec![known_category(2), tasks_category(&[plain_link()])];
    let n = cats[1].len();
    cats[1][n - 1] ^= 0xFF;
    let parsed = parse(&file(2, 2, &cats));
    assert!(!parsed.whole);
    assert_eq!(parsed.categories.len(), 1);
}

#[test]
fn a_category_count_past_the_end_keeps_the_whole_ones() {
    let parsed = parse(&file(
        2,
        5,
        &[known_category(2), tasks_category(&[plain_link()])],
    ));
    assert!(!parsed.whole);
    assert_eq!(parsed.categories.len(), 2);
}

#[test]
fn an_entry_count_past_the_end_drops_that_category() {
    let mut tasks = tasks_category(&[plain_link()]);
    tasks[4..8].copy_from_slice(&u32le(2));
    let parsed = parse(&file(2, 2, &[known_category(1), tasks]));
    assert!(!parsed.whole);
    assert_eq!(parsed.categories.len(), 1);
    let huge = parse(&file(2, 1, &[[u32le(2), u32le(u32::MAX)].concat()]));
    assert!(!huge.whole && huge.categories.is_empty());
}

#[test]
fn an_entry_of_another_class_ends_the_category() {
    let mut other = tasks_category(&[plain_link()]);
    other[8] ^= 0xFF; // the first byte of the class id
    let parsed = parse(&file(2, 2, &[known_category(2), other]));
    assert!(!parsed.whole);
    assert_eq!(parsed.categories.len(), 1);
}

#[test]
fn an_unknown_category_type_ends_the_parse() {
    let parsed = parse(&file(
        2,
        2,
        &[known_category(2), [u32le(7), u32le(FOOTER)].concat()],
    ));
    assert!(!parsed.whole);
    assert_eq!(parsed.categories.len(), 1);
}

#[test]
fn a_custom_name_that_runs_past_the_end_is_refused() {
    let mut cat = custom_category("Name", &[]);
    cat[4..6].copy_from_slice(&0xFFFFu16.to_le_bytes());
    let parsed = parse(&file(2, 1, &[cat]));
    assert!(!parsed.whole && parsed.categories.is_empty());
}

#[test]
fn an_empty_file_with_no_categories_is_whole() {
    let parsed = parse(&file(2, 0, &[]));
    assert!(parsed.whole && parsed.categories.is_empty());
}

#[test]
fn scan_finds_links_by_class_id_and_skips_the_one_in_the_link_header() {
    let a = plain_link();
    let b = plain_link();
    let bytes = [vec![0xEE; 5], entry(&a), vec![1, 2, 3], entry(&b)].concat();
    let found = scan(&bytes);
    assert_eq!(found.len(), 2);
    assert_eq!(found[0].start, 5 + 16);
    assert!(found[0].end > found[0].start);
    assert_eq!(found[1].end, bytes.len());
    assert!(scan(&[]).is_empty());
    assert!(scan(&[0u8; 40]).is_empty());
}
