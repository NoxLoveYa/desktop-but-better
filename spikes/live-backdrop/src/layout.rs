//! Where the glass, its window, the backdrop region and the test probes are. Pure geometry.
//!
//! Three nested rectangles, all in virtual-desktop physical pixels:
//!
//! * `glass`: the bar itself.
//! * `window`: the glass grown by the draw margin (`GlassParams::draw_rect`); the glass
//!   window and its swap chain have exactly this size.
//! * `region`: the window grown by the blur reach; this is what a backdrop source must
//!   deliver (`docs/live-backdrop.md`, "Requirement").

use glass_shader::params::GlassParams;

use crate::sys::{capture::LocalRect, win::MonitorInfo};

/// A rectangle on the virtual desktop. May stick out of the monitor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Region {
    pub x: i32,
    pub y: i32,
    pub w: u32,
    pub h: u32,
}

impl Region {
    pub fn bottom(&self) -> i32 {
        self.y + self.h as i32
    }

    #[cfg(test)]
    fn right(&self) -> i32 {
        self.x + self.w as i32
    }

    pub fn grow(&self, n: u32) -> Region {
        Region {
            x: self.x - n as i32,
            y: self.y - n as i32,
            w: self.w + 2 * n,
            h: self.h + 2 * n,
        }
    }

    #[cfg(test)]
    fn contains(&self, x: i32, y: i32) -> bool {
        x >= self.x && y >= self.y && x < self.right() && y < self.bottom()
    }

    #[cfg(test)]
    fn contains_region(&self, o: &Region) -> bool {
        o.x >= self.x && o.y >= self.y && o.right() <= self.right() && o.bottom() <= self.bottom()
    }

    pub fn pixels(&self) -> u64 {
        u64::from(self.w) * u64::from(self.h)
    }

