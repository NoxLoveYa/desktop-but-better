//! Cards, rows and the controls of a row: the pieces every page is made of.

use dbb_config::Settings;
use dbb_settings::rows::{get, is_enabled, ChoiceOpt, Control, Row, Value};
use egui::{
    Align, Color32, CornerRadius, CursorIcon, FontId, Frame, Layout, Margin, Rect, RichText, Sense, Slider, Stroke, StrokeKind, Ui,
    UiBuilder,
};

use super::theme::Palette;
use super::{Action, UiState};

/// Space between the two columns of a row.
const GAP: f32 = 16.0;
const MIN_ROW_H: f32 = 48.0;

/// A titled group of rows on a rounded translucent plate. Rows are separated by hairlines.
pub fn card(ui: &mut Ui, pal: &Palette, title: &str, add_rows: impl FnOnce(&mut Ui)) {
    if !title.is_empty() {
        ui.add_space(4.0);
        ui.label(RichText::new(title).size(12.5).color(pal.weak));
    }
    Frame::new()
        .fill(pal.card_fill)
        .stroke(Stroke::new(1.0, pal.card_stroke))
        .corner_radius(CornerRadius::same(12))
        .inner_margin(Margin::symmetric(16, 0))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 0.0;
            add_rows(ui);
        });
    ui.add_space(12.0);
}

/// The text and size of one row.
#[derive(Clone, Copy, Debug)]
pub struct RowSpec<'a> {
    pub label: &'a str,
    pub hint: &'a str,
    /// Width of the box on the right that holds the control.
    pub control_w: f32,
    /// False greys the row and its control out.
    pub enabled: bool,
}

impl<'a> RowSpec<'a> {
    pub fn new(label: &'a str, hint: &'a str, control_w: f32) -> Self {
        Self { label, hint, control_w, enabled: true }
    }

    pub fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }
}

/// One row: the label and a hint on the left, `add_control` on the right, both centred on the row. `first` rows have no
/// hairline above them.
pub fn row_frame(ui: &mut Ui, pal: &Palette, first: bool, spec: RowSpec, add_control: impl FnOnce(&mut Ui)) {
    let RowSpec { label, hint, control_w, enabled } = spec;
    let width = ui.available_width();
    let text_w = (width - control_w - GAP).max(140.0);
    let (label_color, hint_color) = if enabled { (pal.text, pal.weak) } else { (pal.weak, pal.weak.gamma_multiply(0.7)) };
    let label_galley = ui.painter().layout(label.to_owned(), FontId::proportional(15.0), label_color, text_w);
    let hint_galley = (!hint.is_empty()).then(|| ui.painter().layout(hint.to_owned(), FontId::proportional(12.5), hint_color, text_w));
    let text_h = label_galley.size().y + hint_galley.as_ref().map_or(0.0, |g| g.size().y + 2.0);
    let height = (text_h + 20.0).max(MIN_ROW_H);

    let (rect, _) = ui.allocate_exact_size(egui::vec2(width, height), Sense::hover());
    if !first {
        ui.painter().hline(rect.x_range(), rect.top(), Stroke::new(1.0, pal.divider));
    }
    let top = rect.top() + (height - text_h) / 2.0;
    ui.painter().galley(egui::pos2(rect.left(), top), label_galley.clone(), label_color);
    if let Some(g) = hint_galley {
        ui.painter().galley(egui::pos2(rect.left(), top + label_galley.size().y + 2.0), g, hint_color);
    }

    let control_rect = Rect::from_min_size(egui::pos2(rect.right() - control_w, rect.top()), egui::vec2(control_w, height));
    let mut child = ui.new_child(UiBuilder::new().max_rect(control_rect).layout(Layout::right_to_left(Align::Center)));
    child.add_enabled_ui(enabled, add_control);
}

