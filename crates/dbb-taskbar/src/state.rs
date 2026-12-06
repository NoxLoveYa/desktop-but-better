//! PURE state-file model: parse and serialize, startup selection, restore rule, build floor check
//! (docs/taskbar-hide-restore.md 6.1, 6.7, section 14). Build step 2. No OS calls; compiles and tests on any OS.

use crate::{Error, Result};

/// The only `format=` value this build reads and writes (6.1).
pub const STATE_FORMAT: u32 = 1;

/// Minimum Windows build `dbb` hides the taskbar on: 26100 (24H2), decision D1 (section 14).
pub const MIN_BUILD: u32 = 26100;

/// Contents of `taskbar-state.txt` (6.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StateFile {
    /// Process id of the instance that wrote the file.
    pub pid: u32,
    /// Creation time of that process (`FILETIME` as u64), protects against PID reuse.
    pub pid_created: u64,
    /// The auto-hide value to put back on restore (6.1, 6.7).
    pub restore_autohide: bool,
}

/// Parses the state file text. Unknown keys are ignored. A missing or wrong `format`, a missing known key, an
/// unparsable value or a line without `=` is an [`Error::StateFile`]. A repeated key: the last one wins.
pub fn parse(text: &str) -> Result<StateFile> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut format = None;
    let mut pid = None;
    let mut pid_created = None;
    let mut restore = None;
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let (key, value) = line
            .split_once('=')
            .ok_or_else(|| Error::StateFile(format!("line without '=': {line:?}")))?;
        let (key, value) = (key.trim(), value.trim());
        match key {
            "format" => format = Some(num::<u32>(key, value)?),
            "pid" => pid = Some(num::<u32>(key, value)?),
            "pid_created" => pid_created = Some(num::<u64>(key, value)?),
            "restore_autohide" => {
                restore = Some(match value {
                    "0" => false,
                    "1" => true,
                    _ => {
                        return Err(Error::StateFile(format!(
                            "restore_autohide must be 0 or 1, got {value:?}"
                        )))
                    }
                })
            }
            _ => {}
        }
    }
    match format {
        Some(STATE_FORMAT) => {}
        Some(other) => return Err(Error::StateFile(format!("unsupported format {other}"))),
        None => return Err(Error::StateFile("missing key: format".into())),
    }
    Ok(StateFile {
        pid: pid.ok_or_else(|| Error::StateFile("missing key: pid".into()))?,
        pid_created: pid_created
            .ok_or_else(|| Error::StateFile("missing key: pid_created".into()))?,
        restore_autohide: restore
            .ok_or_else(|| Error::StateFile("missing key: restore_autohide".into()))?,
    })
}

fn num<T: std::str::FromStr>(key: &str, value: &str) -> Result<T> {
    value
        .parse()
        .map_err(|_| Error::StateFile(format!("{key}: not a number: {value:?}")))
}

/// The file text for `s`, in the layout of 6.1 (the caller writes it atomically).
pub fn serialize(s: &StateFile) -> String {
    format!(
        "format={STATE_FORMAT}\npid={}\npid_created={}\nrestore_autohide={}\n",
        s.pid,
        s.pid_created,
        u8::from(s.restore_autohide)
    )
}

/// Result of the startup selection (6.1). The caller logs and rewrites the file with its own pid.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Startup {
    /// No state file: clean start. `restore_autohide` is the current auto-hide bit.
    Fresh { restore_autohide: bool },
    /// The file names a live process: exit without changes.
    AnotherInstance,
    /// Previous run ended uncleanly: adopt the file by the restore rule. The caller logs `warn`
    /// "recovered from unclean exit".
    Recovered { restore_autohide: bool },
    /// The file could not be parsed: use the current state. The caller logs `error`.
    Corrupt { restore_autohide: bool },
}

impl Startup {
    /// The value to record as `restore_autohide`, or `None` when this instance must exit.
    pub fn restore_autohide(self) -> Option<bool> {
        match self {
            Startup::Fresh { restore_autohide }
            | Startup::Recovered { restore_autohide }
            | Startup::Corrupt { restore_autohide } => Some(restore_autohide),
            Startup::AnotherInstance => None,
        }
    }
}

/// Startup selection table of 6.1.
///
/// - `file`: the state file text, `None` when the file is absent.
/// - `current`: the current `ABM_GETSTATE` auto-hide bit.
/// - `process_created`: creation time of the live process with the given pid, `None` when no such process exists or
///   it cannot be queried. Only called when the file parses. A different creation time means PID reuse: the process
///   in the file is gone.
pub fn select_startup(
    file: Option<&str>,
    current: bool,
    process_created: impl FnOnce(u32) -> Option<u64>,
) -> Startup {
    let Some(text) = file else {
        return Startup::Fresh {
            restore_autohide: current,
        };
    };
    let Ok(state) = parse(text) else {
        return Startup::Corrupt {
            restore_autohide: current,
        };
    };
    if process_created(state.pid) == Some(state.pid_created) {
        Startup::AnotherInstance
    } else {
        Startup::Recovered {
            restore_autohide: restore_value(state.restore_autohide, current),
        }
    }
}

/// Restore rule (6.7): the auto-hide value every restore path puts back, `restore_autohide && current`. While `dbb`
/// holds auto-hide on, a user can only have changed it to off, and off wins.
pub fn restore_value(restore_autohide: bool, current: bool) -> bool {
    restore_autohide && current
}

/// Build floor check (section 14): `build >= 26100`, so 26100, 26200, 26300 and 28000 pass.
pub fn build_supported(build: u32) -> bool {
    build >= MIN_BUILD
}

#[cfg(test)]
mod tests {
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
}
