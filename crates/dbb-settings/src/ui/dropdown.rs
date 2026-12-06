//! The dropdown: a pill button and a popup list in the look of our glass menus (docs/visual-design.md 3). The popup is a
//! near-black glass plate with a hairline and a soft shadow; rows are rounded pills that light up under the pointer, and
//! the current value carries a check mark. It fades in and out in 100 ms and asks for repaints only while it does.

use dbb_win::glyph::Glyph;
use egui::{
    Area, CornerRadius, CursorIcon, Key, Modifiers, Order, Rect, Sense, Stroke, StrokeKind, Ui,
};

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

    let (down, up, enter, esc) = if was_open {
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
    };
    let items_ok = !items.is_empty();
    if was_open && items_ok {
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
    }
    if enabled && items_ok {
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
    if st.open {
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
    if esc || picked.is_some() {
        st.open = false;
    }

    // The button.
    let fill = if !enabled {
        pal.control.gamma_multiply(0.5)
    } else if st.open {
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
    if response.has_focus() && !st.open {
        ui.painter().rect_stroke(
            rect.expand(2.0),
            CornerRadius::same(BUTTON_RADIUS + 2),
            Stroke::new(1.5, pal.accent),
            StrokeKind::Outside,
        );
    }

    // The list. It is drawn while open and during the fade-out that follows.
    let t = ctx.animate_bool_with_time(id.with("fade"), st.open, FADE);
    if t > 0.0 && items_ok {
        let galleys: Vec<_> = items
            .iter()
            .map(|it| {
                let color = if it.enabled { pal.text } else { pal.weak };
                ui.painter()
                    .layout_no_wrap(it.label.clone(), theme::regular(TEXT_SIZE), color)
            })
            .collect();
        let widest = galleys.iter().map(|g| g.size().x).fold(0.0, f32::max);
        let size = egui::vec2(
            width.max(widest + ROW_PAD_L + CHECK_COL + ROW_PAD_R + 2.0 * INSET),
            items.len() as f32 * ROW_H + 2.0 * INSET,
        );
        let pos = popup_pos(rect, size, ctx.content_rect().shrink(POPUP_EDGE));
        let live = st.open;
        Area::new(id.with("popup"))
            .order(Order::Foreground)
            .fixed_pos(pos)
            .constrain(false)
            .interactable(live)
            .show(&ctx, |ui| {
                ui.set_opacity(t);
                // The area snaps its position to the pixel grid: paint where it really is.
                let (popup, _) = ui.allocate_exact_size(size, Sense::hover());
                let strength = if pal.dark { 0.5 } else { 0.22 };
                shadow::paint(ui.painter(), popup, f32::from(POPUP_RADIUS), 16.0, strength);
                ui.painter()
                    .rect_filled(popup, CornerRadius::same(POPUP_RADIUS), pal.menu_fill);
                ui.painter().rect_stroke(
                    popup,
                    CornerRadius::same(POPUP_RADIUS),
                    Stroke::new(1.0, pal.menu_border),
                    StrokeKind::Inside,
                );
                let moved = ui.input(|i| i.pointer.delta() != egui::Vec2::ZERO);
                for (i, (item, galley)) in items.iter().zip(galleys).enumerate() {
                    let row = Rect::from_min_size(
                        popup.min + egui::vec2(INSET, INSET + i as f32 * ROW_H),
                        egui::vec2(size.x - 2.0 * INSET, ROW_H),
                    );
                    let sense = if live && item.enabled {
                        Sense::click()
                    } else {
                        Sense::hover()
                    };
                    let r = ui.interact(row, id.with(("row", i)), sense);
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
                        ui.painter().rect_filled(
                            row,
                            CornerRadius::same(ROW_RADIUS),
                            pal.menu_hover,
                        );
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
                }
                // A press outside both the list and the button closes it.
                if live {
                    let outside = ui.input(|i| {
                        i.pointer
                            .any_pressed()
                            .then(|| i.pointer.interact_pos())
                            .flatten()
                    });
                    if outside.is_some_and(|p| !popup.contains(p) && !rect.contains(p)) {
                        st.open = false;
                        ui.ctx().memory_mut(|m| m.surrender_focus(response.id));
                    }
                }
            });
        if picked.is_some() {
            st.open = false;
            ctx.memory_mut(|m| m.surrender_focus(response.id));
        }
    }
    ctx.data_mut(|d| d.insert_temp(id, st));
    picked
}

#[cfg(test)]
mod tests {
    use super::*;

    fn items(spec: &[(bool, bool)]) -> Vec<Item> {
        spec.iter()
            .enumerate()
            .map(|(i, (selected, enabled))| Item {
                label: format!("row {i}"),
                selected: *selected,
                enabled: *enabled,
            })
            .collect()
    }

    #[test]
    fn the_keyboard_skips_disabled_rows_and_wraps() {
        let list = items(&[(false, true), (false, false), (true, true)]);
        assert_eq!(next_enabled(&list, 0, 1), 2);
        assert_eq!(next_enabled(&list, 2, 1), 0);
        assert_eq!(next_enabled(&list, 0, -1), 2);
        assert_eq!(start_row(&list), 2);
        assert_eq!(start_row(&items(&[(false, false), (false, true)])), 1);
    }

    #[test]
    fn the_popup_opens_below_with_its_right_edge_on_the_button_and_flips_up_without_room() {
        let limit = Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(800.0, 600.0));
        let size = egui::vec2(180.0, 100.0);
        let button = Rect::from_min_size(egui::pos2(500.0, 100.0), egui::vec2(146.0, BUTTON_H));
        let p = popup_pos(button, size, limit);
        assert_eq!((p.x + size.x, p.y), (button.right(), button.bottom() + GAP));
        let low = Rect::from_min_size(egui::pos2(500.0, 560.0), egui::vec2(146.0, BUTTON_H));
        let p = popup_pos(low, size, limit);
        assert_eq!(p.y + size.y, low.top() - GAP);
    }

    /// Frames of an open list: it asks for repaints only while it fades, and a closed one draws nothing extra.
    #[test]
    fn an_open_list_settles_and_a_forced_open_one_picks_with_the_keyboard() {
        let ctx = egui::Context::default();
        theme::install(&ctx);
        let pal = theme::palette(true);
        let list = items(&[(true, true), (false, true), (false, true)]);
        let frame = |t: f64, force: bool, keys: Vec<egui::Event>| {
            let raw = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(600.0, 400.0),
                )),
                time: Some(t),
                events: keys,
                ..Default::default()
            };
            let mut picked = None;
            let mut out = ctx.run_ui(raw, |ui| {
                picked = show(ui, &pal, "k", 140.0, "row 0", &list, force);
            });
            out.textures_delta.clear();
            let delay = out
                .viewport_output
                .get(&egui::ViewportId::ROOT)
                .map_or(std::time::Duration::MAX, |v| v.repaint_delay);
            (picked, delay)
        };
        let key = |k: Key| egui::Event::Key {
            key: k,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
        };
        frame(0.0, true, vec![]);
        for i in 1..6 {
            frame(f64::from(i) * 0.1, false, vec![]);
        }
        let (picked, delay) = frame(1.0, false, vec![]);
        assert!(
            picked.is_none() && !delay.is_zero(),
            "an idle open list must not repaint at once"
        );
        assert_eq!(frame(1.1, false, vec![key(Key::ArrowDown)]).0, None);
        assert_eq!(frame(1.2, false, vec![key(Key::Enter)]).0, Some(1));
        let (picked, _) = frame(1.3, false, vec![key(Key::Enter)]);
        assert_eq!(picked, None, "a closed list ignores Enter without focus");
    }
}
