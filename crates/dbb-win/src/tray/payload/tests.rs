use super::synth::{build, mutate, Rng, Spec};
use super::*;

const LAYOUTS: [Layout; 2] = [Layout::X86, Layout::X64];

fn rich(layout: Layout, tier: Tier) -> Spec {
    Spec {
        layout,
        tier,
        message: NIM_MODIFY,
        hwnd: 0x0002_0F10,
        uid: 42,
        flags: NIF_MESSAGE | NIF_ICON | NIF_TIP | NIF_STATE | NIF_INFO | NIF_GUID,
        callback_msg: 0x0401,
        hicon: 0x0007_00A2,
        tip: "Tip \u{00e9}\u{4e2d}".to_owned(),
        state: 1,
        state_mask: 3,
        info: "balloon text".to_owned(),
        version_or_timeout: 4,
        info_title: "title".to_owned(),
        info_flags: 2,
        guid: [9; 16],
        balloon_icon: 0x0009_0001,
        ..Spec::default()
    }
}

#[test]
fn known_sizes_match_shellapi() {
    // sizeof(NOTIFYICONDATAW): 956 (x86), 976 (x64); V1..V3 from the NOTIFYICONDATA_V*_SIZE macros.
    assert_eq!(
        [Tier::V1, Tier::V2, Tier::V3, Tier::V4].map(|t| cb_size_of(Layout::X86, t)),
        [152, 936, 952, 956]
    );
    assert_eq!(
        [Tier::V1, Tier::V2, Tier::V3, Tier::V4].map(|t| cb_size_of(Layout::X64, t)),
        [168, 952, 968, 976]
    );
    // One collision: x86 V3 and x64 V2 are both 952 bytes.
    let mut all: Vec<u32> = LAYOUTS
        .iter()
        .flat_map(|l| TIERS.iter().map(move |t| cb_size_of(*l, *t)))
        .collect();
    all.sort_unstable();
    all.dedup();
    assert_eq!(all.len(), 7);
    assert_eq!(
        classify_cb_size(952),
        vec![(Layout::X86, Tier::V3), (Layout::X64, Tier::V2)]
    );
    assert_eq!(classify_cb_size(976), vec![(Layout::X64, Tier::V4)]);
    assert!(classify_cb_size(953).is_empty());
}

#[test]
fn size_952_is_settled_on_the_content() {
    // Both readings of the same bytes, whatever the handle values.
    for (hwnd, hicon, flags) in [
        (0x0002_0F10, 0x0007_00A2, 0x3F),
        (0x10, 0x20, NIF_MESSAGE),
        (0x1_0432, 0, NIF_TIP),
    ] {
        let x86 = Spec {
            layout: Layout::X86,
            tier: Tier::V3,
            hwnd,
            hicon,
            flags,
            ..Spec::default()
        };
        let p = parse(&build(&x86)).unwrap();
        assert!(p.ambiguous);
        assert_eq!(
            (p.nid.layout, p.nid.tier, p.nid.hwnd, p.nid.hicon),
            (Layout::X86, Tier::V3, hwnd, hicon)
        );
        let x64 = Spec {
            layout: Layout::X64,
            tier: Tier::V2,
            hwnd,
            hicon,
            flags,
            ..Spec::default()
        };
        let p = parse(&build(&x64)).unwrap();
        assert!(p.ambiguous);
        assert_eq!(
            (p.nid.layout, p.nid.tier, p.nid.hwnd, p.nid.hicon),
            (Layout::X64, Tier::V2, hwnd, hicon)
        );
    }
    // Other sizes are never ambiguous.
    assert!(!parse(&build(&Spec::default())).unwrap().ambiguous);
}

#[test]
fn roundtrip_every_layout_and_tier() {
    for layout in LAYOUTS {
        for tier in TIERS {
            let s = rich(layout, tier);
            let p = parse(&build(&s)).unwrap_or_else(|e| panic!("{layout} {tier}: {e}"));
            assert_eq!(p.message, NIM_MODIFY);
            assert_eq!(p.nid_offset, 8);
            assert_eq!(p.tail_len, 0);
            let n = &p.nid;
            assert_eq!(
                (n.layout, n.tier, n.cb_size),
                (layout, tier, cb_size_of(layout, tier))
            );
            assert_eq!(
                (n.hwnd, n.uid, n.flags, n.callback_msg, n.hicon),
                (s.hwnd, 42, s.flags, 0x0401, s.hicon)
            );
            assert_eq!(n.tip, s.tip);
            if tier >= Tier::V2 {
                assert_eq!(
                    (n.state, n.state_mask, n.version_or_timeout, n.info_flags),
                    (1, 3, 4, 2)
                );
                assert_eq!(
                    (n.info.as_str(), n.info_title.as_str()),
                    ("balloon text", "title")
                );
            } else {
                assert_eq!((n.state, n.version_or_timeout), (0, 0));
                assert!(n.info.is_empty());
            }
            assert_eq!(n.guid, (tier >= Tier::V3).then_some([9u8; 16]));
            assert_eq!(
                n.balloon_icon,
                if tier >= Tier::V4 { 0x0009_0001 } else { 0 }
            );
        }
    }
}

