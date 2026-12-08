//! The slider control of a row: a thin track with a round knob.

use crate::rows::{Row, Value};
use egui::{Color32, CornerRadius, CursorIcon, Rect, RichText, Sense, Stroke, Ui};

use super::HINT_SIZE;
use crate::ui::theme::{self, Palette};
use crate::ui::Action;

/// A thin track and a round white knob, no value text. The value follows the pointer (and the arrow keys when it has
/// the focus) and is rounded to the control's step. Returns the new value when it differs from `now`, and whether the
/// pointer was let go this frame (the value is final).
pub(super) fn slider_bar(
    ui: &mut Ui,
    pal: &Palette,
    width: f32,
    range: &std::ops::RangeInclusive<f64>,
    step: f64,
    now: f64,
) -> (Option<f64>, bool) {
    const KNOB_R: f32 = 8.0;
    let (lo, hi) = (*range.start(), *range.end());
    let (rect, response) = ui.allocate_exact_size(egui::vec2(width, 20.0), Sense::click_and_drag());
    let response = response.on_hover_cursor(CursorIcon::PointingHand);
    let span = (rect.width() - 2.0 * KNOB_R).max(1.0);
    let round = |v: f64| (lo + ((v - lo) / step).round() * step).clamp(lo, hi);
    let mut value = now;
    if let (true, Some(pos)) = (
        response.dragged() || response.clicked(),
        response.interact_pointer_pos(),
    ) {
        let t = f64::from(((pos.x - rect.left() - KNOB_R) / span).clamp(0.0, 1.0));
        value = round(lo + t * (hi - lo));
    }
    if response.has_focus() {
        let (left, right) = ui.input(|i| {
            (
                i.key_pressed(egui::Key::ArrowLeft),
                i.key_pressed(egui::Key::ArrowRight),
            )
        });
        if left != right {
            value = round(value + if right { step } else { -step });
        }
    }
    let t = if hi > lo {
        ((now.clamp(lo, hi) - lo) / (hi - lo)) as f32
    } else {
        0.0
    };
    let enabled = ui.is_enabled();
    let p = ui.painter();
    let track = Rect::from_center_size(rect.center(), egui::vec2(rect.width(), 4.0));
    let track_color = if enabled {
        pal.track
    } else {
        pal.track.gamma_multiply(0.5)
    };
    p.rect_filled(track, CornerRadius::same(2), track_color);
    let knob = egui::pos2(rect.left() + KNOB_R + span * t, rect.center().y);
    p.circle_filled(
        knob + egui::vec2(0.0, 1.0),
        KNOB_R + 0.5,
        Color32::from_black_alpha(if enabled { 70 } else { 30 }),
    );
    p.circle_filled(
        knob,
        KNOB_R,
        Color32::WHITE.gamma_multiply(if enabled { 1.0 } else { 0.7 }),
    );
    if response.has_focus() {
        p.circle_stroke(knob, KNOB_R + 2.5, Stroke::new(1.5, pal.accent));
    }
    let changed = ((value - now).abs() >= step * 0.5).then_some(value);
    // A drag that ended or a plain click: the value is final, the file should have it now.
    (changed, response.drag_stopped() || response.clicked())
}

/// A slider row control. egui re-rounds nothing here: the bar only reports a value that differs from the current one by
/// half a step, or the window would redraw in a loop (the lesson of glass-preview's panel).
#[allow(clippy::too_many_arguments)]
pub(super) fn slider(
    ui: &mut Ui,
    pal: &Palette,
    r: &Row,
    range: std::ops::RangeInclusive<f64>,
    integer: bool,
    decimals: usize,
    ends: Option<(&str, &str)>,
    now: f64,
    out: &mut Vec<Action>,
) {
    // The row is right-to-left: the first widget added is the rightmost.
    if let Some((_, high)) = ends {
        ui.label(
            RichText::new(high)
                .font(theme::regular(HINT_SIZE))
                .color(pal.weak),
        );
    }
    let step = if integer {
        1.0
    } else {
        10f64.powi(-(decimals as i32))
    };
    let width = if ends.is_some() { 140.0 } else { 180.0 };
    let (changed, released) = slider_bar(ui, pal, width, &range, step, now);
    if let Some((low, _)) = ends {
        ui.label(
            RichText::new(low)
                .font(theme::regular(HINT_SIZE))
                .color(pal.weak),
        );
    }
    if let Some(v) = changed {
        out.push(Action::Change {
            key: r.key,
            value: Value::Num(v),
            urgent: false,
        });
    }
    if released {
        out.push(Action::WriteNow);
    }
}
