//! The `?` web search and the `=` calculator (`docs/launcher-extras.md` §3.4, §3.5), and the files the command modes
//! never ask for.

use super::*;
use crate::catalog::Engine;
use crate::view::{Note, Section};

#[test]
fn enter_opens_the_search_url_built_locally_and_closes() {
    let mut s = cmd_session();
    type_text(&mut s, "?a b");
    let v = s.view();
    assert_eq!(v.rows.len(), 1);
    assert_eq!(
        (v.rows[0].section, v.rows[0].kind),
        (Section::Web, Kind::Web)
    );
    assert_eq!(v.rows[0].title, "Search DuckDuckGo for \u{201c}a b\u{201d}");
    assert_eq!(v.rows[0].detail, "Opens in your browser");
    assert_eq!(v.focus, Some(Focus::Row(0)));
    let o = press(&mut s, VK_RETURN);
    assert_eq!(
        o.intents,
        vec![Intent::OpenUrl {
            url: "https://duckduckgo.com/?q=a%20b".to_owned()
        }]
    );
    assert!(o.close);
}

#[test]
fn the_engine_setting_picks_the_url() {
    let mut s = session_with(
        base_entries(),
        Facts {
            engine: Engine::Google,
            ..cmd_facts()
        },
    );
    type_text(&mut s, "?caf\u{e9}&x");
    let o = press(&mut s, VK_RETURN);
    assert_eq!(
        o.intents,
        vec![Intent::OpenUrl {
            url: "https://www.google.com/search?q=caf%C3%A9%26x".to_owned()
        }]
    );
    assert!(crate::web::is_search_url(match &o.intents[0] {
        Intent::OpenUrl { url } => url,
        _ => unreachable!(),
    }));
}

#[test]
fn a_bare_question_mark_selects_nothing_and_enter_opens_nothing() {
    for typed in ["?", "?   "] {
        let mut s = cmd_session();
        type_text(&mut s, typed);
        assert_eq!(s.view().focus, Some(Focus::Field), "{typed:?}");
        assert!(s.view().rows.is_empty());
        assert_eq!(s.view().note, Some(Note::Web(Engine::DuckDuckGo)));
        let o = press(&mut s, VK_RETURN);
        assert!(o.intents.is_empty() && !o.close, "{typed:?}");
    }
}

#[test]
fn a_question_mark_after_the_first_character_is_a_plain_search() {
    let mut s = cmd_session();
    type_text(&mut s, "what is x?");
    assert!(s.view().rows.iter().all(|r| r.kind != Kind::Web));
}

#[test]
fn the_web_menu_opens_the_search() {
    let mut s = cmd_session();
    type_text(&mut s, "?rust");
    press(&mut s, VK_APPS);
    let o = press(&mut s, VK_RETURN);
    assert_eq!(
        o.intents,
        vec![Intent::OpenUrl {
            url: "https://duckduckgo.com/?q=rust".to_owned()
        }]
    );
    assert!(o.close);
}

#[test]
fn equals_gives_the_calculator_even_for_a_bare_number() {
    let mut s = cmd_session();
    type_text(&mut s, "=2024");
    let v = s.view();
    assert_eq!(v.rows.len(), 1);
    assert_eq!(
        (v.rows[0].section, v.rows[0].title.as_str()),
        (Section::Calc, "2024")
    );
    assert_eq!(v.focus, Some(Focus::Row(0)));
    assert_eq!(v.note, None);
    let o = press(&mut s, VK_RETURN);
    assert_eq!(
        o.intents,
        vec![Intent::Copy {
            text: "2024".to_owned()
        }]
    );
    assert!(o.close);
    // The same digits without the prefix are a search, not an answer.
    let mut s = cmd_session();
    type_text(&mut s, "2024");
    assert!(s.view().rows.iter().all(|r| r.kind != Kind::Calc));
}

#[test]
fn equals_with_an_expression_and_with_something_that_does_not_parse() {
    let mut s = cmd_session();
    type_text(&mut s, "=2^10");
    assert_eq!(s.view().rows[0].title, "1024");
    for typed in ["=x", "="] {
        let mut s = cmd_session();
        type_text(&mut s, typed);
        assert!(s.view().rows.is_empty(), "{typed:?}");
        assert_eq!(s.view().note, Some(Note::Calc), "{typed:?}");
        assert!(press(&mut s, VK_RETURN).intents.is_empty());
    }
}

#[test]
fn the_command_modes_never_ask_for_files() {
    let facts = Facts {
        file_search: true,
        ..cmd_facts()
    };
    for typed in [">no", "?no", "=1+1", "kill no"] {
        let mut s = session_with(base_entries(), facts);
        type_text(&mut s, typed);
        let o = s.timer(T0 + 1_000);
        assert!(
            !o.intents
                .iter()
                .any(|i| matches!(i, Intent::FileQuery { .. })),
            "{typed:?}"
        );
        assert!(!s.view().files_pending, "{typed:?}");
    }
    let mut s = session_with(base_entries(), facts);
    type_text(&mut s, "no");
    let o = s.timer(T0 + 1_000);
    assert!(o
        .intents
        .iter()
        .any(|i| matches!(i, Intent::FileQuery { .. })));
}
