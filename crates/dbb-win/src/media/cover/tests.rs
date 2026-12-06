use super::*;

fn image(size: u32) -> Image {
    Image {
        size,
        width: size,
        height: size,
        rgba: vec![0; (size * size * 4) as usize].into(),
    }
}

fn cover(hash: u64, small: Option<u32>, big: Option<u32>) -> Cover {
    Cover {
        hash,
        source: (1920, 1080),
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
fn the_large_cover_is_as_tall_as_the_picture_between_sixteen_by_nine_wide_and_tall() {
    assert_eq!(cover_height(272, 1920, 1080), 153, "16:9");
    assert_eq!(cover_height(272, 500, 500), 272, "1:1");
    assert_eq!(cover_height(272, 1080, 1920), 484, "9:16");
    assert_eq!(cover_height(272, 4000, 100), 153, "a banner is cut to 16:9");
    assert_eq!(
        cover_height(272, 100, 4000),
        484,
        "a tall strip is cut to 9:16"
    );
    assert_eq!(cover_height(272, 4, 3), 204);
    assert!(cover_height(0, 0, 0) >= 1, "never a side of 0");
}

#[test]
fn the_plan_covers_the_target_keeping_the_shape() {
    // The bar's cover: a square from the middle; the picture covers it.
    let square = plan(1920, 1080, 40, true).unwrap();
    assert_eq!(square.target, (40, 40));
    assert_eq!(square.scaled, (71, 40));
    // The large cover: the picture's shape at the full width.
    let wide = plan(1280, 720, 272, false).unwrap();
    assert_eq!((wide.target, wide.scaled), ((272, 153), (272, 153)));
    let tall = plan(720, 1280, 272, false).unwrap();
    assert_eq!((tall.target, tall.scaled), ((272, 484), (272, 484)));
    assert_eq!(
        plan(100, 100, 272, false).unwrap().scaled,
        (272, 272),
        "a small picture is scaled up to the box as well"
    );
    // A picture beyond 16:9 is scaled to cover the clamped box (and cut after).
    let banner = plan(4000, 1000, 272, false).unwrap();
    assert_eq!(banner.target, (272, 153));
    assert!(banner.scaled.0 >= 272 && banner.scaled.1 >= 153);
    assert_eq!(plan(0, 10, 40, true), None);
    assert_eq!(plan(10, 10, 0, true), None);
    // Never smaller than the target, never beyond 4 times the box, for any shape.
    for (w, h) in [(7, 3), (3, 7), (8192, 1), (1, 8192), (333, 334)] {
        for square in [true, false] {
            let p = plan(w, h, 56, square).unwrap();
            assert!(
                p.scaled.0 >= p.target.0 && p.scaled.1 >= p.target.1,
                "{w}x{h}: {p:?}"
            );
            assert!(p.scaled.0 <= 224 && p.scaled.1 <= 224, "{w}x{h}: {p:?}");
        }
    }
}

#[test]
fn the_middle_is_cut_out_and_swapped_to_rgba() {
    // 4 x 1 picture, BGRA: four pixels with distinct blue.
    let bgra = [
        1, 20, 30, 255, 2, 20, 30, 255, 3, 20, 30, 255, 4, 20, 30, 255,
    ];
    let to = |side, target| Plan {
        side,
        source: (4, 1),
        scaled: (4, 1),
        target,
    };
    let img = crop(&bgra, 4, 1, &to(40, (2, 1))).unwrap();
    assert_eq!((img.size, img.width, img.height), (40, 2, 1));
    assert_eq!(&img.rgba[..], [30, 20, 2, 255, 30, 20, 3, 255]);
    let all = crop(&bgra, 4, 1, &to(40, (4, 1))).unwrap();
    assert_eq!((all.width, all.height), (4, 1), "the whole picture");
    let rows = [0_u8; 3 * 4 * 4];
    let img = crop(&rows, 3, 4, &to(8, (3, 2))).unwrap();
    assert_eq!((img.width, img.height), (3, 2), "cut at the top and bottom");
}

#[test]
fn a_crop_refuses_data_that_does_not_match_and_cuts_a_target_down_to_the_picture() {
    let bgra = vec![0_u8; 2 * 2 * 4];
    let to = |target| Plan {
        side: 4,
        source: (2, 2),
        scaled: (2, 2),
        target,
    };
    let img = crop(&bgra, 2, 2, &to((9, 9))).unwrap();
    assert_eq!(
        (img.width, img.height),
        (2, 2),
        "a target beyond the picture"
    );
    assert!(crop(&bgra[..15], 2, 2, &to((2, 2))).is_none(), "too short");
    assert!(
        crop(&bgra, 1, 1, &to((1, 1))).is_none(),
        "too long for the size it says"
    );
    assert!(crop(&[], 0, 0, &to((1, 1))).is_none());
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
    let joined = with_image(Some(&held), 5, false, (image(272), (1, 1)));
    assert_eq!(
        (
            joined.hash,
            joined.small.as_ref().map(|i| i.size),
            joined.big.as_ref().map(|i| i.size)
        ),
        (5, Some(40), Some(272))
    );
    let fresh = with_image(Some(&held), 6, false, (image(272), (1, 1)));
    assert_eq!(
        (fresh.hash, fresh.small.is_none(), fresh.big.is_some()),
        (6, true, true),
        "another picture drops the old sizes"
    );
    let first = with_image(None, 7, true, (image(40), (640, 360)));
    assert_eq!((first.small.is_some(), first.big.is_none()), (true, true));
    assert_eq!(first.source, (640, 360), "the picture's own shape is kept");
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
