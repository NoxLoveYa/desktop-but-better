//! The dock: one for the whole desktop, floating and centred on one monitor, 6 px above the bottom edge
//! (`docs/visual-design.md` Overall, `docs/shell-design.md` 6.1). W4a made its geometry; W7a (this module) fills it:
//!
//! - [`items`] (pure): pinned apps, divider, running apps; [`layout`] (pure): slots, scaled positions, the glass per
//!   frame; [`magnify`] (pure): hover effects and the widest glass; [`input`] (pure): mouse messages, hit test,
//!   hover / press / click / drag rules; [`reorder`] (pure): the geometry of dragging a pinned icon to a new place;
//! - [`render`]: the frame into the `GlassWindow` (icons, indicators, divider, label); [`ui`]: the state that ties
//!   the model, the icon cache, the animator and the window together ([`DockUi`]);
//! - [`menus`], [`follow`]: stubs for W14 and W13.
//!
//! The reserved strip is `height_px + bottom_gap_px` thick (79 + 6 = 85). The window is the glass plus a film margin
//! on three sides; below the glass it reaches at most the bottom of the strip (a window must not spill onto the monitor
//! below). **Above** the glass it has the headroom of the widest, tallest state: magnified icons, the launch bounce
//! and the name label. The window is click-through; its input region is the glass at rest and the glass plus the
//! raised icons while the cursor is on the dock.

pub mod autohide;
pub mod dodge;
pub mod follow;
pub mod input;
pub mod items;
pub mod layout;
pub mod magnify;
pub mod menus;
pub mod placement;
pub mod render;
pub mod reorder;
pub mod start_gate;
pub mod trigger;
pub mod ui;

use dbb_config::{Dock, HoverEffect};

use crate::anim::Magnify;
use crate::bar::{scale, Piece, Rect};
use layout::{Kind, Params};

pub use ui::DockUi;

/// Film and shadow margin around the glass (shell-design 4.1: about 9 px).
pub const FILM: i32 = 9;
/// Icon slots the placeholder glass is sized for until the model exists (W6a).
pub const PLACEHOLDER_SLOTS: i32 = 6;

/// Messages and the timer the dock's wiring uses. They sit well above the `msgs` block so that packages that add
/// `WM_APP + n` there do not collide.
pub mod wm {
    use windows::Win32::UI::WindowsAndMessaging::WM_APP;

    /// One frame of the frame clock (`WPARAM`/`LPARAM`: `dbb_win::frame_clock::Frame`).
    pub const FRAME: u32 = WM_APP + 0x40;
    /// The window tracker has something to process.
    pub const APPS: u32 = WM_APP + 0x41;
    /// The icon worker has results.
    pub const ICONS: u32 = WM_APP + 0x42;
    /// A launch thread finished.
    pub const LAUNCHED: u32 = WM_APP + 0x43;
    /// Forwarded mouse input of an input window (`glass_window::unpack_input`).
    pub const INPUT: u32 = WM_APP + 0x44;
    /// Not a posted message: `WM_TIMER` of [`TIMER_STARTING`], routed with this number.
    pub const TIMER: u32 = WM_APP + 0x45;
    /// Not a posted message: `TaskbarCreated`, routed with this number.
    pub const TASKBAR: u32 = WM_APP + 0x46;
    /// The cursor entered (`lParam` 1) or left (0) the reveal trigger of an auto-hiding dock (`wParam`: the trigger's
    /// window, `dock::trigger`).
    pub const TRIGGER: u32 = WM_APP + 0x47;
    /// Not a posted message: `WM_TIMER` of [`TIMER_AUTOHIDE`], routed with this number.
    pub const AUTOHIDE: u32 = WM_APP + 0x48;
    /// A popup (a menu or a popover) closed: a dock that was held open by its menu lets go (`popup::Host::close`).
    pub const POPUP_CLOSED: u32 = WM_APP + 0x49;
    /// The one-shot timer for the end of an app's `starting` state.
    pub const TIMER_STARTING: usize = 0x40;
    /// The one-shot leave timer of the auto-hiding docks (`autohide::LEAVE_MS`): one for all docks, set for the earliest.
    pub const TIMER_AUTOHIDE: usize = 0x41;
    /// Id of the Esc hot key that exists only while a pinned icon is being dragged (`WM_HOTKEY`, routed by `app.rs`).
    pub const HOTKEY_ESC: i32 = 0x40;

