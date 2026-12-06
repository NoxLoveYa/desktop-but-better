use super::*;

/// A picture of one luma per column band: `bands[x * bands.len() / width]`, any row.
struct Bands {
    size: [u32; 2],
    bands: Vec<f32>,
}

impl Pixels for Bands {
    fn size(&self) -> [u32; 2] {
        self.size
    }

    fn luma_at(&self, x: u32, _: u32) -> f32 {
        self.bands
            [(x as usize * self.bands.len() / self.size[0] as usize).min(self.bands.len() - 1)]
    }
}

fn near(a: f32, b: f32) -> bool {
    (a - b).abs() < 1e-3
}

#[test]
fn luma_weighs_green_most() {
    assert!(near(luma([0, 0, 0]), 0.0) && near(luma([255, 255, 255]), 1.0));
    assert!(luma([0, 255, 0]) > luma([255, 0, 0]) && luma([255, 0, 0]) > luma([0, 0, 255]));
}

#[test]
fn crop_area_is_centred_has_the_aspect_and_stays_on_the_monitor() {
    let [x0, y0, x1, y1] = crop_area([1920, 1080], 8.0, 0.5);
    assert!(
        near((x0 + x1) / 2.0, 960.0) && near(x1 - x0, 960.0) && near((x1 - x0) / (y1 - y0), 8.0)
    );
    assert!(near(y1, 1056.0) && y0 >= 0.0);
    // A tall aspect is capped by the monitor's height, a bad one counts as square.
    let [_, y0, _, y1] = crop_area([1920, 1080], 0.5, 1.0);
    assert!(near(y1 - y0, 1080.0) && y0 >= 0.0);
    let [x0, _, x1, _] = crop_area([100, 100], f32::NAN, 0.5);
    assert!(near(x1 - x0, 50.0));
}

#[test]
fn positions_come_from_the_system_values() {
    assert_eq!(Position::from_raw(0), Some(Position::Center));
    assert_eq!(Position::from_raw(4), Some(Position::Fill));
    assert_eq!(Position::from_raw(5), Some(Position::Span));
    assert_eq!(Position::from_raw(6), None);
    assert_eq!(Position::from_raw(-1), None);
}

#[test]
fn stretch_scales_each_axis_on_its_own() {
    let p = source_point(Position::Stretch, [100, 50], [200, 200], [100.0, 100.0]).unwrap();
    assert!(near(p[0], 50.0) && near(p[1], 25.0));
}

#[test]
fn fill_covers_the_area_and_crops_the_long_axis() {
    // A square picture on a wide monitor: scaled to the width, cropped top and bottom.
    let top = source_point(Position::Fill, [100, 100], [400, 100], [0.0, 0.0]).unwrap();
    assert!(near(top[0], 0.0) && near(top[1], 37.5), "{top:?}");
    let mid = source_point(Position::Fill, [100, 100], [400, 100], [200.0, 50.0]).unwrap();
    assert!(near(mid[0], 50.0) && near(mid[1], 50.0));
    // A tall picture on a wide monitor, and the other way round: always inside the picture.
    for (img, area) in [([50, 200], [400, 100]), ([400, 100], [100, 400])] {
        for p in [
            [0.0, 0.0],
            [area[0] as f32 - 0.5, area[1] as f32 - 0.5],
            [3.0, 90.0],
        ] {
            assert!(
                source_point(Position::Fill, img, area, p).is_some(),
                "{img:?} {area:?} {p:?}"
            );
        }
    }
}

#[test]
fn fit_leaves_the_background_around_the_picture() {
    // 100x100 on 400x100: 100 wide in the middle, 150 of background on each side.
    assert!(source_point(Position::Fit, [100, 100], [400, 100], [149.0, 50.0]).is_none());
    let p = source_point(Position::Fit, [100, 100], [400, 100], [150.5, 50.0]).unwrap();
    assert!(near(p[0], 0.5));
    assert!(source_point(Position::Fit, [100, 100], [400, 100], [250.5, 50.0]).is_none());
}

