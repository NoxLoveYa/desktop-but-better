use dbb_launcher::catalog::{Facts, Kind};
use dbb_launcher::view::Section;
use dbb_win::glyph::Glyph;

use super::list::{action_glyph, kind_name, section_title};
use super::*;
use crate::launcher::panel::testutil::{doc, facts, tile, Fixture, Rec, Spec};
use crate::popup::Event;

fn type_in(f: &mut Fixture, text: &str) {
    for c in text.chars() {
        f.panel.on_event(Event::Char(c));
    }
}

#[test]
fn the_glass_is_pinned_at_the_maximum_and_the_scheme_held_once_per_open() {
    let mut f = Fixture::new(Spec::default());
    let max = f.glass_in_window();
    let mut rec = Rec::default();
    f.paint(&mut rec);
    type_in(&mut f, "note");
    f.paint(&mut rec);
    f.paint(&mut rec);
    assert_eq!(
        rec.bounds,
        vec![Some(max)],
        "set_glass_bounds(0, Some(max)), once"
    );
    assert_eq!(rec.holds, vec![true], "hold_scheme(true), once");
    assert_eq!(rec.glass.len(), 3, "the glass is set on every paint");
}

#[test]
fn a_cold_open_pins_the_blur_once_the_first_glass_exists() {
    // The window has no piece 0 before the first `glass` call, so a pin asked for before it does nothing.
    let mut f = Fixture::new(Spec::default());
    let max = f.glass_in_window();
    let mut rec = Rec::default();
    f.paint(&mut rec);
    assert_eq!(
        rec.bounds,
        vec![Some(max)],
        "pinned on the very first paint"
    );
    assert_eq!(rec.holds, vec![true]);
    assert_eq!(rec.glass.len(), 1);
}

#[test]
fn a_new_open_pins_and_holds_again() {
    let mut rec = Rec::default();
    for _ in 0..2 {
        let mut f = Fixture::new(Spec::default());
        f.paint(&mut rec);
        f.paint(&mut rec);
    }
    assert_eq!((rec.bounds.len(), rec.holds.len()), (2, 2));
}

#[test]
fn the_glass_height_snaps_with_the_content_and_never_changes_its_place_or_width() {
    let mut f = Fixture::new(Spec::default());
    let mut rec = Rec::default();
    let empty_height = f.panel.geo.glass().height() as f32;
    f.paint(&mut rec);
    type_in(&mut f, "e");
    f.paint(&mut rec);
    let (empty, typed) = (rec.glass[0], rec.glass[1]);
    assert_eq!((empty.x, empty.y, empty.w), (typed.x, typed.y, typed.w));
    assert_ne!(empty.h, typed.h, "the height follows the content");
    // The height is the layout's, whole: no animation, in either direction.
    assert_eq!(empty.h, empty_height);
    assert_eq!(typed.h, f.panel.geo.glass().height() as f32);
}

#[test]
fn the_open_motion_grows_the_glass_about_its_top_centre_and_fades_the_content() {
    let mut f = Fixture::new(Spec {
        animate: true,
        ..Spec::default()
    });
    let mut rec = Rec::default();
    f.paint(&mut rec);
    let start = rec.glass[0];
    assert!(
        rec.quads.values().all(|q| q.opacity == 0.0),
        "faded out at the start"
    );
    f.panel.on_event(Event::Frame { now: i64::MAX });
    f.paint(&mut rec);
    let end = rec.glass[1];
    assert!(start.w < end.w && start.h < end.h);
    assert_eq!(start.y, end.y, "the top edge stays");
    assert!(
        ((start.x + start.w / 2.0) - (end.x + end.w / 2.0)).abs() < 0.01,
        "the centre stays"
    );
    assert!(rec.quads.values().all(|q| q.opacity == 1.0));
}

#[test]
fn the_empty_state_shows_the_field_the_hint_and_the_footer() {
    let mut f = Fixture::new(Spec::default());
    let mut rec = Rec::default();
    f.paint(&mut rec);
    assert!(
        rec.images.contains_key(&(I_TEXT + T_PLACEHOLDER)),
        "the placeholder"
    );
    assert!(
        rec.images.contains_key(&(I_TEXT + T_HINT)),
        "Right-click an app to pin it"
    );
    assert!(rec.quads.contains_key(&Q_CARET), "the caret");
    assert!(
        rec.images.contains_key(&(I_TEXT + T_NAME))
            && rec.images.contains_key(&(I_TEXT + T_INITIALS))
    );
    assert!(rec.quads.contains_key(&Q_START) && rec.quads.contains_key(&Q_POWER));
    assert!(!rec.quads.contains_key(&Q_DOT), "no update is pending");
    assert!(
        !rec.quads.contains_key(&Q_PLATE),
        "nothing is selected: the field"
    );
}

#[test]
fn the_power_glyph_carries_the_update_dot_only_while_updates_are_pending() {
    for pending in [false, true] {
        let mut f = Fixture::new(Spec {
            facts: Facts {
                updates_pending: pending,
                ..facts()
            },
            ..Spec::default()
        });
        let mut rec = Rec::default();
        f.paint(&mut rec);
        assert_eq!(rec.quads.contains_key(&Q_DOT), pending);
    }
}

