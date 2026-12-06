//! The window's soft shadow: a ring of vertex-coloured triangles round the rounded outline, black at the edge and clear
//! `reach` points away, stronger at the bottom than at the top. It is drawn outside the outline only; the glass inside
//! stays untouched (a blurred filled shape would darken it). The dropdown lists draw it as egui shapes; the window's own
//! shadow rasterises the same mesh into the bitmap of its shadow window (`shadow_win.rs`).

use egui::{epaint::Vertex, Color32, Mesh, Painter, Pos2, Rect, Shape, TextureId};

/// Segments per rounded corner.
const STEPS: usize = 8;
/// Rings from the edge outward; the fall-off is quadratic over them.
const LAYERS: usize = 5;
/// Share of the strength kept at the top edge (the bottom keeps all of it).
const TOP_SHARE: f32 = 0.55;

/// The outline of `rect` with corner `radius`: points on the corners with their outward unit normals, clockwise from the
/// top-right corner.
fn outline(rect: Rect, radius: f32) -> Vec<(Pos2, [f32; 2])> {
    let r = radius.min(rect.width() / 2.0).min(rect.height() / 2.0);
    let corners = [
        (egui::pos2(rect.right() - r, rect.top() + r), -90.0f32),
        (egui::pos2(rect.right() - r, rect.bottom() - r), 0.0),
        (egui::pos2(rect.left() + r, rect.bottom() - r), 90.0),
        (egui::pos2(rect.left() + r, rect.top() + r), 180.0),
    ];
    let mut points = Vec::with_capacity(4 * (STEPS + 1));
    for (centre, start) in corners {
        for i in 0..=STEPS {
            let a = (start + 90.0 * i as f32 / STEPS as f32).to_radians();
            let n = [a.cos(), a.sin()];
            points.push((centre + egui::vec2(n[0], n[1]) * r, n));
        }
    }
    points
}

/// The triangles of the shadow ring; `strength` is the alpha at the bottom edge, 0 to 1.
pub fn mesh(rect: Rect, radius: f32, reach: f32, strength: f32) -> Mesh {
    let points = outline(rect, radius);
    let n = points.len();
    let mut mesh = Mesh::with_texture(TextureId::default());
    for layer in 0..=LAYERS {
        let t = layer as f32 / LAYERS as f32;
        let fall = (1.0 - t) * (1.0 - t);
        for (p, normal) in &points {
            let share = TOP_SHARE + (1.0 - TOP_SHARE) * (normal[1] + 1.0) / 2.0;
            let alpha = (strength * share * fall * 255.0).round().clamp(0.0, 255.0) as u8;
            let pos = *p + egui::vec2(normal[0], normal[1]) * (reach * t);
            mesh.vertices.push(Vertex {
                pos,
                uv: egui::epaint::WHITE_UV,
                color: Color32::from_black_alpha(alpha),
            });
        }
    }
    for layer in 0..LAYERS {
        let (a, b) = ((layer * n) as u32, ((layer + 1) * n) as u32);
        for i in 0..n as u32 {
            let j = (i + 1) % n as u32;
            mesh.indices
                .extend([a + i, a + j, b + i, a + j, b + j, b + i]);
        }
    }
    mesh
}

/// Draws the shadow round `rect`.
pub fn paint(painter: &Painter, rect: Rect, radius: f32, reach: f32, strength: f32) {
    painter.add(Shape::mesh(mesh(rect, radius, reach, strength)));
}

#[cfg(test)]
mod tests {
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
}