    /// A message the dock handles through `DockUi::on_message`. [`INPUT`] is not one of them: `app.rs` resolves it
    /// (the top bars look first) and hands the dock the mouse message through `DockUi::on_forwarded`.
    pub fn owns(msg: u32) -> bool {
        (FRAME..=POPUP_CLOSED).contains(&msg) && msg != INPUT
    }
}

/// Thickness of the reserved strip in device pixels.
pub fn strip_thickness(d: &Dock, dpi: u32) -> i32 {
    scale((d.height_px + d.bottom_gap_px) as i32, dpi)
}

/// Sizes of the dock window at one scale.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Metrics {
    /// The glass at rest.
    pub glass_w: i32,
    pub glass_h: i32,
    pub radius: i32,
    pub bottom_gap: i32,
    pub margin: i32,
    /// The whole window: the widest glass plus the film on both sides.
    pub window_w: i32,
    /// From the top of the window to the top of the glass: the film plus the room for raised icons and the label.
    pub head: i32,
}

/// `slots` icons wide: `2 * padding + slots * icon + (slots - 1) * gap`, every part scaled on its own. The window is
/// as wide as the glass and has only the film above it: the placeholder until the dock has content.
pub fn metrics(d: &Dock, dpi: u32, slots: i32) -> Metrics {
    let slots = slots.max(1);
    let glass_w = 2 * scale(d.padding_px as i32, dpi)
        + slots * scale(d.icon_px as i32, dpi)
        + (slots - 1) * scale(d.gap_px as i32, dpi);
    let glass_h = scale(d.height_px as i32, dpi);
    let margin = scale(FILM, dpi);
    Metrics {
        glass_w,
        glass_h,
        radius: (glass_h * 3 + 4) / 8,
        bottom_gap: scale(d.bottom_gap_px as i32, dpi),
        margin,
        window_w: glass_w + 2 * margin,
        head: margin,
    }
}

/// What the content needs of the window, from the items and the settings (pure).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Geometry {
    /// Sizes after the fit to a narrow monitor.
    pub params: Params,
    /// The effect in force: `Magnify` becomes `None` when the monitor has no room for even the lowest setting.
    pub effect: HoverEffect,
    /// The largest icon scale of magnification in force (1 when not magnifying).
    pub scale: f32,
    pub rest_w: f32,
    /// The widest the glass gets.
    pub max_w: f32,
    /// Width of the glass sprite and of the room it has: even, so the glass centres on a whole pixel.
    pub bound_w: i32,
    pub metrics: Metrics,
}

/// `avail`: the room for the glass (monitor width minus the film on both sides).
pub fn geometry(d: &Dock, dpi: u32, kinds: &[Kind], avail: f32) -> Geometry {
    let base = metrics(d, dpi, 1);
    let params = layout::fit(&Params::new(d, dpi), kinds, avail);
    let wanted = d.magnification;
    let (effect, scale) = match d.hover_effect {
        HoverEffect::Magnify => match magnify::limit_scale(
            &params,
            kinds,
            wanted.clamp(
                crate::anim::MIN_MAGNIFICATION,
                crate::anim::MAX_MAGNIFICATION,
            ),
            avail,
        ) {
            s if s >= crate::anim::MIN_MAGNIFICATION => (HoverEffect::Magnify, s),
            _ => (HoverEffect::None, 1.0),
        },
        other => (other, 1.0),
    };
    let rest_w = layout::rest_width(&params, kinds);
    let max_w = if effect == HoverEffect::Magnify {
        magnify::max_width(
            &params,
            kinds,
            &Magnify::new(scale, params.icon + params.gap),
        )
    } else {
        rest_w
    };
    // Two pixels of slack on each side (spring overshoot), rounded up to an even width.
    let bound_w = ((max_w + 4.0).ceil() as i32 + 1) & !1;
    let extent = match effect {
        HoverEffect::Magnify => params.icon * scale,
        HoverEffect::Grow => params.icon * (1.0 + layout::GROW / 2.0),
        HoverEffect::Lift => params.icon + params.lift,
        HoverEffect::None => params.icon,
    };
    let rise = (extent - params.icon_bottom()).max(0.0).ceil() as i32;
    // The label zone holds the real text height: the label never shrinks below its minimum size at a small `ui.scale`.
    // A bigger label, a pill or a larger gap grow it (and with it the window's head); with the label off the base stays.
    let label_zone = if d.label {
        (params.label_zone as i32).max(render::label_zone_min(&render::label_look(d, dpi)))
    } else {
        params.label_zone as i32
    };
    let head = base.margin + rise + params.bounce().ceil() as i32 + label_zone;
    let metrics = Metrics {
        glass_w: rest_w.round() as i32,
        glass_h: params.glass_h as i32,
        radius: base.radius,
        bottom_gap: base.bottom_gap,
        margin: base.margin,
        window_w: bound_w + 2 * base.margin,
        head,
    };
    Geometry {
        params,
        effect,
        scale,
        rest_w,
        max_w,
        bound_w,
        metrics,
    }
}

