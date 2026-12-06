//! The dropdown: a pill button and a popup list in the look of our glass menus (docs/visual-design.md 3). The popup is a
//! near-black glass plate with a hairline and a soft shadow; rows are rounded pills that light up under the pointer, and
//! the current value carries a check mark. It fades in and out in 100 ms and asks for repaints only while it does.

use dbb_win::glyph::Glyph;
use egui::{
    Area, CornerRadius, CursorIcon, Key, Modifiers, Order, Rect, Sense, Stroke, StrokeKind, Ui,
};

use super::skin::{self, Role};
use super::theme::{self, Palette};
use super::{icons, shadow, POPUP_EDGE};

/// Height and corner radius of the button (the pill of every control).
const BUTTON_H: f32 = 24.0;
const BUTTON_RADIUS: u8 = 6;
/// Space between the button and the popup.
const GAP: f32 = 4.0;
const POPUP_RADIUS: u8 = 10;
const ROW_H: f32 = 28.0;
const ROW_RADIUS: u8 = 7;
/// Space between the popup's edge and its rows.
const INSET: f32 = 5.0;
/// Inside a row: left padding, the check column (glyph and space), right padding.
const ROW_PAD_L: f32 = 8.0;
const CHECK_COL: f32 = 22.0;
const ROW_PAD_R: f32 = 10.0;
const TEXT_SIZE: f32 = 13.0;
/// Seconds the popup takes to fade in or out.
const FADE: f32 = 0.1;

/// One row of the list.
#[derive(Clone, Debug)]
pub struct Item {
    pub label: String,
    /// The current value: marked with a check.
    pub selected: bool,
    /// False greys the row out and skips it for the keyboard.
    pub enabled: bool,
}

/// What the dropdown remembers between frames.
#[derive(Clone, Copy, Debug, Default)]
struct State {
    open: bool,
    /// The row the keyboard (or the last pointer move) points at.
    hot: usize,
}

/// First enabled row at or after `from` going in `step` (1 or -1) direction, wrapping round.
fn next_enabled(items: &[Item], from: usize, step: isize) -> usize {
    let n = items.len() as isize;
    let mut i = from as isize;
    for _ in 0..n {
        i = (i + step).rem_euclid(n);
        if items[i as usize].enabled {
            return i as usize;
        }
    }
    from
}

fn start_row(items: &[Item]) -> usize {
    items
        .iter()
        .position(|i| i.selected && i.enabled)
        .or_else(|| items.iter().position(|i| i.enabled))
        .unwrap_or(0)
}

/// Where the popup goes: its right edge on the button's, below it, or above it when there is no room below.
fn popup_pos(button: Rect, size: egui::Vec2, limit: Rect) -> egui::Pos2 {
    let below = button.bottom() + GAP;
    let above = button.top() - GAP - size.y;
    let y = if below + size.y <= limit.bottom() || above < limit.top() {
        below.min(limit.bottom() - size.y).max(limit.top())
    } else {
        above
    };
    let x = (button.right() - size.x)
        .max(limit.left())
        .min(limit.right() - size.x);
    egui::pos2(x, y)
}

/// The keys the list takes while it is open: down, up, enter or space, escape.
fn read_keys(ui: &mut Ui, was_open: bool) -> (bool, bool, bool, bool) {
    if was_open {
        ui.input_mut(|i| {
            (
                i.consume_key(Modifiers::NONE, Key::ArrowDown),
                i.consume_key(Modifiers::NONE, Key::ArrowUp),
                i.consume_key(Modifiers::NONE, Key::Enter)
                    | i.consume_key(Modifiers::NONE, Key::Space),
                i.consume_key(Modifiers::NONE, Key::Escape),
            )
        })
    } else {
        (false, false, false, false)
    }
}

/// The keyboard moves the hot row; enter on an enabled row picks it.
fn step_keys(items: &[Item], st: &mut State, down: bool, up: bool, enter: bool) -> Option<usize> {
    let mut picked = None;
    st.hot = st.hot.min(items.len() - 1);
    if down {
        st.hot = next_enabled(items, st.hot, 1);
    }
    if up {
        st.hot = next_enabled(items, st.hot, -1);
    }
    if enter && items[st.hot].enabled {
        picked = Some(st.hot);
    }
    picked
}

/// A click, an arrow key on the focused button or the dev switch opens (or toggles) the list.
fn step_open(
    ctx: &egui::Context,
    response: &egui::Response,
    items: &[Item],
    st: &mut State,
    was_open: bool,
    enter: bool,
    force_open: bool,
) {
    // A click on the button toggles it (a key press that picked a row must not close and reopen it).
    if response.clicked() && !enter {
        st.open = !st.open;
        if st.open {
            st.hot = start_row(items);
        }
    }
    if !was_open
        && response.has_focus()
        && ctx.input(|i| i.key_pressed(Key::ArrowDown) || i.key_pressed(Key::ArrowUp))
    {
        st.open = true;
        st.hot = start_row(items);
    }
    if force_open && !st.open {
        st.open = true;
        st.hot = start_row(items);
    }
}

