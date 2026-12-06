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

/// The Presets page with a list, the name field, the delete question and a preview with many changes and notes draws,
/// and the buttons answer with the actions of `PresetAction`.
#[test]
fn the_presets_page_draws_each_of_its_states() {
    use crate::presets::{Mode, PresetAction};
    use dbb_config::preset::{self, folder};

    let dir = std::env::temp_dir().join(format!("dbb-settings-ui-presets-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    folder::save(
        &dir,
        &preset::capture(&Settings::default(), "Evening"),
        false,
    )
    .unwrap();
    std::fs::write(dir.join("broken.json"), "x").unwrap();
    let listed = folder::list(&dir);
    let _ = std::fs::remove_dir_all(&dir);

    let settings = Settings::default();
    let ctx = egui::Context::default();
    theme::install(&ctx, crate::Flavor::Classic);
    let env = Env::default();
    let view = View {
        settings: &settings,
        pal: theme::palette(true),
        status: None,
        env: &env,
        preview: None,
    };
    let mut state = UiState::new(Page::Presets);
    state.presets.set_list(listed, &settings);
    let mut clock = 0.0;
    let mut idle = |state: &mut UiState| {
        let mut last = (Vec::new(), Duration::MAX);
        for _ in 0..4 {
            clock += 0.5;
            last = run_frame(&ctx, state, &view, clock);
        }
        last.0
    };
    assert!(idle(&mut state).is_empty());

    state.presets.begin_save();
    assert!(idle(&mut state).is_empty());
    assert_eq!(state.presets.mode, Mode::Saving);
    state.presets.close_asking();

    let evening = state
        .presets
        .entries()
        .iter()
        .find(|e| e.name == "Evening")
        .cloned()
        .unwrap();
    state.presets.begin_rename(&evening);
    assert!(idle(&mut state).is_empty());
    state.presets.begin_delete(&evening);
    assert!(idle(&mut state).is_empty());
    state.presets.close_asking();

    state
        .presets
        .applied("Minimal", preset::capture(&settings, "u"));
    state.presets.ask_replace(PresetAction::SaveCurrent {
        name: "Evening".into(),
        replace: false,
    });
    assert!(idle(&mut state).is_empty());

    let busy = r#"{"dbb_preset":1,"name":"Busy","settings":{"glass":{"appearance":0.1,"blur":0.5,
        "edge_dark":0.1,"refraction":1.3,"opacity":0.9},"top_bar":{"background":true,
        "background_opacity":40,"window_title":false},"clock":{"date_format":"none"},"dock":{
        "hover_effect":"none","label":false,"bounce":false,"indicator_style":"dot","icon_px":40,
        "pinned":[]}}}"#;
    state
        .presets
        .open_preview(preset::import_json(busy).unwrap(), &settings);
    assert!(idle(&mut state).is_empty());
}

/// The glass window reports its body, a floating sidebar plate inset 8 (168 wide, radius 12) and the cards of the page; the
/// classic window reports nothing and keeps its strip along the left edge.
#[test]
fn the_glass_window_reports_its_plates_and_the_classic_one_none() {
    use skin::{Plate, Role};

    let settings = Settings::default();
    let env = Env {
        glass: true,
        ..Env::default()
    };
    let run = |flavor: crate::Flavor| -> Vec<Plate> {
        let ctx = egui::Context::default();
        theme::install(&ctx, flavor);
        let view = View {
            settings: &settings,
            pal: theme::palette_for(flavor, true),
            status: None,
            env: &env,
            preview: None,
        };
        let mut state = UiState::new(Page::General);
        run_frame(&ctx, &mut state, &view, 0.5);
        skin::take(&ctx)
    };
    assert!(run(crate::Flavor::Classic).is_empty());
    let plates = run(crate::Flavor::Glass);
    assert_eq!(plates[0].role, Role::Body);
    assert_eq!(plates[0].radius, CornerRadius::same(14));
    let side = plates[1];
    assert_eq!(side.role, Role::Sidebar);
    assert_eq!(side.radius, CornerRadius::same(12));
    assert_eq!(
        side.rect,
        Rect::from_min_size(egui::pos2(8.0, 8.0), egui::vec2(168.0, 640.0 - 16.0))
    );
    assert!(plates[2..].iter().all(|p| p.role == Role::Card));
    assert!(plates.len() > 2, "the General page has cards");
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
            theme::install(&ctx, crate::Flavor::Classic);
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