#[test]
fn every_message_code_parses_and_the_next_does_not() {
    for m in NIM_ADD..=NIM_SETVERSION {
        let s = Spec {
            message: m,
            ..Spec::default()
        };
        assert_eq!(parse(&build(&s)).unwrap().message, m);
    }
    let s = Spec {
        message: 5,
        ..Spec::default()
    };
    assert_eq!(parse(&build(&s)), Err(ParseError::UnknownMessage(5)));
}

#[test]
fn x86_handles_are_sign_extended() {
    let s = Spec {
        layout: Layout::X86,
        hwnd: -16,
        hicon: -2,
        ..Spec::default()
    };
    let n = parse(&build(&s)).unwrap().nid;
    assert_eq!((n.hwnd, n.hicon), (-16, -2));
    // A 32-bit value with the top bit set, as raw bytes.
    let mut raw = build(&Spec {
        layout: Layout::X86,
        ..Spec::default()
    });
    raw[8 + 4..8 + 8].copy_from_slice(&0xFFFF_FFF0u32.to_le_bytes());
    assert_eq!(parse(&raw).unwrap().nid.hwnd, -16);
}

#[test]
fn x64_handles_keep_all_64_bits() {
    let s = Spec {
        layout: Layout::X64,
        hwnd: 0x1234_5678_9ABC,
        ..Spec::default()
    };
    assert_eq!(parse(&build(&s)).unwrap().nid.hwnd, 0x1234_5678_9ABC);
}

#[test]
fn every_prefix_of_a_valid_payload_is_rejected() {
    for layout in LAYOUTS {
        for tier in TIERS {
            let full = build(&rich(layout, tier));
            for len in 0..full.len() {
                let r = parse(&full[..len]);
                assert!(
                    r.is_err(),
                    "{layout} {tier}: prefix {len} of {} parsed",
                    full.len()
                );
                if len >= 12 {
                    assert_eq!(
                        r,
                        Err(ParseError::Truncated {
                            need: full.len(),
                            have: len
                        })
                    );
                } else {
                    assert_eq!(r, Err(ParseError::TooShort { len }));
                }
            }
            assert!(parse(&full).is_ok());
        }
    }
}

#[test]
fn oversized_payload_keeps_the_tail_and_a_huge_one_is_refused() {
    for layout in LAYOUTS {
        let s = Spec {
            layout,
            tail: 100,
            ..Spec::default()
        };
        let p = parse(&build(&s)).unwrap();
        assert_eq!(p.tail_len, 100);
        assert_eq!(p.nid.cb_size, cb_size_of(layout, Tier::V4));
    }
    let big = vec![0u8; MAX_PAYLOAD + 1];
    assert_eq!(
        parse(&big),
        Err(ParseError::TooLarge {
            len: MAX_PAYLOAD + 1
        })
    );
    // The limit itself is looked at (and rejected for its content, not its size).
    assert_eq!(parse(&vec![0u8; MAX_PAYLOAD]), Err(ParseError::BadMagic(0)));
}

#[test]
fn wrong_cb_size_is_refused_for_each_tier_and_layout() {
    for layout in LAYOUTS {
        for tier in TIERS {
            let good = cb_size_of(layout, tier);
            let full = build(&rich(layout, tier));
            for bad in [
                0,
                1,
                4,
                good - 1,
                good + 1,
                good + 4,
                1000,
                4096,
                0x7FFF_FFFF,
                0x8000_0000,
                u32::MAX,
            ] {
                if !classify_cb_size(bad).is_empty() {
                    continue; // another real size: tested below
                }
                let mut d = full.clone();
                d[8..12].copy_from_slice(&bad.to_le_bytes());
                assert_eq!(
                    parse(&d),
                    Err(ParseError::BadCbSize { first: bad }),
                    "{layout} {tier} cb {bad}"
                );
            }
        }
    }
}

