//! The window's content: a sidebar of pages and a scrolling page of cards of rows, drawn with egui over the glass. Nothing
//! here writes a file or talks to Windows: a frame returns [`Action`]s and `app.rs` carries them out.

pub mod dropdown;
pub mod icons;
pub mod pages;
pub mod presets;
pub mod scrollbar;
pub mod shadow;
pub mod skin;
pub mod theme;
pub mod widgets;

use std::path::PathBuf;

use crate::{
    page::Page,
    presets::{PresetAction, PresetsState},
    rows::Value,
};
use dbb_config::{Pin, Settings};
use dbb_win::glyph::Glyph;
use egui::{
    scroll_area::ScrollBarVisibility, Align2, Color32, CornerRadius, CursorIcon, Rect, RichText,
    ScrollArea, Sense, Stroke, Ui, UiBuilder,
};

use theme::Palette;

/// Which edge or corner of the window a resize drag started on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Edge {
    North,
    South,
    East,
    West,
    NorthEast,
    NorthWest,
    SouthEast,
    SouthWest,
}

/// What the user asked for in one frame.
#[derive(Clone, Debug)]
pub enum Action {
    /// The window's own title bar and edges (the glass window has no native frame).
    Close,
    Minimise,
    DragWindow,
    ResizeWindow(Edge),
    Select(Page),
    /// A control changed a key. `urgent`: write at once (a toggle or a choice); otherwise a slider that is still
    /// moving, written at most every 250 ms (and at once on [`Action::WriteNow`]).
    Change {
        key: &'static str,
        value: Value,
        urgent: bool,
    },
    /// A slider was let go: write what is queued now.
    WriteNow,
    /// The pinned apps as they should be now (removed, moved).
    SetPins(Vec<Pin>),
    AddPin,
    OpenLogs,
    OpenSettingsFile,
    OpenCredits,
    /// "Open the other settings window": starts the sibling exe on the Advanced page.
    OpenOtherApp,
    RestoreTaskbar,
    ResetSettings,
    /// The Presets page asked for something (apply, copy, paste, save, rename, delete, undo).
    Presets(PresetAction),
}

/// What the window remembers between frames.
#[derive(Debug)]
pub struct UiState {
    pub page: Page,
    /// "ResetÃ¢â‚¬Â¦" was pressed and waits for its confirmation.
    pub confirm_reset: bool,
    /// The clock format shows its text field (also while the value is a ready-made one).
    pub clock_custom: bool,
    /// The text of that field.
    pub clock_text: String,
    /// The page's overlay scroll bar.
    pub scroll: scrollbar::ScrollBar,
    /// Dev switch (`--open-dropdown <key>`): the dropdown of this row opens by itself, once.
    pub dev_open: Option<String>,
    /// The Presets page: its list, name field, preview and undo.
    pub presets: PresetsState,
}

impl UiState {
    pub fn new(page: Page) -> Self {
        Self {
            page,
            confirm_reset: false,
            clock_custom: false,
            clock_text: String::new(),
            scroll: scrollbar::ScrollBar::default(),
            dev_open: None,
            presets: PresetsState::new(),
        }
    }
}

/// The line under a page heading.
#[derive(Clone, Debug)]
pub struct Status {
    pub text: String,
    pub error: bool,
}

/// Facts about the surroundings the pages show.
#[derive(Clone, Debug, Default)]
pub struct Env {
    pub logs_dir: Option<PathBuf>,
    pub settings_file: Option<PathBuf>,
    pub credits: Option<PathBuf>,
    /// The window is on glass (false: the opaque fallback, which the UI paints a page colour for).
    pub glass: bool,
    /// The file picker is open.
    pub picking: bool,
}

/// Everything a frame reads.
pub struct View<'a> {
    pub settings: &'a Settings,
    pub pal: Palette,
    pub status: Option<&'a Status>,
    pub env: &'a Env,
    /// The rendered preview strip of the Appearance page (`preview.rs`), when there is one.
    pub preview: Option<egui::TextureId>,
}