/// The rows of one card of a page, drawn from the row table.
pub fn table_card(ui: &mut Ui, pal: &Palette, state: &mut UiState, settings: &Settings, title: &str, rows: &[&Row], out: &mut Vec<Action>) {
    card(ui, pal, title, |ui| {
        for (i, r) in rows.iter().enumerate() {
            let spec = RowSpec::new(r.label, r.hint, control_width(&r.control)).enabled(is_enabled(r, settings));
            row_frame(ui, pal, i == 0, spec, |ui| control(ui, pal, state, settings, r, out));
        }
    });
}

fn control_width(c: &Control) -> f32 {
    match c {
        Control::Toggle => 46.0,
        Control::Slider { ends: Some(_), .. } => 380.0,
        Control::Slider { .. } => 300.0,
        Control::Choice(_) => 210.0,
        Control::Text { .. } => 330.0,
    }
}

fn control(ui: &mut Ui, pal: &Palette, state: &mut UiState, settings: &Settings, r: &Row, out: &mut Vec<Action>) {
    let Some(now) = get(settings, r.key) else { return };
    match (&r.control, now) {
        (Control::Toggle, Value::Bool(on)) => {
            let mut v = on;
            if toggle(ui, pal, r.key, &mut v).changed() {
                out.push(Action::Change { key: r.key, value: Value::Bool(v), urgent: true });
            }
        }
        (Control::Slider { num, integer, unit, decimals, ends }, Value::Num(n)) => {
            slider(ui, pal, r, num.min..=num.max, *integer, unit, *decimals, *ends, n, out);
        }
        (Control::Choice(opts), Value::Name(name)) => choice(ui, r.key, opts, &name, out),
        (Control::Text { presets }, Value::Name(text)) => clock_text(ui, state, r.key, presets, &text, out),
        _ => {}
    }
}

/// A switch: a pill with a knob that slides.
fn toggle(ui: &mut Ui, pal: &Palette, key: &str, on: &mut bool) -> egui::Response {
    let size = egui::vec2(42.0, 24.0);
    let (rect, mut response) = ui.allocate_exact_size(size, Sense::click());
    if response.clicked() {
        *on = !*on;
        response.mark_changed();
    }
    response = response.on_hover_cursor(CursorIcon::PointingHand);
    let t = ui.ctx().animate_bool_with_time(ui.scope_id().with(key), *on, 0.12);
    let enabled = ui.is_enabled();
    let off = if pal.dark { Color32::from_white_alpha(60) } else { Color32::from_black_alpha(55) };
    let mut track = lerp_color(off, pal.accent, t);
    if !enabled {
        track = track.gamma_multiply(0.5);
    }
    let p = ui.painter();
    p.rect_filled(rect, CornerRadius::same(12), track);
    let knob_x = egui::lerp((rect.left() + 12.0)..=(rect.right() - 12.0), t);
    p.circle_filled(egui::pos2(knob_x, rect.center().y), 9.5, Color32::WHITE.gamma_multiply(if enabled { 1.0 } else { 0.7 }));
    if response.has_focus() {
        p.rect_stroke(rect.expand(2.0), CornerRadius::same(14), Stroke::new(1.5, pal.accent), StrokeKind::Outside);
    }
    response
}

fn lerp_color(a: Color32, b: Color32, t: f32) -> Color32 {
    let f = |x: u8, y: u8| (f32::from(x) + (f32::from(y) - f32::from(x)) * t).round() as u8;
    Color32::from_rgba_premultiplied(f(a.r(), b.r()), f(a.g(), b.g()), f(a.b(), b.b()), f(a.a(), b.a()))
}