#[test]
fn typing_shows_the_query_rows_and_headers_and_a_shorter_list_clears_the_rest() {
    let mut f = Fixture::new(Spec::default());
    let mut rec = Rec::default();
    type_in(&mut f, "e");
    f.paint(&mut rec);
    assert!(rec.images.contains_key(&(I_TEXT + T_QUERY)));
    assert!(!rec.images.contains_key(&(I_TEXT + T_PLACEHOLDER)));
    let rows = (0..MAX_ROWS)
        .filter(|k| rec.quads.contains_key(&(Q_ROW_ICON + k)))
        .count();
    assert!(rows >= 3, "Edge, Excel and Explorer: {rows}");
    assert!(
        rec.images.contains_key(&(I_TEXT + T_HEADER)),
        "a section header"
    );
    assert!(rec.quads.contains_key(&Q_PLATE), "the selected row's plate");
    // A query with a single match: the rows that are not there any more are cleared.
    type_in(&mut f, "xyzq");
    f.paint(&mut rec);
    let left = (0..MAX_ROWS)
        .filter(|k| rec.quads.contains_key(&(Q_ROW_ICON + k)))
        .count();
    assert_eq!(left, 0, "no results: no row icon is left over");
    assert!(
        rec.images.contains_key(&(I_TEXT + T_HINT)),
        "No results for ..."
    );
    assert!(
        !rec.images.contains_key(&(I_TEXT + T_ROW)),
        "the first row's title is cleared"
    );
}

#[test]
fn the_pinned_grid_shows_one_icon_and_name_per_tile_and_drops_them_for_a_query() {
    let mut f = Fixture::new(Spec {
        pins: vec![tile("a"), tile("b"), tile("c")],
        ..Spec::default()
    });
    let mut rec = Rec::default();
    f.paint(&mut rec);
    for i in 0..3 {
        assert!(rec.quads.contains_key(&(Q_TILE_ICON + i)), "tile {i}");
        assert!(rec.images.contains_key(&(I_TEXT + T_TILE + i)));
    }
    assert!(
        !rec.images.contains_key(&(I_TEXT + T_HINT)),
        "pins: no hint"
    );
    type_in(&mut f, "n");
    f.paint(&mut rec);
    assert!((0..3).all(|i| !rec.quads.contains_key(&(Q_TILE_ICON + i))));
}

#[test]
fn a_menu_replaces_the_list_and_its_items_are_drawn() {
    let mut f = Fixture::new(Spec {
        pins: vec![tile("a")],
        ..Spec::default()
    });
    let r = f.panel.on_event(Event::Key(0x28));
    assert!(r.redraw, "Down into the grid");
    f.panel.on_event(Event::Key(0x5D));
    assert!(f.panel.session.view().menu.is_some());
    let mut rec = Rec::default();
    f.paint(&mut rec);
    let items = f.panel.session.view().menu.as_ref().unwrap().items.len();
    for j in 0..items {
        assert!(rec.images.contains_key(&(I_TEXT + T_MENU + j)), "item {j}");
    }
    assert!(
        !rec.quads.contains_key(&(Q_TILE_ICON)),
        "the grid is covered"
    );
}

#[test]
fn a_menu_clears_the_hint_the_list_below_it_showed() {
    // No pins: the hint shows, and the Power item of the footer has a menu.
    let mut f = Fixture::new(Spec::default());
    let mut rec = Rec::default();
    f.paint(&mut rec);
    assert!(rec.images.contains_key(&(I_TEXT + T_HINT)));
    let r = f
        .panel
        .geo
        .footer_rect(dbb_launcher::view::FooterItem::Power);
    let (x, y) = ((r.left + r.right) / 2, (r.top + r.bottom) / 2);
    f.panel.on_event(Event::MouseDown {
        x,
        y,
        primary: false,
    });
    assert!(f.panel.session.view().menu.is_some());
    f.paint(&mut rec);
    assert!(
        !rec.images.contains_key(&(I_TEXT + T_HINT)) && !rec.quads.contains_key(&(Q_TEXT + T_HINT)),
        "the hint is not drawn under the menu"
    );
}

#[test]
fn one_glyph_in_two_sizes_has_an_image_for_each_size() {
    // The tile grid draws the window glyph at 32 px, the app rows below the top hit at 24 px: each quad shows an image
    // of its own size.
    let mut f = Fixture::new(Spec {
        pins: vec![tile("a")],
        ..Spec::default()
    });
    let mut rec = Rec::default();
    f.paint(&mut rec);
    let tile_quad = rec.quads[&Q_TILE_ICON];
    type_in(&mut f, "e");
    f.paint(&mut rec);
    let row_quad = rec.quads[&(Q_ROW_ICON + 1)];
    assert_ne!(row_quad.rect.w, tile_quad.rect.w, "two sizes");
    for quad in [tile_quad, row_quad] {
        let slot = quad.image.expect("a glyph image");
        assert_eq!(
            rec.images[&slot],
            [quad.rect.w.round() as u32; 2],
            "the image is as big as the quad"
        );
    }
    assert_ne!(tile_quad.image, row_quad.image, "two sizes, two slots");
}

