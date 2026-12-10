//! The panel geometry and hit test, in physical pixels (§8.1).
//!
//! Design sizes (100 % DPI) are scaled by `dpi / 96` and rounded one by one, so every element has the same size at a
//! DPI whatever it is stacked with. Two rects never depend on the view: the maximum glass and the window around it
//! (§8.2.2 rule 1). The glass itself only changes height, from its top edge down.
//!
//! The glass stacks, inside its padding: the search field, the list area, the footer. The list area holds, from the top:
//! the pinned grid with its header (empty query), the result rows with a header where a section starts, and the hint
//! line. Rows scroll by whole rows from `View::first_row`; the grid and the first section header belong to row 0 and
//! scroll away with it. An open menu level replaces the list area.

mod note;

use crate::nav::{FOOTER, GRID_COLUMNS, GRID_MAX};
use crate::view::{Focus, FooterItem, Hint, Row, Section, View};

pub use note::NOTE_H;

/// Glass width, design px.
pub const GLASS_W: i32 = 680;
/// Tallest glass, design px.
pub const GLASS_MAX_H: i32 = 600;
/// Glass corner radius, design px.
pub const RADIUS: i32 = 22;
/// Padding inside the glass, design px.
pub const PAD: i32 = 12;
/// Search field height, design px.
pub const FIELD_H: i32 = 52;
/// Section header height, design px.
pub const HEADER_H: i32 = 24;
/// Top hit row height, design px.
pub const TOP_HIT_H: i32 = 52;
/// Other rows, menu items and hint lines, design px.
pub const ROW_H: i32 = 40;
/// Footer height, design px.
pub const FOOTER_H: i32 = 48;
/// Pinned tile size, design px.
pub const TILE_W: i32 = 100;
/// Pinned tile size, design px.
pub const TILE_H: i32 = 88;
/// Footer button plate, design px.
pub const PLATE: i32 = 32;
/// Transparent margin of the window around the glass on each side, design px (about 768 px wide with the glass).
pub const FILM: i32 = 44;
/// From the field's left edge to where its text starts: padding 12, magnifier 20, gap 10, design px.
pub const TEXT_INSET: i32 = 42;
/// Caret width, design px.
pub const CARET_W: i32 = 2;
/// Caret height (the 20 px text's line), design px.
pub const CARET_H: i32 = 24;

const TOP_FRACTION: (i32, i32) = (18, 100);
const WIDTH_CLAMP: (i32, i32) = (92, 100);
const HEIGHT_CLAMP: (i32, i32) = (75, 100);
const BOTTOM_MARGIN: i32 = 12;
const FOOTER_GAP: i32 = 4;

/// An integer rectangle; `right` and `bottom` are exclusive.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RectI {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl RectI {
    pub const fn new(left: i32, top: i32, right: i32, bottom: i32) -> Self {
        RectI {
            left,
            top,
            right,
            bottom,
        }
    }

    pub const fn width(&self) -> i32 {
        self.right - self.left
    }

    pub const fn height(&self) -> i32 {
        self.bottom - self.top
    }

    pub const fn contains(&self, x: i32, y: i32) -> bool {
        x >= self.left && x < self.right && y >= self.top && y < self.bottom
    }

    const fn inflate(&self, d: i32) -> RectI {
        RectI::new(self.left - d, self.top - d, self.right + d, self.bottom + d)
    }
}

/// One design size at `dpi`, rounded to the nearest pixel.
pub fn scale(design: i32, dpi: u32) -> i32 {
    ((i64::from(design) * i64::from(dpi) + 48) / 96) as i32
}

/// What one list block draws.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Block {
    Header(Section),
    Grid,
    Row(usize),
    Hint,
    Note,
    MenuItem(usize),
}

/// A block with its height and the first row that scrolls it away.
#[derive(Clone, Copy, Debug)]
struct Item {
    block: Block,
    height: i32,
    owner: usize,
}

/// The placed rectangles of one view.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Geometry {
    dpi: u32,
    window: RectI,
    glass: RectI,
    max_glass: RectI,
    field: RectI,
    headers: Vec<(Section, RectI)>,
    rows: Vec<(usize, RectI)>,
    tiles: Vec<RectI>,
    hint: Option<RectI>,
    note: Option<RectI>,
    menu: Vec<RectI>,
    footer: [RectI; 3],
}

/// What the layout reads of a view.
struct Input<'a> {
    rows: &'a [Row],
    tiles: usize,
    query_empty: bool,
    hint: Option<Hint>,
    note: Option<note::Place>,
    first_row: usize,
    menu_items: Option<usize>,
}

