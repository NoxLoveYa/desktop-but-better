use super::super::devices::RowKind;
use super::super::keys::{next_focus, step_in_group};
use super::super::layout::*;
use super::super::slider::*;
use super::*;

const W: Widths = Widths {
    percent: 30,
    current: 100,
    list: 100,
    action: 90,
};

fn shape(list: &[RowKind], apps: Option<usize>, mixer: bool) -> Shape {
    Shape {
        expandable: true,
        list: list.to_vec(),
        apps: apps.map(|n| vec![false; n]),
        mixer,
    }
}

fn four_apps() -> Layout {
    Layout::new(96, W, &shape(&[], Some(4), true))
}

#[test]
fn four_apps_folded_is_the_height_of_the_spec() {
    let l = four_apps();
    // 6 + 44 + 11 + 32 + 11 + 26 + 4 x 32 + 11 + 28 + 28 + 6
    assert_eq!(l.h, 331);
    assert_eq!(l.w, MIN_W);
}

#[test]
fn the_list_apps_and_tags_add_their_own_heights() {
    let six = [RowKind::Device; 6];
    assert_eq!(
        Layout::new(96, W, &shape(&six, Some(4), true)).h,
        331 + 6 * 28
    );
    let mut s = shape(&[], Some(4), true);
    s.apps = Some(vec![false, true, false, true]);
    assert_eq!(
        Layout::new(96, W, &s).h,
        331 + 2 * 12,
        "a tag line is 12 high"
    );
    let l = Layout::new(96, W, &s);
    assert_eq!(l.apps[1].row.h, 44);
    assert_eq!(l.apps[0].row.h, 32);
    // No Apps section: no header, no mixer link, one separator less.
    let off = Layout::new(96, W, &shape(&[], None, false));
    assert_eq!(off.h, 6 + 44 + 11 + 32 + 11 + 28 + 6);
    assert!(off.apps_header.is_none() && off.mixer.is_none() && off.apps.is_empty());
    assert_eq!(off.separators.len(), 2);
    assert_eq!(off.apps_section, IRect::default());
    // No app plays: one dimmed row of the row height.
    let none = Layout::new(96, W, &shape(&[], Some(0), true));
    assert_eq!(none.apps_empty.map(|r| r.h), Some(28));
    assert_eq!(none.h, 6 + 44 + 11 + 32 + 11 + 26 + 28 + 11 + 28 + 28 + 6);
}

#[test]
fn the_largest_popover_is_about_700() {
    let list = [
        RowKind::Message,
        RowKind::Device,
        RowKind::Device,
        RowKind::Device,
        RowKind::Device,
        RowKind::Device,
        RowKind::Device,
        RowKind::HiddenToggle,
    ];
    let mut s = shape(&list, Some(8), true);
    s.apps = Some(vec![true, true, false, false, false, false, false, false]);
    let h = Layout::new(96, W, &s).h;
    assert!((650..=720).contains(&h), "{h}");
}

#[test]
fn the_sections_stack_inside_the_padding_without_a_gap() {
    let list = [RowKind::Device, RowKind::HiddenToggle];
    let l = Layout::new(96, W, &shape(&list, Some(2), true));
    let rows = [
        l.separators[0],
        l.current,
        l.list[0].row,
        l.list[1].row,
        l.separators[1],
        l.apps_header.unwrap(),
        l.apps[0].row,
        l.apps[1].row,
        l.separators[2],
        l.mixer.unwrap(),
        l.settings,
    ];
    assert_eq!(rows[0].y, 6 + SLIDER_ROW_H);
    for pair in rows.windows(2) {
        assert_eq!(pair[0].y + pair[0].h, pair[1].y, "no gap, no overlap");
    }
    assert!(rows.iter().all(|r| r.x == 6 && r.w == l.w - 12));
    assert_eq!(l.h, l.settings.y + l.settings.h + 6);
    assert_eq!(l.current.h, CURRENT_H);
    assert_eq!(
        l.apps_section,
        IRect {
            x: 6,
            y: l.apps_header.unwrap().y,
            w: l.w - 12,
            h: l.separators[2].y - l.apps_header.unwrap().y
        }
    );
}

