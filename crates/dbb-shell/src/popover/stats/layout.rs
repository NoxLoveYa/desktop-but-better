//! The boxes of the stats popover: a title row, then a block per available value (the name and the reading, the adapter's
//! name under the GPU, the graph), a separator and the "Task Manager…" row.

use super::super::{pin_box, IRect};
use super::{px, style, GRAPH_H, SECTION_GAP, SECTION_HEAD_H, SUB_H, WIDTH};

/// A value the popover can show, in the order it is drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Section {
    Cpu,
    Memory,
    Gpu,
    Temperature,
    Network,
}

impl Section {
    pub const ALL: [Section; 5] = [
        Section::Cpu,
        Section::Memory,
        Section::Gpu,
        Section::Temperature,
        Section::Network,
    ];

    /// Its place in [`Section::ALL`], which numbers its slots of the window's content model.
    pub fn index(self) -> usize {
        self as usize
    }

    pub fn name(self) -> &'static str {
        match self {
            Section::Cpu => "CPU",
            Section::Memory => "Memory",
            Section::Gpu => "GPU",
            Section::Temperature => "GPU temperature",
            Section::Network => "Network",
        }
    }

    /// The widest reading it can show: the popover's width is made for it, so a tick never resizes the popover.
    pub fn widest(self) -> &'static str {
        match self {
            Section::Cpu | Section::Gpu => "100 %",
            Section::Memory => "999.9 of 999.9 GB · 100 %",
            Section::Temperature => "212 °F",
            Section::Network => "↓ 999 MB/s  ↑ 999 MB/s",
        }
    }
}

/// One block's boxes, in glass pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SectionBox {
    pub section: Section,
    /// The name on the left and the reading on the right.
    pub head: IRect,
    /// The dimmed line under the head (the GPU's adapter); `None` when the block has none.
    pub sub: Option<IRect>,
    pub graph: IRect,
}

/// Where everything is, in glass pixels.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Layout {
    pub w: i32,
    pub h: i32,
    pub title: IRect,
    pub sections: Vec<SectionBox>,
    pub separator: IRect,
    /// The "Task Manager…" row, the one control.
    pub task: IRect,
    /// The pin button, at the right end of the title row.
    pub pin: IRect,
}

impl Layout {
    /// `blocks`: each block's section and whether it has a line under its head; `text_w`: the widest name and reading side
    /// by side (the popover is as wide as that needs, at least [`WIDTH`]).
    pub fn new(dpi: u32, blocks: &[(Section, bool)], text_w: i32) -> Self {
        let (pad, inset) = (px(style::PAD, dpi), px(style::ROW_PAD_X, dpi));
        let needed = 2 * (pad + inset) + text_w + px(style::HINT_GAP, dpi);
        let w = px(WIDTH, dpi).max(needed);
        let mut y = pad;
        let mut next = |h: i32| {
            let r = IRect {
                x: pad,
                y,
                w: w - 2 * pad,
                h,
            };
            y += h;
            r
        };
        let title = next(px(style::ROW_H, dpi));
        let sections = blocks
            .iter()
            .map(|&(section, has_sub)| {
                let head = next(px(SECTION_HEAD_H, dpi));
                let sub = has_sub.then(|| next(px(SUB_H, dpi)));
                let row = next(px(GRAPH_H, dpi));
                next(px(SECTION_GAP, dpi));
                SectionBox {
                    section,
                    head,
                    sub,
                    graph: IRect {
                        x: row.x + inset,
                        w: row.w - 2 * inset,
                        ..row
                    },
                }
            })
            .collect();
        let separator = next(px(style::SEPARATOR_H, dpi));
        let task = next(px(style::ROW_H, dpi));
        Self {
            w,
            h: y + pad,
            title,
            sections,
            separator,
            task,
            pin: pin_box(title, dpi),
        }
    }

    /// Whether a point of the glass is on the one control, the Task Manager row.
    pub fn on_task(&self, x: i32, y: i32) -> bool {
        self.task.contains(x, y)
    }
}
