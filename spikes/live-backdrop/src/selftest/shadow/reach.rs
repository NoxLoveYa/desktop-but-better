//! How far a framed window's DWM shadow reaches beyond `GetWindowRect`, per side, inactive and
//! active, on a plain white backdrop (255 everywhere, so any darker pixel is shadow): the
//! measurement the margin of `shadow_margin.rs` rests on. It reads the real screen (the glass
//! cloaked, as for the clean grab), far from the mirror's region. `--test shadow` runs it after
//! the placements.

use dbb_win::backdrop::{
    capture::LocalRect,
    geometry::{shadow_margin, Margin},
    windows_set::{window_dpi, window_rect},
};

use crate::{
    harness::os::{foreground, force_foreground, hwnd_from_value},
    selftest::{fidelity::frames::clean_grab_rect, Report, TestEnv},
    stage::{Content, Stage, StageStyle},
};

/// How far from the window rectangle the measurement looks.
const SCAN_PX: i32 = 200;

/// The distance from the window edge to the outermost darker pixel along `line` (pixel 0 is the
/// first one outside the edge, going outwards; `255` is the backdrop), 0 when none is darker.
pub fn reach_of_line(line: &[u8]) -> i32 {
    line.iter().rposition(|&v| v < 255).map_or(0, |i| i as i32 + 1)
}

/// The levels below white (255 - the darkest channel) along the same line.
fn darkness(line: &[u8]) -> Vec<u8> {
    line.iter().map(|&v| 255 - v).collect()
}

/// The darkest channel of pixel `i` of a BGRA buffer.
fn level(bgra: &[u8], i: usize) -> u8 {
    bgra[i * 4..i * 4 + 3].iter().copied().min().unwrap_or(255)
}

/// Shadow reach on each side, as the largest over a few lines along the edge (clear of the
/// corners): `(left, top, right, bottom)` and the peak level (255 - lowest pixel) per side.
#[derive(Debug, PartialEq, Eq)]
pub struct Reach {
    pub reach: Margin,
    pub peak: [u8; 4],
}

/// `bgra` is the grab of `grab` (monitor-local, `w` x `h` pixels); the window is at `win`
/// (screen) with the grab's origin at `origin` (screen).
pub fn measure_sides(bgra: &[u8], w: i32, origin: (i32, i32), win: dbb_win::backdrop::Rect) -> Reach {
    let at = |x: i32, y: i32| -> Option<u8> {
        let (cx, cy) = (x - origin.0, y - origin.1);
        let h = (bgra.len() / 4) as i32 / w;
        (cx >= 0 && cy >= 0 && cx < w && cy < h).then(|| level(bgra, (cy * w + cx) as usize))
    };
    // Lines along an edge, a quarter, a half and three quarters of the way, clear of the corners.
    let across = |lo: i32, hi: i32| [lo + (hi - lo) / 4, lo + (hi - lo) / 2, lo + 3 * (hi - lo) / 4];
    let mut sides = [(0i32, 0u8); 4];
    for (side, slot) in sides.iter_mut().enumerate() {
        for pos in match side {
            0 | 2 => across(win.top, win.bottom),
            _ => across(win.left, win.right),
        } {
            let line: Vec<u8> = (1..=SCAN_PX)
                .map(|k| {
                    let (x, y) = match side {
                        0 => (win.left - k, pos),
                        1 => (pos, win.top - k),
                        2 => (win.right - 1 + k, pos),
                        _ => (pos, win.bottom - 1 + k),
                    };
                    at(x, y).unwrap_or(255)
                })
                .collect();
            slot.0 = slot.0.max(reach_of_line(&line));
            slot.1 = slot.1.max(darkness(&line).into_iter().max().unwrap_or(0));
        }
    }
    Reach {
        reach: Margin {
            left: sides[0].0,
            top: sides[1].0,
            right: sides[2].0,
            bottom: sides[3].0,
        },
        peak: [sides[0].1, sides[1].1, sides[2].1, sides[3].1],
    }
}

