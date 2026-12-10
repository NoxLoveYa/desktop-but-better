use super::*;

const AUDIO: [Glyph; 13] = [
    Glyph::Mic,
    Glyph::MicMuted,
    Glyph::Headphones,
    Glyph::Headset,
    Glyph::SpeakerDevice,
    Glyph::Monitor,
    Glyph::Digital,
    Glyph::Virtual,
    Glyph::Remote,
    Glyph::Eye,
    Glyph::EyeSlash,
    Glyph::Ignore,
    Glyph::Restore,
];

/// The coverage of `glyph` at 96 px, and a reader of it at a point of the 24 by 24 grid.
fn at96(glyph: Glyph) -> impl Fn(f32, f32) -> u8 {
    let c = coverage(glyph, 96);
    move |x, y| c[(y * 4.0) as usize * 96 + (x * 4.0) as usize]
}

#[test]
fn audio_glyphs_rasterise_at_the_popover_sizes_with_the_ink_inside_the_box() {
    for glyph in AUDIO {
        for px in [16usize, 20, 24, 32, 48] {
            let c = coverage(glyph, px as u32);
            assert!(c.iter().any(|&v| v > 160), "{glyph:?} {px}: nothing solid");
            assert!(
                c.iter().any(|&v| v > 0 && v < 255),
                "{glyph:?} {px}: no antialiased edge"
            );
            let border = (0..px).flat_map(|i| [i, (px - 1) * px + i, i * px, i * px + px - 1]);
            for i in border {
                assert_eq!(c[i], 0, "{glyph:?} {px}: ink on the border at {i}");
            }
        }
    }
}

#[test]
fn audio_glyphs_keep_the_margin_and_the_size_of_the_set() {
    for glyph in AUDIO {
        let c = coverage(glyph, 96);
        let (mut lo, mut hi) = ([96usize; 2], [0usize; 2]);
        for (i, &v) in c.iter().enumerate() {
            if v > 0 {
                let (x, y) = (i % 96, i / 96);
                lo = [lo[0].min(x), lo[1].min(y)];
                hi = [hi[0].max(x + 1), hi[1].max(y + 1)];
            }
        }
        let units = |p: usize| p as f32 / 4.0;
        let (x0, y0, x1, y1) = (units(lo[0]), units(lo[1]), units(hi[0]), units(hi[1]));
        assert!(
            x0 >= 1.5 && y0 >= 1.5 && x1 <= 22.5 && y1 <= 22.5,
            "{glyph:?}: {x0} {y0} {x1} {y1}"
        );
        assert!(
            (x1 - x0).max(y1 - y0) >= 13.0,
            "{glyph:?} is too small: {} x {}",
            x1 - x0,
            y1 - y0
        );
    }
}

#[test]
fn a_slashed_glyph_is_its_base_cut_along_the_diagonal() {
    // Each base has ink 1.7 units off the diagonal, where the slash leaves a gap.
    for (slashed, base, gap) in [
        (Glyph::MicMuted, Glyph::Mic, (11.5, 9.1)),
        (Glyph::EyeSlash, Glyph::Eye, (13.2, 10.8)),
    ] {
        let (with, without) = (at96(slashed), at96(base));
        assert!(with(12.0, 12.0) > 200, "{slashed:?}: the slash itself");
        // The gap beside the slash keeps the base apart from it, and the far corners are as in the base.
        assert_eq!(with(gap.0, gap.1), 0, "{slashed:?}: gap beside the slash");
        assert!(
            without(gap.0, gap.1) > 200,
            "{base:?}: ink where the gap is"
        );
        // Far from the slash (the mic's foot, the eye's right corner) nothing changes.
        for (x, y) in [(14.8, 20.4), (20.5, 12.0)] {
            assert_eq!(with(x, y), without(x, y), "{slashed:?} at ({x}, {y})");
        }
        assert_ne!(coverage(slashed, 48), coverage(base, 48));
    }
}

