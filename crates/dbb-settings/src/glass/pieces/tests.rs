use dbb_glass::Rect as PxCanvas;
use egui::{pos2, CornerRadius, Rect};

use super::*;

fn plate(role: Role, x: f32, y: f32, w: f32, h: f32, radius: u8) -> Plate {
    Plate {
        rect: Rect::from_min_size(pos2(x, y), egui::vec2(w, h)),
        radius: CornerRadius::same(radius),
        role,
    }
}

fn dark() -> Look {
    Look {
        appearance: 0.5,
        light: false,
        edge_dark: 0.5,
        blur: 1.0,
        refraction: 1.0,
    }
}

const WINDOW: [u32; 2] = [1320, 960];

/// The window's plates at 150 %: the body, the sidebar (inset 8, 168 wide, radius 12), a card, a hero and a popup.
fn page() -> Vec<Plate> {
    vec![
        plate(Role::Body, 0.0, 0.0, 880.0, 640.0, 14),
        plate(Role::Sidebar, 8.0, 8.0, 168.0, 624.0, 12),
        plate(Role::Card, 204.0, 80.0, 648.0, 200.0, 12),
        plate(Role::Hero, 204.0, 300.0, 648.0, 100.0, 12),
        plate(Role::Popup, 600.0, 120.0, 200.0, 120.0, 14),
    ]
}

#[test]
fn plates_become_pieces_with_pixel_rects_radii_and_roles() {
    let pieces = pieces(&page(), 1.5, WINDOW);
    let roles: Vec<Role> = pieces.iter().map(|p| p.role).collect();
    assert_eq!(
        roles,
        [Role::Sidebar, Role::Card, Role::Hero, Role::Popup],
        "the body is DWM's: it is no piece, and the order is the paint order"
    );
    let side = pieces[0];
    assert_eq!(
        side.full,
        PxRect {
            left: 12,
            top: 12,
            w: 252,
            h: 936
        }
    );
    assert_eq!(side.cut, side.full, "inside the window nothing is cut");
    assert_eq!(side.radius, 18.0, "12 pt at 150 %");
    assert_eq!(pieces[3].radius, 21.0, "14 pt at 150 %");
}

#[test]
fn a_piece_carries_the_scheme_the_overlay_and_a_distinct_z_each() {
    for (look, scheme) in [
        (dark(), 0.0),
        (
            Look {
                light: true,
                ..dark()
            },
            1.0,
        ),
    ] {
        let pieces = pieces(&page(), 1.5, WINDOW);
        let items = items(&pieces, &look, 1.5);
        assert_eq!(items.len(), pieces.len());
        for (_, item) in &items {
            assert!(item.params.overlay, "option B: the overlay glass");
            assert_eq!(item.params.scheme, scheme);
        }
        let mut zs: Vec<i32> = items.iter().map(|(z, _)| *z).collect();
        let sorted = zs.clone();
        zs.sort_unstable();
        zs.dedup();
        assert_eq!(zs, sorted, "z is distinct and rises with the roles");
        assert_eq!(zs.len(), items.len());
    }
}