/// The geometry of `view` on the monitor work area `work` at `dpi`.
pub fn layout(view: &View, work: RectI, dpi: u32) -> Geometry {
    place(&input(view, view.first_row), work, dpi)
}

/// The largest useful `first_row`: the first row from which everything after it (rows and the trailing hint) fits, so
/// scrolling never leaves blank space below the last row. 0 when the whole list fits. [`layout`] clamps to it.
pub fn max_first_row(view: &View, work: RectI, dpi: u32) -> usize {
    let items = items(&input(view, 0), dpi);
    last_first(&items, view.rows.len(), list_avail(work, dpi))
}

/// The `first_row` that shows `row` whole with the least scrolling from `view.first_row`.
pub fn scroll_to(view: &View, work: RectI, dpi: u32, row: usize) -> usize {
    let max = max_first_row(view, work, dpi);
    if row >= view.rows.len() {
        return view.first_row.min(max);
    }
    let mut first = view.first_row.min(max).min(row);
    while first < row
        && !place(&input(view, first), work, dpi)
            .rows
            .iter()
            .any(|(i, _)| *i == row)
    {
        first += 1;
    }
    first
}

fn input(view: &View, first_row: usize) -> Input<'_> {
    Input {
        rows: &view.rows,
        tiles: view.tiles.len(),
        query_empty: view.query.is_empty(),
        hint: view.hint,
        note: note::place_of(view.note.as_ref()),
        first_row,
        menu_items: view.menu.as_ref().map(|m| m.items.len()),
    }
}

/// The maximum glass: centred, 18 % down, kept 12 px inside the work area. Independent of the view.
fn max_glass_rect(work: RectI, dpi: u32) -> RectI {
    let (work_w, work_h) = (work.width(), work.height());
    let width = scale(GLASS_W, dpi).min(work_w * WIDTH_CLAMP.0 / WIDTH_CLAMP.1);
    let height = scale(GLASS_MAX_H, dpi).min(work_h * HEIGHT_CLAMP.0 / HEIGHT_CLAMP.1);
    let left = work.left + (work_w - width) / 2;
    let wanted = work.top
        + (f64::from(work_h) * f64::from(TOP_FRACTION.0) / f64::from(TOP_FRACTION.1)).round()
            as i32;
    let top = wanted
        .min(work.bottom - scale(BOTTOM_MARGIN, dpi) - height)
        .max(work.top);
    RectI::new(left, top, left + width, top + height)
}

/// The window: the maximum glass plus the film, cut to the work area. The film is only a margin, so it shrinks on a
/// clamped side and the glass never moves. Built from the work area and DPI alone, like the maximum glass.
fn window_rect(max_glass: RectI, work: RectI, dpi: u32) -> RectI {
    let film = max_glass.inflate(scale(FILM, dpi));
    RectI::new(
        film.left.max(work.left),
        film.top.max(work.top),
        film.right.min(work.right),
        film.bottom.min(work.bottom),
    )
}

/// What the glass spends on everything but the list: its padding, the field and the footer.
fn chrome(dpi: u32) -> i32 {
    2 * scale(PAD, dpi) + scale(FIELD_H, dpi) + scale(FOOTER_H, dpi)
}

/// The tallest the list area can be.
fn list_avail(work: RectI, dpi: u32) -> i32 {
    (max_glass_rect(work, dpi).height() - chrome(dpi)).max(0)
}

/// The first row from which every block after it fits `list_height` (see [`max_first_row`]).
fn last_first(items: &[Item], rows: usize, list_height: i32) -> usize {
    let mut best = rows.saturating_sub(1);
    let (mut used, mut i) = (0, items.len());
    while i > 0 {
        let owner = items[i - 1].owner;
        let mut group = 0;
        while i > 0 && items[i - 1].owner == owner {
            i -= 1;
            group += items[i].height;
        }
        if used + group > list_height {
            break;
        }
        used += group;
        best = owner;
    }
    best.min(rows.saturating_sub(1))
}

