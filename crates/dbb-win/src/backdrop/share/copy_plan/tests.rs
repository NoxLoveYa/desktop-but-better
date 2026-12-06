use super::*;

/// Applies a copy plan to a CPU image the way the D3D11 context would.
fn apply(ops: &[CopyOp], frame: &[u8], w: u32, h: u32) -> Vec<u8> {
    let mut slot = vec![0xEEu8; (w * h * 4) as usize];
    for op in ops {
        let mut rows: Vec<Vec<u8>> = Vec::new();
        for y in op.y0..op.y1 {
            let src: &[u8] = match op.from {
                CopySource::Frame => frame,
                CopySource::Slot => &slot,
            };
            let start = ((y * w + op.x0) * 4) as usize;
            rows.push(src[start..start + ((op.x1 - op.x0) * 4) as usize].to_vec());
        }
        for (i, row) in rows.iter().enumerate() {
            let start = (((op.dy + i as u32) * w + op.dx) * 4) as usize;
            slot[start..start + row.len()].copy_from_slice(row);
        }
    }
    slot
}

fn image(w: u32, h: u32) -> Vec<u8> {
    (0..w * h)
        .flat_map(|i| {
            let (x, y) = (i % w, i / w);
            [x as u8, y as u8, (x * 7 + y * 13) as u8, 255]
        })
        .collect()
}

#[test]
fn the_plan_gives_what_the_cpu_edge_fill_gives() {
    let (w, h) = (37u32, 23u32);
    let frame = image(w, h);
    // Fully on the monitor, sticking out on every side, left and right only, top only,
    // bottom only, one pixel margins and big margins.
    for valid in [
        (0, 0, w, h),
        (10, 7, 30, 15),
        (1, 1, w - 1, h - 1),
        (0, 4, w, h),
        (5, 0, w, h),
        (0, 0, w, 3),
        (20, 12, 21, 13),
        (9, 0, 28, h),
    ] {
        let ops = plan_copies(w, h, valid);
        let got = apply(&ops, &frame, w, h);
        let mut want = frame.clone();
        fill_off_monitor(&mut want, w, h, valid);
        assert_eq!(got, want, "valid {valid:?}, {} ops", ops.len());
    }
}

#[test]
fn doubling_keeps_the_copy_count_logarithmic() {
    // A top-bar-like region: margins of 10 px left, right and above, nothing below.
    let ops = plan_copies(2580, 57, (10, 10, 2570, 57));
    // A 10 px margin is 1 + 1 + 2 + 4 + 2 pixels: 5 copies a side. main + 3 x 5 = 16.
    assert_eq!(ops.len(), 16);
    // 59 px margins (the widest top bar at 200 %) are 7 copies a side, not 59.
    let ops = plan_copies(2696, 210, (59, 59, 2637, 210));
    assert_eq!(ops.len(), 1 + 3 * 7);
}

#[test]
fn nothing_valid_means_nothing_to_copy() {
    assert!(plan_copies(100, 50, (0, 0, 0, 0)).is_empty());
    assert!(plan_copies(100, 50, (10, 10, 5, 20)).is_empty());
    assert!(plan_copies(100, 50, (0, 0, 101, 50)).is_empty());
}

#[test]
fn copies_never_overlap_their_own_source() {
    let ops = plan_copies(200, 60, (13, 9, 170, 41));
    for op in ops.iter().filter(|o| o.from == CopySource::Slot) {
        let (w, h) = (op.x1 - op.x0, op.y1 - op.y0);
        let disjoint = op.dx + w <= op.x0 || op.x1 <= op.dx || op.dy + h <= op.y0 || op.y1 <= op.dy;
        assert!(disjoint, "{op:?}");
    }
}

#[test]
fn the_edge_fill_ignores_an_empty_or_out_of_bounds_valid_part() {
    let frame = image(8, 4);
    for valid in [(0, 0, 0, 0), (3, 1, 3, 2), (0, 0, 9, 4)] {
        let mut got = frame.clone();
        fill_off_monitor(&mut got, 8, 4, valid);
        assert_eq!(got, frame, "{valid:?}");
    }
}