#[test]
fn the_slider_row_runs_mute_then_track_then_percent_then_pin() {
    let l = four_apps();
    assert!(l.mute.x + l.mute.w < l.band.x);
    assert!(l.band.x + l.band.w < l.percent.x);
    assert_eq!(
        l.percent.x + l.percent.w + super::super::super::PIN_GAP,
        l.pin.x,
        "the level, then the pin button"
    );
    assert_eq!(l.pin.x + l.pin.w, l.w - 6, "flush right in the slider row");
    // The thumb overhangs the track by half its width on each side, inside the band.
    assert_eq!(l.track.x, l.band.x + THUMB / 2);
    assert_eq!(l.track.x + l.track.w, l.band.x + l.band.w - THUMB / 2);
    assert_eq!(
        l.mute.y + l.mute.h / 2,
        l.band.y + l.band.h / 2,
        "centred on the row"
    );
    // The pin answers to no control: its hit test is the wrapper's alone.
    let [x, y] = l.pin.centre();
    assert_eq!(l.target_at(x as i32, y as i32), None);
}

#[test]
fn the_current_row_has_its_glyph_at_the_left_and_the_chevron_at_the_right() {
    let l = four_apps();
    let c = l.current;
    assert_eq!(l.current_glyph.x, c.x + style::ROW_PAD_X);
    assert_eq!(
        (l.current_glyph.w, l.current_glyph.h),
        (style::ICON, style::ICON)
    );
    assert_eq!(l.chevron.x + l.chevron.w, c.x + c.w - style::ROW_PAD_X);
    assert_eq!(l.chevron.w, 24);
    assert_eq!(l.current_glyph.y + l.current_glyph.h / 2, c.y + c.h / 2);
}

#[test]
fn a_device_row_is_indented_and_has_its_button_at_the_right_end() {
    let l = Layout::new(96, W, &shape(&[RowKind::Device], Some(0), true));
    let b = &l.list[0];
    assert_eq!(
        b.glyph.x,
        b.row.x + style::ROW_PAD_X + 12,
        "12 more than the current row"
    );
    assert_eq!((b.button.w, b.button.h), (20, 20));
    assert!(b.button.x + b.button.w <= b.row.x + b.row.w);
    assert_eq!(b.button.y + 10, b.row.y + b.row.h / 2);
}

#[test]
fn an_app_row_has_the_plate_the_name_the_track_and_the_percent_in_a_line() {
    let mut s = shape(&[], Some(2), true);
    s.apps = Some(vec![false, true]);
    let l = Layout::new(96, W, &s);
    for a in &l.apps {
        assert_eq!((a.plate.w, a.plate.h), (28, 28));
        assert!(a.plate.x >= a.row.x);
        assert_eq!(a.name.w, 96);
        assert!(a.plate.x + a.plate.w < a.name.x);
        assert!(a.name.x + a.name.w < a.band.x);
        assert!(a.band.x + a.band.w < a.percent.x);
        assert!(a.band.w >= 100, "the track is at least 100 wide");
        assert_eq!(
            a.percent.x + a.percent.w,
            a.row.x + a.row.w - style::ROW_PAD_X
        );
        assert_eq!(a.track.x, a.band.x + APP_THUMB / 2);
        assert_eq!(a.band.h, 32, "the first line only");
    }
    assert!(l.apps[0].tag.is_none());
    let tag = l.apps[1].tag.unwrap();
    assert_eq!(tag.h, 12);
    assert!(tag.y >= l.apps[1].row.y + 30 && tag.y + tag.h <= l.apps[1].row.y + l.apps[1].row.h);
}

#[test]
fn the_popover_is_320_wide_and_grows_for_long_names_up_to_380() {
    assert_eq!(four_apps().w, 320);
    let wide = |current, list| {
        let w = Widths { current, list, ..W };
        Layout::new(96, w, &shape(&[RowKind::Device], Some(1), true)).w
    };
    assert_eq!(
        wide(250, 10),
        2 * (6 + style::ROW_PAD_X) + style::ICON + style::ICON_GAP + 250 + 8 + 24
    );
    assert_eq!(
        wide(10, 250),
        2 * (6 + style::ROW_PAD_X) + 12 + style::ICON + style::ICON_GAP + 250 + 8 + 24
    );
    assert_eq!(wide(5000, 10), MAX_W);
    assert_eq!(wide(10, 5000), MAX_W);
    // At least the width the app rows need.
    assert!(Layout::new(96, Widths { percent: 80, ..W }, &shape(&[], Some(1), true)).w >= 320);
}

