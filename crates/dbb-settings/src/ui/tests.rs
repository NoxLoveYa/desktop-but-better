use super::*;
use dbb_config::{HoverEffect, Pin};
use std::time::Duration;

/// One frame at `time` seconds. Without a clock egui's animations (the scroll bar fading in on a tall page, a switch
/// sliding) never advance and would look like a page that repaints for ever.
fn run_frame(
    ctx: &egui::Context,
    state: &mut UiState,
    view: &View,
    time: f64,
) -> (Vec<Action>, Duration) {
    let raw = egui::RawInput {
        screen_rect: Some(Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(880.0, 640.0),
        )),
        time: Some(time),
        ..Default::default()
    };
    let mut out = Vec::new();
    let mut full = ctx.run_ui(raw, |ui| show(ui, state, view, &mut out));
    full.textures_delta.clear();
    let delay = full
        .viewport_output
        .get(&egui::ViewportId::ROOT)
        .map_or(Duration::MAX, |v| v.repaint_delay);
    assert!(!full.shapes.is_empty(), "a frame must draw something");
    (out, delay)
}

fn busy_settings() -> Settings {
    let mut s = Settings::default();
    s.dock.pinned = vec![
        Pin {
            path: Some("C:\\Tools\\Calc.exe".into()),
            name: Some("Calc".into()),
            ..Pin::default()
        },
        Pin {
            aumid: Some("Microsoft.Notepad_8wekyb3d8bbwe!App".into()),
            ..Pin::default()
        },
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
            // One clock for all pages: egui's animations assume time never runs backwards.
            let mut clock = 0.0;
            theme::install(&ctx);
            ctx.set_theme(if dark {
                egui::Theme::Dark
            } else {
                egui::Theme::Light
            });
            let mut variants = vec![busy_settings(), Settings::default()];
            let mut lift = busy_settings();
            lift.dock.hover_effect = HoverEffect::Lift;
            lift.clock.format = "ddd HH:mm".into();
            variants.push(lift);
            for settings in &variants {
                let env = Env {
                    glass,
                    ..Env::default()
                };
                let status = Status {
                    text: "Could not save: nope".into(),
                    error: true,
                };
                let view = View {
                    settings,
                    pal: theme::palette(dark),
                    status: Some(&status),
                    env: &env,
                    preview: None,
                };
                for page in Page::ALL {
                    let mut state = UiState::new(page);
                    let mut last = (Vec::new(), Duration::MAX);
                    for _ in 0..8 {
                        clock += 0.5;
                        last = run_frame(&ctx, &mut state, &view, clock);
                    }
                    assert!(
                        last.0.is_empty(),
                        "{page:?} dark={dark} glass={glass}: idle frame gave {:?}",
                        last.0
                    );
                    assert!(
                        !last.1.is_zero(),
                        "{page:?} dark={dark} glass={glass}: wants to repaint at once, idle"
                    );
                }
            }
        }
    }
}