#[test]
fn the_mic_is_a_capsule_in_a_cup_on_a_stem() {
    let at = at96(Glyph::Mic);
    assert!(at(12.0, 8.2) > 200, "the capsule");
    assert_eq!(at(12.0, 15.0), 0, "the gap between the capsule and the cup");
    assert!(at(12.0, 17.0) > 200, "the bottom of the cup");
    assert!(at(12.0, 19.0) > 200, "the stem");
    assert!(at(9.5, 20.4) > 200 && at(14.5, 20.4) > 200, "the foot");
    assert_eq!(at(5.0, 5.0), 0);
}

#[test]
fn headphones_have_a_band_and_two_cups_and_the_headset_adds_a_boom() {
    let (phones, set) = (at96(Glyph::Headphones), at96(Glyph::Headset));
    assert!(phones(12.0, 5.0) > 200, "the band");
    assert!(
        phones(4.8, 16.0) > 200 && phones(19.2, 16.0) > 200,
        "the cups"
    );
    assert_eq!(phones(12.0, 14.0), 0, "open between the cups");
    assert_eq!(phones(8.0, 20.7), 0, "no boom on the plain pair");
    assert!(set(8.0, 20.7) > 200, "the boom");
    assert!(set(11.4, 20.7) > 200, "the boom's tip");
}

#[test]
fn the_device_kinds_are_all_different_and_differ_from_the_top_bar_and_the_speaker_waves() {
    let kinds = [
        Glyph::Headphones,
        Glyph::Headset,
        Glyph::SpeakerDevice,
        Glyph::Monitor,
        Glyph::Digital,
        Glyph::Virtual,
        Glyph::Remote,
        Glyph::Mic,
    ];
    for (i, a) in kinds.iter().enumerate() {
        for b in &kinds[i + 1..] {
            assert_ne!(coverage(*a, 24), coverage(*b, 24), "{a:?} and {b:?}");
        }
        for other in [Glyph::TopBar, Glyph::Speaker3, Glyph::Speaker0] {
            assert_ne!(coverage(*a, 24), coverage(other, 24), "{a:?} and {other:?}");
        }
    }
}

#[test]
fn the_monitor_has_a_hollow_screen_and_a_stand_the_top_bar_does_not() {
    let at = at96(Glyph::Monitor);
    assert_eq!(at(12.0, 10.8), 0, "the screen is hollow");
    assert!(at(3.2, 10.8) > 200, "the bezel");
    assert!(at(12.0, 18.5) > 200, "the neck");
    assert!(at(9.0, 20.2) > 200 && at(15.0, 20.2) > 200, "the foot");
    assert_eq!(at(5.0, 18.5), 0, "nothing beside the neck");
}

#[test]
fn the_eye_has_a_pupil_in_a_lens_that_is_open_above_and_below() {
    let at = at96(Glyph::Eye);
    assert!(at(12.0, 12.0) > 200, "the pupil");
    assert_eq!(at(12.0, 8.5), 0, "open between the pupil and the lid");
    assert!(at(12.0, 6.0) > 200, "the upper lid");
    assert!(at(12.0, 18.0) > 200, "the lower lid");
    assert!(at(3.2, 12.0) > 200, "the corner");
}

#[test]
fn ignore_is_a_ring_with_a_slash_and_restore_is_restart_turned_the_other_way() {
    let at = at96(Glyph::Ignore);
    assert!(at(12.0, 3.4) > 200, "the ring");
    assert!(at(12.0, 12.0) > 200, "the slash");
    assert_eq!(at(17.0, 7.0), 0, "inside the ring, off the slash");
    // Restore is Restart mirrored left to right.
    let (restart, restore) = (coverage(Glyph::Restart, 96), coverage(Glyph::Restore, 96));
    for y in 0..96 {
        for x in 0..96 {
            let (a, b) = (restart[y * 96 + x], restore[y * 96 + (95 - x)]);
            assert!(a.abs_diff(b) <= 2, "({x},{y}): {a} vs {b}");
        }
    }
    assert_ne!(restart, restore);
}
