use super::*;

use crate::top_bar::bars::tray_state::follow_setting;

#[test]
fn the_chevrons_state_survives_until_the_file_is_read_back_and_a_file_edit_wins() {
    let mut seen = false;
    // Start: the file says collapsed.
    assert!(!follow_setting(false, &mut seen, false, false));
    // The chevron flipped it to expanded; an icon came in before the file was read back: the file still says collapsed.
    assert!(follow_setting(false, &mut seen, true, true), "not undone");
    // The write is read back.
    assert!(follow_setting(true, &mut seen, true, false));
    assert!(seen);
    // Another icon later: still expanded.
    assert!(follow_setting(true, &mut seen, true, false));
    // The user edits the file to collapsed: the file wins over the bar's state.
    assert!(!follow_setting(false, &mut seen, true, false));
    // The file says expanded at start (a saved state): the first read adopts it.
    let mut fresh = false;
    assert!(follow_setting(true, &mut fresh, false, false));
}

#[test]
fn an_echo_older_than_the_last_click_is_ignored_until_that_clicks_write_is_over() {
    // The file said expanded; two quick clicks: collapsed, then expanded again. The first write is read back while the
    // second is not written yet: the file says collapsed, the bar must stay expanded.
    let mut seen = true;
    assert!(
        follow_setting(false, &mut seen, true, true),
        "the older write's echo is not the bar's state"
    );
    assert!(seen, "and it is not remembered as seen");
    // The second write lands: the file says expanded again, the same as the bar.
    assert!(follow_setting(true, &mut seen, true, true));
    // With no write pending an edit of the file wins, as before.
    assert!(!follow_setting(false, &mut seen, true, false));
    // A click's own value read back while its write is not over (a watcher that fires between the rename and the
    // worker's last line) is adopted: it is the click's value.
    let mut seen = false;
    assert!(follow_setting(true, &mut seen, true, true));
    assert!(seen);
}

fn icon(uid: u32, tip: &str, picture: Option<u8>) -> IconView {
    IconView {
        key: IconKey::Id {
            hwnd: 0x100 + uid as isize,
            uid,
        },
        hwnd: 0x100 + uid as isize,
        uid,
        version: 4,
        callback_msg: 0x400 + uid,
        tip: tip.into(),
        show_tip: false,
        image: picture
            .map(|p| std::sync::Arc::new(crate::tray::model::Image::new(1, 1, vec![p, p, p, 255]))),
        pid: 4000 + uid,
    }
}

fn row(icons: Vec<IconView>) -> Option<TrayView> {
    Some(TrayView { icons })
}

#[test]
fn only_what_is_drawn_of_the_tray_row_is_in_the_draw_key() {
    let base = vec![
        icon(1, "one", Some(1)),
        icon(2, "two", Some(2)),
        icon(3, "three", Some(3)),
    ];
    // `open`: some bar shows the icons.
    let key = |v: &Option<TrayView>, drawn, open| draw_key(v.as_ref(), drawn, open);
    let a = row(base.clone());
    // Only the tip text changed (an app that updates it every second, a download's progress).
    let mut tips = base.clone();
    tips[0].tip = "one: 41%".into();
    tips[2].tip = "three: now".into();
    assert_eq!(
        key(&a, 3, true),
        key(&row(tips), 3, true),
        "a tip-only change draws nothing"
    );
    // A callback, a version, the tip flag are not drawn either.
    let mut other = base.clone();
    other[1].callback_msg += 1;
    other[1].version = 3;
    other[1].show_tip = true;
    assert_eq!(key(&a, 3, true), key(&row(other), 3, true));
    // A picture of a drawn icon, the order, the count and the expanded state are.
    let mut pic = base.clone();
    pic[1].image = icon(2, "two", Some(9)).image;
    assert_ne!(
        key(&a, 3, true),
        key(&row(pic.clone()), 3, true),
        "a picture of a drawn icon"
    );
    let mut order = base.clone();
    order.swap(0, 1);
    assert_ne!(key(&a, 3, true), key(&row(order), 3, true), "the order");
    assert_ne!(
        key(&a, 3, true),
        key(&row(base[..2].to_vec()), 3, true),
        "one icon fewer"
    );
    assert_ne!(
        key(&a, 3, true),
        key(&row(base.clone()), 3, false),
        "collapsed"
    );
    assert_ne!(key(&a, 3, true), key(&None, 3, true), "no row at all");
    // An icon that is not drawn (the bar is too narrow: it is in the popover) changes nothing visible; collapsed, none is.
    assert_eq!(
        key(&a, 2, true),
        key(
            &row({
                let mut hidden = pic.clone();
                hidden[1].image = base[1].image.clone();
                hidden[2].image = icon(3, "three", Some(7)).image;
                hidden
            }),
            2,
            true
        ),
        "the third icon is not drawn"
    );
    let mut quiet = base.clone();
    quiet[0].image = icon(1, "one", Some(8)).image;
    assert_eq!(
        key(&row(base), 3, false),
        key(&row(quiet), 3, false),
        "collapsed: no picture is drawn"
    );
}

