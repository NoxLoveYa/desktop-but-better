use super::*;

fn sig(len: usize, hash: u16) -> Sig {
    Sig { len, hash }
}

#[test]
fn file_names_are_utc_dates() {
    assert_eq!(file_name(0), "sweep-19700101-000000.log");
    assert_eq!(file_name(1_000_000_000), "sweep-20010909-014640.log");
    // Leap day.
    assert_eq!(file_name(1_709_210_096), "sweep-20240229-123456.log");
}

#[test]
fn log_round_trips() {
    let mut text = header_line("arc", 8524);
    text += &event_line(
        12.5,
        &Key::Win {
            event: 0x800C,
            obj: -4,
            hwnd: 658_000,
        },
    );
    text += &event_line(
        20.0,
        &Key::Uia {
            fam: "uia-prop Name".into(),
            detail: "Text[TextBlock|]".into(),
        },
    );
    text += &other_focus_line(30.0);
    text += &change_line(&Change {
        t_prev: 1000.0,
        t: 2000.0,
        before: sig(55, 0xc14d),
        after: sig(31, 0xa1b2),
        replaced: true,
    });
    text += &end_line(150_000.0);
    let l = parse(&text);
    assert_eq!(l.top_pid, 8524);
    assert_eq!(l.evs.len(), 2);
    assert!(matches!(
        l.evs[0].key,
        Key::Win {
            event: 0x800C,
            obj: -4,
            hwnd: 658_000
        }
    ));
    assert!(
        matches!(&l.evs[1].key, Key::Uia { fam, detail } if fam == "uia-prop Name" && detail == "Text[TextBlock|]")
    );
    assert_eq!(l.focus_other, 1);
    assert_eq!(l.changes.len(), 1);
    let c = &l.changes[0];
    assert_eq!((c.t_prev, c.t), (1000.0, 2000.0));
    assert!(c.before == sig(55, 0xc14d) && c.after == sig(31, 0xa1b2) && c.replaced);
    assert_eq!(l.run_ms, Some(150_000.0));
}

#[test]
fn a_cut_last_line_and_a_missing_end_are_tolerated() {
    let text = "H\tarc\t7\nW\t1.0\t32779\t0\t5\nW\t2.0\t327";
    let l = parse(text);
    assert_eq!(l.evs.len(), 1);
    assert_eq!(l.run_ms, None);
    assert_eq!(l.top_pid, 7);
}
