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
