use super::*;

#[test]
fn decimation_is_one_two_four_or_eight() {
    let got: Vec<u32> = (0..=9).map(supported_decimation).collect();
    assert_eq!(got, vec![1, 1, 2, 2, 4, 4, 4, 4, 8, 8]);
    assert_eq!(supported_decimation(100), 8);
    assert_eq!(max_sigma_px(1), 10.0);
    assert_eq!(max_sigma_px(4), 40.0);
    assert_eq!(max_sigma_px(8), 80.0);
}

#[test]
fn pad_is_the_decimated_kernel_radius_times_the_decimation() {
    // Kernel radius is 2 * pairs, pairs = ceil(3 sigma / 2), sigma in decimated px.
    assert_eq!(pad_px(6.0, 1), 18);
    assert_eq!(pad_px(6.0, 2), 20); // sigma 3: radius 10
    assert_eq!(pad_px(40.0, 4), 120); // sigma 10: radius 30
    assert_eq!(pad_px(12.0, 4), 40); // sigma 3: radius 10
    assert_eq!(pad_px(40.0, 8), 128); // sigma 5: radius 16
    assert_eq!(pad_px(80.0, 8), 240); // sigma 10: radius 30
}

#[test]
fn sigma_above_the_cap_is_clamped() {
    // 40 px at full resolution cannot be built: it is the 10 px kernel.
    assert_eq!(pad_px(40.0, 1), pad_px(10.0, 1));
    assert_eq!(pad_px(40.0, 2), pad_px(20.0, 2));
    assert_eq!(pad_px(100.0, 4), 120);
    assert_eq!(pad_px(200.0, 8), 240);
}

#[test]
fn paired_taps_keep_the_total_weight() {
    for sigma in [0.5f32, 1.5, 3.0, 5.0, 10.0] {
        let kernel = Kernel::gaussian(sigma);
        assert_eq!(kernel.taps.len() as u32 * 2, kernel.radius());
        assert!(kernel.taps.len() <= MAX_TAPS);
        let total = kernel.centre + 2.0 * kernel.taps.iter().map(|t| t[1]).sum::<f32>();
        assert!((total - 1.0).abs() < 1e-5, "sigma {sigma}: {total}");
    }
}

#[test]
fn source_reads_are_the_rounded_region_grown_by_the_pad() {
    let region = Rect {
        x: 100,
        y: 50,
        w: 157,
        h: 161,
    };
    // Sigma 8 at decimation 4: 2 decimated px, radius 6, pad 24; 157 -> 160, 161 -> 164.
    assert_eq!(
        source_reads(region, 8.0, 4),
        Rect {
            x: 76,
            y: 26,
            w: 160 + 48,
            h: 164 + 48
        }
    );
    // At decimation 1 nothing is rounded.
    let reads = source_reads(region, 2.0, 1);
    assert_eq!((reads.w, reads.h), (157 + 12, 161 + 12));
}

#[test]
fn pad_is_a_multiple_of_the_decimation_and_covers_three_sigma() {
    for d in [1u32, 2, 4, 8] {
        let mut sigma = 0.5;
        while sigma <= max_sigma_px(d) {
            let pad = pad_px(sigma, d);
            assert_eq!(pad % d, 0, "sigma {sigma}, decimation {d}");
            assert!(pad as f32 >= (3.0 * sigma).min(2.0 * MAX_TAPS as f32 * d as f32) - 1.0);
            sigma += 0.5;
        }
    }
}