/// Radius of the window's rounded corners; the glass sprite of `gfx.rs` is clipped to the same.
pub const WINDOW_RADIUS: f32 = 14.0;
/// How far the glass window's shadow reaches past its edge, in points. The shadow lives in a window of its own behind the
/// glass window (`shadow_win.rs`), so that clicks in this margin pass to whatever is behind.
pub const SHADOW_PAD: f32 = 24.0;
/// Alpha of the glass window's shadow at its bottom edge, 0 to 1.
pub fn window_shadow_strength(dark: bool) -> f32 {
    if dark {
        0.55
    } else {
        0.30
    }
}
const SIDEBAR_W: f32 = 176.0;
const CONTENT_PAD: f32 = 28.0;
const CONTENT_MAX_W: f32 = 680.0;
/// The strip along the top of the window that drags it.
const DRAG_H: f32 = 40.0;
/// The invisible resize border lies inside the window edge (the window has no margin, so nothing outside it can be
/// grabbed) and is this wide; it stops short of the scroll bar. The corner zones are `CORNER` square.
const EDGE_IN: f32 = 6.0;
const CORNER: f32 = 14.0;
/// A dropdown's list keeps this far from the window edge (its soft shadow is cut by the window).
const POPUP_EDGE: f32 = 8.0;
const ROW_H: f32 = 34.0;

/// Height of the live preview image.
pub const PREVIEW_H: f32 = 70.0;
/// Space round the preview image inside its card.
pub const PREVIEW_PAD: f32 = 10.0;

/// The size, in points, the live preview image has in a window `window_w` points wide: what `pages.rs` lays out, so the
/// texture can be rendered at exactly that size.
pub fn preview_size(window_w: f32) -> [f32; 2] {
    let content = (window_w - SIDEBAR_W - 2.0 * CONTENT_PAD).clamp(100.0, CONTENT_MAX_W);
    [
        (content - 2.0 * widgets::CARD_PAD_X - 2.0 * PREVIEW_PAD).max(60.0),
        PREVIEW_H,
    ]
}

fn page_glyph(page: Page) -> Glyph {
    match page {
        Page::General => Glyph::Gear,
        Page::Appearance => Glyph::Contrast,
        Page::Presets => Glyph::Window,
        Page::TopBar => Glyph::TopBar,
        Page::Dock => Glyph::DockBar,
        Page::Pinned => Glyph::Pin,
        Page::Advanced => Glyph::Hammer,
        Page::About => Glyph::Info,
    }
}

/// Draws the whole window.
pub fn show(ui: &mut Ui, state: &mut UiState, view: &View, out: &mut Vec<Action>) {
    let pal = &view.pal;
    let glass = view.env.glass;
    // The glass window has no margin: its shadow is a window of its own behind it.
    let full = ui.max_rect();
    let radius = if glass { WINDOW_RADIUS as u8 } else { 0 };
    skin::begin(ui.ctx());
    if glass {
        skin::fill(ui, pal, full, CornerRadius::same(radius), skin::Role::Body);
    } else {
        ui.painter().rect_filled(full, CornerRadius::ZERO, pal.page);
    }
    let side = Rect::from_min_max(full.min, egui::pos2(full.min.x + SIDEBAR_W, full.max.y));
    let main = Rect::from_min_max(egui::pos2(side.max.x, full.min.y), full.max);
    let geom = SideGeom::new(pal, full, side, radius);
    skin::fill(ui, pal, geom.plate, geom.radius, skin::Role::Sidebar);

    // The drag strip goes first: whatever is drawn over it later takes the pointer first.
    if glass {
        let strip = Rect::from_min_max(full.min, egui::pos2(full.max.x, full.min.y + DRAG_H));
        if ui
            .interact(
                strip,
                ui.scope_id().with("drag-strip"),
                Sense::click_and_drag(),
            )
            .drag_started()
        {
            out.push(Action::DragWindow);
        }
    }

    let mut side_ui = ui.new_child(UiBuilder::new().max_rect(geom.content));
    sidebar(&mut side_ui, state, pal, &geom, out);

    scrolling_page(ui, state, view, out, full, main);

    if glass {
        window_buttons(ui, full, pal, out);
        resize_edges(ui, full, out);
        // The hairline goes over everything, on the rounded outline.
        ui.painter().rect_stroke(
            full.shrink(0.5),
            CornerRadius::same(radius),
            Stroke::new(1.0, pal.hairline),
            egui::StrokeKind::Inside,
        );
    }
}