#[test]
fn center_keeps_the_pixel_size_and_crops_a_large_picture() {
    assert!(source_point(Position::Center, [100, 100], [400, 400], [10.0, 10.0]).is_none());
    let p = source_point(Position::Center, [100, 100], [400, 400], [200.0, 200.0]).unwrap();
    assert!(near(p[0], 50.0) && near(p[1], 50.0));
    // A 1000 wide picture on 400: the area shows the middle 400.
    let p = source_point(Position::Center, [1000, 1000], [400, 400], [0.0, 0.0]).unwrap();
    assert!(near(p[0], 300.0) && near(p[1], 300.0));
}

#[test]
fn tile_repeats_from_the_corner() {
    let p = source_point(Position::Tile, [30, 20], [400, 400], [65.0, 41.0]).unwrap();
    assert!(near(p[0], 5.0) && near(p[1], 1.0));
}

#[test]
fn the_strip_average_follows_the_placement() {
    // Left half black, right half white.
    let pic = Bands {
        size: [200, 100],
        bands: vec![0.0, 1.0],
    };
    // Stretched over a 400x300 monitor, a strip over the left quarter is black, over the right quarter white.
    let s = |x0, x1| {
        strip_luma(
            Some(&pic),
            Position::Stretch,
            0.5,
            [400, 300],
            [x0, 0, x1, 28],
        )
    };
    assert!(near(s(0, 100), 0.0) && near(s(300, 400), 1.0));
    let all = s(0, 400);
    assert!((all - 0.5).abs() < 0.03, "{all}");
}

#[test]
fn what_the_picture_does_not_cover_is_the_background() {
    let pic = Bands {
        size: [100, 100],
        bands: vec![1.0],
    };
    // Fit: 100 px of white in the middle of 400, black background elsewhere.
    let all = strip_luma(Some(&pic), Position::Fit, 0.0, [400, 100], [0, 0, 400, 20]);
    assert!((all - 0.25).abs() < 0.03, "{all}");
    let left = strip_luma(Some(&pic), Position::Fit, 0.0, [400, 100], [0, 0, 100, 20]);
    assert!(near(left, 0.0));
    assert!(near(
        strip_luma(None, Position::Fill, 0.8, [400, 100], [0, 0, 400, 20]),
        0.8
    ));
}

#[test]
fn a_strip_on_the_second_monitor_of_a_span_reads_its_own_part() {
    // One picture over two 200 px monitors: black on the first, white on the second.
    let pic = Bands {
        size: [400, 100],
        bands: vec![0.0, 1.0],
    };
    let on = |origin: i32| {
        strip_luma(
            Some(&pic),
            Position::Span,
            0.5,
            [400, 100],
            [origin, 0, origin + 200, 20],
        )
    };
    assert!(near(on(0), 0.0) && near(on(200), 1.0));
}

#[test]
fn the_sample_grid_is_bounded_for_odd_strips() {
    let pic = Bands {
        size: [10, 10],
        bands: vec![0.5],
    };
    for strip in [[0, 0, 1, 1], [0, 0, 7680, 90], [5, 5, 5, 5], [0, 0, 3, 200]] {
        let v = strip_luma(Some(&pic), Position::Fill, 0.0, [7680, 400], strip);
        assert!(near(v, 0.5), "{strip:?}: {v}");
    }
}

/// The real call on this PC: whatever the wallpaper is, it returns something sensible and never panics.
#[test]
fn the_real_wallpaper_reads_or_says_why_not() {
    let r = Rect {
        left: 0,
        top: 0,
        right: 1920,
        bottom: 1080,
    };
    match sample(r, 28) {
        Sample::Picture { luma, .. } | Sample::Colour { luma } => {
            assert!((0.0..=1.0).contains(&luma))
        }
        Sample::Unavailable(why) => assert!(!why.is_empty()),
    }
}
