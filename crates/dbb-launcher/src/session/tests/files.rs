use super::*;
use crate::view::Section;

/// Types `text` at `now`, lets the pause end and returns the files request: (generation, sql).
fn ask(s: &mut Session, text: &str, now: u64) -> (u64, String) {
    type_at(s, text, now);
    let o = s.timer(now + 100);
    match &o.intents[..] {
        [Intent::FileQuery { generation, sql }] => (*generation, sql.clone()),
        other => panic!("no files request: {other:?}"),
    }
}

#[test]
fn typing_waits_for_the_pause_then_sends_one_files_request() {
    let mut s = session();
    let o = s.text("r", &decompose, 5_000);
    assert_eq!(o.timer_ms, Timer::Start(100));
    assert!(s.view().files_pending);
    type_at(&mut s, "eport", 5_000);
    assert!(s.timer(5_099).intents.is_empty(), "the pause is not over");
    let o = s.timer(5_100);
    let [Intent::FileQuery { sql, .. }] = &o.intents[..] else {
        panic!("{:?}", o.intents)
    };
    assert!(sql.contains("\"report*\""), "{sql}");
    assert!(s.view().files_pending, "pending until the answer");
    assert_eq!(
        o.timer_ms,
        Timer::Start(FILES_ANSWER_TIMEOUT_MS as u32),
        "the safety net is the only thing left due"
    );
    assert!(s.timer(5_200).intents.is_empty(), "one request per pause");
}

#[test]
fn the_timer_stops_once_nothing_is_due() {
    let mut s = session();
    let (g, _) = ask(&mut s, "report", 1_000);
    assert!(
        s.set_files(g, Vec::new()).redraw,
        "the answer ends the wait"
    );
    assert_eq!(s.timer(1_300).timer_ms, Timer::Stop);
    let mut s = session_with(
        base_entries(),
        Facts {
            file_search: false,
            ..facts()
        },
    );
    assert_eq!(s.text("r", &decompose, T0).timer_ms, Timer::Stop);
}

#[test]
fn an_empty_answer_ends_the_wait_and_shows_the_no_results_hint() {
    let mut s = session();
    let (g, _) = ask(&mut s, "zzzz", 1_000);
    assert!(s.view().files_pending && s.view().hint.is_none());
    s.set_files(g, Vec::new());
    assert!(!s.view().files_pending);
    assert_eq!(s.view().hint, Some(crate::view::Hint::NoResults));
}

#[test]
fn a_files_request_without_an_answer_stops_waiting_after_five_seconds() {
    let mut s = session();
    let (g, _) = ask(&mut s, "zzzz", 1_000);
    let sent = 1_100;
    let o = s.timer(sent + FILES_ANSWER_TIMEOUT_MS - 1);
    assert!(s.view().files_pending && !o.redraw);
    assert_eq!(o.timer_ms, Timer::Start(1));
    let o = s.timer(sent + FILES_ANSWER_TIMEOUT_MS);
    assert!(o.redraw && !s.view().files_pending);
    assert_eq!(o.timer_ms, Timer::Stop);
    assert!(
        s.set_files(g, vec![doc("C:\\late.txt")]).redraw,
        "a late answer to the same request still counts"
    );
    assert_eq!(s.view().rows.last().unwrap().section, Section::Files);
}

#[test]
fn turning_file_search_on_during_a_query_asks_for_the_files() {
    let mut s = session_with(
        base_entries(),
        Facts {
            file_search: false,
            ..facts()
        },
    );
    type_at(&mut s, "report", 2_000);
    assert!(!s.view().files_pending);
    let o = s.set_facts(facts());
    assert!(s.view().files_pending);
    assert_eq!(o.timer_ms, Timer::Start(100));
    let o = s.timer(2_100);
    assert!(matches!(&o.intents[..], [Intent::FileQuery { .. }]));
    let mut idle = session_with(
        base_entries(),
        Facts {
            file_search: false,
            ..facts()
        },
    );
    let o = idle.set_facts(facts());
    assert!(!idle.view().files_pending, "an empty query asks nothing");
    assert_eq!(o.timer_ms, Timer::Keep);
}

#[test]
fn each_request_has_a_newer_generation_even_across_sessions() {
    let mut a = session();
    let (g1, _) = ask(&mut a, "one", 1_000);
    type_at(&mut a, "x", 1_500);
    let g2 = a.timer(2_000).intents.iter().find_map(|i| match i {
        Intent::FileQuery { generation, .. } => Some(*generation),
        _ => None,
    });
    assert!(g2.unwrap() > g1);
    let mut b = session();
    let (g3, _) = ask(&mut b, "two", 1_000);
    assert!(g3 > g2.unwrap(), "the counter lives for the process");
}

#[test]
fn the_answer_of_the_request_in_flight_shows_the_files_section() {
    let mut s = session();
    let (g, _) = ask(&mut s, "report", 1_000);
    let o = s.set_files(g, vec![doc("C:\\docs\\report.txt")]);
    assert!(o.redraw);
    let v = s.view();
    assert!(!v.files_pending);
    let row = v.rows.last().unwrap();
    assert_eq!(
        (row.section, row.key.as_str()),
        (Section::Files, "file:C:\\docs\\report.txt")
    );
    assert_eq!(row.kind, Kind::File);
}

