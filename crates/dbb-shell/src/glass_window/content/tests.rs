use super::*;
use dbb_win::text::{Shadow, TextStyle};

fn rect(x: f32, w: f32) -> RectF {
    RectF {
        x,
        y: 5.0,
        w,
        h: 32.0,
    }
}

fn quad(image: Option<usize>) -> QuadSpec {
    QuadSpec {
        z: 100,
        rect: rect(10.0, 20.0),
        radius: 4.0,
        fill: Fill::Solid([1.0; 4]),
        image,
        opacity: 1.0,
    }
}

#[test]
fn a_piece_changes_only_when_its_rectangle_or_radius_does() {
    let mut c = Content::default();
    assert!(
        c.set_piece(1, rect(6.0, 220.0), 16.0),
        "a new piece, past the end"
    );
    assert_eq!(c.piece_count(), 2, "piece 0 is an empty placeholder");
    assert!(!c.set_piece(1, rect(6.0, 220.0), 16.0));
    assert!(c.set_piece(1, rect(6.0, 221.0), 16.0));
    assert!(c.set_piece(1, rect(6.0, 221.0), 15.0));
    assert!(c.truncate_pieces(1));
    assert!(!c.truncate_pieces(5));
}

#[test]
fn piece_bounds_survive_a_rectangle_change() {
    let mut c = Content::default();
    c.set_piece(0, rect(10.0, 100.0), 16.0);
    assert!(c.set_piece_bounds(0, Some(rect(0.0, 160.0))));
    assert!(!c.set_piece_bounds(0, Some(rect(0.0, 160.0))));
    c.set_piece(0, rect(10.0, 120.0), 16.0);
    assert_eq!(c.pieces[0].bounds, Some(rect(0.0, 160.0)));
    assert!(!c.set_piece_bounds(3, None), "no such piece");
}

#[test]
fn an_image_is_uploaded_again_only_when_its_pixels_change() {
    let mut c = Content::default();
    let a = vec![255u8; 4 * 4 * 4];
    assert_eq!(c.set_image(0, &a, 4, 4, Alpha::Straight), Ok(true));
    let v = c.images[&Slot::User(0)].version;
    assert_eq!(c.set_image(0, &a, 4, 4, Alpha::Straight), Ok(false));
    assert_eq!(c.images[&Slot::User(0)].version, v);
    let b = vec![0u8; 4 * 4 * 4];
    assert_eq!(c.set_image(0, &b, 4, 4, Alpha::Straight), Ok(true));
    assert!(c.images[&Slot::User(0)].version > v);
    assert!(c.clear_image(0) && !c.clear_image(0));
}

#[test]
fn a_wrong_sized_image_is_refused_and_the_old_one_stays() {
    let mut c = Content::default();
    let a = vec![9u8; 2 * 2 * 4];
    c.set_image(0, &a, 2, 2, Alpha::Straight).unwrap();
    assert!(c.set_image(0, &[0; 15], 2, 2, Alpha::Straight).is_err());
    assert!(c.set_image(0, &[], 0, 0, Alpha::Straight).is_err());
    assert_eq!(c.images[&Slot::User(0)].rgba, a);
}

#[test]
fn a_quad_changes_only_when_its_values_do() {
    let mut c = Content::default();
    assert!(c.set_quad(3, quad(Some(1))));
    assert!(!c.set_quad(3, quad(Some(1))));
    assert!(c.set_quad(
        3,
        QuadSpec {
            opacity: 0.5,
            ..quad(Some(1))
        }
    ));
    assert_eq!(c.quads[&Slot::User(3)].image, Some(Slot::User(1)));
    assert!(c.clear_quad(3) && !c.clear_quad(3));
}

/// GDI is there on every Windows machine that builds this; the line is drawn once, then only moved.
#[test]
fn text_is_rasterised_once_and_then_only_moved() {
    let mut c = Content::default();
    let t = |x: f32, colour: [f32; 4]| TextSpec {
        text: "Fri 4 Dec 21:42",
        style: TextStyle::regular(13),
        origin: [x, 8.0],
        colour,
        z: 120,
        opacity: 1.0,
        shadow_colour: [0.0, 0.0, 0.0, 0.4],
    };
    assert_eq!(c.set_text(0, &t(10.0, [1.0; 4])), Ok(true));
    let v = c.images[&Slot::Text(0)].version;
    let q = c.quads[&Slot::Text(0)];
    assert_eq!((q.rect.x, q.z, q.image), (10.0, 120, Some(Slot::Text(0))));
    assert!(q.rect.w > 20.0 && q.rect.h > 5.0);
    // Same text and style at another place and colour: the quad moves, the image stays.
    assert_eq!(c.set_text(0, &t(30.0, [0.5; 4])), Ok(true));
    assert_eq!(c.images[&Slot::Text(0)].version, v);
    assert_eq!(c.quads[&Slot::Text(0)].rect.x, 30.0);
    assert_eq!(c.set_text(0, &t(30.0, [0.5; 4])), Ok(false));
    // Other text: a new image.
    let other = TextSpec {
        text: "Mon 7 Dec 09:05",
        ..t(30.0, [0.5; 4])
    };
    assert_eq!(c.set_text(0, &other), Ok(true));
    assert!(c.images[&Slot::Text(0)].version > v);
    // An empty line clears the slot.
    assert!(c.set_text(0, &TextSpec { text: "", ..other }).is_err());
    assert!(!c.images.contains_key(&Slot::Text(0)) && !c.quads.contains_key(&Slot::Text(0)));
}

#[test]
fn a_text_shadow_is_a_second_image_and_a_quad_just_below() {
    let mut c = Content::default();
    let style = TextStyle::semibold(12).with_shadow(Shadow {
        offset: [0, 1],
        blur: 2,
    });
    let spec = TextSpec {
        text: "Finder",
        style,
        origin: [20.0, 10.0],
        colour: [1.0; 4],
        z: 130,
        opacity: 1.0,
        shadow_colour: [0.0, 0.0, 0.0, 0.5],
    };
    assert_eq!(c.set_text(2, &spec), Ok(true));
    let shadow = c.quads[&Slot::TextShadow(2)];
    assert_eq!(
        (shadow.z, shadow.image, shadow.fill),
        (
            129,
            Some(Slot::TextShadow(2)),
            Fill::Solid([0.0, 0.0, 0.0, 0.5])
        )
    );
    // The blurred shadow reaches past the text image on the left.
    assert!(shadow.rect.x < 20.0);
    // Without a shadow in the style the shadow parts go.
    let plain = TextSpec {
        style: TextStyle::semibold(12),
        ..spec
    };
    assert_eq!(c.set_text(2, &plain), Ok(true));
    assert!(
        !c.quads.contains_key(&Slot::TextShadow(2)) && !c.images.contains_key(&Slot::TextShadow(2))
    );
    assert!(c.clear_text(2) && !c.clear_text(2));
}
