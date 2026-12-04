//! The demo's four icons, generated in code: opaque gradient squares (the quad's corner
//! radius rounds them) with a white circle, triangle, bars or ring. Hard edges on purpose, so
//! the refraction of a glass button over one is easy to see. No image files, no licences.

/// Colours of the gradient (top-left, bottom-right) per icon.
const GRADIENTS: [([f32; 3], [f32; 3]); 4] = [
    ([0.10, 0.45, 0.95], [0.20, 0.80, 0.95]), // blue to cyan
    ([1.00, 0.55, 0.10], [0.95, 0.20, 0.30]), // orange to red
    ([0.15, 0.70, 0.35], [0.10, 0.60, 0.65]), // green to teal
    ([0.55, 0.30, 0.90], [0.95, 0.40, 0.70]), // purple to pink
];

/// Signed distance to a box (centre, half size), in the unit square.
fn box_distance(p: [f32; 2], centre: [f32; 2], half: [f32; 2]) -> f32 {
    let q = [
        (p[0] - centre[0]).abs() - half[0],
        (p[1] - centre[1]).abs() - half[1],
    ];
    q[0].max(0.0).hypot(q[1].max(0.0)) + q[0].max(q[1]).min(0.0)
}

/// Distance to a triangle: the largest signed distance to its three edges (exact inside,
/// conservative outside, which is fine for a coverage ramp).
fn triangle_distance(p: [f32; 2], v: [[f32; 2]; 3]) -> f32 {
    let centroid = [
        (v[0][0] + v[1][0] + v[2][0]) / 3.0,
        (v[0][1] + v[1][1] + v[2][1]) / 3.0,
    ];
    (0..3)
        .map(|i| {
            let (a, b) = (v[i], v[(i + 1) % 3]);
            let edge = [b[0] - a[0], b[1] - a[1]];
            let len = edge[0].hypot(edge[1]);
            let mut normal = [edge[1] / len, -edge[0] / len];
            // Point the normal away from the centroid.
            if normal[0] * (centroid[0] - a[0]) + normal[1] * (centroid[1] - a[1]) > 0.0 {
                normal = [-normal[0], -normal[1]];
            }
            normal[0] * (p[0] - a[0]) + normal[1] * (p[1] - a[1])
        })
        .fold(f32::MIN, f32::max)
}

/// Distance in the unit square to the symbol of icon `index`; negative inside.
fn symbol_distance(index: usize, p: [f32; 2]) -> f32 {
    let from_centre = (p[0] - 0.5).hypot(p[1] - 0.5);
    match index {
        0 => from_centre - 0.22,
        1 => triangle_distance(p, [[0.5, 0.24], [0.77, 0.71], [0.23, 0.71]]),
        2 => [(0.30, 0.13), (0.50, 0.23), (0.70, 0.18)]
            .into_iter()
            .map(|(x, half_h)| box_distance(p, [x, 0.72 - half_h], [0.055, half_h]))
            .fold(f32::MAX, f32::min),
        _ => (from_centre - 0.21).abs() - 0.055,
    }
}

/// Icon `index` (taken modulo 4) as `size` x `size` straight-alpha RGBA8, fully opaque.
pub fn icon_rgba(index: usize, size: u32) -> Vec<u8> {
    let (from, to) = GRADIENTS[index % GRADIENTS.len()];
    let n = size.max(1) as f32;
    let mut out = Vec::with_capacity((size * size * 4) as usize);
    for y in 0..size {
        for x in 0..size {
            let p = [(x as f32 + 0.5) / n, (y as f32 + 0.5) / n];
            let t = (p[0] + p[1]) / 2.0;
            // Antialiased coverage: one pixel wide ramp around the edge.
            let cover = (0.5 - symbol_distance(index % GRADIENTS.len(), p) * n).clamp(0.0, 1.0);
            for c in 0..3 {
                let base = from[c] + (to[c] - from[c]) * t;
                out.push(((base + (1.0 - base) * cover) * 255.0).round() as u8);
            }
            out.push(255);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pixel(rgba: &[u8], size: u32, x: u32, y: u32) -> [u8; 4] {
        let i = ((y * size + x) * 4) as usize;
        [rgba[i], rgba[i + 1], rgba[i + 2], rgba[i + 3]]
    }

    #[test]
    fn icons_are_opaque_and_different() {
        let icons: Vec<Vec<u8>> = (0..4).map(|i| icon_rgba(i, 64)).collect();
        for icon in &icons {
            assert_eq!(icon.len(), 64 * 64 * 4);
            assert!(icon.chunks(4).all(|p| p[3] == 255));
        }
        for a in 0..4 {
            for b in a + 1..4 {
                assert_ne!(icons[a], icons[b], "icons {a} and {b}");
            }
        }
    }

    #[test]
    fn symbols_are_white_where_they_should_be() {
        let size = 64;
        let white = [255, 255, 255, 255];
        // Circle: its centre. Triangle: a bit above the centroid. Bars: the middle one.
        assert_eq!(pixel(&icon_rgba(0, size), size, 32, 32), white);
        assert_eq!(pixel(&icon_rgba(1, size), size, 32, 40), white);
        assert_eq!(pixel(&icon_rgba(2, size), size, 32, 40), white);
        // Ring: white on the ring (13.4 px from the centre), gradient at the centre.
        let ring = icon_rgba(3, size);
        assert_eq!(pixel(&ring, size, 32 + 13, 32), white);
        assert_ne!(pixel(&ring, size, 32, 32), white);
        // The corner is gradient colour: the bluish top-left of icon 0.
        let corner = pixel(&icon_rgba(0, size), size, 0, 0);
        assert!(corner[2] > corner[0] + 100, "{corner:?}");
    }

    #[test]
    fn the_index_wraps() {
        assert_eq!(icon_rgba(5, 16), icon_rgba(1, 16));
    }
}
