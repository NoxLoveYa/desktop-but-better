use super::*;
use crate::{content::Fill, geom::RectF};

fn quad_at(x: f32, y: f32, w: f32, h: f32, opacity: f32) -> Quad {
    Quad {
        rect: RectF { x, y, w, h },
        corner_radius_px: 0.0,
        fill: Fill::Solid([1.0; 4]),
        image: None,
        opacity,
    }
}

fn item(id: u32, z: i32) -> Item {
    Item {
        id: ItemId(id),
        z,
        seq: u64::from(id),
        visible: true,
        kind: ItemKind::Quad(quad_at(0.0, 0.0, 10.0, 10.0, 1.0)),
        gpu: ItemGpu::None,
        uniforms_dirty: false,
        reserve: [0, 0],
        reads_backdrop: false,
    }
}

#[test]
fn items_are_found_by_id_after_adds_and_removes() {
    // Ids are handed out in insertion order and never reused; removal keeps the order.
    let mut items: Vec<Item> = (0..40).map(|n| item(n, 0)).collect();
    for n in 0..40 {
        assert_eq!(find_item(&items, ItemId(n)), Some(n as usize));
    }
    for gone in [0, 17, 39, 5, 6] {
        let index = find_item(&items, ItemId(gone)).unwrap();
        assert_eq!(items.remove(index).id, ItemId(gone));
        assert_eq!(find_item(&items, ItemId(gone)), None, "removed {gone}");
    }
    items.push(item(40, 3));
    items.push(item(41, -2));
    for (index, it) in items.iter().enumerate() {
        assert_eq!(find_item(&items, it.id), Some(index));
    }
    assert_eq!(find_item(&items, ItemId(99)), None);
    assert_eq!(find_item(&[], ItemId(0)), None);
}

/// The planner's input for a glass and a quad.
fn planned(id: u32, z: i32, glass: bool) -> PlanItem {
    PlanItem {
        id: ItemId(id),
        z,
        seq: u64::from(id),
        bounds: Rect {
            x: 0,
            y: 0,
            w: 4,
            h: 4,
        },
        glass: glass.then_some(GlassGeom {
            footprint: Rect {
                x: 0,
                y: 0,
                w: 4,
                h: 4,
            },
            blurred: true,
            reads_backdrop: false,
        }),
    }
}

#[test]
fn the_last_glass_is_the_highest_order_key() {
    assert_eq!(last_glass_key(&[]), None);
    assert_eq!(last_glass_key(&[planned(0, 0, false)]), None);
    // In draw order: glass 1 (z 0), a quad, glass 3 (z 5), a quad above it.
    let items = [
        planned(1, 0, true),
        planned(2, 1, false),
        planned(3, 5, true),
        planned(4, 9, false),
    ];
    assert_eq!(last_glass_key(&items), Some((5, 3)));
}

#[test]
fn a_move_after_every_glass_needs_no_re_plan() {
    let old = quad_at(10.0, 10.0, 40.0, 40.0, 1.0);
    // Away from any glass, over one, across its edge, resized into it, a sub-pixel move
    // that changes the pixel bounds.
    let moved = [
        quad_at(300.0, 10.0, 40.0, 40.0, 1.0),
        quad_at(120.0, 70.0, 40.0, 40.0, 1.0),
        quad_at(100.5, 60.0, 40.0, 40.0, 1.0),
        quad_at(10.0, 10.0, 400.0, 300.0, 1.0),
        quad_at(10.4, 10.0, 40.0, 40.0, 0.5),
    ];
    let top = Some((0, 7));
    for new in &moved {
        // Later z, and the same z inserted later.
        for key in [(1, 8), (0, 8), (5, 20)] {
            assert!(!quad_change_replans(&old, new, key, top), "{key:?} {new:?}");
        }
    }
    // Without any glass the bounds never matter.
    assert!(!quad_change_replans(&old, &moved[1], (-3, 0), None));
}

#[test]
fn a_move_that_is_not_after_every_glass_re_plans() {
    let old = quad_at(10.0, 10.0, 40.0, 40.0, 1.0);
    let top = Some((2, 7));
    // Bounds change away from every glass or into one: the planner may need either, so both
    // re-plan.
    for new in [
        quad_at(300.0, 10.0, 40.0, 40.0, 1.0),
        quad_at(100.5, 60.0, 40.0, 40.0, 1.0),
        quad_at(10.0, 10.0, 400.0, 300.0, 1.0),
    ] {
        // Below the glass (lower z), between glass items (lower seq at equal z), and the glass
        // itself at the same key.
        for key in [(1, 8), (2, 3), (2, 7), (-4, 9)] {
            assert!(quad_change_replans(&old, &new, key, top), "{key:?} {new:?}");
        }
    }
}

#[test]
fn a_look_change_or_a_sub_pixel_move_needs_no_re_plan_anywhere() {
    let old = quad_at(10.0, 10.0, 40.0, 40.0, 1.0);
    let top = Some((9, 9));
    // Same pixel bounds (10..50): the colour or a sub-pixel shift inside the same pixels.
    for new in [
        quad_at(10.0, 10.0, 40.0, 40.0, 0.5),
        quad_at(10.0, 10.0, 39.5, 40.0, 1.0),
    ] {
        assert!(!quad_change_replans(&old, &new, (0, 1), top), "{new:?}");
    }
}

#[test]
fn starting_or_stopping_to_draw_always_re_plans() {
    let drawn = quad_at(10.0, 10.0, 40.0, 40.0, 1.0);
    let clear = quad_at(10.0, 10.0, 40.0, 40.0, 0.0);
    let empty = quad_at(10.0, 10.0, 0.0, 40.0, 1.0);
    for key in [(10, 50), (-1, 0)] {
        for glass_top in [None, Some((0, 0))] {
            for other in [&clear, &empty] {
                assert!(quad_change_replans(&drawn, other, key, glass_top));
                assert!(quad_change_replans(other, &drawn, key, glass_top));
            }
        }
    }
}