/// A slider with its value. egui re-rounds the number it is handed and then reports a change every frame; only a real
/// difference counts, or the window would redraw in a loop (the lesson of glass-preview's panel).
#[allow(clippy::too_many_arguments)]
fn slider(
    ui: &mut Ui,
    pal: &Palette,
    r: &Row,
    range: std::ops::RangeInclusive<f64>,
    integer: bool,
    unit: &str,
    decimals: usize,
    ends: Option<(&str, &str)>,
    now: f64,
    out: &mut Vec<Action>,
) {
    // The row is right-to-left: the first widget added is the rightmost.
    match ends {
        Some((_, high)) => ui.label(RichText::new(high).size(12.5).color(pal.weak)),
        None => ui.label(RichText::new(format!("{now:.decimals$}{unit}")).color(pal.weak).monospace().size(13.0)),
    };
    let mut v = now;
    let mut widget = Slider::new(&mut v, range).show_value(false);
    widget = if integer { widget.integer() } else { widget.step_by(10f64.powi(-(decimals as i32))) };
    let response = ui.add(widget);
    if let Some((low, _)) = ends {
        ui.label(RichText::new(low).size(12.5).color(pal.weak));
    }
    let step = if integer { 0.5 } else { 0.5 * 10f64.powi(-(decimals as i32)) };
    if response.changed() && (v - now).abs() >= step {
        out.push(Action::Change { key: r.key, value: Value::Num(v), urgent: false });
    }
}

fn choice(ui: &mut Ui, key: &'static str, opts: &[ChoiceOpt], now: &str, out: &mut Vec<Action>) {
    let current = opts.iter().find(|o| o.name == now).map_or(now, |o| o.label);
    let mut picked: &str = now;
    egui::ComboBox::from_id_salt(key).selected_text(current).width(190.0).show_ui(ui, |ui| {
        for o in opts {
            let text = match o.note {
                Some(note) => format!("{} (in {note})", o.label),
                None => o.label.to_string(),
            };
            ui.add_enabled_ui(o.note.is_none(), |ui| ui.selectable_value(&mut picked, o.name, text));
        }
    });
    if picked != now {
        out.push(Action::Change { key, value: Value::Name(picked.to_string()), urgent: true });
    }
}

/// The clock format: a list of ready-made formats and "Custom", which shows a field for a `GetTimeFormatEx` picture. The
/// field is applied on Enter or when it loses focus, not on every key (a half-typed picture would show on the bar).
fn clock_text(ui: &mut Ui, state: &mut UiState, key: &'static str, presets: &[(&'static str, &'static str)], now: &str, out: &mut Vec<Action>) {
    let preset = presets.iter().find(|(v, _)| *v == now);
    let custom = preset.is_none() || state.clock_custom;
    let shown = if custom { "Custom" } else { preset.map_or("Custom", |(_, l)| *l) };
    egui::ComboBox::from_id_salt(key).selected_text(shown).width(150.0).show_ui(ui, |ui| {
        for (value, label) in presets {
            if ui.selectable_label(!custom && now == *value, *label).clicked() {
                state.clock_custom = false;
                out.push(Action::Change { key, value: Value::Name((*value).to_string()), urgent: true });
            }
        }
        if ui.selectable_label(custom, "Custom").clicked() {
            state.clock_custom = true;
        }
    });
    if custom {
        let edit = egui::TextEdit::singleline(&mut state.clock_text).desired_width(120.0).hint_text("HH:mm");
        let response = ui.add(edit);
        if response.lost_focus() {
            let text = state.clock_text.trim().to_string();
            if !text.is_empty() && text != now {
                out.push(Action::Change { key, value: Value::Name(text), urgent: true });
            }
        }
        if !response.has_focus() && !response.lost_focus() {
            state.clock_text = now.to_string();
        }
    }
}

/// A button that reads as an action; `danger` colours it red.
pub fn action_button(ui: &mut Ui, pal: &Palette, text: &str, danger: bool) -> egui::Response {
    let color = if danger { pal.danger } else { pal.text };
    ui.add(egui::Button::new(RichText::new(text).color(color)).min_size(egui::vec2(0.0, 30.0))).on_hover_cursor(CursorIcon::PointingHand)
}

/// A plain value on the right of a row (About page).
pub fn value_text(ui: &mut Ui, pal: &Palette, text: &str) {
    ui.label(RichText::new(text).color(pal.weak));
}
