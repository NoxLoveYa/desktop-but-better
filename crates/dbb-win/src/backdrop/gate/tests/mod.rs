use super::*;

mod gpu;
mod recheck;
mod wait;

fn region() -> Region {
    Region {
        x: 1,
        y: 2,
        w: 3,
        h: 4,
    }
}

fn seen(texels: &[u8]) -> Seen {
    Seen {
        region: region(),
        texels: texels.to_vec(),
    }
}

#[test]
fn the_level_is_the_constant_for_a_bar_and_smaller_for_a_tiny_region() {
    assert_eq!(level_for(822, 111), MIP_LEVEL);
    assert_eq!(level_for(2580, 57), MIP_LEVEL);
    assert_eq!(level_for(8, 8), 3);
    assert_eq!(level_for(4, 100), 2);
    assert_eq!(level_for(1, 1), 0);
    assert_eq!(level_for(0, 0), 0);
}

/// A frame with more than twice the pixels that the gate was made for is compared one level coarser for every factor of
/// four in its area; up to there nothing changes.
#[test]
fn the_level_grows_with_the_area_of_a_big_frame() {
    assert_eq!(level_for(1000, 1000), 3);
    assert_eq!(
        level_for(1999, 1000),
        3,
        "just under twice the detail pixels"
    );
    assert_eq!(level_for(2000, 1000), 4);
    assert_eq!(level_for(3840, 100), 3, "a 4K wide bar is small");
    assert_eq!(level_for(3840, 2160), 5, "8.3 M pixels");
    assert_eq!(level_for(7680, 4320), 6, "33 M pixels");
    assert_eq!(mip_size(7680, 4320, 6), (120, 68));
}

#[test]
fn the_scratch_texture_is_padded_to_a_multiple_of_the_level_and_the_mip_is_exact() {
    assert_eq!(padded_size(822, 111, 3), (824, 112));
    assert_eq!(padded_size(824, 112, 3), (824, 112));
    assert_eq!(padded_size(2580, 57, 3), (2584, 64));
    assert_eq!(padded_size(5, 7, 0), (5, 7));
    assert_eq!(padded_size(5, 7, 2), (8, 8));
    assert_eq!(mip_size(822, 111, 3), (103, 14));
    assert_eq!(mip_size(2580, 57, 3), (323, 8));
    assert_eq!(mip_size(8, 8, 3), (1, 1));
    assert_eq!(mip_size(5, 7, 2), (2, 2));
}

#[test]
fn only_a_frame_past_8k_is_not_gated() {
    assert!(gateable(2580, 57));
    assert!(gateable(1001, 1000));
    assert!(gateable(3840, 2160));
    assert!(gateable(7680, 4320));
    assert!(!gateable(8192, 8192));
    assert!(!gateable(u32::MAX, u32::MAX));
}

#[test]
fn a_frame_is_dropped_only_when_it_shows_the_picture_published_last() {
    let a = seen(&[1, 2, 3, 255]);
    let near = seen(&[1 + TOLERANCE, 2, 3, 255]);
    let far = seen(&[1 + TOLERANCE + 1, 2, 3, 255]);
    let elsewhere = Seen {
        region: Region { x: 9, ..region() },
        texels: a.texels.clone(),
    };
    assert!(gate_drops(Some(&near), Some(&a), false, false));
    assert!(
        !gate_drops(Some(&far), Some(&a), false, false),
        "a visible change is published"
    );
    assert!(
        !gate_drops(Some(&a), Some(&a), true, false),
        "the first frame is never gated"
    );
    assert!(
        !gate_drops(Some(&a), Some(&a), false, true),
        "a tap that wants every frame turns the gate off"
    );
    assert!(
        !gate_drops(Some(&elsewhere), Some(&a), false, false),
        "another region forces a publish"
    );
    assert!(
        !gate_drops(None, Some(&a), false, false),
        "a frame that was not reduced is published"
    );
    assert!(
        !gate_drops(Some(&a), None, false, false),
        "nothing published before: nothing to compare with"
    );
}

#[test]
fn the_last_picture_changes_only_when_a_frame_is_published() {
    let (a, b) = (seen(&[1, 2, 3, 255]), seen(&[9, 9, 9, 255]));
    assert_eq!(
        remember(false, Some(b.clone()), Some(a.clone())),
        (Some(a.clone()), Some(b.clone())),
        "not published: unchanged, the new one is spare"
    );
    assert_eq!(remember(false, None, None), (None, None));
    assert_eq!(
        remember(true, Some(b.clone()), Some(a.clone())),
        (Some(b), Some(a.clone())),
        "published: the new one, the old one is spare"
    );
    assert_eq!(
        remember(true, None, Some(a.clone())),
        (None, Some(a)),
        "published but not reduced: not known any more"
    );
}

#[test]
fn packing_drops_the_row_padding_and_reuses_the_buffer() {
    // Two rows of two texels, 12 bytes apart (4 bytes of padding).
    let data = [
        1, 2, 3, 4, 5, 6, 7, 8, 0xEE, 0xEE, 0xEE, 0xEE, 9, 10, 11, 12, 13, 14, 15, 16, 0xEE, 0xEE,
        0xEE, 0xEE,
    ];
    let mut out = Vec::with_capacity(64);
    out.extend_from_slice(&[0xAA; 40]);
    let at = out.as_ptr();
    pack_into(&mut out, &data, 12, 2, 2);
    assert_eq!(
        out,
        vec![1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16]
    );
    assert_eq!(
        out.as_ptr(),
        at,
        "no new allocation: what was there is replaced"
    );
}

#[test]
fn equal_texels_and_changes_within_the_tolerance_are_the_same_picture() {
    let a = [10, 20, 30, 255, 200, 100, 50, 255];
    assert!(seen(&a).same_picture(&seen(&a)));
    // Every colour channel off by the tolerance, in both directions; alpha anything.
    let b = [
        10 + TOLERANCE,
        20 - TOLERANCE,
        30 + TOLERANCE,
        0,
        200 - TOLERANCE,
        100,
        50 + TOLERANCE,
        7,
    ];
    assert!(seen(&a).same_picture(&seen(&b)));
    assert!(seen(&b).same_picture(&seen(&a)));
}

#[test]
fn one_channel_past_the_tolerance_is_another_picture() {
    let a = [10, 20, 30, 255, 200, 100, 50, 255];
    let mut b = a;
    b[5] += TOLERANCE + 1;
    assert!(!seen(&a).same_picture(&seen(&b)));
    let mut c = a;
    c[0] -= TOLERANCE + 1;
    assert!(!seen(&a).same_picture(&seen(&c)));
}

#[test]
fn another_region_or_another_size_is_another_picture() {
    let a = [1, 2, 3, 255];
    assert!(!seen(&a).same_picture(&Seen {
        region: Region { x: 9, ..region() },
        texels: a.to_vec()
    }));
    assert!(!seen(&a).same_picture(&seen(&[1, 2, 3, 255, 1, 2, 3, 255])));
}

#[test]
fn a_slow_fade_is_shown_once_it_has_moved_by_more_than_the_tolerance_from_what_was_shown() {
    // The caller keeps the last published picture and compares each frame with it, not with the one before.
    let mut shown = seen(&[100, 100, 100, 255]);
    let mut published = 0;
    for level in 100..=140u8 {
        let frame = seen(&[level, level, level, 255]);
        if !frame.same_picture(&shown) {
            published += 1;
            shown = frame;
        }
    }
    // 40 levels in steps of the tolerance + 1 = 4: 10 frames, never more than TOLERANCE levels off.
    assert_eq!(published, 10);
}
