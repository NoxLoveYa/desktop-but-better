//! How a thumbnail is drawn during an animation: the [`Pose`] and its integer layout.
//!
//! DWM draws a thumbnail by mapping a whole-pixel source span onto a whole-pixel destination span.
//! A scaled window has sub-pixel edges, so [`Pose::fit`] searches the source span and the
//! destination span (a few pixels either way) that put the window's edges closest to where the
//! exact scale puts them.

use super::super::geometry::{Margin, Rect};

/// How a thumbnail is drawn during an animation: the grown window rectangle is scaled by `scale` about
/// `anchor` (virtual-desktop pixels) and drawn at `opacity` (0 to 1). A morph (maximise, restore-down)
/// has a `frame` instead: the window's rectangle now, the thumbnail's content stretched into it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pose {
    pub scale: f32,
    pub anchor: (f32, f32),
    pub opacity: f32,
    /// `[left, top, right, bottom]` of the window's rectangle (virtual-desktop pixels, fractional). When
    /// set, `scale` and `anchor` are unused, and the window is laid out without its shadow (DWM shows none
    /// during the morph: a maximised window has none, and a restored one gets it back at the end).
    pub frame: Option<[f32; 4]>,
    /// With `frame`: how far the visible frame of the window lies inside its rectangle, `[left, top, right,
    /// bottom]` pixels (the invisible resize border: 7 px left, right and bottom of a normal window, 8 px
    /// all round of a maximised one). `frame` is the visible frame, so the source is the visible frame too:
    /// stretching the border along with the window would make it 30 px thick.
    pub crop: [i32; 4],
}

#[cfg(test)]
impl Pose {
    /// A pose that scales about a point.
    pub fn scaled(scale: f32, anchor: (f32, f32), opacity: f32) -> Self {
        Self {
            scale,
            anchor,
            opacity,
            frame: None,
            crop: [0; 4],
        }
    }
}

/// How far the source span of a thumbnail may move from the nominal one (the window grown by the shadow
/// margin) at its start, and change in length, in pixels: the shadow margin has headroom over the
/// shadow's reach (48 / 40 / 48 / 88 against 38 / 30 / 38 / 72). The far end moves by both, up to twice
/// this: at the bottom (headroom 16) that cuts 4 px of shadow under 1 level. A clamp of the far end
/// to one slack costs the fit more than that (worst edge error 0.30 px against 0.2).
const SOURCE_SLACK: i32 = 10;

/// One axis of a thumbnail's layout: the integers `(s0, s1, lo, hi)` (source span in window coordinates,
/// destination span on the screen) that put the window's two edges, at source offsets `0` and `len`,
/// closest to where the exact scale puts them: `exact(p) = origin + scale x p`.
///
/// DWM draws a thumbnail by mapping the source span onto the destination span, both whole pixels, so
/// `p` lands at `lo + (p - s0) x (hi - lo) / (s1 - s0)`. Rounding the destination of the nominal span
/// leaves the window up to half a pixel off, and since the real window is drawn with sub-pixel
/// edges (soft, anti-aliased) a pixel-snapped copy of a high-contrast edge differs from it by that much.
/// Two steps get closer. (1) The scale `(hi - lo) / (s1 - s0)`: of the span lengths within
/// `SOURCE_SLACK` of the nominal one, the pair that gives the ratio nearest `scale`. (2) The position:
/// moving the source start by one pixel moves the window by `scale` of a pixel against the whole-pixel
/// destination, so over `2 x SOURCE_SLACK + 1` source starts the window's left edge takes fractional
/// positions `1 - scale` apart (all of them, from 96 % of the size down); the start (and its
/// destination) with the smallest error at both edges wins, ties to the one nearest the nominal.
fn fit_axis(origin: f32, scale: f32, len: i32, nominal: (i32, i32)) -> (i32, i32, i32, i32) {
    let exact = |p: f32| origin + scale * p;
    let want = [exact(0.0), exact(len as f32)];
    // 1. The lengths.
    let nominal_len = nominal.1 - nominal.0;
    let mut lengths = (
        nominal_len,
        (scale * nominal_len as f32).round() as i32,
        f32::INFINITY,
    );
    // The source always holds the whole window (`0..len`): with no margin (a morph) a source that stops
    // short cuts the window off, scaled up by the whole scale.
    for n in (nominal_len - SOURCE_SLACK).max(len).max(2)..=nominal_len + SOURCE_SLACK {
        for m in
            ((scale * n as f32).round() as i32 - 1).max(1)..=(scale * n as f32).round() as i32 + 1
        {
            let off = (m as f32 / n as f32 - scale).abs();
            // Less ratio error wins; the same only with a length nearer the nominal.
            if off < lengths.2 - 1e-7
                || (off < lengths.2 + 1e-7
                    && (n - nominal_len).abs() < (lengths.0 - nominal_len).abs())
            {
                lengths = (n, m, off);
            }
        }
    }
    let (n, m) = (lengths.0, lengths.1);
    // 2. The position.
    let mut best = (nominal.0, nominal.0 + n, 0, 0, f32::INFINITY);
    for s0 in nominal.0 - SOURCE_SLACK..=(nominal.0 + SOURCE_SLACK).min(0) {
        if s0 + n < len {
            continue;
        }
        let lo0 = exact(s0 as f32).round() as i32;
        for lo in lo0 - 1..=lo0 + 1 {
            let got = |p: f32| lo as f32 + (p - s0 as f32) * m as f32 / n as f32;
            let err = (got(0.0) - want[0]).powi(2) + (got(len as f32) - want[1]).powi(2);
            let nearer = (s0 - nominal.0).abs() < (best.0 - nominal.0).abs();
            if err < best.4 - 1e-6 || (err < best.4 + 1e-6 && nearer) {
                best = (s0, s0 + n, lo, lo + m, err);
            }
        }
    }
    (best.0, best.1, best.2, best.3)
}