/// The scene refuses a glass whose draw rect leaves the canvas, and the layer crops to the window: a plate that leaves the
/// window by any amount must still give a draw rect inside the canvas, with its cut edge far enough outside the window.
#[test]
fn a_plate_leaving_the_window_by_any_amount_draws_inside_the_canvas() {
    for ppp in [1.0f32, 1.25, 1.5, 2.0] {
        let g = grow(ppp);
        let canvas = [WINDOW[0] + 2 * g, WINDOW[1] + 2 * g];
        let mut tops = Vec::new();
        let mut y = -4000.0f32;
        while y < 4000.0 {
            tops.push(y);
            y += 13.0;
        }
        for (x, w) in [
            (-3000.0, 6000.0),
            (100.0, 300.0),
            (800.0, 900.0),
            (-50.0, 120.0),
        ] {
            for &top in &tops {
                let plates = [plate(Role::Card, x, top, w, 600.0, 12)];
                for piece in pieces(&plates, ppp, WINDOW) {
                    let item = glass_item(&piece, &dark(), ppp).expect("a piece with area");
                    let r: PxCanvas = item.draw_rect();
                    assert!(
                        r.x >= 0
                            && r.y >= 0
                            && r.x + r.w as i32 <= canvas[0] as i32
                            && r.y + r.h as i32 <= canvas[1] as i32,
                        "ppp {ppp}, plate at ({x}, {top}): draw rect {r:?} outside {canvas:?}"
                    );
                    let c = piece.cut;
                    let need = trim_of(&piece.full, ppp);
                    assert!(
                        need >= (14.0 * ppp).ceil() as i32 + 2,
                        "the corner must be out"
                    );
                    let (w, h) = (WINDOW[0] as i32, WINDOW[1] as i32);
                    // A cut edge is the trim outside the window, never inside it.
                    for (edge, cut, outside) in [
                        (piece.full.left, c.left, -c.left),
                        (piece.full.top, c.top, -c.top),
                        (piece.full.right(), c.right(), c.right() - w),
                        (piece.full.bottom(), c.bottom(), c.bottom() - h),
                    ] {
                        if cut != edge {
                            assert_eq!(outside, need, "ppp {ppp}: cut edge at {cut}");
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn a_plate_wholly_outside_the_trim_is_not_a_piece() {
    let ppp = 1.0;
    let full = PxRect::of(plate(Role::Card, 10.0, 0.0, 200.0, 100.0, 12).rect, ppp);
    let far = WINDOW[1] as f32 + trim_of(&full, ppp) as f32 + 1.0;
    assert!(pieces(
        &[plate(Role::Card, 10.0, far, 200.0, 100.0, 12)],
        ppp,
        WINDOW
    )
    .is_empty());
    let near = far - 2.0;
    assert_eq!(
        pieces(
            &[plate(Role::Card, 10.0, near, 200.0, 100.0, 12)],
            ppp,
            WINDOW
        )
        .len(),
        1
    );
}

#[test]
fn only_the_eight_cards_nearest_the_middle_are_glass() {
    let mut plates = vec![plate(Role::Sidebar, 8.0, 8.0, 168.0, 900.0, 12)];
    // Twelve cards, 100 px apart, the first above the window's middle (y 480) and the last below it.
    for i in 0..12 {
        plates.push(plate(
            Role::Card,
            200.0,
            20.0 + 100.0 * i as f32,
            600.0,
            80.0,
            12,
        ));
    }
    plates.push(plate(Role::Hero, 200.0, 0.0, 600.0, 50.0, 12));
    let kept = pieces(&plates, 1.0, WINDOW);
    let cards: Vec<i32> = kept
        .iter()
        .filter(|p| p.role == Role::Card)
        .map(|p| p.full.top)
        .collect();
    assert_eq!(
        cards,
        [120, 220, 320, 420, 520, 620, 720, 820][..],
        "centres 160..860 around 480"
    );
    assert_eq!(
        kept.iter().filter(|p| p.role != Role::Card).count(),
        2,
        "the others stay"
    );
    // Fewer cards: all stay.
    assert_eq!(pieces(&plates[..9], 1.0, WINDOW).len(), 9);
}

/// What the cut rule is for: the glow width, the shadow, the lens and the blur are fractions of the shorter side, so a card
/// whose height is cut would change them while it scrolls. Pinned, the cut card resolves to the pixels the whole card has.
#[test]
fn a_cut_card_resolves_to_the_pixels_of_the_whole_card() {
    let full = Look::base(&dark(), [640.0, 300.0], 18.0, 144);
    // The lens travel is capped at the shorter side, so a cut under a third of the whole card cannot hold it; it is the part of
    // the card that is out of the window anyway.
    for cut_h in [300.0f32, 250.0, 120.0] {
        let cut = [640.0, cut_h];
        let pinned = pinned(full.clone(), cut);
        let (a, b) = (full.resolve(), pinned.resolve());
        for (what, x, y) in [
            ("sigma", a.sigma_px, b.sigma_px),
            ("lens depth", a.lens_depth_px, b.lens_depth_px),
            ("lens travel", a.lens_disp_px, b.lens_disp_px),
            ("glow", a.glow_width_px, b.glow_width_px),
            ("shadow radius", a.shadow_radius_px, b.shadow_radius_px),
            ("shadow offset", a.shadow_offset_px, b.shadow_offset_px),
        ] {
            assert!(
                (x - y).abs() < 1e-3,
                "cut to {cut_h}: {what} {x} against {y}"
            );
        }
        assert_eq!(a.margin, b.margin, "cut to {cut_h}: the margin");
        assert_eq!(pinned.size_px, cut);
    }
    // Without the rule the numbers do move: the test would catch a missing pin.
    let loose = GlassParams {
        size_px: [640.0, 120.0],
        ..full.clone()
    };
    assert!((loose.resolve().glow_width_px - full.resolve().glow_width_px).abs() > 1.0);
}

#[test]
fn the_shadow_room_is_the_same_wherever_a_piece_is() {
    let ppp = 1.5;
    assert_eq!(room(ppp), grow(ppp) as i32 - trim_cap(ppp));
    assert!(room(ppp) >= (SHADOW_ROOM_PT * ppp) as i32);
    assert_eq!(grow(ppp) % 8, 0, "a whole 8 px");
    for ppp in [1.0f32, 1.25, 1.5, 1.75, 2.0, 3.0] {
        for y in [100.0, -50.0, 5000.0] {
            let plates = [plate(Role::Card, 40.0, y, 300.0, 200.0, 12)];
            for p in pieces(&plates, ppp, WINDOW) {
                let item = glass_item(&p, &dark(), ppp).unwrap();
                let margin = item.params.resolve().margin as i32;
                assert!(margin <= room(ppp), "ppp {ppp}, y {y}: margin {margin}");
            }
        }
    }
}
