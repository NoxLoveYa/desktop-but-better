use super::*;

fn r(l: i32, t: i32, rr: i32, b: i32) -> Rect {
    Rect {
        left: l,
        top: t,
        right: rr,
        bottom: b,
    }
}

#[test]
fn scale_rounds_to_the_nearest_pixel() {
    assert_eq!(scale(37, 96), 37);
    assert_eq!(scale(37, 144), 56); // 55.5
    assert_eq!(scale(37, 120), 46); // 46.25
    assert_eq!(scale(79, 192), 158);
    assert_eq!(scale(0, 144), 0);
}

#[test]
fn the_ui_scale_multiplies_the_monitor_dpi() {
    assert_eq!(ui_dpi(96, 0.75), 72);
    assert_eq!(ui_dpi(144, 0.75), 108);
    assert_eq!(ui_dpi(96, 1.0), 96);
    assert_eq!(ui_dpi(96, f32::NAN), 96);
    // The design numbers at the defaults: top bar 0.75: strip 37 -> 28; dock 0.6 (layout dpi 57.6 rounds to 58): glass 79 -> 48, icon 56 -> 34.
    let (bar, dock) = (ui_dpi(96, 0.75), ui_dpi(96, 0.6));
    assert_eq!(
        (scale(37, bar), scale(79, dock), scale(56, dock)),
        (28, 48, 34)
    );
}

#[test]
fn input_spans_cover_the_pieces_and_nothing_between_them() {
    let pieces = [
        Piece {
            rect: r(6, 5, 106, 37),
            radius: 16,
        },
        Piece {
            rect: r(200, 5, 300, 37),
            radius: 16,
        },
    ];
    let spans = input_spans(&pieces);
    let hit = |x: i32, y: i32| {
        spans
            .iter()
            .any(|s| x >= s.0 && x < s.2 && y >= s.1 && y < s.3)
    };
    assert!(hit(56, 20) && hit(250, 20));
    assert!(!hit(150, 20), "the gap between the islands takes no input");
    assert!(!hit(56, 2), "above the glass takes no input");
    assert!(!hit(6, 5), "the rounded corner is cut away");
    // Nothing outside the pieces' bounds.
    for s in &spans {
        assert!(pieces.iter().any(|p| s.0 >= p.rect.left
            && s.2 <= p.rect.right
            && s.1 >= p.rect.top
            && s.3 <= p.rect.bottom));
    }
}

#[test]
fn an_empty_piece_gives_no_spans() {
    assert!(input_spans(&[Piece {
        rect: r(5, 5, 5, 20),
        radius: 4
    }])
    .is_empty());
    assert!(input_spans(&[]).is_empty());
}
