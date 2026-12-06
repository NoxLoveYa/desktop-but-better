use super::*;
use crate::glyph::shape::Shape;

fn disc() -> Vec<Op> {
    vec![Op::Add(Shape::Circle {
        center: [12.0, 12.0],
        radius: 6.0,
    })]
}

#[test]
fn coverage_is_solid_inside_empty_outside_and_soft_on_the_edge() {
    let px = 48;
    let c = coverage(&disc(), 24.0, px);
    assert_eq!(c.len(), (px * px) as usize);
    assert_eq!(c[(24 * px + 24) as usize], 255);
    assert_eq!(c[0], 0);
    assert!(c.iter().any(|&v| v > 0 && v < 255));
}

#[test]
fn area_follows_the_size() {
    // A disc of radius 6 on a 24 grid covers pi * 36 / 576 of the image at any size.
    for px in [16u32, 32, 100] {
        let c = coverage(&disc(), 24.0, px);
        let area: f32 = c.iter().map(|&v| f32::from(v) / 255.0).sum();
        let expected = std::f32::consts::PI * 36.0 / 576.0 * (px * px) as f32;
        assert!(
            (area / expected - 1.0).abs() < 0.03,
            "{px}: {area} vs {expected}"
        );
    }
}

#[test]
fn sub_cuts_a_hole() {
    let mut ops = disc();
    ops.push(Op::Sub(Shape::Circle {
        center: [12.0, 12.0],
        radius: 3.0,
    }));
    let px = 48;
    let c = coverage(&ops, 24.0, px);
    assert_eq!(c[(24 * px + 24) as usize], 0);
    assert_eq!(c[(24 * px + 24 + 9) as usize], 255);
}
