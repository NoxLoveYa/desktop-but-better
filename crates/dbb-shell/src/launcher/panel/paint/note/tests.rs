use dbb_launcher::catalog::{Engine, Facts, ProcItem, WinItem};
use dbb_launcher::intent::{ProcRef, Target};
use dbb_launcher::layout::{scale, NOTE_H, ROW_H, TOP_HIT_H};
use dbb_launcher::view::Section;
use dbb_win::glyph::Glyph;

use super::*;
use crate::launcher::panel::paint::{I_TEXT, Q_ROW_ICON};
use crate::launcher::panel::testutil::{facts, Fixture, Rec, Spec, DPI};
use crate::popup::Event;

fn commands() -> Fixture {
    Fixture::new(Spec {
        facts: Facts {
            commands: true,
            windows: true,
            ..facts()
        },
        ..Spec::default()
    })
}

fn type_in(f: &mut Fixture, text: &str) {
    for c in text.chars() {
        f.panel.on_event(Event::Char(c));
    }
}

fn window(hwnd: i64, title: &str) -> WinItem {
    WinItem {
        hwnd,
        title: title.to_owned(),
        app: "Notes".to_owned(),
        app_key: None,
        icon: Some(Target::Path("C:\\n\\notes.exe".to_owned())),
        place: "Monitor 2".to_owned(),
        minimized: true,
        elevated: false,
    }
}

fn program(name: &str, image: &str, memory: u64) -> ProcItem {
    ProcItem {
        key: format!("proc:c:\\p\\{image}"),
        name: name.to_owned(),
        image: image.to_owned(),
        path: Some(format!("C:\\p\\{image}")),
        procs: vec![ProcRef {
            pid: 100,
            created: 1,
        }],
        memory: Some(memory),
        windows: 1,
        admin: Vec::new(),
    }
}

/// The height of every row the layout shows: the top hit's, else a normal row's (design pixels at 96 dpi).
fn heights_are_the_existing_ones(f: &Fixture) {
    let v = f.panel.session.view();
    assert!(!v.rows.is_empty());
    for (i, row) in v.rows.iter().enumerate().skip(v.first_row) {
        let Some(rect) = f.panel.geo.row_rect(i) else {
            break;
        };
        let design = if row.section == Section::TopHit {
            TOP_HIT_H
        } else {
            ROW_H
        };
        assert_eq!(
            rect.height(),
            scale(design, DPI),
            "{:?} {}",
            row.section,
            row.key
        );
    }
}

#[test]
fn every_note_has_its_words_from_the_spec() {
    let words = |n: Note| note_text(&n, None);
    assert!(words(Note::Prefixes).starts_with("Type > to run"));
    assert!(words(Note::Prefixes).ends_with("= to calculate"));
    assert_eq!(words(Note::KillWord), "kill <name> ends a program");
    assert!(words(Note::Run).contains("Ctrl+Shift+Enter runs it as administrator"));
    assert!(words(Note::Kill).contains("Enter again ends it"));
    assert_eq!(
        words(Note::Web(Engine::Bing)),
        "Type to search the web with Bing in your browser"
    );
    assert!(words(Note::Web(Engine::DuckDuckGo)).contains("DuckDuckGo"));
    assert!(words(Note::Calc).contains("=2^10 or =5 km in mi"));
    assert_eq!(
        words(Note::ReadingProcesses),
        "Reading the running programs\u{2026}"
    );
    assert_eq!(words(Note::PressEnterToRun), "Press Enter to run it");
    assert_eq!(
        words(Note::RunFailed("Windows cannot find 'x'.".into())),
        "Windows cannot find 'x'."
    );
    assert_eq!(words(Note::EndFailed("No.".into())), "No.");
    let mixed = words(Note::EndedMixed);
    assert!(mixed.starts_with("Ended the normal processes"), "{mixed}");
    assert!(mixed.contains("Ctrl+Shift+Enter"), "{mixed}");
}

#[test]
fn needs_administrator_says_what_to_do_only_for_a_program() {
    let n = Note::NeedsAdmin;
    assert_eq!(note_text(&n, Some(Kind::Window)), "Needs administrator");
    assert_eq!(note_text(&n, None), "Needs administrator");
    assert!(note_text(&n, Some(Kind::Process)).contains("Ctrl+Shift+Enter ends it"));
}

#[test]
fn window_rows_lay_out_in_the_row_heights_and_the_top_hit_in_its_own() {
    let mut f = commands();
    f.panel
        .session
        .set_windows(vec![window(1, "Todo list"), window(2, "Todo later")]);
    type_in(&mut f, "todo");
    f.panel.refresh();
    let v = f.panel.session.view();
    assert_eq!(v.rows[0].section, Section::TopHit);
    assert!(v.rows.iter().any(|r| r.section == Section::Windows));
    heights_are_the_existing_ones(&f);
    assert!(f.panel.geo.note_rect().is_none(), "a search has no note");
}

