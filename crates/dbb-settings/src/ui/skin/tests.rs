use super::*;
use crate::ui::dropdown::{self, Item};
use crate::ui::theme::{self, Surface};
use crate::ui::widgets;
use crate::Flavor;
use egui::epaint::ClippedShape;

const AREA: Rect = Rect::from_min_max(egui::pos2(10.0, 20.0), egui::pos2(110.0, 90.0));

/// One frame of `add`, with the clock at `time`; the shapes it painted.
fn frame(ctx: &Context, time: f64, add: impl FnOnce(&mut Ui)) -> Vec<ClippedShape> {
    let raw = egui::RawInput {
        screen_rect: Some(Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(600.0, 400.0),
        )),
        time: Some(time),
        ..Default::default()
    };
    let mut add = Some(add);
    let mut out = ctx.run_ui(raw, |ui| {
        if let Some(add) = add.take() {
            add(ui);
        }
    });
    out.textures_delta.clear();
    out.shapes
}

fn rects(shapes: &[ClippedShape]) -> Vec<&egui::epaint::RectShape> {
    shapes
        .iter()
        .filter_map(|s| match &s.shape {
            Shape::Rect(r) => Some(r),
            _ => None,
        })
        .collect()
}

#[test]
fn classic_fill_paints_the_shape_the_old_call_did_and_records_nothing() {
    let ctx = Context::default();
    let pal = theme::palette(true);
    let radius = CornerRadius::same(10);
    let shapes = frame(&ctx, 0.0, |ui| {
        for (role, color) in [
            (Role::Body, pal.veil),
            (Role::Sidebar, pal.sidebar_fill),
            (Role::Card, pal.card_fill),
            (Role::Hero, pal.card_fill),
            (Role::Popup, pal.menu_fill),
        ] {
            fill(ui, &pal, AREA, radius, role);
            // What the call sites painted before the seam.
            ui.painter().rect_filled(AREA, radius, color);
        }
    });
    let all = rects(&shapes);
    assert_eq!(all.len(), 10);
    for pair in all.chunks(2) {
        assert_eq!(pair[0], pair[1]);
    }
    assert!(take(&ctx).is_empty());
}

#[test]
fn glass_fill_collects_the_plate_with_its_rect_and_role_and_paints_the_veil() {
    let ctx = Context::default();
    let pal = theme::palette_for(Flavor::Glass, true);
    assert_eq!(pal.surface, Surface::Glass);
    let radius = CornerRadius::same(12);
    let shapes = frame(&ctx, 0.0, |ui| {
        fill(ui, &pal, AREA, radius, Role::Sidebar);
        fill(
            ui,
            &pal,
            AREA.translate(egui::vec2(0.0, 5.0)),
            radius,
            Role::Hero,
        );
    });
    let all = rects(&shapes);
    assert_eq!(all.len(), 2);
    assert_eq!(all[0].fill, pal.sidebar_fill);
    assert_eq!(all[1].fill, pal.hero_fill);
    assert_eq!(all[0].rect, AREA);
    assert_eq!(all[0].corner_radius, radius);
    let plates = take(&ctx);
    assert_eq!(
        plates,
        vec![
            Plate {
                rect: AREA,
                radius,
                role: Role::Sidebar
            },
            Plate {
                rect: AREA.translate(egui::vec2(0.0, 5.0)),
                radius,
                role: Role::Hero
            },
        ]
    );
    assert!(take(&ctx).is_empty(), "taking empties the collector");
}

#[test]
fn a_new_frame_drops_the_plates_of_the_last_one() {
    let ctx = Context::default();
    let pal = theme::palette_for(Flavor::Glass, false);
    frame(&ctx, 0.0, |ui| {
        fill(ui, &pal, AREA, CornerRadius::same(4), Role::Card)
    });
    begin(&ctx);
    assert!(take(&ctx).is_empty());
}

/// A card has the shape egui's frame gave it before: one rect of the card's fill and radius, under its rows.
#[test]
fn a_classic_card_paints_one_rect_of_the_cards_fill_and_radius_10() {
    let ctx = Context::default();
    let pal = theme::palette(false);
    let shapes = frame(&ctx, 0.0, |ui| {
        widgets::card(ui, &pal, "", |ui| {
            ui.label("row");
        })
    });
    let found: Vec<_> = rects(&shapes)
        .into_iter()
        .filter(|r| r.fill == pal.card_fill)
        .collect();
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].corner_radius, CornerRadius::same(10));
    assert_eq!(found[0].stroke, egui::Stroke::NONE);
    // The plate is under the label.
    let at = |f: &dyn Fn(&Shape) -> bool| shapes.iter().position(|s| f(&s.shape));
    let rect_at = at(&|s| matches!(s, Shape::Rect(r) if r.fill == pal.card_fill));
    let text_at = at(&|s| matches!(s, Shape::Text(_)));
    assert!(rect_at < text_at);
    assert!(take(&ctx).is_empty());
}

#[test]
fn a_glass_card_and_a_hero_card_report_their_plates_at_radius_12() {
    let ctx = Context::default();
    let pal = theme::palette_for(Flavor::Glass, true);
    frame(&ctx, 0.0, |ui| {
        widgets::card(ui, &pal, "Title", |ui| {
            ui.label("row");
        });
        widgets::card_with(ui, &pal, "", Role::Hero, |ui| {
            ui.label("row");
        });
    });
    let plates = take(&ctx);
    let roles: Vec<_> = plates.iter().map(|p| p.role).collect();
    assert_eq!(roles, [Role::Card, Role::Hero]);
    assert!(plates.iter().all(|p| p.radius == CornerRadius::same(12)));
    assert!(plates[0].rect.bottom() <= plates[1].rect.top());
    assert!(plates[0].rect.width() > 50.0);
}

#[test]
fn an_open_dropdown_list_is_a_popup_plate_in_the_glass_look() {
    let ctx = Context::default();
    let pal = theme::palette_for(Flavor::Glass, true);
    let items = [Item {
        label: "a".into(),
        selected: true,
        enabled: true,
    }];
    let mut plates = Vec::new();
    for step in 0..3 {
        frame(&ctx, f64::from(step) * 0.5, |ui| {
            dropdown::show(ui, &pal, "k", 140.0, "a", &items, step == 0);
        });
        plates.extend(take(&ctx));
    }
    assert!(plates.iter().any(|p| p.role == Role::Popup));
    assert!(plates.iter().all(|p| p.role == Role::Popup));
}

#[test]
fn radius_picks_by_surface() {
    assert_eq!(radius(&theme::palette(true), 6, 9), CornerRadius::same(6));
    assert_eq!(
        radius(&theme::palette_for(Flavor::Glass, true), 6, 9),
        CornerRadius::same(9)
    );
}
