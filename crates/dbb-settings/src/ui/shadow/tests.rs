use super::*;

#[test]
fn the_ring_starts_at_the_outline_fades_out_and_is_lighter_on_top() {
    let rect = Rect::from_min_size(egui::pos2(30.0, 30.0), egui::vec2(200.0, 100.0));
    let m = mesh(rect, 14.0, 20.0, 0.5);
    let n = 4 * (STEPS + 1);
    assert_eq!(m.vertices.len(), n * (LAYERS + 1));
    assert_eq!(m.indices.len(), n * LAYERS * 6);
    assert!(m.indices.iter().all(|&i| (i as usize) < m.vertices.len()));
    // The first ring lies on the outline (inside the rect expanded by a pixel), the last one `reach` away and clear.
    assert!(m.vertices[..n]
        .iter()
        .all(|v| rect.expand(0.5).contains(v.pos)));
    assert!(m.vertices[n * LAYERS..]
        .iter()
        .all(|v| v.color.a() == 0 && !rect.contains(v.pos)));
    // Bottom-centre of the outline is darker than top-centre.
    let at = |y: f32| {
        m.vertices[..n]
            .iter()
            .filter(|v| (v.pos.y - y).abs() < 0.5)
            .map(|v| v.color.a())
            .max()
            .unwrap()
    };
    assert!(
        at(rect.bottom()) > at(rect.top()),
        "{} {}",
        at(rect.bottom()),
        at(rect.top())
    );
}
