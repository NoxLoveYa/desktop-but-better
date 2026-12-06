use super::*;

fn image(size: u32) -> Image {
    Image {
        size,
        rgba: vec![0; (size * size * 4) as usize].into(),
    }
}

fn cover(hash: u64, small: Option<u32>, big: Option<u32>) -> Cover {
    Cover {
        hash,
        small: small.map(image),
        big: big.map(image),
    }
}

#[test]
fn the_hash_is_fnv1a_64() {
    assert_eq!(fnv1a64(b""), 0xcbf2_9ce4_8422_2325);
    assert_eq!(fnv1a64(b"a"), 0xaf63_dc4c_8601_ec8c);
    assert_ne!(fnv1a64(b"ab"), fnv1a64(b"ba"));
}

#[test]
fn the_stream_cap_is_8_mib() {
    assert!(!stream_size_ok(0), "an empty stream is no cover");
    assert!(stream_size_ok(1));
    assert!(stream_size_ok(8 * 1024 * 1024));
    assert!(!stream_size_ok(8 * 1024 * 1024 + 1));
}

#[test]
fn the_loader_tells_a_stream_of_the_cap_from_a_longer_one_by_asking_for_one_byte_more() {
    // `LoadAsync(MAX_BYTES + 1)` answers with the cap itself for a stream of exactly the cap, and with one byte more for
    // a longer one: the second is refused without a size query on the player's stream.
    assert!(stream_size_ok(MAX_BYTES));
    assert!(!stream_size_ok(MAX_BYTES + 1));
}

#[test]
fn at_most_eight_sessions_keep_a_cover_the_shown_and_the_latest_played_first() {
    // (id, rank): id 9 is the shown one (the highest rank).
    let ranks: Vec<(u64, u64)> = (1..=9)
        .map(|id| (id, if id == 9 { u64::MAX } else { id * 10 }))
        .collect();
    let kept = keep_covers(&ranks, MAX_COVERS);
    assert_eq!(kept.len(), 8);
    assert!(kept.contains(&9), "the shown session keeps its cover");
    assert!(
        !kept.contains(&1),
        "the one that played longest ago loses it"
    );
    assert_eq!(
        kept,
        [2, 3, 4, 5, 6, 7, 8, 9],
        "in the order of the sessions"
    );
}

#[test]
fn few_sessions_all_keep_a_cover_and_a_tie_goes_to_the_lower_id() {
    assert_eq!(keep_covers(&[(5, 0), (6, 0)], 8), [5, 6]);
    assert_eq!(keep_covers(&[(7, 3), (4, 3), (9, 3)], 2), [7, 4]);
    assert!(keep_covers(&[], 8).is_empty());
}

#[test]
fn the_picture_cap_is_8192_pixels_a_side() {
    assert!(pixels_ok(1, 1) && pixels_ok(8192, 8192) && pixels_ok(8192, 1));
    assert!(
        !pixels_ok(8193, 100) && !pixels_ok(100, 8193) && !pixels_ok(0, 100) && !pixels_ok(100, 0)
    );
}

#[test]
fn a_picture_is_fitted_inside_the_box_keeping_its_shape() {
    assert_eq!(fit(1000, 1000, 40), Some((40, 40)));
    assert_eq!(fit(1000, 500, 100), Some((100, 50)));
    assert_eq!(fit(500, 1000, 100), Some((50, 100)));
    assert_eq!(
        fit(100, 100, 272),
        Some((272, 272)),
        "a small picture is scaled up to the box as well"
    );
    assert_eq!(fit(1, 1000, 40), Some((1, 40)), "never a side of 0");
    assert_eq!(fit(1001, 1000, 544), Some((544, 543)));
    assert_eq!(fit(0, 10, 40), None);
    assert_eq!(fit(10, 10, 0), None);
    // Never larger than the box, for any shape.
    for (w, h) in [(7, 3), (3, 7), (8192, 1), (1, 8192), (333, 334)] {
        let (fw, fh) = fit(w, h, 56).unwrap();
        assert!(
            fw >= 1 && fh >= 1 && fw <= 56 && fh <= 56 && fw.max(fh) == 56,
            "{w}x{h} -> {fw}x{fh}"
        );
    }
}

#[test]
fn a_letterboxed_picture_is_centred_and_swapped_to_rgba() {
    // 2 x 1 picture, BGRA: blue-ish and red-ish pixels.
    let bgra = [10, 20, 30, 255, 40, 50, 60, 255];
    let img = letterbox(&bgra, 2, 1, 4).unwrap();
    assert_eq!(img.size, 4);
    assert_eq!(img.rgba.len(), 4 * 4 * 4);
    let px = |x: usize, y: usize| &img.rgba[(y * 4 + x) * 4..(y * 4 + x) * 4 + 4];
    // Offset (4 - 2) / 2 = 1 across, (4 - 1) / 2 = 1 down.
    assert_eq!(px(1, 1), [30, 20, 10, 255]);
    assert_eq!(px(2, 1), [60, 50, 40, 255]);
    let ink: usize = img
        .rgba
        .as_chunks::<4>()
        .0
        .iter()
        .filter(|p| p[3] != 0)
        .count();
    assert_eq!(ink, 2, "everything else is transparent");
}

