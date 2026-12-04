//! The window's content: a sidebar of pages and a scrolling page of cards of rows, drawn with egui over the glass. Nothing
//! here writes a file or talks to Windows: a frame returns [`Action`]s and `app.rs` carries them out.

pub mod pages;
pub mod theme;
pub mod widgets;

use std::path::PathBuf;

use dbb_config::{Pin, Settings};
use dbb_settings::{page::Page, rows::Value};
use egui::{Align2, CornerRadius, CursorIcon, FontId, Rect, RichText, ScrollArea, Sense, Stroke, Ui, UiBuilder};

use theme::Palette;

/// What the user asked for in one frame.
#[derive(Clone, Debug)]
pub enum Action {
    Select(Page),
    /// A control changed a key. `urgent`: write at once (a toggle or a choice); otherwise a slider that is still
    /// moving, written at most every few tens of milliseconds.
    Change { key: &'static str, value: Value, urgent: bool },
    /// The pinned apps as they should be now (removed, moved).
    SetPins(Vec<Pin>),
    AddPin,
    OpenLogs,
    OpenSettingsFile,
    OpenCredits,
    RestoreTaskbar,
    ResetSettings,
}

/// What the window remembers between frames.
#[derive(Debug)]
pub struct UiState {
    pub page: Page,
    /// "Reset…" was pressed and waits for its confirmation.
    pub confirm_reset: bool,
    /// The clock format shows its text field (also while the value is a ready-made one).
    pub clock_custom: bool,
    /// The text of that field.
    pub clock_text: String,
}

impl UiState {
    pub fn new(page: Page) -> Self {
        Self { page, confirm_reset: false, clock_custom: false, clock_text: String::new() }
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
}

const SIDEBAR_W: f32 = 208.0;
const CONTENT_MAX_W: f32 = 680.0;

/// Draws the whole window.
pub fn show(ui: &mut Ui, state: &mut UiState, view: &View, out: &mut Vec<Action>) {
    let pal = &view.pal;
    let full = ui.max_rect();
    if !view.env.glass {
        ui.painter().rect_filled(full, CornerRadius::ZERO, pal.page);
    }
    let side = Rect::from_min_max(full.min, egui::pos2(full.min.x + SIDEBAR_W, full.max.y));
    let main = Rect::from_min_max(egui::pos2(side.max.x, full.min.y), full.max);
    ui.painter().rect_filled(side, CornerRadius::ZERO, pal.sidebar_fill);
    ui.painter().vline(side.right(), side.y_range(), Stroke::new(1.0, pal.divider));

    let mut side_ui = ui.new_child(UiBuilder::new().max_rect(side.shrink2(egui::vec2(10.0, 16.0))));
    sidebar(&mut side_ui, state, pal, out);

    let mut main_ui = ui.new_child(UiBuilder::new().max_rect(main.shrink2(egui::vec2(28.0, 0.0))));
    ScrollArea::vertical().auto_shrink(false).show(&mut main_ui, |ui| {
        ui.set_max_width(CONTENT_MAX_W);
        ui.add_space(22.0);
        ui.label(RichText::new(state.page.title()).size(26.0));
        ui.add_space(6.0);
        if let Some(s) = view.status {
            let color = if s.error { pal.danger } else { pal.weak };
            ui.label(RichText::new(&s.text).size(13.0).color(color));
        }
        ui.add_space(8.0);
        pages::show(ui, state, view, out);
        ui.add_space(24.0);
    });
}

fn sidebar(ui: &mut Ui, state: &UiState, pal: &Palette, out: &mut Vec<Action>) {
    ui.spacing_mut().item_spacing.y = 2.0;
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        ui.add_space(14.0);
        ui.label(RichText::new("Settings").size(13.0).color(pal.weak));
    });
    ui.add_space(6.0);
    for page in Page::ALL {
        let (rect, response) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 36.0), Sense::click());
        let selected = state.page == page;
        let fill = if selected {
            pal.accent
        } else if response.hovered() {
            pal.hover
        } else {
            egui::Color32::TRANSPARENT
        };
        ui.painter().rect_filled(rect, CornerRadius::same(10), fill);
        if response.has_focus() && !selected {
            ui.painter().rect_stroke(rect, CornerRadius::same(10), Stroke::new(1.5, pal.accent), egui::StrokeKind::Inside);
        }
        let color = if selected { pal.on_accent } else { pal.text };
        ui.painter().text(
            egui::pos2(rect.left() + 14.0, rect.center().y),
            Align2::LEFT_CENTER,
            page.title(),
            FontId::proportional(15.0),
            color,
        );
        if response.on_hover_cursor(CursorIcon::PointingHand).clicked() && !selected {
            out.push(Action::Select(page));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dbb_config::{HoverEffect, Pin};
    use std::time::Duration;

    /// One frame at `time` seconds. Without a clock egui's animations (the scroll bar fading in on a tall page, a switch
    /// sliding) never advance and would look like a page that repaints for ever.
    fn run_frame(ctx: &egui::Context, state: &mut UiState, view: &View, time: f64) -> (Vec<Action>, Duration) {
        let raw = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(880.0, 640.0))),
            time: Some(time),
            ..Default::default()
        };
        let mut out = Vec::new();
        let mut full = ctx.run_ui(raw, |ui| show(ui, state, view, &mut out));
        full.textures_delta.clear();
        let delay = full.viewport_output.get(&egui::ViewportId::ROOT).map_or(Duration::MAX, |v| v.repaint_delay);
        assert!(!full.shapes.is_empty(), "a frame must draw something");
        (out, delay)
    }

    fn busy_settings() -> Settings {
        let mut s = Settings::default();
        s.dock.pinned = vec![
            Pin { path: Some("C:\\Tools\\Calc.exe".into()), name: Some("Calc".into()), ..Pin::default() },
            Pin { aumid: Some("Microsoft.Notepad_8wekyb3d8bbwe!App".into()), ..Pin::default() },
        ];
        s
    }

    /// Every page draws without panicking, in both schemes and on both bases, and a frame in which nobody touched
    /// anything asks for nothing: no action (a slider that re-rounds its value would show up here as a `Change` every
    /// frame and make the window redraw for ever) and no zero repaint delay once egui has settled.
    #[test]
    fn every_page_draws_and_an_idle_frame_asks_for_nothing() {
        for dark in [true, false] {
            for glass in [true, false] {
                let ctx = egui::Context::default();
                theme::install(&ctx);
                ctx.set_theme(if dark { egui::Theme::Dark } else { egui::Theme::Light });
                let mut variants = vec![busy_settings(), Settings::default()];
                let mut lift = busy_settings();
                lift.dock.hover_effect = HoverEffect::Lift;
                lift.clock.format = "ddd HH:mm".into();
                variants.push(lift);
                for settings in &variants {
                    let env = Env { glass, ..Env::default() };
                    let status = Status { text: "Could not save: nope".into(), error: true };
                    let view = View { settings, pal: theme::palette(dark), status: Some(&status), env: &env };
                    for page in Page::ALL {
                        let mut state = UiState::new(page);
                        let mut last = (Vec::new(), Duration::MAX);
                        for frame in 0..8 {
                            last = run_frame(&ctx, &mut state, &view, f64::from(frame) * 0.5);
                        }
                        assert!(last.0.is_empty(), "{page:?} dark={dark} glass={glass}: idle frame gave {:?}", last.0);
                        assert!(!last.1.is_zero(), "{page:?} dark={dark} glass={glass}: wants to repaint at once, idle");
                    }
                }
            }
        }
    }
}