#[test]
fn the_scale_grows_every_size() {
    let s = shape(&[RowKind::Device, RowKind::More], Some(3), true);
    let one = Layout::new(96, W, &s);
    let two = Layout::new(
        192,
        Widths {
            percent: 60,
            current: 200,
            list: 200,
            action: 180,
        },
        &s,
    );
    assert_eq!((two.w, two.h), (2 * one.w, 2 * one.h));
}

#[test]
fn a_point_finds_its_control() {
    let list = [RowKind::Note, RowKind::Device, RowKind::HiddenToggle];
    let l = Layout::new(96, W, &shape(&list, Some(2), true));
    let c = |r: IRect| (r.centre()[0] as i32, r.centre()[1] as i32);
    let t = |r: IRect| {
        let (x, y) = c(r);
        l.target_at(x, y)
    };
    assert_eq!(t(l.mute), Some(Target::Mute));
    assert_eq!(t(l.band), Some(Target::Track));
    assert_eq!(t(l.current), Some(Target::Current));
    assert_eq!(t(l.list[0].row), None, "the note is no control");
    assert_eq!(t(l.list[1].row), Some(Target::List(1)));
    assert_eq!(t(l.list[1].button), Some(Target::ListButton(1)));
    assert_eq!(t(l.list[2].row), Some(Target::List(2)));
    assert_eq!(
        l.target_at(l.list[2].button.x + 1, l.list[2].button.y + 1),
        Some(Target::List(2)),
        "Hidden (n) has no button"
    );
    assert_eq!(t(l.apps[0].plate), Some(Target::AppMute(0)));
    assert_eq!(t(l.apps[1].band), Some(Target::AppTrack(1)));
    assert_eq!(t(l.mixer.unwrap()), Some(Target::Mixer));
    assert_eq!(t(l.settings), Some(Target::Settings));
    // The name, the header and the separators are not controls.
    assert_eq!(t(l.apps[0].name), None);
    assert_eq!(t(l.apps_header.unwrap()), None);
    assert_eq!(t(l.separators[0]), None);
    assert_eq!(l.target_at(0, 0), None);
    // A current row that opens nothing answers nothing.
    let mut s = shape(&[], Some(0), true);
    s.expandable = false;
    let alone = Layout::new(96, W, &s);
    let (x, y) = c(alone.current);
    assert_eq!(alone.target_at(x, y), None);
}

#[test]
fn the_rect_of_a_target_is_its_plate() {
    let l = Layout::new(96, W, &shape(&[RowKind::Device], Some(1), true));
    assert_eq!(l.rect(Target::Current), l.current);
    assert_eq!(l.rect(Target::List(0)), l.list[0].row);
    assert_eq!(
        l.rect(Target::ListButton(0)),
        l.list[0].row,
        "the row lights, not the button"
    );
    assert_eq!(l.rect(Target::AppMute(0)), l.apps[0].plate);
    assert_eq!(l.rect(Target::AppTrack(0)), l.apps[0].band);
    assert_eq!(l.rect(Target::List(5)), IRect::default());
}

#[test]
fn tab_walks_the_slider_mute_the_outputs_the_apps_and_the_links() {
    let list = [
        RowKind::Message,
        RowKind::Note,
        RowKind::Device,
        RowKind::More,
    ];
    let l = Layout::new(96, W, &shape(&list, Some(2), true));
    assert_eq!(
        l.ring(),
        [
            Target::Track,
            Target::Mute,
            Target::Current,
            Target::List(0),
            Target::List(2),
            Target::List(3),
            Target::AppTrack(0),
            Target::AppTrack(1),
            Target::Mixer,
            Target::Settings,
        ]
    );
    let mut s = shape(&[], None, false);
    s.expandable = false;
    assert_eq!(
        Layout::new(96, W, &s).ring(),
        [Target::Track, Target::Mute, Target::Settings]
    );
}

#[test]
fn tab_goes_round_and_starts_again_from_a_control_that_left() {
    let ring = [Target::Track, Target::Mute, Target::Settings];
    assert_eq!(next_focus(&ring, None), Some(Target::Track));
    assert_eq!(next_focus(&ring, Some(Target::Track)), Some(Target::Mute));
    assert_eq!(
        next_focus(&ring, Some(Target::Settings)),
        Some(Target::Track)
    );
    assert_eq!(
        next_focus(&ring, Some(Target::List(4))),
        Some(Target::Track)
    );
}

