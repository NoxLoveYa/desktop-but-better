use super::*;

#[test]
fn an_icon_menu_opens_above_the_icon_top_and_the_empty_dock_menu_at_the_cursor() {
    let at = Anchor { x: 400, y: 1300 };
    let item = Request::Item {
        app: None,
        pinned: true,
        name: "Notes".into(),
        target: None,
        anchor: at,
    };
    assert_eq!(
        popup_anchor(&item),
        popup::Anchor::Above(Rect {
            left: 400,
            top: 1300,
            right: 401,
            bottom: 1301
        })
    );
    assert_eq!(
        popup_anchor(&Request::Empty { anchor: at }),
        popup::Anchor::Point { x: 400, y: 1300 }
    );
}