/// The page, in a scroll area with its overlay bar, in the `main` part of the window.
fn scrolling_page(
    ui: &mut Ui,
    state: &mut UiState,
    view: &View,
    out: &mut Vec<Action>,
    full: Rect,
    main: Rect,
) {
    let pal = &view.pal;
    // The page scrolls under an overlay bar (`scrollbar.rs`) in the gutter at the right edge. The scroll area reaches the
    // window's edge (the wheel works over the gutter) but the content keeps `CONTENT_PAD` on both sides, so no card ever
    // lies under the bar and the padding is symmetric.
    let track = scrollbar::track(full, DRAG_H);
    let near = scrollbar::near_strip(full, track);
    let wanted = state.scroll.drag(ui, track);
    let mut main_ui = ui.new_child(UiBuilder::new().max_rect(Rect::from_min_max(
        egui::pos2(main.min.x + CONTENT_PAD, main.min.y),
        main.max,
    )));
    let mut area = ScrollArea::vertical()
        .auto_shrink(false)
        .scroll_bar_visibility(ScrollBarVisibility::AlwaysHidden);
    if let Some(y) = wanted {
        area = area.vertical_scroll_offset(y);
    }
    let scrolled = area.show(&mut main_ui, |ui| {
        // `set_max_width` also widens: never past what the window leaves.
        ui.set_max_width((ui.available_width() - CONTENT_PAD).min(CONTENT_MAX_W));
        ui.add_space(22.0);
        ui.label(RichText::new(state.page.title()).font(theme::bold(20.0)));
        ui.add_space(4.0);
        if let Some(s) = view.status {
            let color = if s.error { pal.danger } else { pal.weak };
            ui.label(
                RichText::new(&s.text)
                    .font(theme::regular(12.0))
                    .color(color),
            );
        }
        ui.add_space(10.0);
        pages::show(ui, state, view, out);
        ui.add_space(24.0);
    });
    let (offset, view, content) = (
        scrolled.state.clamped_offset().y,
        scrolled.inner_rect.height(),
        scrolled.content_size.y,
    );
    state
        .scroll
        .paint(ui, track, near, pal, offset, view, content);
}

/// Minimise and close, small and quiet, at the top right.
fn window_buttons(ui: &mut Ui, full: Rect, pal: &Palette, out: &mut Vec<Action>) {
    let size = egui::vec2(30.0, 24.0);
    let top = full.top() + 10.0;
    let close = Rect::from_min_size(egui::pos2(full.right() - 12.0 - size.x, top), size);
    let minimise = close.translate(egui::vec2(-size.x - 2.0, 0.0));
    for (rect, glyph, id, is_close) in [
        (minimise, Glyph::Minimise, "minimise", false),
        (close, Glyph::Close, "close", true),
    ] {
        let response = ui
            .interact(rect, ui.scope_id().with(id), Sense::click())
            .on_hover_cursor(CursorIcon::PointingHand);
        if response.hovered() {
            let fill = if is_close {
                pal.danger.gamma_multiply(0.45)
            } else {
                pal.hover
            };
            ui.painter()
                .rect_filled(rect, skin::radius(pal, 6, 9), fill);
        }
        icons::paint(
            ui,
            glyph,
            rect.center(),
            14.0,
            if response.hovered() {
                pal.text
            } else {
                pal.weak
            },
        );
        if response.clicked() {
            out.push(if is_close {
                Action::Close
            } else {
                Action::Minimise
            });
        }
    }
}

/// Eight invisible zones along the window's edge start a resize drag (the glass window has no native border).
fn resize_edges(ui: &mut Ui, full: Rect, out: &mut Vec<Action>) {
    let (l, t, r, b) = (full.left(), full.top(), full.right(), full.bottom());
    let i = EDGE_IN;
    let at = |x0: f32, y0: f32, x1: f32, y1: f32| {
        Rect::from_min_max(egui::pos2(x0, y0), egui::pos2(x1, y1))
    };
    // Edges first, corners last: the later zone wins where they overlap.
    let zones = [
        (
            Edge::North,
            at(l + CORNER, t, r - CORNER, t + i),
            CursorIcon::ResizeVertical,
        ),
        (
            Edge::South,
            at(l + CORNER, b - i, r - CORNER, b),
            CursorIcon::ResizeVertical,
        ),
        (
            Edge::West,
            at(l, t + CORNER, l + i, b - CORNER),
            CursorIcon::ResizeHorizontal,
        ),
        (
            Edge::East,
            at(r - i, t + CORNER, r, b - CORNER),
            CursorIcon::ResizeHorizontal,
        ),
        (
            Edge::NorthWest,
            at(l, t, l + CORNER, t + CORNER),
            CursorIcon::ResizeNwSe,
        ),
        (
            Edge::NorthEast,
            at(r - CORNER, t, r, t + CORNER),
            CursorIcon::ResizeNeSw,
        ),
        (
            Edge::SouthWest,
            at(l, b - CORNER, l + CORNER, b),
            CursorIcon::ResizeNeSw,
        ),
        (
            Edge::SouthEast,
            at(r - CORNER, b - CORNER, r, b),
            CursorIcon::ResizeNwSe,
        ),
    ];
    for (edge, rect, cursor) in zones {
        let response = ui.interact(
            rect,
            ui.scope_id().with(("resize", edge as u8)),
            Sense::drag(),
        );
        if response.hovered() || response.dragged() {
            ui.ctx().set_cursor_icon(cursor);
        }
        if response.drag_started() {
            out.push(Action::ResizeWindow(edge));
        }
    }
}

