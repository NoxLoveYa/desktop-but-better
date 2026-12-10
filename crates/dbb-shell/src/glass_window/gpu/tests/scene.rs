//! What `Items::sync` puts into the scene: islands, flat pieces, the top bar, images and quads.

use super::dock::GROW;
use super::*;

#[test]
fn two_islands_draw_in_one_pass_and_an_unchanged_model_draws_nothing() {
    let Some(mut rig) = rig() else {
        eprintln!("no DX12 adapter: skipped");
        return;
    };
    rig.content.set_piece(0, rect(6.0, 220.0), 16.0);
    rig.content.set_piece(1, rect(870.0, 180.0), 16.0);
    assert!(rig.owed(), "the first frame is owed");
    let stats = rig.scene.stats();
    assert_eq!(
        (stats.passes, stats.dependent_glass, stats.textures_created),
        (1, 0, 0),
        "overlay: one pass, no blur"
    );

    let px = rig.draw();
    assert!(
        Rig::alpha(&px, 116, 5) > 0,
        "the hairline on the top row of the left island"
    );
    assert_eq!(
        &px[((20 * WINDOW[0] + 116) * 4) as usize..][..4],
        &[0, 0, 0, 0],
        "the body is DWM's: nothing drawn inside"
    );
    assert!(Rig::alpha(&px, 116, 37) > 0, "the film under the island");
    assert_eq!(Rig::alpha(&px, 400, 20), 0, "nothing between the islands");

    // The same model again: no frame. This is the "0 presents while idle" of the milestone.
    assert!(!rig.owed());
    assert!(!rig.owed());
    // One pixel wider: a frame, rewritten in place (no texture made).
    rig.content.set_piece(0, rect(6.0, 221.0), 16.0);
    assert!(rig.owed());
    assert_eq!(rig.scene.stats().textures_created, 0);
    assert!(!rig.owed());
}

#[test]
fn a_piece_without_room_has_no_overlay_and_is_not_an_error() {
    let Some(mut rig) = rig() else { return };
    // Flush with the window edge: the draw rect would leave the canvas, which the scene refuses.
    rig.content.set_piece(
        0,
        RectF {
            x: 0.0,
            y: 0.0,
            w: 100.0,
            h: 41.0,
        },
        16.0,
    );
    rig.content.set_piece(1, rect(300.0, 100.0), 16.0);
    assert!(rig.owed());
    assert_eq!(rig.items.glass[0], None);
    assert!(rig.items.glass[1].is_some());
    // Back inside: the overlay appears.
    rig.content.set_piece(0, rect(6.0, 100.0), 16.0);
    assert!(rig.owed());
    assert!(rig.items.glass[0].is_some());
}

#[test]
fn a_flat_piece_draws_no_edge_even_flush_with_the_window_and_a_plate_beside_it_still_does() {
    let Some(mut rig) = rig() else { return };
    // The top bar's strip: the whole window, square. Its sprite is the glass; the overlay has nothing to add.
    let whole = RectF {
        x: 0.0,
        y: 0.0,
        w: WINDOW[0] as f32,
        h: WINDOW[1] as f32,
    };
    rig.content.set_piece(0, whole, 0.0);
    assert!(rig.content.set_piece_flat(0, true));
    // A plate inside it is normal glass.
    rig.content.set_piece(
        1,
        RectF {
            x: 100.0,
            y: 6.0,
            w: 120.0,
            h: 28.0,
        },
        14.0,
    );
    assert!(rig.owed());
    assert_eq!(rig.items.glass[0], None, "no overlay for a flat piece");
    assert!(rig.items.glass[1].is_some(), "the plate keeps its rim");
    let px = rig.draw();
    for (x, y) in [
        (0, 0),
        (WINDOW[0] - 1, 0),
        (0, WINDOW[1] - 1),
        (WINDOW[0] - 1, WINDOW[1] - 1),
        (500, 0),
        (500, WINDOW[1] - 1),
    ] {
        assert_eq!(
            Rig::alpha(&px, x, y),
            0,
            "nothing at the edge of the strip, ({x}, {y})"
        );
    }
    assert!(Rig::alpha(&px, 160, 6) > 0, "the plate's hairline");
    // Back to normal glass: flush with the window it has no room, as before.
    assert!(rig.content.set_piece_flat(0, false));
    rig.owed();
    assert_eq!(rig.items.glass[0], None);
    // The flat flag is not reset by moving the piece.
    assert!(rig.content.set_piece_flat(0, true));
    rig.content.set_piece(
        0,
        RectF {
            w: whole.w - 1.0,
            ..whole
        },
        0.0,
    );
    assert!(rig.content.pieces[0].flat);
}

