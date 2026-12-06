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
    theme::install(&ctx, crate::Flavor::Classic);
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