/// Where the sidebar's plate is and how its content sits in it. Classic: the plate is the window's left strip, rounded at
/// the window's corners. Glass: a floating plate inset 8 from the window edge (`docs/settings-glass.md` 5.2).
struct SideGeom {
    plate: Rect,
    radius: CornerRadius,
    /// The rect the title and the rows are laid out in.
    content: Rect,
    /// The title's left-centre, from the content's top-left.
    title: egui::Vec2,
    /// The first row's top, from the content's top.
    rows_top: f32,
}

impl SideGeom {
    fn new(pal: &Palette, full: Rect, side: Rect, window_radius: u8) -> Self {
        if pal.surface == theme::Surface::Glass {
            let plate = Rect::from_min_max(
                full.min + egui::vec2(8.0, 8.0),
                egui::pos2(side.max.x, full.max.y - 8.0),
            );
            Self {
                plate,
                radius: CornerRadius::same(12),
                content: plate.shrink(6.0),
                title: egui::vec2(8.0, 22.0),
                rows_top: 50.0,
            }
        } else {
            Self {
                plate: side,
                radius: CornerRadius {
                    nw: window_radius,
                    sw: window_radius,
                    ne: 0,
                    se: 0,
                },
                content: side.shrink2(egui::vec2(8.0, 0.0)),
                title: egui::vec2(10.0, 28.0),
                rows_top: 56.0,
            }
        }
    }
}

fn sidebar(ui: &mut Ui, state: &UiState, pal: &Palette, geom: &SideGeom, out: &mut Vec<Action>) {
    let origin = ui.max_rect().min;
    ui.painter().text(
        origin + geom.title,
        Align2::LEFT_CENTER,
        "dbb settings",
        theme::bold(14.0),
        pal.text,
    );
    ui.add_space(geom.rows_top);
    ui.spacing_mut().item_spacing.y = 2.0;
    for page in Page::ALL {
        let (rect, response) =
            ui.allocate_exact_size(egui::vec2(ui.available_width(), ROW_H), Sense::click());
        let selected = state.page == page;
        let fill = if selected {
            pal.selected
        } else if response.hovered() {
            pal.hover
        } else {
            Color32::TRANSPARENT
        };
        let row_radius = skin::radius(pal, 8, 9);
        ui.painter().rect_filled(rect, row_radius, fill);
        if response.has_focus() && !selected {
            ui.painter().rect_stroke(
                rect,
                row_radius,
                Stroke::new(1.5, pal.accent),
                egui::StrokeKind::Inside,
            );
        }
        let ink = if selected {
            pal.selected_text
        } else {
            pal.text.gamma_multiply(0.82)
        };
        icons::paint(
            ui,
            page_glyph(page),
            egui::pos2(rect.left() + 20.0, rect.center().y),
            16.0,
            ink,
        );
        let font = if selected {
            theme::semibold(13.0)
        } else {
            theme::regular(13.0)
        };
        ui.painter().text(
            egui::pos2(rect.left() + 38.0, rect.center().y),
            Align2::LEFT_CENTER,
            page.title(),
            font,
            ink,
        );
        if response.on_hover_cursor(CursorIcon::PointingHand).clicked() && !selected {
            out.push(Action::Select(page));
        }
    }
}

#[cfg(test)]
mod tests;