/// The top bar's glass pieces as the bar makes them: the strip when `strip` (flat, the whole window), then a plate for
/// every element (the hover rectangles of the real layout, all toggles on, drawn in as `compose::plates` does).
fn top_bar_pieces(strip: bool) -> Vec<(RectF, f32, bool)> {
    use crate::top_bar::compose::{self, Inputs, Measure};
    use crate::top_bar::tray_row::TrayRow;
    use dbb_win::{glyph::Glyph, text::TextStyle};

    struct Ruler;
    impl Measure for Ruler {
        fn image(&self, text: &str, _: TextStyle) -> Option<[i32; 2]> {
            (!text.is_empty()).then(|| [7 * text.chars().count() as i32 + 4, 21])
        }
    }
    let inputs = Inputs {
        window_w: TOP_BAR[0] as i32,
        strip_h: TOP_BAR[1] as i32,
        dpi: 96,
        name: Some("Finder".into()),
        title: Some("Documents".into()),
        clock: "Fri 4 Dec 21:42".into(),
        bell: true,
        volume: Some(Glyph::Speaker2),
        display: false,
        microphone: None,
        network: Some(Glyph::Wifi3),
        bluetooth: None,
        keyboard: None,
        stats: None,
        battery: Some(crate::battery::Item {
            glyph: Glyph::Battery4,
            text: "83%".into(),
        }),
        tray: Some(TrayRow {
            expanded: false,
            icons: 3,
        }),
        media: None,
    };
    let frame = compose::compose(&inputs, &Ruler);
    let all = dbb_config::ItemBackground {
        windows: true,
        app: true,
        clock: true,
        tray: true,
        volume: true,
        network: true,
        battery: true,
        bell: true,
        ..dbb_config::ItemBackground::default()
    };
    let plates = compose::plates(&frame, &all, TOP_BAR[1] as i32, 96);
    let rect = |p: &crate::bar::Piece| RectF {
        x: p.rect.left as f32,
        y: p.rect.top as f32,
        w: p.rect.width() as f32,
        h: p.rect.height() as f32,
    };
    let strip = compose::background(strip, TOP_BAR[0] as i32, TOP_BAR[1] as i32);
    strip
        .iter()
        .map(|p| (rect(p), p.radius as f32, true))
        .chain(
            plates
                .iter()
                .map(|(_, p)| (rect(p), p.radius as f32, false)),
        )
        .collect()
}

/// A top bar window (37 px, no film) in refraction: the canvas is the window grown by `GROW`.
const TOP_BAR: [u32; 2] = [1920, 37];

/// Plans the pieces of a top bar in refraction with the plates (and the strip) reading the plain backdrop or not, and
/// returns what the scene planned: `(dependent glass, passes, textures made)`.
fn plan_top_bar(rig: &mut Rig, strip: bool, reads_backdrop: bool) -> (u32, u32, u32) {
    rig.items.reset_glass(&mut rig.scene);
    rig.content.truncate_pieces(0);
    for (i, (rect, radius, flat)) in top_bar_pieces(strip).into_iter().enumerate() {
        rig.content.set_piece(i, rect, radius);
        rig.content.set_piece_flat(i, flat);
        rig.content.set_piece_reads_backdrop(i, reads_backdrop);
    }
    assert!(rig.owed());
    assert!(
        rig.items.glass.iter().all(Option::is_some),
        "every piece has its glass"
    );
    let s = rig.scene.stats();
    (s.dependent_glass, s.passes, s.textures_created)
}

#[test]
fn the_top_bar_plates_and_strip_read_the_backdrop_and_none_is_dependent() {
    let Some(mut rig) = rig_sized(TOP_BAR, Some(GROW)) else {
        eprintln!("no DX12 adapter: skipped");
        return;
    };
    for strip in [false, true] {
        // The control: plates that touch each other, or lie on the strip, are dependent glass without the flag.
        let (before, passes_before, textures_before) = plan_top_bar(&mut rig, strip, false);
        assert!(before > 0, "strip {strip}: the layout does make dependent glass when the pieces do not ask for the backdrop");
        let (dependent, passes, textures) = plan_top_bar(&mut rig, strip, true);
        eprintln!("top bar, strip {strip}: dependent {before} -> {dependent}, passes {passes_before} -> {passes}, textures {textures_before} -> {textures}");
        assert_eq!(dependent, 0, "strip {strip}");
        // One blur (two passes) per piece and one pass for the layer: no work texture, no composite blur.
        let pieces = top_bar_pieces(strip).len() as u32;
        assert_eq!(passes, 2 * pieces + 1, "strip {strip}");
        assert!(
            passes < passes_before && textures <= textures_before,
            "strip {strip}"
        );
    }
    rig.gpu.wait();
    assert_eq!(rig.gpu.error_count(), 0, "wgpu reported errors");
}