    /// The same rectangle relative to the monitor's top-left corner.
    pub fn to_local(self, mon: &MonitorInfo) -> LocalRect {
        LocalRect {
            x: self.x - mon.x,
            y: self.y - mon.y,
            w: self.w,
            h: self.h,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Bar {
    /// Full monitor width, flush with the top edge.
    TopBar,
    /// Centred, a gap above the bottom edge.
    Dock,
}

impl Bar {
    pub fn name(self) -> &'static str {
        match self {
            Bar::TopBar => "topbar",
            Bar::Dock => "dock",
        }
    }
}

/// Size of the dock at scale 1: 790 x 79 (the look spec's dock; 1580 x 158 at 200 %).
const DOCK_SIZE: (u32, u32) = (790, 79);
const TOPBAR_HEIGHT: u32 = 37;
const DOCK_GAP: u32 = 8;

/// The bar's glass rectangle on `mon` at UI scale `scale` (1 or 2).
pub fn bar_glass(bar: Bar, scale: u32, mon: &MonitorInfo) -> Region {
    match bar {
        Bar::TopBar => Region {
            x: mon.x,
            y: mon.y,
            w: mon.w,
            h: TOPBAR_HEIGHT * scale,
        },
        Bar::Dock => {
            let (w, h) = (DOCK_SIZE.0 * scale, DOCK_SIZE.1 * scale);
            Region {
                x: mon.x + (mon.w.saturating_sub(w) / 2) as i32,
                y: mon.y + mon.h as i32 - h as i32 - (DOCK_GAP * scale) as i32,
                w,
                h,
            }
        }
    }
}

/// Glass look for a bar: the default look at the bar's size, corner radius 0.34 of the
/// height (the macOS dock).
pub fn bar_params(glass: &Region, appearance: f32) -> GlassParams {
    GlassParams {
        size_px: [glass.w as f32, glass.h as f32],
        corner_radius_px: 0.34 * glass.h as f32,
        appearance,
        ..GlassParams::default()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Layout {
    pub glass: Region,
    pub window: Region,
    pub region: Region,
    pub margin: u32,
    pub reach: u32,
}

pub fn layout(glass: Region, params: &GlassParams) -> Layout {
    let resolved = params.resolve();
    let (margin, reach) = (resolved.margin, resolved.blur_reach_px());
    let window = glass.grow(margin);
    Layout {
        glass,
        window,
        region: window.grow(reach),
        margin,
        reach,
    }
}

/// Where the latency tests look. Both probes share one x, so a vertical-bar stage shows the
/// same colour at both.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Probes {
    /// Outside the glass window, on the real screen.
    pub a: (i32, i32),
    /// Inside the glass shape.
    pub b: (i32, i32),
}

/// Distance between the glass window and probe A.
const PROBE_GAP: i32 = 12;

pub fn probes(l: &Layout, mon: &MonitorInfo) -> Probes {
    let x = l.glass.x + (l.glass.w / 2) as i32;
    let b = (x, l.glass.y + (l.glass.h / 2) as i32);
    // Below the glass when the bar is in the top half of the monitor, above it otherwise.
    let in_top_half = l.glass.y + (l.glass.h / 2) as i32 <= mon.y + (mon.h / 2) as i32;
    let ay = if in_top_half {
        l.window.bottom() + PROBE_GAP
    } else {
        l.window.y - PROBE_GAP
    };
    Probes { a: (x, ay), b }
}

/// Control probes: B moved out of the glass, 24 px further from it than A, still on the stage.
pub fn probes_outside(p: &Probes, l: &Layout) -> Probes {
    let below = p.a.1 > l.glass.y;
    Probes {
        a: p.a,
        b: (p.a.0, p.a.1 + if below { 24 } else { -24 }),
    }
}

/// Width of one vertical bar of the stage, and how many there are.
pub const CELL_PX: i32 = 8;
pub const CELLS: i32 = 60;
pub const STAGE_W: i32 = CELL_PX * CELLS;
/// Rows of stage beyond the probes.
const STAGE_PAD: i32 = 60;

/// The stage window: `STAGE_W` wide, with probe x in the middle of a bar, tall enough to
/// span both probes, clamped to the monitor vertically.
pub fn stage_rect(p: &Probes, mon: &MonitorInfo) -> Region {
    let x = p.a.0 - CELL_PX / 2 - CELL_PX * (CELLS / 2);
    let top = (p.a.1.min(p.b.1) - STAGE_PAD).max(mon.y);
    let bottom = (p.a.1.max(p.b.1) + STAGE_PAD).min(mon.y + mon.h as i32);
    Region {
        x,
        y: top,
        w: STAGE_W as u32,
        h: (bottom - top).max(1) as u32,
    }
}

/// A stage rectangle well away from the glass, for "content animating elsewhere".
pub fn elsewhere_rect(l: &Layout, mon: &MonitorInfo) -> Region {
    let w = 400u32;
    let h = 300u32;
    let on_top = l.glass.y < mon.y + (mon.h / 2) as i32;
    let y = if on_top {
        mon.y + mon.h as i32 - h as i32 - 120
    } else {
        mon.y + 120
    };
    Region {
        x: mon.x + 60,
        y,
        w,
        h,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn monitor() -> MonitorInfo {
        MonitorInfo {
            handle: 1,
            x: 0,
            y: 0,
            w: 2560,
            h: 1440,
            refresh_hz: 60,
        }
    }

    #[test]
    fn nested_rectangles_and_centre_alignment() {
        let mon = monitor();
        for bar in [Bar::TopBar, Bar::Dock] {
            for scale in [1, 2] {
                for appearance in [0.0, 0.5, 1.0] {
                    let glass = bar_glass(bar, scale, &mon);
                    let params = bar_params(&glass, appearance);
                    let l = layout(glass, &params);
                    assert!(l.window.contains_region(&l.glass));
                    assert!(l.region.contains_region(&l.window));
                    assert_eq!(l.window.w, glass.w + 2 * l.margin);
                    assert_eq!(l.region.w, l.window.w + 2 * l.reach);
                    // The glass renderer puts the draw rect at the centre of the region:
                    // it must land exactly `reach` px inside it.
                    let centre = [(l.region.w / 2) as i32, (l.region.h / 2) as i32];
                    let rect = params.draw_rect(centre);
                    assert_eq!(
                        (rect.x, rect.y, rect.w, rect.h),
                        (l.reach as i32, l.reach as i32, l.window.w, l.window.h),
                        "{bar:?} x{scale} appearance {appearance}"
                    );
                }
            }
        }
    }

    #[test]
    fn presets_match_the_spec_sizes() {
        let mon = monitor();
        let top = bar_glass(Bar::TopBar, 2, &mon);
        assert_eq!((top.w, top.h), (2560, 74));
        let dock = bar_glass(Bar::Dock, 2, &mon);
        assert_eq!((dock.w, dock.h), (1580, 158));
        assert!(dock.bottom() < mon.h as i32);
        // Tinted end: the region is the glass grown by margin and reach, and it is what a
        // source has to deliver.
        let params = bar_params(&top, 1.0);
        let l = layout(top, &params);
        assert!(l.reach > 30, "reach {}", l.reach);
        assert_eq!(l.region.h, 74 + 2 * (l.margin + l.reach));
    }

    #[test]
    fn probes_and_stage() {
        let mon = monitor();
        for bar in [Bar::TopBar, Bar::Dock] {
            let glass = bar_glass(bar, 2, &mon);
            let l = layout(glass, &bar_params(&glass, 0.5));
            let p = probes(&l, &mon);
            assert!(l.glass.contains(p.b.0, p.b.1), "B inside the glass");
            assert!(!l.window.contains(p.a.0, p.a.1), "A outside the glass window");
            assert_eq!(p.a.0, p.b.0);
            let s = stage_rect(&p, &mon);
            assert!(s.contains(p.a.0, p.a.1) && s.contains(p.b.0, p.b.1));
            assert!(s.y >= mon.y && s.bottom() <= mon.y + mon.h as i32);
            // The probe column is the middle of a bar.
            let in_stage = p.a.0 - s.x;
            assert_eq!(in_stage % CELL_PX, CELL_PX / 2);
            let control = probes_outside(&p, &l);
            assert!(!l.window.contains(control.b.0, control.b.1));
            assert!(stage_rect(&control, &mon).contains(control.b.0, control.b.1));
            let elsewhere = elsewhere_rect(&l, &mon);
            assert!(elsewhere.right() < l.region.x || elsewhere.y >= l.region.bottom()
                || elsewhere.bottom() <= l.region.y);
        }
    }

    #[test]
    fn region_to_local_is_relative_to_the_monitor() {
        let mon = MonitorInfo {
            x: -1920,
            y: 100,
            ..monitor()
        };
        let r = Region {
            x: -1900,
            y: 90,
            w: 10,
            h: 10,
        };
        let l = r.to_local(&mon);
        assert_eq!((l.x, l.y), (20, -10));
    }
}
