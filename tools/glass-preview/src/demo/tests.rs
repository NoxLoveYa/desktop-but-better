use super::*;
use dbb_glass::Shape;

/// The panel's box for a panel of `panel` px centred at `centre`: (left, top, right, bottom).
fn panel_box(panel: [f32; 2], centre: [i32; 2]) -> [f32; 4] {
    let (cx, cy) = (centre[0] as f32, centre[1] as f32);
    [
        cx - panel[0] / 2.0,
        cy - panel[1] / 2.0,
        cx + panel[0] / 2.0,
        cy + panel[1] / 2.0,
    ]
}

fn inside(outer: [f32; 4], x: f32, y: f32, w: f32, h: f32) -> bool {
    x >= outer[0] - 0.01
        && y >= outer[1] - 0.01
        && x + w <= outer[2] + 0.01
        && y + h <= outer[3] + 0.01
}

fn label_for(panel: [f32; 2]) -> [u32; 2] {
    text::rasterize(LABEL_TEXT, label_font_px(panel))
        .expect("GDI can draw text")
        .size
}

#[test]
fn default_layout_has_the_documented_numbers() {
    // 400x160 panel in a 536x296 window.
    let l = layout([400.0, 160.0], [268, 148], [100, 22]);
    // Icons: 56 px, gap 14, row 266 wide, centred, 10 px above the centre.
    assert!(l.icons.iter().all(|r| r.w == 56.0 && r.h == 56.0));
    assert_eq!(l.icons[0].x, 268.0 - 133.0);
    assert_eq!(l.icons[1].x - l.icons[0].x, 70.0);
    assert_eq!(l.icons[0].y, 148.0 - 10.0 - 28.0);
    assert_eq!(l.icon_radius, 14.0);
    // Button: 112x56 capsule, centre 80 px from the right edge, in the icons' row.
    assert_eq!(l.button_size, [112.0, 56.0]);
    assert_eq!(l.button_centre, [268 + 200 - 80, 148 - 10]);
    // It covers the last icon (and stops short of the one before it), which is the point
    // of the glass button.
    let (b_left, b_right) = (
        l.button_centre[0] as f32 - 56.0,
        l.button_centre[0] as f32 + 56.0,
    );
    assert!(b_left <= l.icons[3].x && b_right >= l.icons[3].x + 56.0);
    assert!(b_left > l.icons[2].x + 56.0);
    // Label: below the icons, centred, whole pixels.
    let label = l.label.expect("fits");
    assert!(label.y >= l.icons[0].y + 56.0);
    assert_eq!(label.x, 268.0 - 50.0);
    assert_eq!(label.w, 100.0);
}

#[test]
fn everything_stays_inside_the_panel_for_any_size() {
    let sizes = [
        [40.0, 24.0],
        [41.0, 25.0],
        [100.0, 60.0],
        [400.0, 160.0],
        [401.0, 161.0],
        [800.0, 320.0],
        [1200.0, 800.0],
        [40.0, 800.0],
        [1200.0, 24.0],
        [300.0, 300.0],
    ];
    for panel in sizes {
        let centre = [700, 500];
        let outer = panel_box(panel, centre);
        let l = layout(panel, centre, label_for(panel));
        for (i, r) in l.icons.iter().enumerate() {
            assert!(inside(outer, r.x, r.y, r.w, r.h), "{panel:?} icon {i}");
        }
        // Icons do not overlap each other.
        for pair in l.icons.windows(2) {
            assert!(
                pair[0].x + pair[0].w <= pair[1].x,
                "{panel:?} icons overlap"
            );
        }
        let [bw, bh] = l.button_size;
        let (bx, by) = (
            l.button_centre[0] as f32 - bw / 2.0,
            l.button_centre[1] as f32 - bh / 2.0,
        );
        assert!(inside(outer, bx, by, bw, bh), "{panel:?} button");
        assert!(bw >= bh && bh >= 4.0, "{panel:?} button size {bw}x{bh}");
        if let Some(r) = l.label {
            assert!(inside(outer, r.x, r.y, r.w, r.h), "{panel:?} label");
        }
    }
}

#[test]
fn at_a_readable_size_the_label_sits_below_the_icons() {
    for panel in [[200.0, 80.0], [400.0, 160.0], [1200.0, 800.0]] {
        let l = layout(panel, [700, 500], label_for(panel));
        let label = l.label.expect("fits");
        assert!(label.y >= l.icons[0].y + l.icons[0].h, "{panel:?}");
    }
}

#[test]
fn a_label_wider_than_the_panel_is_dropped() {
    assert!(layout([40.0, 24.0], [100, 100], [200, 20]).label.is_none());
    assert!(layout([400.0, 160.0], [200, 100], [0, 0]).label.is_none());
}

#[test]
fn the_demo_lies_inside_the_panel_silhouette() {
    // What the hit test relies on: no demo item reaches outside the panel shape, so clicks on
    // the empty stage still pass through. Checked on the rounded box, corners included.
    let panel = [400.0, 160.0];
    let shape = Shape {
        half_w: 200.0,
        half_h: 80.0,
        radius: 60.0,
    };
    let centre = [268, 148];
    let l = layout(panel, centre, label_for(panel));
    let mut rects: Vec<RectF> = l.icons.to_vec();
    rects.extend(l.label);
    rects.push(RectF {
        x: l.button_centre[0] as f32 - l.button_size[0] / 2.0,
        y: l.button_centre[1] as f32 - l.button_size[1] / 2.0,
        w: l.button_size[0],
        h: l.button_size[1],
    });
    for r in rects {
        for (x, y) in [
            (r.x, r.y),
            (r.x + r.w, r.y),
            (r.x, r.y + r.h),
            (r.x + r.w, r.y + r.h),
        ] {
            let sdf = shape.sdf(x - centre[0] as f32, y - centre[1] as f32);
            assert!(sdf < 0.0, "corner ({x}, {y}) of {r:?} is outside: {sdf}");
        }
    }
}

#[test]
fn the_label_font_scales_with_the_panel() {
    assert_eq!(label_font_px([400.0, 160.0]), 16);
    assert_eq!(label_font_px([200.0, 80.0]), 8);
    assert_eq!(label_font_px([40.0, 24.0]), 4);
    // A very wide panel is limited by its height, a very flat one by half its width.
    assert_eq!(label_font_px([1200.0, 800.0]), 60);
    assert_eq!(label_font_px([100.0, 800.0]), 5);
}
