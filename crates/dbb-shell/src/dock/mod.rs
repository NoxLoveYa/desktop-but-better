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
pub mod drop;
pub mod follow;
pub mod hover_preview;
pub mod input;
pub mod items;
pub mod jump;
pub mod layout;
pub mod magnify;
pub mod menus;
pub mod placement;
pub mod render;
pub mod reorder;
pub mod stack;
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

/// Messages and the timers the dock's wiring uses. They sit well above the `msgs` block (1 to 0x16, room to 0x27) so
/// that ids added there do not collide; `msgs::APP_MESSAGES` and `APP_TIMERS` list them all.
pub mod wm {
    use windows::Win32::UI::WindowsAndMessaging::WM_APP;

    /// One frame of the frame clock (`WPARAM`/`LPARAM`: `dbb_win::frame_clock::Frame`).
    pub const FRAME: u32 = WM_APP + 0x40;
    /// The window tracker has something to process.
    pub const APPS: u32 = WM_APP + 0x41;
    /// A launch thread finished.
    pub const LAUNCHED: u32 = WM_APP + 0x43;
    /// Forwarded mouse input of an input window (`glass_window::unpack_input`).
    pub const INPUT: u32 = WM_APP + 0x44;
    /// Not a posted message: `WM_TIMER` of [`TIMER_STARTING`], routed with this number.
    pub const TIMER: u32 = WM_APP + 0x45;
    /// Not a posted message: `TaskbarCreated`, routed with this number.
    pub const TASKBAR: u32 = WM_APP + 0x46;
    /// The cursor entered (`lParam` 1), left (0) or moved on (2, only while the dock is up) the reveal trigger of an
    /// auto-hiding dock (`wParam`: the trigger's window, `trigger::Event`).
    pub const TRIGGER: u32 = WM_APP + 0x47;
    /// Not a posted message: `WM_TIMER` of [`TIMER_AUTOHIDE`], routed with this number.
    pub const AUTOHIDE: u32 = WM_APP + 0x48;
    /// A popup (a menu or a popover) closed: a dock that was held open by its menu lets go (`popup::Host::close`).
    pub const POPUP_CLOSED: u32 = WM_APP + 0x49;
    /// The hover preview tells the dock (`popover::window_list::preview::Signal` in `wParam`): the pointer entered or
    /// left it, or it closed (docs/window-switching.md 2.4b).
    pub const PREVIEW: u32 = WM_APP + 0x4A;
    /// Not a posted message: `WM_TIMER` of [`TIMER_PREVIEW`], routed with this number.
    pub const PREVIEW_TIMER: u32 = WM_APP + 0x4B;
    /// A mouse button went down or up on the reveal trigger (`wParam` and `lParam` as the input windows pack theirs:
    /// `glass_window::unpack_input`, `with_keys`; the position is in the trigger's pixels).
    pub const TRIGGER_BUTTON: u32 = WM_APP + 0x4C;
    /// The one-shot timer for the end of an app's `starting` state.
    pub const TIMER_STARTING: usize = 0x40;
    /// The one-shot leave timer of the auto-hiding docks (`autohide::LEAVE_MS`): one for all docks, set for the earliest.
    pub const TIMER_AUTOHIDE: usize = 0x41;
    /// The one-shot timer of the hover preview (`hover_preview::Machine::deadline`): the delay before it opens, or the
    /// grace before it closes. Set only while one of them waits.
    pub const TIMER_PREVIEW: usize = 0x42;
    /// Id of the Esc hot key that exists only while a pinned icon is being dragged (`WM_HOTKEY`, routed by `app.rs`).
    pub const HOTKEY_ESC: i32 = 0x40;

    /// A message the dock handles through `DockUi::on_message`. [`INPUT`] is not one of them: `app.rs` resolves it
    /// (the top bars look first) and hands the dock the mouse message through `DockUi::on_forwarded`. Nor is the icon
    /// worker's `apps::icons::WM_APP_ICONS`: the app pumps the shared cache and tells every user (`App::on_icons`).
    pub fn owns(msg: u32) -> bool {
        (FRAME..=TRIGGER_BUTTON).contains(&msg)
            && msg != INPUT
            && msg != crate::apps::icons::WM_APP_ICONS
    }
}

/// Thickness of the reserved strip in device pixels.
pub fn strip_thickness(d: &Dock, dpi: u32) -> i32 {
    scale((d.height_px + d.bottom_gap_px) as i32, dpi)
}

/// Corner radius of a glass `glass_h` tall: `floor(glass_h * fraction + 0.5)` (`dock.corner_radius`; at 0.375 this is the
/// `(glass_h * 3 + 4) / 8` the dock always had). The fraction is kept inside the setting's range.
pub fn corner_radius(glass_h: i32, fraction: f32) -> i32 {
    let range = dbb_config::range::DOCK_CORNER_RADIUS;
    let fraction = if fraction.is_finite() {
        fraction.clamp(range.min as f32, range.max as f32)
    } else {
        range.default as f32
    };
    (glass_h as f32 * fraction + 0.5).floor() as i32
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
        radius: corner_radius(glass_h, d.corner_radius),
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
            &Magnify::with_spread(scale, params.icon + params.gap, params.spread),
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
mod tests;