#[test]
fn the_flat_strips_corner_pixels_are_those_of_its_interior() {
    // The owner's bar (scale 0.75: 28 px high, refraction, strip and a plate): the strip's own glass leaves no bright
    // or seamed pixel at a corner. A white square seen there came from the backdrop (a window in the mirror), not
    // from the strip.
    const W: [u32; 2] = [2560, 28];
    for plate in [false, true] {
        let Some(mut rig) = rig_sized(W, Some(32)) else {
            return;
        };
        rig.content.set_piece(
            0,
            RectF {
                x: 0.0,
                y: 0.0,
                w: W[0] as f32,
                h: W[1] as f32,
            },
            0.0,
        );
        rig.content.set_piece_flat(0, true);
        rig.content.set_piece_reads_backdrop(0, true);
        if plate {
            rig.content.set_piece(
                1,
                RectF {
                    x: 1200.0,
                    y: 2.0,
                    w: 120.0,
                    h: 24.0,
                },
                12.0,
            );
            rig.content.set_piece_reads_backdrop(1, true);
        }
        assert!(rig.owed());
        let target = rig.gpu.target("probe layer", W[0], W[1]);
        let view = target.create_view(&wgpu::TextureViewDescriptor::default());
        let mut enc = rig
            .gpu
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        rig.scene.encode_layer(&mut enc, &view, None);
        rig.gpu.queue.submit([enc.finish()]);
        let px = rig.gpu.read_rgba8(&target);
        let at = |x: u32, y: u32| {
            let i = ((y * W[0] + x) * 4) as usize;
            [px[i], px[i + 1], px[i + 2], px[i + 3]]
        };
        let inner = at(100, 14);
        assert_eq!(inner[3], 255, "plate {plate}: the strip is opaque");
        for (x, y) in [
            (0, 0),
            (1, 0),
            (0, 1),
            (8, 8),
            (W[0] - 1, 0),
            (0, W[1] - 1),
            (W[0] - 1, W[1] - 1),
            (100, 0),
            (100, W[1] - 1),
        ] {
            assert_eq!(at(x, y), inner, "plate {plate}: corner pixel ({x}, {y})");
        }
    }
}

#[test]
fn a_dropped_piece_leaves_the_scene() {
    let Some(mut rig) = rig() else { return };
    rig.content.set_piece(0, rect(6.0, 220.0), 16.0);
    rig.content.set_piece(1, rect(870.0, 180.0), 16.0);
    assert!(rig.owed());
    rig.content.truncate_pieces(1);
    assert!(rig.owed());
    assert_eq!(rig.items.glass.len(), 1);
    let px = rig.draw();
    assert_eq!(
        Rig::alpha(&px, 960, 5),
        0,
        "the second island's hairline is gone"
    );
}

#[test]
fn images_and_quads_follow_the_model_and_go_in_the_right_order() {
    let Some(mut rig) = rig() else { return };
    let white = vec![255u8; 8 * 8 * 4];
    rig.content
        .set_image(0, &white, 8, 8, Alpha::Straight)
        .unwrap();
    rig.content.set_quad(
        3,
        QuadSpec {
            z: 100,
            rect: RectF {
                x: 40.0,
                y: 10.0,
                w: 8.0,
                h: 8.0,
            },
            radius: 2.0,
            fill: Fill::Solid([1.0; 4]),
            image: Some(0),
            opacity: 1.0,
        },
    );
    rig.content.set_piece(0, rect(6.0, 220.0), 16.0);
    assert!(rig.owed());
    let px = rig.draw();
    assert_eq!(
        Rig::alpha(&px, 44, 14),
        255,
        "the icon is drawn over the glass"
    );
    assert!(!rig.owed());

    // The icon changes: one more frame. The quad then goes, and the image with it (quad first).
    rig.content
        .set_image(0, &vec![0u8; 8 * 8 * 4], 8, 8, Alpha::Straight)
        .unwrap();
    assert!(rig.owed());
    rig.content.clear_quad(3);
    rig.content.clear_image(0);
    assert!(rig.owed());
    assert!(rig.items.quads.is_empty() && rig.items.images.is_empty());
    let px = rig.draw();
    assert_eq!(Rig::alpha(&px, 44, 14), 0);
    rig.gpu.wait();
    assert_eq!(rig.gpu.error_count(), 0, "wgpu reported errors");
}