/// Keeps the arrow keys and Escape for the list while it is open.
fn lock_focus(ctx: &egui::Context, response: &egui::Response) {
    // Keep the arrow keys and Escape for the list while it is open.
    response.request_focus();
    ctx.memory_mut(|m| {
        m.set_focus_lock_filter(
            response.id,
            egui::EventFilter {
                tab: false,
                horizontal_arrows: false,
                vertical_arrows: true,
                escape: true,
            },
        )
    });
}

/// The button: the pill, the current value, the chevron and the focus ring.
fn paint_button(
    ui: &mut Ui,
    pal: &Palette,
    rect: Rect,
    response: &egui::Response,
    open: bool,
    current: &str,
    enabled: bool,
) {
    let fill = if !enabled {
        pal.control.gamma_multiply(0.5)
    } else if open {
        pal.control_active
    } else if response.hovered() {
        pal.control_hover
    } else {
        pal.control
    };
    let ink = if enabled { pal.text } else { pal.weak };
    let p = ui.painter();
    p.rect_filled(rect, CornerRadius::same(BUTTON_RADIUS), fill);
    let mut job = egui::text::LayoutJob::simple_singleline(
        current.to_owned(),
        theme::regular(TEXT_SIZE),
        ink,
    );
    job.wrap.max_width = (rect.width() - 10.0 - 26.0).max(10.0);
    job.wrap.max_rows = 1;
    job.wrap.break_anywhere = true;
    job.wrap.overflow_character = Some('…');
    let galley = p.layout_job(job);
    p.galley(
        egui::pos2(rect.left() + 10.0, rect.center().y - galley.size().y / 2.0),
        galley,
        ink,
    );
    icons::paint(
        ui,
        Glyph::ChevronDown,
        egui::pos2(rect.right() - 14.0, rect.center().y),
        12.0,
        ink.gamma_multiply(0.75),
    );
    if response.has_focus() && !open {
        ui.painter().rect_stroke(
            rect.expand(2.0),
            CornerRadius::same(BUTTON_RADIUS + 2),
            Stroke::new(1.5, pal.accent),
            StrokeKind::Outside,
        );
    }
}

/// What the open list needs to paint and to read the pointer.
struct Dropdown<'a> {
    id: egui::Id,
    pal: &'a Palette,
    /// The button the list hangs from, and its widget id.
    button: Rect,
    button_id: egui::Id,
    width: f32,
    items: &'a [Item],
}

/// Where the popup is and how the pointer treats it this frame.
struct Plate {
    rect: Rect,
    size: egui::Vec2,
    moved: bool,
    live: bool,
}

