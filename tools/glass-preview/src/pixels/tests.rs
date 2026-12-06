use super::*;

#[test]
fn unpremultiply_restores_colour() {
    let out = unpremultiply(&[50, 100, 150, 200, 9, 9, 9, 0, 1, 2, 3, 255]);
    assert_eq!(&out[..4], &[64, 128, 191, 200]);
    assert_eq!(&out[4..8], &[9, 9, 9, 0]);
    assert_eq!(&out[8..], &[1, 2, 3, 255]);
}

#[test]
fn diff_counts_only_big_changes() {
    let a = vec![10u8; 4 * 4 * 4];
    let mut b = a.clone();
    b[0] = 40; // one pixel off by 30
    b[4] = 14; // one pixel off by 4, below the threshold
    let d = diff_stats(&a, &b, 4, (0, 0, 4, 4));
    assert_eq!((d.changed, d.total, d.max), (1, 16, 30));
}
