//! The copy plan: the part of a captured frame that is on the monitor, and the repeated edge
//! around it. [`fill_off_monitor`] does it on CPU pixels; [`plan_copies`] gives the D3D11
//! `CopySubresourceRegion` calls that do the same on the GPU. The test at the bottom holds the two
//! equal.

/// Where a copy reads from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CopySource {
    /// The captured frame (same size and origin as the slot).
    Frame,
    /// The slot itself, in a part that is already filled.
    Slot,
}

/// One `CopySubresourceRegion`: the box `(x0, y0)..(x1, y1)` of `from` goes to `(dx, dy)` of the
/// slot.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CopyOp {
    /// What is read.
    pub from: CopySource,
    /// Box left.
    pub x0: u32,
    /// Box top.
    pub y0: u32,
    /// Box right, exclusive.
    pub x1: u32,
    /// Box bottom, exclusive.
    pub y1: u32,
    /// Destination left.
    pub dx: u32,
    /// Destination top.
    pub dy: u32,
}

/// The copies that turn a `w` x `h` frame into the slot content the CPU path produces: the `valid`
/// rectangle (`x0, y0, x1, y1`, the part of the region that is on the monitor) copied as it is,
/// everything outside it filled by repeating the nearest valid pixel ([`fill_off_monitor`]). The
/// repeat uses doubling copies (1 pixel, then 1, 2, 4 ...), so a 20 px margin is 5 small copies,
/// not 20. Empty when `valid` is empty or outside the frame.
pub fn plan_copies(w: u32, h: u32, valid: (u32, u32, u32, u32)) -> Vec<CopyOp> {
    let (x0, y0, x1, y1) = valid;
    if x1 <= x0 || y1 <= y0 || x1 > w || y1 > h {
        return Vec::new();
    }
    let op = |from, a: (u32, u32), b: (u32, u32), d: (u32, u32)| CopyOp {
        from,
        x0: a.0,
        y0: a.1,
        x1: b.0,
        y1: b.1,
        dx: d.0,
        dy: d.1,
    };
    let mut ops = vec![op(CopySource::Frame, (x0, y0), (x1, y1), (x0, y0))];
    // Left of the valid part, rows y0..y1.
    if x0 > 0 {
        ops.push(op(CopySource::Frame, (x0, y0), (x0 + 1, y1), (x0 - 1, y0)));
        let mut filled = 1;
        while filled < x0 {
            let n = filled.min(x0 - filled);
            ops.push(op(
                CopySource::Slot,
                (x0 - filled, y0),
                (x0 - filled + n, y1),
                (x0 - filled - n, y0),
            ));
            filled += n;
        }
    }
    // Right of it.
    if x1 < w {
        ops.push(op(CopySource::Frame, (x1 - 1, y0), (x1, y1), (x1, y0)));
        let mut filled = 1;
        while x1 + filled < w {
            let n = filled.min(w - x1 - filled);
            ops.push(op(
                CopySource::Slot,
                (x1, y0),
                (x1 + n, y1),
                (x1 + filled, y0),
            ));
            filled += n;
        }
    }
    // Above and below, over the full width (the sides are filled by now).
    if y0 > 0 {
        ops.push(op(CopySource::Slot, (0, y0), (w, y0 + 1), (0, y0 - 1)));
        let mut filled = 1;
        while filled < y0 {
            let n = filled.min(y0 - filled);
            ops.push(op(
                CopySource::Slot,
                (0, y0 - filled),
                (w, y0 - filled + n),
                (0, y0 - filled - n),
            ));
            filled += n;
        }
    }
    if y1 < h {
        ops.push(op(CopySource::Slot, (0, y1 - 1), (w, y1), (0, y1)));
        let mut filled = 1;
        while y1 + filled < h {
            let n = filled.min(h - y1 - filled);
            ops.push(op(CopySource::Slot, (0, y1), (w, y1 + n), (0, y1 + filled)));
            filled += n;
        }
    }
    ops
}

/// Repeats the edge pixels of `valid` (`x0, y0, x1, y1`, the part of a `w` x `h` BGRA image that
/// is on the monitor) over the rest of the image. Does nothing for an empty or out-of-bounds
/// `valid`.
pub fn fill_off_monitor(bgra: &mut [u8], w: u32, h: u32, valid: (u32, u32, u32, u32)) {
    let (x0, y0, x1, y1) = valid;
    if x1 <= x0 || y1 <= y0 || x1 > w || y1 > h {
        return;
    }
    let (w, h) = (w as usize, h as usize);
    let (x0, y0, x1, y1) = (x0 as usize, y0 as usize, x1 as usize, y1 as usize);
    for y in 0..h {
        let sy = y.clamp(y0, y1 - 1);
        if sy != y {
            let (src, dst) = (sy * w * 4, y * w * 4);
            bgra.copy_within(src..src + w * 4, dst);
        }
        let row = &mut bgra[y * w * 4..][..w * 4];
        let left: [u8; 4] = row[x0 * 4..x0 * 4 + 4].try_into().unwrap_or_default();
        let right: [u8; 4] = row[(x1 - 1) * 4..x1 * 4].try_into().unwrap_or_default();
        for x in 0..x0 {
            row[x * 4..x * 4 + 4].copy_from_slice(&left);
        }
        for x in x1..w {
            row[x * 4..x * 4 + 4].copy_from_slice(&right);
        }
    }
}

#[cfg(test)]
mod tests {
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
            let disjoint =
                op.dx + w <= op.x0 || op.x1 <= op.dx || op.dy + h <= op.y0 || op.y1 <= op.dy;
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
}