pub fn run(env: &TestEnv, rep: &mut Report) {
    let mon = env.monitor;
    let backdrop_rect = dbb_win::backdrop::Region { x: mon.x + 400, y: mon.y + 250, w: 1500, h: 1000 };
    let window_rect_wanted = dbb_win::backdrop::Region { x: mon.x + 900, y: mon.y + 500, w: 520, h: 380 };
    let Ok(backdrop) = Stage::start(&env.registry, backdrop_rect, Content::White) else {
        return rep.check("shadow reach: white backdrop window", false, "could not create it");
    };
    let Ok(framed) = Stage::start_styled(&env.registry, window_rect_wanted, Content::Stripe(3), StageStyle::Framed) else {
        return rep.check("shadow reach: framed window", false, "could not create it");
    };
    let _ = &backdrop;
    let previous = foreground();
    let h = framed.hwnd();
    let margin = shadow_margin(window_dpi(h));
    rep.line(format!(
        "shadow reach on a white backdrop (what the margin L{} T{} R{} B{} must cover):",
        margin.left, margin.top, margin.right, margin.bottom
    ));
    for active in [false, true] {
        if active {
            let _ = force_foreground(hwnd_from_value(h));
        }
        env.sleep(400);
        let Some(win) = window_rect(h) else {
            return rep.check("shadow reach: window rectangle", false, "none");
        };
        let grab = LocalRect {
            x: win.left - SCAN_PX - mon.x,
            y: win.top - SCAN_PX - mon.y,
            w: (win.width() + 2 * SCAN_PX) as u32,
            h: (win.height() + 2 * SCAN_PX) as u32,
        };
        let (bgra, _) = match clean_grab_rect(env, grab) {
            Ok(g) => g,
            Err(e) => return rep.check("shadow reach: grab", false, e),
        };
        let r = measure_sides(&bgra, grab.w as i32, (win.left - SCAN_PX, win.top - SCAN_PX), win);
        let state = if active { "active" } else { "inactive" };
        rep.line(format!(
            "    {state:8}: reach left {} top {} right {} bottom {} px beyond the window rectangle; peak levels below white {:?}",
            r.reach.left, r.reach.top, r.reach.right, r.reach.bottom, r.peak
        ));
        rep.check(
            &format!("shadow reach ({state}) is within the margin"),
            r.reach.left <= margin.left
                && r.reach.top <= margin.top
                && r.reach.right <= margin.right
                && r.reach.bottom <= margin.bottom,
            format!(
                "L {}/{} T {}/{} R {}/{} B {}/{} (measured / margin)",
                r.reach.left, margin.left, r.reach.top, margin.top, r.reach.right, margin.right, r.reach.bottom, margin.bottom
            ),
        );
    }
    if previous != 0 {
        let _ = force_foreground(hwnd_from_value(previous));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dbb_win::backdrop::Rect;

    #[test]
    fn the_reach_is_the_distance_to_the_outermost_darker_pixel() {
        assert_eq!(reach_of_line(&[255, 255, 255]), 0);
        assert_eq!(reach_of_line(&[250, 255, 255]), 1);
        assert_eq!(reach_of_line(&[200, 240, 254, 255, 255, 255]), 3);
        // A gap inside the shadow does not shorten it.
        assert_eq!(reach_of_line(&[240, 255, 254, 255]), 3);
        assert_eq!(darkness(&[255, 250, 100]), vec![0, 5, 155]);
    }

    #[test]
    fn the_sides_are_measured_outwards_from_the_window_rectangle() {
        // A 10x10 grab of white with a 4x4 window at (3,3)-(7,7); a one-pixel shadow ring that is
        // 2 px deep on the left and 1 px deep elsewhere.
        let (w, h) = (10i32, 10i32);
        let mut img = vec![255u8; (w * h * 4) as usize];
        let mut dark = |x: i32, y: i32, v: u8| {
            let i = ((y * w + x) * 4) as usize;
            img[i..i + 3].fill(v);
        };
        for y in 3..7 {
            dark(2, y, 240);
            dark(1, y, 250);
            dark(7, y, 245);
        }
        for x in 3..7 {
            dark(x, 2, 245);
            dark(x, 7, 245);
        }
        let win = Rect { left: 3, top: 3, right: 7, bottom: 7 };
        let r = measure_sides(&img, w, (0, 0), win);
        assert_eq!(r.reach, Margin { left: 2, top: 1, right: 1, bottom: 1 });
        assert_eq!(r.peak, [15, 10, 10, 10]);
    }
}