impl Dropdown<'_> {
    /// The list: the plate and its rows, fading in and out. The row clicked this frame.
    fn paint(&self, ui: &mut Ui, ctx: &egui::Context, t: f32, st: &mut State) -> Option<usize> {
        let pal = self.pal;
        let galleys: Vec<_> = self
            .items
            .iter()
            .map(|it| {
                let color = if it.enabled { pal.text } else { pal.weak };
                ui.painter()
                    .layout_no_wrap(it.label.clone(), theme::regular(TEXT_SIZE), color)
            })
            .collect();
        let widest = galleys.iter().map(|g| g.size().x).fold(0.0, f32::max);
        let size = egui::vec2(
            self.width
                .max(widest + ROW_PAD_L + CHECK_COL + ROW_PAD_R + 2.0 * INSET),
            self.items.len() as f32 * ROW_H + 2.0 * INSET,
        );
        let pos = popup_pos(self.button, size, ctx.content_rect().shrink(POPUP_EDGE));
        let live = st.open;
        Area::new(self.id.with("popup"))
            .order(Order::Foreground)
            .fixed_pos(pos)
            .constrain(false)
            .interactable(live)
            .show(ctx, |ui| {
                ui.set_opacity(t);
                self.paint_popup(ui, size, live, galleys, st)
            })
            .inner
    }

    /// The plate, its rows and the press outside that closes the list.
    fn paint_popup(
        &self,
        ui: &mut Ui,
        size: egui::Vec2,
        live: bool,
        galleys: Vec<std::sync::Arc<egui::Galley>>,
        st: &mut State,
    ) -> Option<usize> {
        let pal = self.pal;
        let mut picked = None;
        // The area snaps its position to the pixel grid: paint where it really is.
        let (popup, _) = ui.allocate_exact_size(size, Sense::hover());
        let strength = if pal.dark { 0.5 } else { 0.22 };
        shadow::paint(ui.painter(), popup, f32::from(POPUP_RADIUS), 16.0, strength);
        skin::fill(
            ui,
            pal,
            popup,
            CornerRadius::same(POPUP_RADIUS),
            Role::Popup,
        );
        ui.painter().rect_stroke(
            popup,
            CornerRadius::same(POPUP_RADIUS),
            Stroke::new(1.0, pal.menu_border),
            StrokeKind::Inside,
        );
        let moved = ui.input(|i| i.pointer.delta() != egui::Vec2::ZERO);
        let plate = Plate {
            rect: popup,
            size,
            moved,
            live,
        };
        for (i, (item, galley)) in self.items.iter().zip(galleys).enumerate() {
            if let Some(row) = self.paint_row(ui, &plate, i, item, galley, st) {
                picked = Some(row);
            }
        }
        // A press outside both the list and the button closes it.
        if live {
            let outside = ui.input(|i| {
                i.pointer
                    .any_pressed()
                    .then(|| i.pointer.interact_pos())
                    .flatten()
            });
            if outside.is_some_and(|p| !popup.contains(p) && !self.button.contains(p)) {
                st.open = false;
                ui.ctx().memory_mut(|m| m.surrender_focus(self.button_id));
            }
        }
        picked
    }

    /// One row: its hit area, hover, check mark and label. `Some(i)` when it was clicked.
    fn paint_row(
        &self,
        ui: &mut Ui,
        plate: &Plate,
        i: usize,
        item: &Item,
        galley: std::sync::Arc<egui::Galley>,
        st: &mut State,
    ) -> Option<usize> {
        let pal = self.pal;
        let (popup, size, moved, live) = (plate.rect, plate.size, plate.moved, plate.live);
        let mut picked = None;
        let row = Rect::from_min_size(
            popup.min + egui::vec2(INSET, INSET + i as f32 * ROW_H),
            egui::vec2(size.x - 2.0 * INSET, ROW_H),
        );
        let sense = if live && item.enabled {
            Sense::click()
        } else {
            Sense::hover()
        };
        let r = ui.interact(row, self.id.with(("row", i)), sense);
        if live && item.enabled {
            if r.hovered() && moved {
                st.hot = i;
            }
            if r.hovered() {
                ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
            }
            if r.clicked() {
                picked = Some(i);
            }
        }
        if live && st.hot == i && item.enabled {
            ui.painter()
                .rect_filled(row, CornerRadius::same(ROW_RADIUS), pal.menu_hover);
        }
        let ink = if item.enabled { pal.text } else { pal.weak };
        if item.selected {
            icons::paint(
                ui,
                Glyph::Check,
                egui::pos2(row.left() + ROW_PAD_L + 7.0, row.center().y),
                14.0,
                ink,
            );
        }
        let text_pos = egui::pos2(
            row.left() + ROW_PAD_L + CHECK_COL,
            row.center().y - galley.size().y / 2.0,
        );
        ui.painter().galley(text_pos, galley, ink);
        picked
    }
}

/// The button and, while open, the list. Returns the index of the row picked this frame. `force_open` opens the list
/// (the `--open-dropdown` dev switch).
pub fn show(
    ui: &mut Ui,
    pal: &Palette,
    key: &str,
    width: f32,
    current: &str,
    items: &[Item],
    force_open: bool,
) -> Option<usize> {
    let id = ui.make_persistent_id(("dropdown", key));
    let ctx = ui.ctx().clone();
    let enabled = ui.is_enabled();
    let (rect, response) = ui.allocate_exact_size(egui::vec2(width, BUTTON_H), Sense::click());
    let response = if enabled {
        response.on_hover_cursor(CursorIcon::PointingHand)
    } else {
        response
    };
    let mut st: State = ctx.data(|d| d.get_temp(id)).unwrap_or_default();
    let was_open = st.open;
    let mut picked = None;

    let (down, up, enter, esc) = read_keys(ui, was_open);
    let items_ok = !items.is_empty();
    if was_open && items_ok {
        picked = step_keys(items, &mut st, down, up, enter);
    }
    if enabled && items_ok {
        step_open(&ctx, &response, items, &mut st, was_open, enter, force_open);
    }
    if st.open {
        lock_focus(&ctx, &response);
    }
    if esc || picked.is_some() {
        st.open = false;
    }

    paint_button(ui, pal, rect, &response, st.open, current, enabled);

    // The list. It is drawn while open and during the fade-out that follows.
    let t = ctx.animate_bool_with_time(id.with("fade"), st.open, FADE);
    if t > 0.0 && items_ok {
        let list = Dropdown {
            id,
            pal,
            button: rect,
            button_id: response.id,
            width,
            items,
        };
        if let Some(i) = list.paint(ui, &ctx, t, &mut st) {
            picked = Some(i);
        }
        if picked.is_some() {
            st.open = false;
            ctx.memory_mut(|m| m.surrender_focus(response.id));
        }
    }
    ctx.data_mut(|d| d.insert_temp(id, st));
    picked
}

#[cfg(test)]
mod tests;
