use super::*;

#[test]
fn premultiply_rounds_to_nearest() {
    let out = premultiply_rgba8(&[255, 128, 1, 128, 200, 100, 50, 0, 10, 20, 30, 255]);
    assert_eq!(out, [128, 64, 1, 128, 0, 0, 0, 0, 10, 20, 30, 255]);
}