#[test]
fn cb_size_of_another_real_size_never_reads_past_the_buffer() {
    // An x86 payload that claims an x64 size, an x64 payload that claims x86, a V1 payload that claims V4, and so on:
    // either `Truncated` or a parse of the bytes that are there; never a panic, never a field from beyond the slice.
    for from in LAYOUTS {
        for from_tier in TIERS {
            let full = build(&rich(from, from_tier));
            for to in LAYOUTS {
                for to_tier in TIERS {
                    let mut d = full.clone();
                    d[8..12].copy_from_slice(&cb_size_of(to, to_tier).to_le_bytes());
                    match parse(&d) {
                        Ok(p) => assert!(p.nid_offset + p.nid.cb_size as usize <= d.len()),
                        Err(e) => assert!(matches!(e, ParseError::Truncated { .. }), "{e}"),
                    }
                }
            }
        }
    }
}

#[test]
fn bad_magic_and_short_headers() {
    let mut d = build(&Spec::default());
    d[0] ^= 1;
    assert!(matches!(parse(&d), Err(ParseError::BadMagic(_))));
    assert_eq!(parse(&[]), Err(ParseError::TooShort { len: 0 }));
    assert_eq!(
        parse(&[0x23, 0x34, 0x75, 0x34]),
        Err(ParseError::TooShort { len: 4 })
    );
}

#[test]
fn nid_offset_is_found_when_the_header_is_longer() {
    for (gap, off) in [(0usize, 8usize), (4, 12), (8, 16), (16, 24)] {
        let s = Spec {
            gap,
            ..Spec::default()
        };
        let p = parse(&build(&s)).unwrap();
        assert_eq!(p.nid_offset, off);
        assert_eq!(p.nid.uid, 7);
    }
    // A gap that is not a candidate is not found.
    let s = Spec {
        gap: 5,
        ..Spec::default()
    };
    assert!(parse(&build(&s)).is_err());
}

#[test]
fn tip_without_terminator_and_invalid_utf16() {
    let long = "x".repeat(300);
    let p = parse(&build(&Spec {
        tip: long,
        ..Spec::default()
    }))
    .unwrap();
    assert_eq!(p.nid.tip.len(), 128);
    let p = parse(&build(&Spec {
        tier: Tier::V1,
        tip: "y".repeat(100),
        ..Spec::default()
    }))
    .unwrap();
    assert_eq!(p.nid.tip.len(), 64);
    // A lone surrogate becomes U+FFFD.
    let mut d = build(&Spec::default());
    let tip = 8 + X64.tip;
    d[tip..tip + 2].copy_from_slice(&0xD800u16.to_le_bytes());
    d[tip + 2..tip + 4].copy_from_slice(&0u16.to_le_bytes());
    assert_eq!(parse(&d).unwrap().nid.tip, "\u{FFFD}");
}

#[test]
fn flag_names_text() {
    assert_eq!(flag_names(0), "-");
    assert_eq!(flag_names(NIF_ICON | NIF_TIP), "ICON|TIP");
    assert_eq!(flag_names(NIF_MESSAGE | 0x100), "MESSAGE|0x100");
}

#[test]
fn mutation_fuzz_never_panics_and_ok_results_fit() {
    let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
    let seeds: Vec<Vec<u8>> = LAYOUTS
        .iter()
        .flat_map(|l| TIERS.iter().map(move |t| build(&rich(*l, *t))))
        .collect();
    let (mut ok, mut err) = (0u32, 0u32);
    for i in 0..40_000 {
        let mut d = seeds[i % seeds.len()].clone();
        for _ in 0..1 + rng.below(3) {
            mutate(&mut d, &mut rng);
        }
        match parse(&d) {
            Ok(p) => {
                ok += 1;
                assert!(p.nid_offset + p.nid.cb_size as usize + p.tail_len == d.len());
                assert!(p.message <= NIM_SETVERSION && d.len() <= MAX_PAYLOAD);
            }
            Err(_) => err += 1,
        }
    }
    assert!(
        ok > 1000 && err > 1000,
        "ok {ok} err {err}: the mutations should reach both outcomes"
    );
}

#[test]
fn random_bytes_never_panic() {
    let mut rng = Rng(12345);
    for _ in 0..20_000 {
        let n = rng.below(1200);
        let mut d: Vec<u8> = (0..n).map(|_| rng.next_u64() as u8).collect();
        if d.len() >= 8 && rng.below(2) == 0 {
            d[0..4].copy_from_slice(&MAGIC.to_le_bytes());
            d[4..8].copy_from_slice(&(rng.below(5) as u32).to_le_bytes());
        }
        let _ = parse(&d);
    }
}