fn place(inp: &Input, work: RectI, dpi: u32) -> Geometry {
    let s = |design: i32| scale(design, dpi);
    let max_glass = max_glass_rect(work, dpi);
    let items = items(inp, dpi);
    let chrome = chrome(dpi);
    let avail = list_avail(work, dpi);
    let total: i32 = items.iter().map(|i| i.height).sum();
    let glass = RectI {
        bottom: (max_glass.top + chrome + total.min(avail)).min(max_glass.bottom),
        ..max_glass
    };
    let inner = RectI::new(
        glass.left + s(PAD),
        glass.top + s(PAD),
        glass.right - s(PAD),
        glass.bottom - s(PAD),
    );
    let field = RectI {
        bottom: inner.top + s(FIELD_H),
        ..inner
    };
    let footer_row = RectI {
        top: inner.bottom - s(FOOTER_H),
        ..inner
    };
    let mut g = Geometry {
        dpi,
        window: window_rect(max_glass, work, dpi),
        glass,
        max_glass,
        field,
        headers: Vec::new(),
        rows: Vec::new(),
        tiles: Vec::new(),
        hint: None,
        note: None,
        menu: Vec::new(),
        footer: footer_rects(footer_row, dpi),
    };
    g.fill_list(
        inp,
        &items,
        RectI {
            top: field.bottom,
            bottom: footer_row.top,
            ..inner
        },
    );
    g
}

fn footer_rects(row: RectI, dpi: u32) -> [RectI; 3] {
    let (plate, gap) = (scale(PLATE, dpi), scale(FOOTER_GAP, dpi));
    let top = row.top + (row.height() - plate) / 2;
    let power = RectI::new(row.right - plate, top, row.right, top + plate);
    let start = RectI::new(power.left - gap - plate, top, power.left - gap, top + plate);
    [
        RectI {
            right: start.left - gap,
            ..row
        },
        start,
        power,
    ]
}

/// The list blocks of the whole view, from the first one (not from `first_row`).
fn items(inp: &Input, dpi: u32) -> Vec<Item> {
    let s = |design: i32| scale(design, dpi);
    let mut out = Vec::new();
    if let Some(n) = inp.menu_items {
        out.extend((0..n).map(|i| Item {
            block: Block::MenuItem(i),
            height: s(ROW_H),
            owner: 0,
        }));
        return out;
    }
    let tiles = inp.tiles.min(GRID_MAX);
    if inp.query_empty && tiles > 0 {
        let grid = (tiles.div_ceil(GRID_COLUMNS)) as i32 * s(TILE_H);
        out.push(Item {
            block: Block::Header(Section::Pinned),
            height: s(HEADER_H),
            owner: 0,
        });
        out.push(Item {
            block: Block::Grid,
            height: grid,
            owner: 0,
        });
    } else if inp.query_empty && inp.hint == Some(Hint::NoPins) {
        out.push(Item {
            block: Block::Header(Section::Pinned),
            height: s(HEADER_H),
            owner: 0,
        });
        out.push(Item {
            block: Block::Hint,
            height: s(ROW_H),
            owner: 0,
        });
    }
    if inp.note == Some(note::Place::Above) {
        out.push(note::item(note::Place::Above, inp.rows.len(), dpi));
    }
    for (i, row) in inp.rows.iter().enumerate() {
        let starts = i == 0 || inp.rows[i - 1].section != row.section;
        if starts && has_header(row.section) {
            out.push(Item {
                block: Block::Header(row.section),
                height: s(HEADER_H),
                owner: i,
            });
        }
        let height = s(if row.section == Section::TopHit {
            TOP_HIT_H
        } else {
            ROW_H
        });
        out.push(Item {
            block: Block::Row(i),
            height,
            owner: i,
        });
    }
    if matches!(inp.hint, Some(Hint::LoadingApps | Hint::NoResults)) {
        out.push(Item {
            block: Block::Hint,
            height: s(ROW_H),
            owner: inp.rows.len(),
        });
    }
    if inp.note == Some(note::Place::Below) {
        out.push(note::item(note::Place::Below, inp.rows.len(), dpi));
    }
    out
}

fn has_header(section: Section) -> bool {
    !matches!(section, Section::TopHit | Section::Calc)
}

impl Geometry {
    /// Places the blocks that start at `inp.first_row` and fit whole into `list`.
    fn fill_list(&mut self, inp: &Input, items: &[Item], list: RectI) {
        let first = inp
            .first_row
            .min(last_first(items, inp.rows.len(), list.height().max(0)));
        let mut y = list.top;
        for item in items.iter().filter(|i| i.owner >= first) {
            if y + item.height > list.bottom {
                break;
            }
            let rect = RectI::new(list.left, y, list.right, y + item.height);
            y = rect.bottom;
            match item.block {
                Block::Header(section) => self.headers.push((section, rect)),
                Block::Row(i) => self.rows.push((i, rect)),
                Block::Hint => self.hint = Some(rect),
                Block::Note => self.note = Some(rect),
                Block::MenuItem(_) => self.menu.push(rect),
                Block::Grid => self.place_tiles(inp.tiles.min(GRID_MAX), rect),
            }
        }
    }