#[test]
fn run_rows_lay_out_in_the_row_heights_under_the_note() {
    let mut f = commands();
    type_in(&mut f, ">cmd");
    f.panel.refresh();
    assert_eq!(f.panel.session.view().rows[0].section, Section::Run);
    heights_are_the_existing_ones(&f);
    // A mode with text has no note; `>` alone has one above its (empty) list.
    assert!(f.panel.geo.note_rect().is_none());
    let mut f = commands();
    type_in(&mut f, ">");
    f.panel.refresh();
    assert_eq!(f.panel.session.view().note, Some(Note::Run));
    let note = f.panel.geo.note_rect().expect("the note");
    assert_eq!(note.height(), scale(NOTE_H, DPI));
}

#[test]
fn process_and_web_rows_lay_out_in_the_row_heights() {
    let mut f = commands();
    type_in(&mut f, "kill ");
    f.panel.session.set_procs(vec![
        program("Chrome", "chrome.exe", 2 << 30),
        program("Notepad", "notepad.exe", 24 << 20),
    ]);
    f.panel.refresh();
    assert!(f
        .panel
        .session
        .view()
        .rows
        .iter()
        .all(|r| r.section == Section::Processes));
    heights_are_the_existing_ones(&f);
    let mut f = commands();
    type_in(&mut f, "?cats");
    f.panel.refresh();
    assert_eq!(f.panel.session.view().rows[0].section, Section::Web);
    heights_are_the_existing_ones(&f);
}

#[test]
fn the_note_is_drawn_while_there_is_one_and_cleared_when_it_goes() {
    let mut f = commands();
    let mut rec = Rec::default();
    type_in(&mut f, ">");
    f.paint(&mut rec);
    assert!(rec.images.contains_key(&(I_TEXT + T_NOTE)), "the note");
    type_in(&mut f, "x");
    f.paint(&mut rec);
    assert!(!rec.images.contains_key(&(I_TEXT + T_NOTE)), "cleared");
    // The empty state shows the list of the prefixes under the Recent rows.
    let mut f = commands();
    let mut rec = Rec::default();
    f.paint(&mut rec);
    assert!(rec.images.contains_key(&(I_TEXT + T_NOTE)));
    assert_eq!(f.panel.session.view().note, Some(Note::Prefixes));
}

#[test]
fn the_note_is_not_drawn_under_a_menu() {
    let mut f = commands();
    let mut rec = Rec::default();
    f.paint(&mut rec);
    assert!(rec.images.contains_key(&(I_TEXT + T_NOTE)));
    let r = f
        .panel
        .geo
        .footer_rect(dbb_launcher::view::FooterItem::Power);
    f.panel.on_event(Event::MouseDown {
        x: (r.left + r.right) / 2,
        y: (r.top + r.bottom) / 2,
        primary: false,
    });
    assert!(f.panel.session.view().menu.is_some());
    f.paint(&mut rec);
    assert!(!rec.images.contains_key(&(I_TEXT + T_NOTE)));
}

#[test]
fn command_web_and_process_rows_have_their_own_glyphs_not_the_gear() {
    let mut f = commands();
    let mut rec = Rec::default();
    type_in(&mut f, ">cmd");
    f.paint(&mut rec);
    let run = rec.quads[&Q_ROW_ICON];
    let size = run.rect.w.round() as u32;
    assert_eq!(run.image, f.panel.glyph_image(Glyph::ChevronRight, size));
    assert_ne!(run.image, f.panel.glyph_image(Glyph::Gear, size));
    let mut f = commands();
    let mut rec = Rec::default();
    type_in(&mut f, "?cats");
    f.paint(&mut rec);
    let web = rec.quads[&Q_ROW_ICON];
    let size = web.rect.w.round() as u32;
    assert_eq!(web.image, f.panel.glyph_image(Glyph::Search, size));
    // A program whose icon is not ready is the generic window glyph for now.
    let mut f = commands();
    let mut rec = Rec::default();
    type_in(&mut f, "kill ");
    f.panel
        .session
        .set_procs(vec![program("Chrome", "chrome.exe", 1 << 30)]);
    f.panel.refresh();
    f.paint(&mut rec);
    let proc = rec.quads[&Q_ROW_ICON];
    let size = proc.rect.w.round() as u32;
    assert_eq!(proc.image, f.panel.glyph_image(Glyph::Window, size));
}
