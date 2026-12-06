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
mod tests;
