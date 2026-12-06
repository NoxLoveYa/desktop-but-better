//! Cards, rows and the controls of a row: the pieces every page is made of.

mod slider;

use crate::rows::{get, is_enabled, ChoiceOpt, Control, Row, Value};
use dbb_config::Settings;
use egui::{
    Align, Color32, CornerRadius, CursorIcon, Frame, Layout, Margin, Rect, RichText, Sense, Stroke,
    StrokeKind, Ui, UiBuilder,
};

use self::slider::slider;
use super::dropdown::{self, Item};
use super::skin::{self, Role};
use super::theme::{self, Palette};
use super::{Action, UiState};

/// Space between the two columns of a row.
const GAP: f32 = 16.0;
const MIN_ROW_H: f32 = 40.0;
/// Horizontal padding inside a card.
pub const CARD_PAD_X: f32 = 14.0;
/// Radius of a card (the mockup's ~10 px).
const CARD_RADIUS: u8 = 10;
/// Radius of a card plate in the glass look.
const GLASS_CARD_RADIUS: u8 = 12;
/// Radius of the dropdown pills, buttons and text fields.
const PILL_RADIUS: u8 = 6;
/// Height of a pill control.
const PILL_H: f32 = 24.0;

pub const LABEL_SIZE: f32 = 13.0;
pub const HINT_SIZE: f32 = 11.5;

/// A titled group of rows on a rounded translucent plate. Rows are separated by hairlines.
pub fn card(ui: &mut Ui, pal: &Palette, title: &str, add_rows: impl FnOnce(&mut Ui)) {
    card_with(ui, pal, title, Role::Card, add_rows);
}

/// [`card`] with the plate of `role` (a `Hero` for the preview of a pasted preset).
pub fn card_with(
    ui: &mut Ui,
    pal: &Palette,
    title: &str,
    role: Role,
    add_rows: impl FnOnce(&mut Ui),
) {
    if !title.is_empty() {
        ui.add_space(4.0);
        ui.label(
            RichText::new(title)
                .font(theme::regular(HINT_SIZE))
                .color(pal.weak),
        );
        ui.add_space(-2.0);
    }
    let slot = skin::slot(ui);
    let rect = Frame::new()
        .inner_margin(Margin::symmetric(CARD_PAD_X as i8, 0))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 0.0;
            add_rows(ui);
        })
        .response
        .rect;
    let radius = skin::radius(pal, CARD_RADIUS, GLASS_CARD_RADIUS);
    skin::fill_slot(ui, slot, pal, rect, radius, role);
    ui.add_space(14.0);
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
    /// True greys the text only; the controls stay usable (a preset file that cannot be read still has Delete).
    pub muted: bool,
}

impl<'a> RowSpec<'a> {
    pub fn new(label: &'a str, hint: &'a str, control_w: f32) -> Self {
        Self {
            label,
            hint,
            control_w,
            enabled: true,
            muted: false,
        }
    }

    pub fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }

    pub fn muted(mut self, muted: bool) -> Self {
        self.muted = muted;
        self
    }
}

/// One row: the label and a hint on the left, `add_control` on the right, both centred on the row. `first` rows have no
/// hairline above them.
pub fn row_frame(
    ui: &mut Ui,
    pal: &Palette,
    first: bool,
    spec: RowSpec,
    add_control: impl FnOnce(&mut Ui),
) {
    let RowSpec {
        label,
        hint,
        control_w,
        enabled,
        muted,
    } = spec;
    let width = ui.available_width();
    let text_w = (width - control_w - GAP).max(140.0);
    let (label_color, hint_color) = if enabled && !muted {
        (pal.text, pal.weak)
    } else {
        (pal.weak, pal.weak.gamma_multiply(0.7))
    };
    let label_galley = ui.painter().layout(
        label.to_owned(),
        theme::regular(LABEL_SIZE),
        label_color,
        text_w,
    );
    let hint_galley = (!hint.is_empty()).then(|| {
        ui.painter().layout(
            hint.to_owned(),
            theme::regular(HINT_SIZE),
            hint_color,
            text_w,
        )
    });
    let text_h = label_galley.size().y + hint_galley.as_ref().map_or(0.0, |g| g.size().y + 1.0);
    let height = (text_h + 20.0).max(MIN_ROW_H);

    let (rect, _) = ui.allocate_exact_size(egui::vec2(width, height), Sense::hover());
    if !first {
        ui.painter()
            .hline(rect.x_range(), rect.top(), Stroke::new(1.0, pal.divider));
    }
    let top = rect.top() + (height - text_h) / 2.0;
    ui.painter().galley(
        egui::pos2(rect.left(), top),
        label_galley.clone(),
        label_color,
    );
    if let Some(g) = hint_galley {
        ui.painter().galley(
            egui::pos2(rect.left(), top + label_galley.size().y + 1.0),
            g,
            hint_color,
        );
    }

    let control_rect = Rect::from_min_size(
        egui::pos2(rect.right() - control_w, rect.top()),
        egui::vec2(control_w, height),
    );
    let mut child = ui.new_child(
        UiBuilder::new()
            .max_rect(control_rect)
            .layout(Layout::right_to_left(Align::Center)),
    );
    child.add_enabled_ui(enabled, add_control);
}