/// The dock window for a reserved `strip` (full monitor width, `strip_thickness` tall): centred, the glass
/// `bottom_gap` above the strip's bottom edge.
pub fn window_rect(strip: Rect, m: &Metrics) -> Rect {
    let w = m.window_w;
    let left = strip.left + (strip.width() - w) / 2;
    let below = m.margin.min(m.bottom_gap);
    let bottom = strip.bottom - m.bottom_gap + below;
    Rect {
        left,
        top: bottom - below - m.glass_h - m.head,
        right: left + w,
        bottom,
    }
}

/// The glass of the dock at rest in window pixels.
pub fn piece(m: &Metrics) -> Piece {
    let left = (m.window_w - m.glass_w) / 2;
    Piece {
        rect: Rect {
            left,
            top: m.head,
            right: left + m.glass_w,
            bottom: m.head + m.glass_h,
        },
        radius: m.radius,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The original design numbers (padding 12); the shipped default padding is 18 since 2026-12-05.
    fn dock() -> Dock {
        Dock {
            padding_px: 12,
            ..Dock::default()
        }
    }

    fn icons(n: usize) -> Vec<Kind> {
        vec![Kind::Icon; n]
    }

    #[test]
    fn the_strip_is_the_glass_plus_the_gap() {
        assert_eq!(strip_thickness(&dock(), 96), 85);
        assert_eq!(strip_thickness(&dock(), 144), 128); // 127.5
    }

    #[test]
    fn every_dock_has_the_strip_and_window_of_its_own_monitor() {
        // `dock.monitor = all`: two monitors with another scale, each dock sized and centred for its own.
        let d = dock();
        let (thin, thick) = (
            strip_thickness(&d, crate::bar::ui_dpi(96, d.scale)),
            strip_thickness(&d, crate::bar::ui_dpi(144, d.scale)),
        );
        assert!(thick > thin, "{thin} {thick}");
        let a = Rect {
            left: 0,
            top: 1440 - thin,
            right: 2560,
            bottom: 1440,
        };
        let b = Rect {
            left: -1920,
            top: 1080 - thick,
            right: 0,
            bottom: 1080,
        };
        let (wa, wb) = (
            window_rect(a, &metrics(&d, crate::bar::ui_dpi(96, d.scale), 6)),
            window_rect(b, &metrics(&d, crate::bar::ui_dpi(144, d.scale), 6)),
        );
        assert_eq!(
            (wa.bottom, wb.bottom),
            (1440, 1080),
            "each window ends at the bottom of its own strip"
        );
        // Centred on its own monitor, give or take the pixel of an odd difference.
        assert!((wa.left + wa.right - 2560).abs() <= 1 && (wb.left + wb.right + 1920).abs() <= 1);
        assert!(
            wb.width() > wa.width(),
            "the denser monitor gets bigger icons"
        );
    }

    #[test]
    fn the_glass_is_sized_by_padding_icons_and_gaps() {
        let m = metrics(&dock(), 96, 6);
        assert_eq!(m.glass_w, 2 * 12 + 6 * 56 + 5 * 8);
        assert_eq!((m.glass_h, m.bottom_gap, m.margin), (79, 6, 9));
    }

    #[test]
    fn the_window_is_centred_and_ends_at_the_strip_bottom() {
        let m = metrics(&dock(), 96, 6);
        let strip = Rect {
            left: -2560,
            top: 1307,
            right: 0,
            bottom: 1392,
        };
        let w = window_rect(strip, &m);
        assert_eq!(
            w.bottom, 1392,
            "the film below the glass stops at the strip"
        );
        assert_eq!(w.left + w.right, -2560, "centred on the monitor");
        assert_eq!(w.width(), m.glass_w + 18);
        // The glass sits 6 px above the strip's bottom edge.
        let g = piece(&m);
        assert_eq!(w.top + g.rect.bottom, 1392 - 6);
    }

    #[test]
    fn a_large_bottom_gap_keeps_the_film_inside_the_gap() {
        let d = Dock {
            bottom_gap_px: 20,
            ..dock()
        };
        let m = metrics(&d, 96, 6);
        let strip = Rect {
            left: 0,
            top: 1300,
            right: 2560,
            bottom: 1440,
        };
        let w = window_rect(strip, &m);
        assert_eq!(w.bottom, 1440 - 20 + 9);
        assert_eq!(w.height(), m.glass_h + 18);
    }

    #[test]
    fn seven_icons_at_100_percent() {
        let g = geometry(&dock(), 96, &icons(7), 2542.0);
        assert_eq!(g.effect, HoverEffect::Magnify);
        assert_eq!(g.scale, 1.6);
        assert_eq!(g.rest_w, 464.0);
        assert!(g.max_w > 530.0 && g.max_w < 620.0, "{}", g.max_w);
        assert_eq!(g.bound_w % 2, 0);
        assert!(g.bound_w as f32 >= g.max_w + 4.0);
        assert_eq!(g.metrics.window_w, g.bound_w + 18);
        assert_eq!(g.metrics.glass_w, 464);
    }

    #[test]
    fn the_window_has_room_above_for_the_biggest_icon_the_bounce_and_the_label() {
        let g = geometry(&dock(), 96, &icons(7), 2542.0);
        let m = &g.metrics;
        // 56 * 1.6 = 89.6 px icon over a 62 px bottom edge: 28 px above the glass; bounce 22; label zone 26; film 9.
        assert_eq!(m.head, 9 + 28 + 22 + 26);
        let strip = Rect {
            left: 0,
            top: 1355,
            right: 2560,
            bottom: 1440,
        };
        let w = window_rect(strip, m);
        assert_eq!(w.bottom, 1440);
        assert_eq!(
            w.top + m.head + m.glass_h,
            1440 - 6,
            "the glass keeps its place on the strip"
        );
        assert!(w.left >= 0 && w.right <= 2560);
    }

    #[test]
    fn other_effects_need_no_width_and_little_height() {
        for effect in [HoverEffect::Lift, HoverEffect::Grow, HoverEffect::None] {
            let g = geometry(
                &Dock {
                    hover_effect: effect,
                    ..dock()
                },
                96,
                &icons(7),
                2542.0,
            );
            assert_eq!(
                g.bound_w, 468,
                "the glass never gets wider than at rest (+4, even)"
            );
            assert_eq!(
                g.metrics.head,
                9 + 22 + 26,
                "{effect:?}: nothing rises over the glass"
            );
        }
    }

    #[test]
    fn a_narrow_monitor_clamps_everything_to_the_room() {
        let d = dock();
        let g = geometry(&d, 96, &icons(7), 500.0);
        assert!(
            g.max_w <= 500.0 && g.bound_w as f32 <= 504.0,
            "magnified glass fits: {} {}",
            g.max_w,
            g.bound_w
        );
        assert!(g.scale < 1.6 && g.scale >= 1.1);
        // No room even for the smallest magnification: none.
        let g = geometry(&d, 96, &icons(7), 470.0);
        assert_eq!((g.effect, g.scale), (HoverEffect::None, 1.0));
        // Not even room at rest: smaller icons.
        let g = geometry(&d, 96, &icons(12), 600.0);
        assert!(g.params.icon < 56.0 && g.rest_w <= 600.0);
    }

    #[test]
    fn the_scale_follows_the_monitor() {
        let g = geometry(&dock(), 144, &icons(7), 5000.0);
        assert_eq!(g.params.icon, 84.0);
        assert_eq!(g.rest_w, 24.0 * 1.5 + 7.0 * 84.0 + 6.0 * 12.0);
    }
}
