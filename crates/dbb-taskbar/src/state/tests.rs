use super::*;

fn file(pid: u32, created: u64, restore: bool) -> String {
    serialize(&StateFile {
        pid,
        pid_created: created,
        restore_autohide: restore,
    })
}

// --- parse / serialize ---

#[test]
fn serialize_layout_matches_spec() {
    let s = StateFile {
        pid: 12345,
        pid_created: 133779264000000000,
        restore_autohide: false,
    };
    assert_eq!(
        serialize(&s),
        "format=1\npid=12345\npid_created=133779264000000000\nrestore_autohide=0\n"
    );
}

#[test]
fn round_trip() {
    for restore in [false, true] {
        for (pid, created) in [(0, 0), (12345, 133779264000000000), (u32::MAX, u64::MAX)] {
            let s = StateFile {
                pid,
                pid_created: created,
                restore_autohide: restore,
            };
            assert_eq!(parse(&serialize(&s)).unwrap(), s);
        }
    }
}

#[test]
fn unknown_keys_ignored() {
    let text = "format=1\nfuture=whatever\npid=7\npid_created=9\nrestore_autohide=1\nz=\n";
    assert_eq!(
        parse(text).unwrap(),
        StateFile {
            pid: 7,
            pid_created: 9,
            restore_autohide: true
        }
    );
}

#[test]
fn crlf_blank_lines_whitespace_and_bom_accepted() {
    let text = "\u{feff}format=1\r\n\r\n pid = 7 \r\npid_created=9\r\nrestore_autohide=0\r\n";
    assert_eq!(
        parse(text).unwrap(),
        StateFile {
            pid: 7,
            pid_created: 9,
            restore_autohide: false
        }
    );
}

#[test]
fn repeated_key_last_wins() {
    let text = "format=1\npid=1\npid=2\npid_created=9\nrestore_autohide=0\n";
    assert_eq!(parse(text).unwrap().pid, 2);
}

#[test]
fn corrupt_input_is_rejected() {
    let cases = [
        "",
        "garbage",
        "\0\0\0\0",
        "format=1\npid=1\npid_created=2\n", // missing restore_autohide
        "format=1\npid=1\nrestore_autohide=0\n", // missing pid_created
        "format=1\npid_created=2\nrestore_autohide=0\n", // missing pid
        "pid=1\npid_created=2\nrestore_autohide=0\n", // missing format
        "format=2\npid=1\npid_created=2\nrestore_autohide=0\n", // unsupported format
        "format=1\npid=x\npid_created=2\nrestore_autohide=0\n", // bad number
        "format=1\npid=-1\npid_created=2\nrestore_autohide=0\n", // negative
        "format=1\npid=4294967296\npid_created=2\nrestore_autohide=0\n", // u32 overflow
        "format=1\npid=1\npid_created=2\nrestore_autohide=2\n", // not 0 or 1
        "format=1\npid=1\npid_created=2\nrestore_autohide=true\n", // not 0 or 1
        "format=1\npid=1\npid_created=2\nrestore_autohide\n", // no '='
    ];
    for c in cases {
        assert!(
            matches!(parse(c), Err(Error::StateFile(_))),
            "should reject {c:?}"
        );
    }
}

// --- startup selection (6.1 table) ---

const PID: u32 = 4242;
const CREATED: u64 = 133779264000000000;

#[test]
fn startup_absent_uses_current() {
    for current in [false, true] {
        let r = select_startup(None, current, |_| panic!("no file: no process lookup"));
        assert_eq!(
            r,
            Startup::Fresh {
                restore_autohide: current
            }
        );
        assert_eq!(r.restore_autohide(), Some(current));
    }
}

#[test]
fn startup_live_process_exits_without_changes() {
    for restore in [false, true] {
        for current in [false, true] {
            let text = file(PID, CREATED, restore);
            let r = select_startup(Some(&text), current, |pid| {
                assert_eq!(pid, PID);
                Some(CREATED)
            });
            assert_eq!(r, Startup::AnotherInstance);
            assert_eq!(r.restore_autohide(), None);
        }
    }
}

#[test]
fn startup_process_gone_adopts_by_restore_rule() {
    // (file, current) -> file && current
    for (restore, current, want) in [
        (false, false, false),
        (false, true, false),
        (true, false, false),
        (true, true, true),
    ] {
        let text = file(PID, CREATED, restore);
        let r = select_startup(Some(&text), current, |_| None);
        assert_eq!(
            r,
            Startup::Recovered {
                restore_autohide: want
            },
            "file={restore} current={current}"
        );
        assert_eq!(r.restore_autohide(), Some(want));
    }
}

#[test]
fn startup_pid_reuse_is_a_stale_file() {
    // Same pid alive, different creation time: previous run is gone.
    for current in [false, true] {
        let text = file(PID, CREATED, true);
        let r = select_startup(Some(&text), current, |_| Some(CREATED + 1));
        assert_eq!(
            r,
            Startup::Recovered {
                restore_autohide: current
            }
        );
    }
}

#[test]
fn startup_stale_file_forced_on_with_current_on_keeps_original_on() {
    // Crash while forced on: file says the user's original was on, current is the forced on.
    let text = file(PID, CREATED, true);
    assert_eq!(
        select_startup(Some(&text), true, |_| None),
        Startup::Recovered {
            restore_autohide: true
        }
    );
    // File says original off: forced on must not become the new "original".
    let text = file(PID, CREATED, false);
    assert_eq!(
        select_startup(Some(&text), true, |_| None),
        Startup::Recovered {
            restore_autohide: false
        }
    );
}

#[test]
fn startup_unparsable_uses_current() {
    for current in [false, true] {
        for text in ["", "garbage", "format=1\npid=1\n"] {
            let r = select_startup(Some(text), current, |_| {
                panic!("unparsable: no process lookup")
            });
            assert_eq!(
                r,
                Startup::Corrupt {
                    restore_autohide: current
                }
            );
            assert_eq!(r.restore_autohide(), Some(current));
        }
    }
}

// --- restore rule (6.7), all four input pairs ---

#[test]
fn restore_rule_all_pairs() {
    assert!(!restore_value(false, false)); // user wants off, state off
    assert!(!restore_value(false, true)); // user wants off, forced on: put back off
    assert!(!restore_value(true, false)); // user turned it off meanwhile: off wins
    assert!(restore_value(true, true)); // original on, still on
}

// --- build floor (section 14) ---

#[test]
fn build_floor() {
    assert_eq!(MIN_BUILD, 26100);
    for below in [0, 19045, 22000, 22621, 22631, 26099] {
        assert!(!build_supported(below), "{below}");
    }
    for ok in [26100, 26200, 26300, 28000, u32::MAX] {
        assert!(build_supported(ok), "{ok}");
    }
}