#[test]
fn up_and_down_stay_in_their_group_and_stop_at_its_ends() {
    let ring = [
        Target::Track,
        Target::Mute,
        Target::Current,
        Target::List(0),
        Target::List(1),
        Target::AppTrack(0),
        Target::AppTrack(1),
        Target::Settings,
    ];
    let step = |f, down| step_in_group(&ring, Some(f), down);
    assert_eq!(step(Target::Current, true), Some(Target::List(0)));
    assert_eq!(
        step(Target::List(1), true),
        Some(Target::List(1)),
        "the end of the list"
    );
    assert_eq!(step(Target::List(0), false), Some(Target::Current));
    assert_eq!(step(Target::Current, false), Some(Target::Current));
    assert_eq!(step(Target::AppTrack(0), true), Some(Target::AppTrack(1)));
    assert_eq!(step(Target::AppTrack(1), true), Some(Target::AppTrack(1)));
    assert_eq!(step(Target::AppTrack(1), false), Some(Target::AppTrack(0)));
    assert_eq!(step(Target::Track, true), None);
    assert_eq!(step(Target::Settings, false), None);
    assert_eq!(step_in_group(&ring, None, true), None);
}

#[test]
fn the_wheel_goes_to_the_app_row_under_it_and_to_the_master_elsewhere() {
    let l = Layout::new(96, W, &shape(&[], Some(2), true));
    let (x, y) = (l.w / 2, l.apps[1].row.y + 5);
    assert_eq!(l.wheel_target(x, y), WheelTarget::App(1));
    // Over the row's tag line too (the row is its two lines).
    assert_eq!(l.wheel_target(x, l.apps[0].row.y + 1), WheelTarget::App(0));
    assert_eq!(l.wheel_target(x, l.band.y + 5), WheelTarget::Master);
    let h = l.apps_header.unwrap();
    assert_eq!(
        l.wheel_target(x, h.y + 3),
        WheelTarget::Master,
        "the header is no app"
    );
    assert_eq!(l.wheel_target(x, l.settings.y + 3), WheelTarget::Master);
    assert_eq!(l.wheel_target(-5, -5), WheelTarget::Master);
}

#[test]
fn the_slider_maps_pixels_to_whole_percent_and_clamps() {
    // A track from 100, 200 px wide.
    assert_eq!(volume_at(100, 100, 200), 0.0);
    assert_eq!(volume_at(200, 100, 200), 0.5);
    assert_eq!(volume_at(300, 100, 200), 1.0);
    assert_eq!(volume_at(-50, 100, 200), 0.0);
    assert_eq!(volume_at(9999, 100, 200), 1.0);
    assert_eq!(
        volume_at(101, 100, 200),
        0.01,
        "half a percent rounds to the nearest"
    );
    assert_eq!(volume_at(150, 100, 0), 0.0, "a track without width");
    assert_eq!(thumb_x(0, 100, 200), 100.0);
    assert_eq!(thumb_x(50, 100, 200), 200.0);
    assert_eq!(thumb_x(100, 100, 200), 300.0);
    assert_eq!(thumb_x(250, 100, 200), 300.0, "never past the end");
}

#[test]
fn the_keys_move_the_slider() {
    assert_eq!(
        (key_target(VK_RIGHT, 50), key_target(VK_UP, 50)),
        (Some(52), Some(52))
    );
    assert_eq!(
        (key_target(VK_LEFT, 50), key_target(VK_DOWN, 50)),
        (Some(48), Some(48))
    );
    assert_eq!(
        (key_target(VK_PRIOR, 50), key_target(VK_NEXT, 50)),
        (Some(60), Some(40))
    );
    assert_eq!(
        (key_target(VK_HOME, 50), key_target(VK_END, 50)),
        (Some(0), Some(100))
    );
    assert_eq!(
        (
            key_target(VK_UP, 99),
            key_target(VK_DOWN, 1),
            key_target(VK_NEXT, 4),
            key_target(VK_PRIOR, 95)
        ),
        (Some(100), Some(0), Some(0), Some(100))
    );
    assert_eq!(key_target(0x41, 50), None);
}

#[test]
fn the_thumb_grows_a_quarter_under_the_pointer() {
    assert_eq!(thumb_size(16, false), 16);
    assert_eq!(thumb_size(16, true), 20);
    assert_eq!(thumb_size(24, true), 30);
    assert!(thumb_size(1, true) >= 1);
}