/// The rows of one card of a page, drawn from the row table. `header` is drawn at the top of the card, above the first
/// row (the live preview of the Appearance page).
#[allow(clippy::too_many_arguments)]
pub fn table_card(
    ui: &mut Ui,
    pal: &Palette,
    state: &mut UiState,
    settings: &Settings,
    title: &str,
    rows: &[&Row],
    header: Option<&mut dyn FnMut(&mut Ui)>,
    out: &mut Vec<Action>,
) {
    let has_header = header.is_some();
    card(ui, pal, title, |ui| {
        if let Some(h) = header {
            h(ui);
        }
        for (i, r) in rows.iter().enumerate() {
            let spec = RowSpec::new(r.label, r.hint, control_width(&r.control))
                .enabled(is_enabled(r, settings));
            row_frame(ui, pal, i == 0 && !has_header, spec, |ui| {
                control(ui, pal, state, settings, r, out)
            });
        }
    });
}

fn control_width(c: &Control) -> f32 {
    match c {
        Control::Toggle => 34.0,
        Control::Slider { ends: Some(_), .. } => 300.0,
        Control::Slider { .. } => 180.0,
        Control::Choice(_) => 150.0,
        Control::Text { .. } => 270.0,
    }
}

fn control(
    ui: &mut Ui,
    pal: &Palette,
    state: &mut UiState,
    settings: &Settings,
    r: &Row,
    out: &mut Vec<Action>,
) {
    let Some(now) = get(settings, r.key) else {
        return;
    };
    match (&r.control, now) {
        (Control::Toggle, Value::Bool(on)) => {
            let mut v = on;
            if toggle(ui, pal, r.key, &mut v).changed() {
                out.push(Action::Change {
                    key: r.key,
                    value: Value::Bool(v),
                    urgent: true,
                });
            }
        }
        (
            Control::Slider {
                num,
                integer,
                decimals,
                ends,
                ..
            },
            Value::Num(n),
        ) => {
            slider(
                ui,
                pal,
                r,
                num.min..=num.max,
                *integer,
                *decimals,
                *ends,
                n,
                out,
            );
        }
        (Control::Choice(opts), Value::Name(name)) => {
            let force = take_dev_open(state, r.key);
            choice(ui, pal, r.key, opts, &name, force, out);
        }
        (Control::Text { presets }, Value::Name(text)) => {
            let force = take_dev_open(state, r.key);
            clock_text(ui, pal, state, r.key, presets, &text, force, out);
        }
        _ => {}
    }
}

/// The `--open-dropdown <key>` dev switch: true once, for the dropdown of that row.
fn take_dev_open(state: &mut UiState, key: &str) -> bool {
    let hit = state.dev_open.as_deref() == Some(key);
    if hit {
        state.dev_open = None;
    }
    hit
}

/// A switch: a 34 by 18 pill with a knob that slides, the accent colour when on.
fn toggle(ui: &mut Ui, pal: &Palette, key: &str, on: &mut bool) -> egui::Response {
    let size = egui::vec2(34.0, 18.0);
    let (rect, mut response) = ui.allocate_exact_size(size, Sense::click());
    if response.clicked() {
        *on = !*on;
        response.mark_changed();
    }
    response = response.on_hover_cursor(CursorIcon::PointingHand);
    let t = ui
        .ctx()
        .animate_bool_with_time(ui.scope_id().with(key), *on, 0.12);
    let enabled = ui.is_enabled();
    let mut track = theme::lerp_color(pal.toggle_off, pal.accent, t);
    if !enabled {
        track = track.gamma_multiply(0.5);
    }
    let p = ui.painter();
    p.rect_filled(rect, CornerRadius::same(9), track);
    let knob_x = egui::lerp((rect.left() + 9.0)..=(rect.right() - 9.0), t);
    p.circle_filled(
        egui::pos2(knob_x, rect.center().y),
        7.0,
        Color32::WHITE.gamma_multiply(if enabled { 1.0 } else { 0.7 }),
    );
    if response.has_focus() {
        p.rect_stroke(
            rect.expand(2.0),
            CornerRadius::same(11),
            Stroke::new(1.5, pal.accent),
            StrokeKind::Outside,
        );
    }
    response
}

