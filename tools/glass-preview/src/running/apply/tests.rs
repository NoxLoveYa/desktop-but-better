use super::*;

#[test]
fn resizing_keeps_the_centre_where_it_was() {
    let centre = |pos: (i32, i32), size: [u32; 2]| {
        (pos.0 + (size[0] / 2) as i32, pos.1 + (size[1] / 2) as i32)
    };
    // 496x256 -> 678x438 (appearance 1): 91 px more on every side.
    assert_eq!(resized_origin((100, 50), [496, 256], [678, 438]), (9, -41));
    // Any chain of sizes, odd ones included, leaves the centre exactly where it started.
    let mut pos = (-300, 700); // a monitor to the left of the primary one
    let mut size = [496u32, 256];
    let start = centre(pos, size);
    for next in [
        [678, 438],
        [497, 257],
        [411, 301],
        [1202, 802],
        [496, 256],
        [51, 25],
    ] {
        pos = resized_origin(pos, size, next);
        size = next;
        assert_eq!(centre(pos, size), start, "{next:?}");
    }
    // The same size changes nothing.
    assert_eq!(resized_origin((7, 9), [100, 80], [100, 80]), (7, 9));
    // Back and forth with even sizes returns to the exact start.
    let there = resized_origin((100, 50), [496, 256], [678, 438]);
    assert_eq!(resized_origin(there, [678, 438], [496, 256]), (100, 50));
}