thread_local! {
    static TRIED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

fn never_drawn(_: Glyph, _: u32) -> Option<glyph::GlyphImage> {
    TRIED.set(TRIED.get() + 1);
    None
}

#[test]
fn a_glyph_that_cannot_be_drawn_clears_its_quad_and_is_not_tried_on_every_frame() {
    let mut f = Fixture::new(Spec {
        pins: vec![tile("a")],
        ..Spec::default()
    });
    f.panel.set_rasterize(never_drawn);
    // A quad an earlier glyph left in the slot must not stay.
    let mut rec = Rec::default();
    rec.quads.insert(
        Q_TILE_ICON,
        white_quad(
            RectF {
                x: 0.0,
                y: 0.0,
                w: 1.0,
                h: 1.0,
            },
            0,
            0,
            1.0,
        ),
    );
    f.paint(&mut rec);
    assert!(!rec.quads.contains_key(&Q_TILE_ICON), "the quad is cleared");
    let tried = TRIED.get();
    assert!(tried >= 1, "the first frame tries");
    f.paint(&mut rec);
    f.paint(&mut rec);
    assert_eq!(TRIED.get(), tried, "no retry on the next frames");
    assert!(!rec.quads.contains_key(&Q_TILE_ICON));
}

#[test]
fn file_rows_show_the_folder_glyph_for_a_folder_and_the_file_glyph_otherwise() {
    let mut f = Fixture::new(Spec::default());
    let mut data = f.panel.applied.clone();
    data.recent = vec![
        doc("C:\\Docs\\Projects", true),
        doc("C:\\Docs\\notes.txt", false),
    ];
    crate::launcher::panel::link::baseline(f.panel.applied.clone());
    crate::launcher::panel::link::publish(data);
    f.panel.on_external();
    let mut rec = Rec::default();
    f.paint(&mut rec);
    let (folder, file) = (rec.quads[&Q_ROW_ICON], rec.quads[&(Q_ROW_ICON + 1)]);
    let size = folder.rect.w.round() as u32;
    assert!(folder.image.is_some());
    assert_eq!(folder.image, f.panel.glyph_image(Glyph::Folder, size));
    assert_eq!(file.image, f.panel.glyph_image(Glyph::File, size));
    assert_ne!(folder.image, file.image);
}

#[test]
fn a_text_that_a_keystroke_keeps_is_not_rendered_twice() {
    // The rows of "no" and of "not" share Notepad's title: the same slot, the same pixels.
    let mut f = Fixture::new(Spec::default());
    let mut rec = Rec::default();
    type_in(&mut f, "no");
    f.paint(&mut rec);
    let before = rec.images.get(&(I_TEXT + T_ROW)).copied();
    type_in(&mut f, "t");
    f.paint(&mut rec);
    assert_eq!(rec.images.get(&(I_TEXT + T_ROW)).copied(), before);
}

#[test]
fn section_titles_kind_names_and_action_glyphs() {
    assert_eq!(section_title(Section::Apps), Some("Apps"));
    assert_eq!(section_title(Section::Pinned), Some("Pinned"));
    assert_eq!(section_title(Section::Recent), Some("Recent"));
    assert_eq!(section_title(Section::TopHit), None);
    assert_eq!(section_title(Section::Calc), None);
    assert_eq!(kind_name(Kind::App), "App");
    assert_eq!(kind_name(Kind::ControlPanel), "Control Panel");
    assert_eq!(kind_name(Kind::Recent), "File");
    assert_eq!(kind_name(Kind::Place), "Place");
    assert_eq!(section_title(Section::Places), Some("Places"));
    for (key, glyph) in [
        ("act:lock", Glyph::Lock),
        ("act:sleep", Glyph::Sleep),
        ("act:signout", Glyph::SignOut),
        ("act:restart", Glyph::Restart),
        ("act:restart-anyway", Glyph::Restart),
        ("act:shutdown", Glyph::Quit),
        ("act:shutdown-anyway", Glyph::Quit),
        ("act:update-restart", Glyph::UpdateRestart),
        ("act:update-shutdown-anyway", Glyph::UpdateShutDown),
        ("act:other", Glyph::Gear),
    ] {
        assert_eq!(action_glyph(key), glyph, "{key}");
    }
}

/// The Enter hint must be a character the bundled font has: GDI draws a missing one as the empty box (U+21B5 was).
#[test]
fn the_enter_hint_is_drawn_with_a_glyph_of_the_font() {
    let style = dbb_win::text::TextStyle::regular(14);
    let ink = |text: &str| dbb_win::text::rasterize(text, style).expect("text").rgba;
    let missing = ink("\u{FFFF}");
    assert_ne!(
        ink(super::list::ENTER_HINT),
        missing,
        "the hint is the empty box"
    );
    assert_eq!(
        ink("\u{21B5}"),
        missing,
        "U+21B5 is the empty box in this font: do not use it"
    );
}
