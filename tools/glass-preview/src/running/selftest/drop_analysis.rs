//! Pure analysis of the drop test: the visible gap of the frame watcher and the magenta counts of
//! the snapshot cache.

use dbb_win::window::Edges;

use crate::capture::WatchFrame;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Gap {
    /// Frames the compositor made without the bubble in them.
    pub(super) missing: usize,
    /// First frame without the bubble until the first frame with it again, ms.
    pub(super) ms: f64,
    pub(super) returned: bool,
}

/// Frames of the watcher between `from` and `to` (100 ns), and how long the bubble was missing.
pub(super) fn analyse_gap(frames: &[WatchFrame], from: i64, to: i64) -> Gap {
    let inside: Vec<&WatchFrame> = frames
        .iter()
        .filter(|f| f.time >= from && f.time <= to)
        .collect();
    let missing = inside.iter().filter(|f| !f.seen).count();
    let Some(first) = inside.iter().position(|f| !f.seen) else {
        return Gap {
            missing: 0,
            ms: 0.0,
            returned: true,
        };
    };
    let lost = inside[first].time;
    match inside[first..].iter().find(|f| f.seen) {
        Some(back) => Gap {
            missing,
            ms: (back.time - lost) as f64 / 10_000.0,
            returned: true,
        },
        None => Gap {
            missing,
            ms: (to - lost) as f64 / 10_000.0,
            returned: false,
        },
    }
}

pub(super) fn count_magenta(bgra: &[u8]) -> usize {
    bgra.as_chunks::<4>()
        .0
        .iter()
        .filter(|p| p[2] > 240 && p[1] < 16 && p[0] > 240)
        .count()
}

/// Bounding box `(left, top, right, bottom)` of the magenta pixels of a `width`-wide BGRA image.
pub(super) fn magenta_bbox(bgra: &[u8], width: u32) -> Option<Edges> {
    let mut bbox: Option<Edges> = None;
    for (i, p) in bgra.as_chunks::<4>().0.iter().enumerate() {
        if p[2] > 240 && p[1] < 16 && p[0] > 240 {
            let (x, y) = ((i as u32 % width) as i32, (i as u32 / width) as i32);
            bbox = Some(match bbox {
                None => (x, y, x + 1, y + 1),
                Some(b) => (b.0.min(x), b.1.min(y), b.2.max(x + 1), b.3.max(y + 1)),
            });
        }
    }
    bbox
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wf(ms: i64, seen: bool) -> WatchFrame {
        WatchFrame {
            time: ms * 10_000,
            seen,
        }
    }

    #[test]
    fn gap_is_zero_when_the_bubble_is_always_there() {
        let frames = [wf(0, true), wf(8, true), wf(16, true)];
        let g = analyse_gap(&frames, 0, 100 * 10_000);
        assert_eq!((g.missing, g.returned), (0, true));
    }

    #[test]
    fn gap_runs_from_first_missing_frame_to_the_first_return() {
        let frames = [
            wf(0, true),
            wf(10, false),
            wf(17, false),
            wf(30, true),
            wf(40, true),
        ];
        let g = analyse_gap(&frames, 0, 100 * 10_000);
        assert_eq!((g.missing, g.returned), (2, true));
        assert!((g.ms - 20.0).abs() < 1e-9);
        // Frames outside the window are ignored.
        let g = analyse_gap(&frames, 25 * 10_000, 100 * 10_000);
        assert_eq!(g.missing, 0);
    }

    #[test]
    fn gap_reports_a_bubble_that_never_came_back() {
        let frames = [wf(0, true), wf(10, false), wf(20, false)];
        let g = analyse_gap(&frames, 0, 50 * 10_000);
        assert!(!g.returned);
        assert_eq!(g.missing, 2);
    }
}
