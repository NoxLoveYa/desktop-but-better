//! What the top bar and the dock share: pixel scaling, the glass pieces of one bar window and the input region made
//! from them. Pure, apart from `window.rs` (the bar as a `GlassWindow` with its app-bar registration) and `render.rs`
//! (the glass look from the settings and the Windows environment).

pub mod render;
pub mod window;

use dbb_glass::Shape;
use dbb_win::hit_test::{glass_spans, Span};

use crate::appbar::{self, Placed};

pub use dbb_win::backdrop::Rect;

/// Which screen edge a bar reserves.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Edge {
    Top,
    Bottom,
}

/// `px` at 100 % scale as device pixels at `dpi` (96 = 100 %), rounded to the nearest pixel.
pub fn scale(px: i32, dpi: u32) -> i32 {
    ((i64::from(px) * i64::from(dpi) + 48) / 96) as i32
}

/// The DPI the top bar or the dock is laid out at: the monitor's DPI times the bar's own scale (`top_bar.scale`,
/// `dock.scale`; `dbb_config::range::TOP_BAR_SCALE`, `DOCK_SCALE`), so every base size passed through [`scale`] shrinks
/// or grows together. At least 1.
pub fn ui_dpi(monitor_dpi: u32, ui_scale: f32) -> u32 {
    let s = if ui_scale.is_finite() { ui_scale } else { 1.0 };
    ((f64::from(monitor_dpi) * f64::from(s)).round() as u32).max(1)
}

/// The strip `bar` takes on `monitor`'s edge. `reserve`: through explorer (`QUERYPOS` + `SETPOS` when the strip
/// changed, registering first when needed). Not `reserve` (`dock.space = overlay`): the bar leaves the registration
/// (if any) and floats in the strip it would have had.
pub fn reserve(
    bar: &mut window::BarWindow,
    monitor: Rect,
    thickness: i32,
    reserve: bool,
) -> Placed {
    let edge = bar.kind().edge();
    bar.reserves = reserve;
    if reserve {
        let placed = crate::trace::timed("app-bar reserve (explorer round trips)", || {
            bar.appbar.place(monitor, thickness)
        });
        crate::trace::step("app-bar reserve");
        match placed {
            Placed::NotRegistered => {
                log::warn!(
                    "explorer refused the app bar of {}; the bar floats without a reservation",
                    bar.device
                );
                Placed::Strip {
                    rect: appbar::cut(edge, monitor, thickness),
                    committed_now: false,
                }
            }
            // No retry: `TaskbarCreated` lays the bars out again, and `place` registers then.
            Placed::NoExplorer => {
                log::info!(
                    "explorer has no taskbar window; the bar of {} floats until TaskbarCreated",
                    bar.device
                );
                Placed::Strip {
                    rect: appbar::cut(edge, monitor, thickness),
                    committed_now: false,
                }
            }
            other => other,
        }
    } else {
        bar.appbar.remove();
        Placed::Strip {
            rect: appbar::cut(edge, monitor, thickness),
            committed_now: false,
        }
    }
}

/// One piece of glass of a bar window: a rounded rectangle in window pixels. The dock has one; the top bar has none, or
/// a flat full-width strip while `top_bar.background` is on and a rounded plate per element with its own background
/// (`BarWindow::place_flat`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Piece {
    pub rect: Rect,
    pub radius: i32,
}

/// The input window's region: exactly the glass pixels of every piece (`dbb_win::hit_test::glass_spans`, the one
/// definition of "on the glass"), each piece cut in its own window-sized frame and moved to its place.
pub fn input_spans(pieces: &[Piece]) -> Vec<Span> {
    let mut out = Vec::new();
    for p in pieces {
        let (w, h) = (p.rect.width(), p.rect.height());
        if w <= 0 || h <= 0 {
            continue;
        }
        let shape = Shape {
            half_w: w as f32 / 2.0,
            half_h: h as f32 / 2.0,
            radius: p.radius as f32,
        };
        for s in glass_spans(&shape, w as u32, h as u32) {
            out.push((
                s.0 + p.rect.left,
                s.1 + p.rect.top,
                s.2 + p.rect.left,
                s.3 + p.rect.top,
            ));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn r(l: i32, t: i32, rr: i32, b: i32) -> Rect {
        Rect {
            left: l,
            top: t,
            right: rr,
            bottom: b,
        }
    }

    #[test]
    fn scale_rounds_to_the_nearest_pixel() {
        assert_eq!(scale(37, 96), 37);
        assert_eq!(scale(37, 144), 56); // 55.5
        assert_eq!(scale(37, 120), 46); // 46.25
        assert_eq!(scale(79, 192), 158);
        assert_eq!(scale(0, 144), 0);
    }

    #[test]
    fn the_ui_scale_multiplies_the_monitor_dpi() {
        assert_eq!(ui_dpi(96, 0.75), 72);
        assert_eq!(ui_dpi(144, 0.75), 108);
        assert_eq!(ui_dpi(96, 1.0), 96);
        assert_eq!(ui_dpi(96, f32::NAN), 96);
        // The design numbers at the defaults: top bar 0.75: strip 37 -> 28; dock 0.6 (layout dpi 57.6 rounds to 58): glass 79 -> 48, icon 56 -> 34.
        let (bar, dock) = (ui_dpi(96, 0.75), ui_dpi(96, 0.6));
        assert_eq!(
            (scale(37, bar), scale(79, dock), scale(56, dock)),
            (28, 48, 34)
        );
    }

    #[test]
    fn input_spans_cover_the_pieces_and_nothing_between_them() {
        let pieces = [
            Piece {
                rect: r(6, 5, 106, 37),
                radius: 16,
            },
            Piece {
                rect: r(200, 5, 300, 37),
                radius: 16,
            },
        ];
        let spans = input_spans(&pieces);
        let hit = |x: i32, y: i32| {
            spans
                .iter()
                .any(|s| x >= s.0 && x < s.2 && y >= s.1 && y < s.3)
        };
        assert!(hit(56, 20) && hit(250, 20));
        assert!(!hit(150, 20), "the gap between the islands takes no input");
        assert!(!hit(56, 2), "above the glass takes no input");
        assert!(!hit(6, 5), "the rounded corner is cut away");
        // Nothing outside the pieces' bounds.
        for s in &spans {
            assert!(pieces.iter().any(|p| s.0 >= p.rect.left
                && s.2 <= p.rect.right
                && s.1 >= p.rect.top
                && s.3 <= p.rect.bottom));
        }
    }

    #[test]
    fn an_empty_piece_gives_no_spans() {
        assert!(input_spans(&[Piece {
            rect: r(5, 5, 5, 20),
            radius: 4
        }])
        .is_empty());
        assert!(input_spans(&[]).is_empty());
    }
}