#[test]
fn an_old_generation_changes_nothing() {
    let mut s = session();
    let (g1, _) = ask(&mut s, "report", 1_000);
    type_at(&mut s, "s", 1_500);
    let (g2, _) = {
        let o = s.timer(2_000);
        let Some(Intent::FileQuery { generation, sql }) = o.intents.first().cloned() else {
            panic!("no request")
        };
        (generation, sql)
    };
    assert!(g2 > g1);
    let before = s.view().clone();
    let o = s.set_files(g1, vec![doc("C:\\old.txt")]);
    assert!(!o.redraw);
    assert_eq!(s.view(), &before);
    assert!(s.view().files_pending, "still waiting for the newest");
    assert!(s.set_files(g2, vec![doc("C:\\new.txt")]).redraw);
}

#[test]
fn an_answer_in_a_later_panel_session_is_old_too() {
    let mut first = session();
    let (g, _) = ask(&mut first, "report", 1_000);
    let mut second = session();
    type_at(&mut second, "report", 8_000);
    assert!(
        !second.set_files(g, vec![doc("C:\\x.txt")]).redraw,
        "nothing asked yet"
    );
    let (g2, _) = {
        let o = second.timer(9_000);
        let Some(Intent::FileQuery { generation, sql }) = o.intents.first().cloned() else {
            panic!("no request")
        };
        (generation, sql)
    };
    assert!(
        !second.set_files(g, vec![doc("C:\\x.txt")]).redraw,
        "an earlier session's generation"
    );
    assert!(second.set_files(g2, vec![doc("C:\\y.txt")]).redraw);
}

#[test]
fn the_answer_to_an_earlier_query_is_dropped_after_the_text_changed() {
    let mut s = session();
    let (g, _) = ask(&mut s, "report", 1_000);
    type_text(&mut s, "x");
    assert!(!s.set_files(g, vec![doc("C:\\x.txt")]).redraw);
    assert!(s.view().files_pending);
}

#[test]
fn clearing_the_query_drops_files_and_the_request() {
    let mut s = session();
    let (g, _) = ask(&mut s, "report", 1_000);
    s.set_files(g, vec![doc("C:\\x.txt")]);
    press(&mut s, VK_ESCAPE);
    assert!(s.view().rows.is_empty() && !s.view().files_pending);
    assert!(s.timer(99_000).intents.is_empty());
}

#[test]
fn file_search_off_or_a_query_without_words_sends_nothing() {
    let mut s = session_with(
        base_entries(),
        Facts {
            file_search: false,
            ..facts()
        },
    );
    type_text(&mut s, "report");
    assert!(!s.view().files_pending && s.timer(99_000).intents.is_empty());
    let mut s = session();
    type_text(&mut s, "'--'");
    assert!(!s.view().files_pending);
}

#[test]
fn a_file_opens_without_a_usage_record_and_ctrl_enter_selects_it() {
    let mut s = session();
    let (g, _) = ask(&mut s, "report", 1_000);
    s.set_files(g, vec![doc("C:\\docs\\report.txt")]);
    s.hover(Some(Focus::Row(s.view().rows.len() - 1)));
    let o = s.key(VK_RETURN, true, false, false, T0);
    assert_eq!(
        o.intents,
        vec![Intent::Locate {
            path: "C:\\docs\\report.txt".to_owned()
        }]
    );
    assert!(
        s.key(VK_RETURN, true, true, false, T0).intents.is_empty(),
        "no admin for a file"
    );
    let o = press(&mut s, VK_RETURN);
    assert_eq!(
        o.intents,
        vec![Intent::Open {
            key: "file:C:\\docs\\report.txt".to_owned(),
            launch: Target::Path("C:\\docs\\report.txt".to_owned()),
        }]
    );
    assert!(o.close);
}

#[test]
fn picked_is_for_apps_settings_and_control_panel_items_never_files_or_actions() {
    let picked = |s: &mut Session| {
        press(s, VK_RETURN)
            .intents
            .iter()
            .filter(|i| matches!(i, Intent::Picked { .. }))
            .count()
    };
    for (query, expect) in [("notepad", 1), ("display", 1), ("devmgmt", 1), ("lock", 0)] {
        let mut s = session();
        type_text(&mut s, query);
        assert_eq!(picked(&mut s), expect, "{query}");
    }
    let mut s = session();
    let (g, _) = ask(&mut s, "report", 1_000);
    s.set_files(g, vec![doc("C:\\report.txt")]);
    s.hover(Some(Focus::Row(0)));
    assert_eq!(picked(&mut s), 0, "a file");
    let mut s = session_with(
        base_entries(),
        Facts {
            history: false,
            ..facts()
        },
    );
    type_text(&mut s, "notepad");
    assert_eq!(picked(&mut s), 0, "history off records nothing");
}