impl Pose {
    /// The rectangle `r` scaled about the anchor, each edge rounded to a pixel (what the layout does
    /// without `fit`: the test's comparison).
    #[cfg(test)]
    pub fn rect(&self, r: Rect) -> Rect {
        let edge = |v: i32, a: f32| (a + self.scale * (v as f32 - a)).round() as i32;
        Rect {
            left: edge(r.left, self.anchor.0),
            top: edge(r.top, self.anchor.1),
            right: edge(r.right, self.anchor.0),
            bottom: edge(r.bottom, self.anchor.1),
        }
    }

    /// `(source, destination)` of the thumbnail of `window` drawn with this pose: the source in window
    /// coordinates (about the window grown by `margin`, each end moved by up to `SOURCE_SLACK` pixels),
    /// the destination on the screen, both whole pixels, chosen so that the window's own edges land as close
    /// as possible to where the exact scale puts them (`fit_axis`).
    pub fn fit(&self, window: Rect, margin: Margin) -> (Rect, Rect) {
        // A morph has its own rectangle (two scales) and no shadow; a scale is about the anchor.
        // A morph has its own rectangle (two scales), no shadow and the visible frame as its source; a scale
        // is about the anchor.
        let (margin, crop, ox, oy, sx, sy, w, h) = match self.frame {
            Some([l, t, r, b]) => {
                let [cl, ct, cr, cb] = self.crop;
                let (w, h) = (
                    (window.width() - cl - cr).max(1),
                    (window.height() - ct - cb).max(1),
                );
                (
                    Margin::ZERO,
                    self.crop,
                    l,
                    t,
                    (r - l) / w as f32,
                    (b - t) / h as f32,
                    w,
                    h,
                )
            }
            None => (
                margin,
                [0; 4],
                self.anchor.0 + self.scale * (window.left as f32 - self.anchor.0),
                self.anchor.1 + self.scale * (window.top as f32 - self.anchor.1),
                self.scale,
                self.scale,
                window.width(),
                window.height(),
            ),
        };
        let (s0x, s1x, left, right) = fit_axis(ox, sx, w, (-margin.left, w + margin.right));
        let (s0y, s1y, top, bottom) = fit_axis(oy, sy, h, (-margin.top, h + margin.bottom));
        (
            Rect {
                left: s0x + crop[0],
                top: s0y + crop[1],
                right: s1x + crop[0],
                bottom: s1y + crop[1],
            },
            Rect {
                left,
                top,
                right,
                bottom,
            },
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn window() -> Rect {
        Rect {
            left: 632,
            top: 268,
            right: 1128,
            bottom: 628,
        }
    }

    /// Where the window's edges land (`[left, right, top, bottom]`, screen pixels) when a thumbnail with
    /// this `(source, destination)` is drawn: the mapping DWM applies, source span onto destination span.
    fn landed(window: Rect, source: Rect, dest: Rect) -> [f32; 4] {
        let at = |p: i32, s: (i32, i32), d: (i32, i32)| {
            d.0 as f32 + (p - s.0) as f32 * (d.1 - d.0) as f32 / (s.1 - s.0) as f32
        };
        let (sx, dx) = ((source.left, source.right), (dest.left, dest.right));
        let (sy, dy) = ((source.top, source.bottom), (dest.top, dest.bottom));
        [
            at(0, sx, dx),
            at(window.width(), sx, dx),
            at(0, sy, dy),
            at(window.height(), sy, dy),
        ]
    }

    #[test]
    fn the_fitted_layout_puts_the_window_edges_within_a_fraction_of_a_pixel() {
        let margin = Margin {
            left: 48,
            top: 40,
            right: 48,
            bottom: 88,
        };
        let win = window();
        let grown = margin.grow(win);
        let (mut fit_total, mut naive_total, mut fit_worst) = (0.0f32, 0.0f32, 0.0f32);
        let (mut fit_worst_below, mut count) = (0.0f32, 0.0);
        for i in 0..400 {
            let scale = 0.8 + 0.0005 * i as f32;
            let pose = Pose::scaled(
                scale,
                (816.2 + 0.01 * i as f32, 416.0 - 0.013 * i as f32),
                1.0,
            );
            let exact = |v: i32, a: f32| a + scale * (v as f32 - a);
            let want = [
                exact(win.left, pose.anchor.0),
                exact(win.right, pose.anchor.0),
                exact(win.top, pose.anchor.1),
                exact(win.bottom, pose.anchor.1),
            ];
            let (source, dest) = pose.fit(win, margin);
            // The source stays about the window grown by the margin (the shadow is still all in it).
            assert!(
                (source.left + margin.left).abs() <= SOURCE_SLACK
                    && (source.top + margin.top).abs() <= SOURCE_SLACK
            );
            // The far end moves with the start and with the length: twice the slack at most. Inwards, that
            // leaves the margin 4 px short of the bottom shadow's reach (88 - 20 = 68 against 72 px, where
            // the shadow is under 1 level); the left, top and right margins keep theirs.
            assert!((source.right - (win.width() + margin.right)).abs() <= 2 * SOURCE_SLACK);
            assert!((source.bottom - (win.height() + margin.bottom)).abs() <= 2 * SOURCE_SLACK);
            let fit = landed(win, source, dest);
            // The same window with the nominal source and the destination rounded, for comparison.
            let naive = landed(
                win,
                Rect {
                    left: -margin.left,
                    top: -margin.top,
                    right: win.width() + margin.right,
                    bottom: win.height() + margin.bottom,
                },
                pose.rect(grown),
            );
            for k in 0..4 {
                fit_total += (fit[k] - want[k]).abs();
                naive_total += (naive[k] - want[k]).abs();
                fit_worst = fit_worst.max((fit[k] - want[k]).abs());
                if scale <= 0.97 {
                    fit_worst_below = fit_worst_below.max((fit[k] - want[k]).abs());
                }
                count += 1.0;
            }
        }
        // Below 97 % (where the sources can be moved by a fraction of a pixel per pixel moved) the edges land
        // within 0.2 px; closer to 100 % the steps are too coarse to help, and half a pixel is the bound.
        assert!(
            fit_worst_below <= 0.2,
            "worst below 97 %: {fit_worst_below}"
        );
        // Rounding the far edges alone is off by a quarter pixel on average, half a pixel at worst; the
        // fit is an order of magnitude closer.
        assert!(naive_total / count > 0.15, "{}", naive_total / count);
        assert!(fit_total / count < 0.1, "mean {}", fit_total / count);
        assert!(fit_worst <= 0.6, "worst {fit_worst}");
        // An identity pose needs no fitting: the plain layout is exact.
        let identity = Pose::scaled(1.0, (816.2, 416.0), 1.0);
        let (source, dest) = identity.fit(win, margin);
        assert_eq!(dest, grown);
        assert_eq!(
            source,
            Rect {
                left: -48,
                top: -40,
                right: win.width() + 48,
                bottom: win.height() + 88
            }
        );
    }

    #[test]
    fn a_morph_lays_the_whole_window_out_without_its_shadow() {
        let window = Rect {
            left: -8,
            top: -8,
            right: 2568,
            bottom: 1400,
        };
        let margin = Margin {
            left: 48,
            top: 40,
            right: 48,
            bottom: 88,
        };
        // Half way from a small window to the maximised one: the visible frame at (200, 100)-(1400, 900).
        let pose = Pose {
            scale: 1.0,
            anchor: (0.0, 0.0),
            opacity: 1.0,
            frame: Some([200.0, 100.0, 1400.0, 900.0]),
            crop: [8, 8, 8, 8],
        };
        let (source, dest) = pose.fit(window, margin);
        // The source is the visible frame (the 8 px border is cut), a little longer or moved by the fit's
        // slack, and holds all of it; no shadow margin is added.
        assert!(
            source.left >= 8 - SOURCE_SLACK && source.left <= 8 + SOURCE_SLACK,
            "{source:?}"
        );
        assert!(
            source.right >= window.width() - 8
                && source.right <= window.width() - 8 + 2 * SOURCE_SLACK,
            "{source:?}"
        );
        // Both edges land within a pixel of the frame: the destination maps the source span to the frame.
        let landed = |p: i32, s: (i32, i32), d: (i32, i32)| {
            d.0 as f32 + (p - s.0) as f32 * (d.1 - d.0) as f32 / (s.1 - s.0) as f32
        };
        let (lx, rx) = (
            landed(8, (source.left, source.right), (dest.left, dest.right)),
            landed(
                window.width() - 8,
                (source.left, source.right),
                (dest.left, dest.right),
            ),
        );
        assert!(
            (lx - 200.0).abs() < 1.0 && (rx - 1400.0).abs() < 1.0,
            "{lx} {rx}"
        );
    }

    #[test]
    fn the_identity_pose_is_the_window() {
        let p = Pose::scaled(1.0, (816.2, 416.0), 1.0);
        assert_eq!(p.rect(window()), window());
    }
}
