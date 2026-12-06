use super::*;

use crate::preset::testdata::{EXAMPLE, EXAMPLE_JSON};

/// A small deterministic byte source (xorshift), so the test needs no crate.
fn bytes(seed: u64, len: usize) -> Vec<u8> {
    let mut x = seed | 1;
    (0..len)
        .map(|_| {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            (x >> 24) as u8
        })
        .collect()
}

#[test]
fn rfc_4648_vectors() {
    for (plain, coded) in [
        ("", ""),
        ("f", "my"),
        ("fo", "mzxq"),
        ("foo", "mzxw6"),
        ("foob", "mzxw6yq"),
        ("fooba", "mzxw6ytb"),
        ("foobar", "mzxw6ytboi"),
    ] {
        assert_eq!(encode(plain.as_bytes()), coded);
        assert_eq!(decode(coded).unwrap(), plain.as_bytes());
    }
}

#[test]
fn round_trips_zero_to_three_hundred_bytes() {
    for len in 0..=300 {
        let data = bytes(len as u64 + 7, len);
        let text = encode(&data);
        assert!(text.chars().all(|c| matches!(c, 'a'..='z' | '2'..='7')));
        assert_eq!(decode(&text).unwrap(), data, "{len} bytes");
    }
}

#[test]
fn the_example_of_the_spec_decodes() {
    let json = unwrap(EXAMPLE).unwrap();
    assert_eq!(json, EXAMPLE_JSON);
    assert_eq!(json.len(), 207);
    assert_eq!(EXAMPLE.len(), 345);
    assert_eq!(wrap(&json), EXAMPLE);
}

#[test]
fn decode_refuses_a_bad_character_a_bad_length_and_stray_bits() {
    assert_eq!(decode("ab1d"), Err(CodecError::BadChar));
    assert_eq!(decode("ab d"), Err(CodecError::BadChar));
    assert_eq!(decode("my======"), Err(CodecError::BadChar));
    for bad in ["a", "aaa", "aaaaaa"] {
        assert_eq!(decode(bad), Err(CodecError::BadLength), "{bad}");
    }
    assert_eq!(decode("ab"), Err(CodecError::StrayBits));
}

#[test]
fn unwrap_accepts_what_chats_do() {
    let tail = &EXAMPLE[PREFIX.len()..];
    let upper = EXAMPLE.to_uppercase();
    let spaced: String = tail
        .as_bytes()
        .chunks(40)
        .map(|c| std::str::from_utf8(c).unwrap())
        .collect::<Vec<_>>()
        .join(" \r\n  ");
    let cases = [
        upper,
        format!("{PREFIX}{spaced}"),
        format!("here is mine: {EXAMPLE} enjoy"),
        format!("`{EXAMPLE}`"),
        format!("{EXAMPLE}\"."),
        format!("Here is mine:\n{}\n\nthanks a lot", EXAMPLE.to_uppercase()),
        format!("{PREFIX}{spaced}\nthanks"),
    ];
    for text in cases {
        assert_eq!(unwrap(&text).unwrap(), EXAMPLE_JSON, "{text}");
    }
}

#[test]
fn unwrap_refuses_a_bad_character_a_bad_length_and_too_much_text() {
    // A bad character ends the run: what is left is not the whole preset.
    let cut = format!("{}1{}", &EXAMPLE[..100], &EXAMPLE[101..]);
    assert_eq!(unwrap(&cut), Err(ImportError::Damaged));
    // One character short: a bad length or a half object.
    assert_eq!(
        unwrap(&EXAMPLE[..EXAMPLE.len() - 1]),
        Err(ImportError::Damaged)
    );
    assert_eq!(unwrap(&format!("{PREFIX}a")), Err(ImportError::Damaged));
    assert_eq!(unwrap(PREFIX), Err(ImportError::Damaged));
    // 64 KB + 1 of text.
    let big = format!(
        "{EXAMPLE}{}",
        " ".repeat(MAX_TEXT_BYTES + 1 - EXAMPLE.len())
    );
    assert_eq!(big.len(), MAX_TEXT_BYTES + 1);
    assert_eq!(unwrap(&big), Err(ImportError::TooLarge));
    // The payload cap.
    let long = format!("{PREFIX}{}", "a".repeat(MAX_PAYLOAD_CHARS + 1));
    assert_eq!(unwrap(&long), Err(ImportError::TooLarge));
}

#[test]
fn a_payload_at_the_cap_is_read() {
    let json = format!(r#"{{"pad":"{}"}}"#, "x".repeat(8192 - 10));
    assert_eq!(json.len(), 8192);
    let text = wrap(&json);
    assert_eq!(text.len() - PREFIX.len(), MAX_PAYLOAD_CHARS);
    assert_eq!(unwrap(&text).unwrap(), json);
}

#[test]
fn unwrap_tells_no_preset_from_a_newer_one() {
    assert_eq!(unwrap("hello"), Err(ImportError::NoPreset));
    assert_eq!(unwrap(""), Err(ImportError::NoPreset));
    assert_eq!(unwrap("dbb-preset-abc"), Err(ImportError::NoPreset));
    assert_eq!(unwrap("dbb-preset-2-mzxw6"), Err(ImportError::NewerVersion));
    assert_eq!(
        unwrap("see DBB-PRESET-12-mzxw6"),
        Err(ImportError::NewerVersion)
    );
}