/// Gives the pill look to dropdowns and buttons built inside `add`: 24 px tall, radius 6, a translucent fill.
fn pill_scope<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    ui.scope(|ui| {
        let s = ui.spacing_mut();
        s.interact_size.y = PILL_H;
        s.button_padding = egui::vec2(10.0, 3.0);
        s.icon_width = 14.0;
        s.icon_spacing = 4.0;
        add(ui)
    })
    .inner
}

fn choice(
    ui: &mut Ui,
    pal: &Palette,
    key: &'static str,
    opts: &[ChoiceOpt],
    now: &str,
    force_open: bool,
    out: &mut Vec<Action>,
) {
    let current = opts.iter().find(|o| o.name == now).map_or(now, |o| o.label);
    let items: Vec<Item> = opts
        .iter()
        .map(|o| Item {
            label: match o.note {
                Some(note) => format!("{} (in {note})", o.label),
                None => o.label.to_string(),
            },
            selected: o.name == now,
            enabled: o.note.is_none(),
        })
        .collect();
    if let Some(i) = dropdown::show(ui, pal, key, 146.0, current, &items, force_open) {
        if opts[i].name != now {
            out.push(Action::Change {
                key,
                value: Value::Name(opts[i].name.to_string()),
                urgent: true,
            });
        }
    }
}

/// The clock format: a list of ready-made formats and "Custom", which shows a field for a `GetTimeFormatEx` picture. The
/// field is applied on Enter or when it loses focus, not on every key (a half-typed picture would show on the bar).
#[allow(clippy::too_many_arguments)]
fn clock_text(
    ui: &mut Ui,
    pal: &Palette,
    state: &mut UiState,
    key: &'static str,
    presets: &[(&'static str, &'static str)],
    now: &str,
    force_open: bool,
    out: &mut Vec<Action>,
) {
    let preset = presets.iter().find(|(v, _)| *v == now);
    let custom = preset.is_none() || state.clock_custom;
    let shown = if custom {
        "Custom"
    } else {
        preset.map_or("Custom", |(_, l)| *l)
    };
    let mut items: Vec<Item> = presets
        .iter()
        .map(|(value, label)| Item {
            label: (*label).to_string(),
            selected: !custom && now == *value,
            enabled: true,
        })
        .collect();
    items.push(Item {
        label: "Custom".to_string(),
        selected: custom,
        enabled: true,
    });
    if let Some(i) = dropdown::show(ui, pal, key, 130.0, shown, &items, force_open) {
        match presets.get(i) {
            Some((value, _)) => {
                state.clock_custom = false;
                out.push(Action::Change {
                    key,
                    value: Value::Name((*value).to_string()),
                    urgent: true,
                });
            }
            None => state.clock_custom = true,
        }
    }
    if custom {
        let edit = egui::TextEdit::singleline(&mut state.clock_text)
            .desired_width(110.0)
            .hint_text("HH:mm")
            .margin(Margin::symmetric(8, 3));
        let response = ui.add(edit);
        if response.lost_focus() {
            let text = state.clock_text.trim().to_string();
            if !text.is_empty() && text != now {
                out.push(Action::Change {
                    key,
                    value: Value::Name(text),
                    urgent: true,
                });
            }
        }
        if !response.has_focus() && !response.lost_focus() {
            state.clock_text = now.to_string();
        }
    }
}

/// A pill button that reads as an action; `danger` colours it red.
pub fn action_button(ui: &mut Ui, pal: &Palette, text: &str, danger: bool) -> egui::Response {
    let color = if danger { pal.danger } else { pal.text };
    pill_scope(ui, |ui| {
        let button = egui::Button::new(RichText::new(text).color(color))
            .corner_radius(CornerRadius::same(PILL_RADIUS))
            .min_size(egui::vec2(0.0, PILL_H));
        ui.add(button).on_hover_cursor(CursorIcon::PointingHand)
    })
}

/// A plain pill button (Up, Down, Add an app).
pub fn pill_button(ui: &mut Ui, enabled: bool, text: &str) -> egui::Response {
    pill_scope(ui, |ui| {
        let button = egui::Button::new(text)
            .corner_radius(CornerRadius::same(PILL_RADIUS))
            .min_size(egui::vec2(0.0, PILL_H));
        ui.add_enabled(enabled, button)
            .on_hover_cursor(CursorIcon::PointingHand)
    })
}

/// A plain value on the right of a row (About page).
pub fn value_text(ui: &mut Ui, pal: &Palette, text: &str) {
    ui.label(RichText::new(text).color(pal.weak));
}