#[test]
fn a_letterbox_refuses_data_that_does_not_match() {
    let bgra = vec![0_u8; 2 * 2 * 4];
    assert!(
        letterbox(&bgra, 2, 2, 2).is_some(),
        "a square that fills the box"
    );
    assert!(letterbox(&bgra[..15], 2, 2, 4).is_none(), "too short");
    assert!(
        letterbox(&bgra, 1, 1, 4).is_none(),
        "too long for the size it says"
    );
    assert!(letterbox(&bgra, 2, 2, 1).is_none(), "larger than the box");
    assert!(letterbox(&[], 0, 0, 4).is_none());
}

#[test]
fn the_same_hash_with_its_sizes_is_decoded_again_for_nothing() {
    let want = Want {
        small: Some(40),
        big: None,
    };
    let held = cover(9, Some(40), None);
    assert!(
        todo(Some(&held), 9, want).is_empty(),
        "the dedupe: nothing to decode"
    );
    assert!(!needs_read(Some(&held), want));
}

#[test]
fn a_new_hash_decodes_every_wanted_size() {
    let want = Want {
        small: Some(40),
        big: Some(272),
    };
    let held = cover(9, Some(40), Some(272));
    assert_eq!(
        todo(Some(&held), 10, want),
        Todo {
            small: Some(40),
            big: Some(272)
        }
    );
    assert_eq!(
        todo(None, 10, want),
        Todo {
            small: Some(40),
            big: Some(272)
        }
    );
    assert_eq!(todo(None, 10, Want::default()), Todo::default());
}

#[test]
fn the_same_hash_decodes_only_the_missing_or_changed_size() {
    let held = cover(9, Some(40), None);
    // The popover opened: the big one is new.
    assert_eq!(
        todo(
            Some(&held),
            9,
            Want {
                small: Some(40),
                big: Some(272)
            }
        ),
        Todo {
            small: None,
            big: Some(272)
        }
    );
    // The bar moved to a bigger DPI: the small one is new, the big one stays.
    let both = cover(9, Some(40), Some(272));
    assert_eq!(
        todo(
            Some(&both),
            9,
            Want {
                small: Some(56),
                big: Some(272)
            }
        ),
        Todo {
            small: Some(56),
            big: None
        }
    );
    // The popover closed: nothing is wanted, nothing is decoded; the big image is kept for a reopen.
    assert!(todo(
        Some(&both),
        9,
        Want {
            small: Some(40),
            big: None
        }
    )
    .is_empty());
}

#[test]
fn a_thumbnail_is_read_again_only_when_it_can_add_something() {
    let want = Want {
        small: Some(40),
        big: Some(272),
    };
    assert!(!needs_read(None, Want::default()), "nothing wanted");
    assert!(needs_read(None, want), "no cover yet");
    assert!(
        needs_read(Some(&cover(1, Some(40), None)), want),
        "the big one is missing"
    );
    assert!(
        needs_read(Some(&cover(1, Some(32), Some(272))), want),
        "the small one is of another box"
    );
    assert!(!needs_read(Some(&cover(1, Some(40), Some(272))), want));
}

#[test]
fn a_decoded_size_joins_the_cover_of_its_picture_or_starts_a_new_one() {
    let held = cover(5, Some(40), None);
    let joined = with_image(Some(&held), 5, false, image(272));
    assert_eq!(
        (
            joined.hash,
            joined.small.as_ref().map(|i| i.size),
            joined.big.as_ref().map(|i| i.size)
        ),
        (5, Some(40), Some(272))
    );
    let fresh = with_image(Some(&held), 6, false, image(272));
    assert_eq!(
        (fresh.hash, fresh.small.is_none(), fresh.big.is_some()),
        (6, true, true),
        "another picture drops the old sizes"
    );
    let first = with_image(None, 7, true, image(40));
    assert_eq!((first.small.is_some(), first.big.is_none()), (true, true));
}

#[test]
fn covers_are_equal_when_picture_and_sizes_are() {
    assert_eq!(cover(1, Some(40), None), cover(1, Some(40), None));
    assert_ne!(cover(1, Some(40), None), cover(2, Some(40), None));
    assert_ne!(cover(1, Some(40), None), cover(1, Some(56), None));
    assert_ne!(cover(1, Some(40), None), cover(1, Some(40), Some(272)));
    assert_eq!(
        cover(1, Some(40), Some(272)).without_big(),
        cover(1, Some(40), None)
    );
}