    fn place_tiles(&mut self, count: usize, grid: RectI) {
        let tile_w = scale(TILE_W, self.dpi).min(grid.width() / GRID_COLUMNS as i32);
        let tile_h = scale(TILE_H, self.dpi);
        let left = grid.left + (grid.width() - tile_w * GRID_COLUMNS as i32) / 2;
        for i in 0..count {
            let (col, line) = ((i % GRID_COLUMNS) as i32, (i / GRID_COLUMNS) as i32);
            let (x, y) = (left + col * tile_w, grid.top + line * tile_h);
            self.tiles.push(RectI::new(x, y, x + tile_w, y + tile_h));
        }
    }

    /// The window to create: the maximum glass plus the film, cut to the work area. Identical for every view of one
    /// work area and DPI.
    pub fn window(&self) -> RectI {
        self.window
    }

    /// The glass now: the maximum glass cut to the content's height (same left, top and width).
    pub fn glass(&self) -> RectI {
        self.glass
    }

    /// The tallest the glass can be. Identical for every view of one work area and DPI.
    pub fn max_glass(&self) -> RectI {
        self.max_glass
    }

    /// Result rows drawn from `first_row`.
    pub fn rows_visible(&self) -> usize {
        self.rows.len()
    }

    /// The search field's rectangle.
    pub fn field(&self) -> RectI {
        self.field
    }

    /// Where the query text starts (its left edge), physical px.
    pub fn text_left(&self) -> i32 {
        self.field.left + scale(TEXT_INSET, self.dpi)
    }

    /// The caret for a text `caret_x` px wide before it (`text::measure` of the text up to the caret). It never goes
    /// right of the field; scrolling a long text sideways is the panel's job (L15, §8.4).
    pub fn caret_rect(&self, caret_x: i32) -> RectI {
        let height = scale(CARET_H, self.dpi);
        let width = scale(CARET_W, self.dpi).max(1);
        let x = (self.text_left() + caret_x.max(0)).min(self.field.right - width);
        let top = self.field.top + (self.field.height() - height) / 2;
        RectI::new(x, top, x + width, top + height)
    }

    /// A visible row's rectangle, `None` when it is scrolled out or a menu covers the list.
    pub fn row_rect(&self, row: usize) -> Option<RectI> {
        self.rows.iter().find(|(i, _)| *i == row).map(|(_, r)| *r)
    }

    /// A shown tile's rectangle (at most 18, only for an empty query).
    pub fn tile_rect(&self, tile: usize) -> Option<RectI> {
        self.tiles.get(tile).copied()
    }

    /// A footer item's rectangle: the account area, the Windows Start plate, the power plate.
    pub fn footer_rect(&self, item: FooterItem) -> RectI {
        self.footer[FOOTER.iter().position(|f| *f == item).unwrap_or(0)]
    }

    /// The section headers drawn, with their rectangles.
    pub fn headers(&self) -> &[(Section, RectI)] {
        &self.headers
    }

    /// The hint line's rectangle.
    pub fn hint_rect(&self) -> Option<RectI> {
        self.hint
    }

    /// The open menu's item rectangles, top to bottom.
    pub fn menu_rects(&self) -> &[RectI] {
        &self.menu
    }

    /// The menu item under a point.
    pub fn menu_hit(&self, x: i32, y: i32) -> Option<usize> {
        self.menu.iter().position(|r| r.contains(x, y))
    }

    /// What is under a point: a row, a tile, a footer item, or the field. Headers, hints, gaps and the film give
    /// `None`; with a menu open the list area gives `None` (use [`Geometry::menu_hit`]).
    pub fn hit(&self, x: i32, y: i32) -> Option<Focus> {
        if !self.glass.contains(x, y) {
            return None;
        }
        if let Some((i, _)) = self.rows.iter().find(|(_, r)| r.contains(x, y)) {
            return Some(Focus::Row(*i));
        }
        if let Some(i) = self.tiles.iter().position(|r| r.contains(x, y)) {
            return Some(Focus::Tile(i));
        }
        if let Some(i) = self.footer.iter().position(|r| r.contains(x, y)) {
            return Some(Focus::Footer(FOOTER[i]));
        }
        self.field.contains(x, y).then_some(Focus::Field)
    }
}

#[cfg(test)]
mod tests;