#[test]
fn a_tip_only_change_takes_the_latest_list_and_draws_nothing_and_a_new_picture_draws() {
    let mut bars = TopBars::new();
    // One bar shows its icons.
    bars.states.insert("D1".into(), BarState::new(true));
    let base = vec![icon(1, "one", Some(1)), icon(2, "two", Some(2))];
    assert!(bars.take_tray(row(base.clone())), "the row appeared");
    assert!(!bars.take_tray(row(base.clone())), "the same list again");
    let mut tips = base.clone();
    tips[1].tip = "two: 90%".into();
    assert!(!bars.take_tray(row(tips)), "a tip-only change: no redraw");
    assert_eq!(
        bars.status.tray.as_ref().map(|t| t.icons[1].tip.as_str()),
        Some("two: 90%"),
        "but the gestures and tips see it"
    );
    let mut pic = base.clone();
    pic[0].image = icon(1, "one", Some(5)).image;
    assert!(bars.take_tray(row(pic)), "a new picture is drawn");
    // The only bar that showed the icons hides them: the key changed, and a list change after it draws no pictures.
    bars.states.get_mut("D1").unwrap().tray_shown = false;
    assert!(bars.take_tray(row(base.clone())), "the row closed");
    assert!(bars.take_tray(None), "the row is gone");
    assert!(!bars.take_tray(None));
}

#[test]
fn each_monitors_bar_has_its_own_tray_state_and_a_click_changes_only_that_one() {
    use dbb_config::TrayExpanded;
    const D1: &str = r"\\.\DISPLAY1";
    const D2: &str = r"\\.\DISPLAY2";
    // The file says: expanded on DISPLAY2 only. A bar made now starts with its monitor's value.
    let mut file = TrayExpanded::default();
    file.set(D2, true);
    let (mut one, mut two) = (BarState::new(file.get(D1)), BarState::new(file.get(D2)));
    assert!(!one.tray_shown && two.tray_shown);
    // A click on DISPLAY1's chevron: its bar flips, the other one does not.
    one.tray_shown = true;
    assert!(one.tray_shown && two.tray_shown);
    // The write lands (DISPLAY1 expanded as well); the file is read back: nothing differs from what the bars show.
    file.set(D1, true);
    assert!(follow_setting(
        file.get(D1),
        &mut one.tray_seen,
        one.tray_shown,
        false
    ));
    assert!(follow_setting(
        file.get(D2),
        &mut two.tray_seen,
        two.tray_shown,
        false
    ));
    assert!(one.tray_seen && two.tray_seen);
    // The user collapses DISPLAY2 in the file: only that bar follows.
    file.set(D2, false);
    assert!(follow_setting(
        file.get(D1),
        &mut one.tray_seen,
        one.tray_shown,
        false
    ));
    assert!(!follow_setting(
        file.get(D2),
        &mut two.tray_seen,
        two.tray_shown,
        false
    ));
    // The state of a monitor that has no bar yet is read from the file when its bar is made.
    assert!(
        BarState::new(file.get(D1)).tray_shown
            && !BarState::new(file.get("\\\\.\\DISPLAY3")).tray_shown
    );
}
