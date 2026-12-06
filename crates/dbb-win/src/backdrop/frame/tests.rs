use super::*;

#[test]
fn a_cpu_frame_keeps_its_pixels_and_gives_them_back() {
    let region = Region {
        x: -4,
        y: 0,
        w: 2,
        h: 1,
    };
    let frame = BackdropFrame::new(region, vec![1, 2, 3, 255, 4, 5, 6, 255], 99, 7);
    assert_eq!(
        (frame.seq, frame.captured_at, frame.region),
        (7, 99, region)
    );
    assert_eq!(frame.bgra().len(), 8);
    assert_eq!(frame.into_bgra().map(|b| b[0]), Some(1));
}
