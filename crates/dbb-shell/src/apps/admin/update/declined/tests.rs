use super::*;

fn record() -> Declined {
    Declined {
        hash: std::array::from_fn(|i| i as u8 * 7),
        reason: "The administrator prompt was cancelled.".into(),
    }
}

/// A folder of its own for one test.
fn dir(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("dbb-declined-{}-{tag}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

#[test]
fn the_file_has_two_lines_with_the_hash_in_hex() {
    let text = record().to_text();
    assert_eq!(
        text,
        "helper=00070e151c232a31383f464d545b626970777e858c939aa1a8afb6bdc4cbd2d9\nreason=The administrator prompt was cancelled.\n"
    );
    assert_eq!(Declined::parse(&text), Some(record()));
}

#[test]
fn the_keys_may_come_in_either_order_and_blank_lines_are_skipped() {
    let r = record();
    let text = format!("\nreason={}\n\nhelper={}\n", r.reason, to_hex(&r.hash));
    assert_eq!(Declined::parse(&text), Some(r));
}

#[test]
fn a_reason_is_one_short_line() {
    let r = Declined {
        reason: format!("a\nhelper={}\u{7}b{}", to_hex(&[9; 32]), "x".repeat(500)),
        ..record()
    };
    let text = r.to_text();
    assert_eq!(text.lines().count(), 2, "{text:?}");
    let back = Declined::parse(&text).expect("what was written reads back");
    assert_eq!(back.hash, r.hash, "a line break in the reason adds no key");
    assert!(back.reason.chars().count() <= MAX_REASON);
    assert!(!back.reason.contains('\u{7}'));
}

#[test]
fn text_that_is_not_the_record_reads_as_nothing_turned_down() {
    let hash = to_hex(&record().hash);
    let texts = [
        String::new(),
        "helper=abc\nreason=x\n".into(),
        format!("helper={hash}\n"),
        "reason=x\n".into(),
        format!("helper={hash}\nreason=x\nreason=y\n"),
        format!("helper={hash}\nreason=x\nextra=1\n"),
        format!("helper={}\nreason=x\n", hash.to_uppercase()),
        format!("helper={}\nreason=x\n", &hash[..62]),
        format!("helper={}zz\nreason=x\n", &hash[..62]),
        format!("helper {hash}\nreason=x\n"),
        "x".repeat(5000),
    ];
    for text in texts {
        assert_eq!(Declined::parse(&text), None, "{text:?}");
    }
}

#[test]
fn a_record_is_written_and_read_back() {
    let d = dir("roundtrip");
    let file = d.join(FILE_NAME);
    assert_eq!(load_from(&file), None, "no file: nothing turned down");
    assert!(save_to(&file, &record()));
    assert_eq!(load_from(&file), Some(record()));
    let newer = Declined {
        hash: [5; 32],
        reason: "again".into(),
    };
    assert!(save_to(&file, &newer));
    assert_eq!(
        load_from(&file),
        Some(newer),
        "the next record replaces the old"
    );
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn a_corrupt_or_oversized_file_is_ignored() {
    let d = dir("corrupt");
    let file = d.join(FILE_NAME);
    std::fs::write(&file, "not the record").unwrap();
    assert_eq!(load_from(&file), None);
    std::fs::write(&file, vec![b'x'; 10_000]).unwrap();
    assert_eq!(load_from(&file), None);
    std::fs::write(&file, [0xff, 0xfe, 0x00]).unwrap();
    assert_eq!(load_from(&file), None, "not UTF-8");
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn hex_reads_back_what_it_wrote() {
    let h: Hash = std::array::from_fn(|i| (i * 13 + 1) as u8);
    assert_eq!(from_hex(&to_hex(&h)), Some(h));
    assert_eq!(to_hex(&[0xab; 32]).len(), 64);
}
