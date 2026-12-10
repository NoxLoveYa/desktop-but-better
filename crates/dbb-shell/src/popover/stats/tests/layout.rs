use super::*;
use crate::popover::stats::graph::SLOTS;

const ALL: [(Section, bool); 5] = [
    (Section::Cpu, false),
    (Section::Memory, false),
    (Section::Gpu, true),
    (Section::Temperature, false),
    (Section::Network, false),
];

#[test]
fn the_layout_stacks_title_blocks_separator_and_task_row() {
    let l = Layout::new(96, &ALL, 150);
    assert_eq!(l.w, WIDTH);
    assert_eq!(l.title.y, 6);
    assert_eq!(l.title.h, style::ROW_H);
    let mut y = l.title.y + l.title.h;
    for block in &l.sections {
        assert_eq!(block.head.y, y, "{:?}", block.section);
        assert_eq!(
            (block.head.h, block.head.x, block.head.w),
            (SECTION_HEAD_H, 6, 288)
        );
        y += block.head.h;
        if let Some(sub) = block.sub {
            assert_eq!((sub.y, sub.h), (y, SUB_H));
            y += sub.h;
        }
        assert_eq!((block.graph.y, block.graph.h), (y, GRAPH_H));
        y += GRAPH_H + SECTION_GAP;
    }
    assert_eq!(l.separator.y, y);
    assert_eq!(l.task.y, y + style::SEPARATOR_H);
    assert_eq!(l.h, l.task.y + l.task.h + 6);
}

#[test]
fn only_the_gpu_has_a_line_for_its_adapter() {
    let l = Layout::new(96, &ALL, 150);
    let subs: Vec<(Section, bool)> = l
        .sections
        .iter()
        .map(|b| (b.section, b.sub.is_some()))
        .collect();
    assert_eq!(subs, ALL);
    // Without the adapter's name (not read yet) the GPU block has no line.
    let bare = Layout::new(96, &[(Section::Gpu, false)], 150);
    let named = Layout::new(96, &[(Section::Gpu, true)], 150);
    assert_eq!(named.h, bare.h + SUB_H);
}

#[test]
fn a_graph_is_inset_like_the_rows_text_and_spans_the_width() {
    let l = Layout::new(96, &ALL, 150);
    for block in &l.sections {
        assert_eq!(block.graph.x, 6 + style::ROW_PAD_X);
        assert_eq!(block.graph.w, WIDTH - 2 * (6 + style::ROW_PAD_X));
    }
}

#[test]
fn a_block_that_is_left_out_takes_its_room_away() {
    let all = Layout::new(96, &ALL, 150);
    let fewer = Layout::new(96, &ALL[..2], 150);
    let block = SECTION_HEAD_H + GRAPH_H + SECTION_GAP;
    assert_eq!(all.h - fewer.h, 3 * block + SUB_H);
    assert_eq!(Layout::new(96, &[], 150).sections.len(), 0);
}

#[test]
fn a_wide_reading_widens_the_popover() {
    let wide = Layout::new(96, &ALL, 400);
    assert_eq!(
        wide.w,
        2 * (6 + style::ROW_PAD_X) + 400 + style::HINT_GAP,
        "name, gap and reading fit"
    );
    assert_eq!(Layout::new(96, &ALL, 0).w, WIDTH);
}

#[test]
fn the_scale_grows_every_size() {
    let one = Layout::new(96, &ALL, 150);
    let two = Layout::new(192, &ALL, 300);
    assert_eq!((two.w, two.h), (2 * one.w, 2 * one.h));
    for (a, b) in one.sections.iter().zip(&two.sections) {
        assert_eq!((b.graph.w, b.graph.h), (2 * a.graph.w, 2 * a.graph.h));
    }
}

#[test]
fn only_the_task_row_is_a_control() {
    let l = Layout::new(96, &ALL, 150);
    let c = |r: IRect| (r.centre()[0] as i32, r.centre()[1] as i32);
    let (x, y) = c(l.task);
    assert!(l.on_task(x, y));
    for r in [
        l.title,
        l.separator,
        l.sections[0].head,
        l.sections[0].graph,
    ] {
        let (x, y) = c(r);
        assert!(!l.on_task(x, y), "{r:?} is shown only");
    }
    assert!(!l.on_task(0, 0));
}

#[test]
fn the_pin_button_ends_the_title_row() {
    for dpi in [96, 144, 192] {
        let l = Layout::new(dpi, &ALL, 150);
        let pin = l.pin;
        assert_eq!(
            (pin.x + pin.w, pin.w),
            (l.title.x + l.title.w, px(crate::popover::PIN_BTN, dpi)),
            "flush right"
        );
        assert!(pin.y >= l.title.y && pin.y + pin.h <= l.title.y + l.title.h);
    }
}

#[test]
fn every_section_has_a_name_a_widest_reading_and_its_own_number() {
    let numbers: Vec<usize> = Section::ALL.iter().map(|s| s.index()).collect();
    assert_eq!(numbers, [0, 1, 2, 3, 4]);
    assert_eq!(Section::Temperature.name(), "GPU temperature");
    assert_eq!(Section::Memory.widest(), "999.9 of 999.9 GB · 100 %");
}

#[test]
fn the_slots_of_the_content_model_do_not_meet() {
    // Quads: plate, separator, tracks, bars of five sections with two series; the pin button's start at 900.
    const { assert!(QUAD_PLATE < QUAD_SEP && QUAD_SEP < QUAD_TRACK) };
    assert!(QUAD_TRACK + Section::ALL.len() <= QUAD_BARS);
    let last = paint::bar_slot(4, 1, SLOTS - 1);
    assert!(last < 900, "{last}");
    assert_eq!(paint::bar_slot(0, 0, 0), QUAD_BARS);
    assert_eq!(paint::bar_slot(0, 1, 0), QUAD_BARS + SLOTS);
    // Texts: the title, three per section, the task row.
    assert_eq!(TEXT_SECTION + 3 * Section::ALL.len(), TEXT_TASK);
    const { assert!(TEXT_TITLE < TEXT_SECTION) };
}
