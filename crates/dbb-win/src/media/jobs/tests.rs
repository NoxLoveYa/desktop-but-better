use super::*;
use crate::media::state::Repeat;

/// A short name per job, to compare lists.
fn names(jobs: &[Job]) -> Vec<String> {
    jobs.iter()
        .map(|j| match j {
            Job::Stop => "stop".into(),
            Job::Sessions => "sessions".into(),
            Job::Current => "current".into(),
            Job::Props(id) => format!("props{id}"),
            Job::Playback(id) => format!("playback{id}"),
            Job::Timeline { id, arrived } => format!("timeline{id}@{arrived}"),
            Job::Command { id, command } => format!("command{id}:{command:?}"),
            Job::TimelineWanted(on) => format!("wanted:{on}"),
            Job::Shown(id) => format!("shown:{id:?}"),
            Job::CoverPx { small, big } => format!("px:{small:?}/{big:?}"),
            Job::Refresh => "refresh".into(),
            Job::CommandDone { id, what, ok } => format!("done{id}:{what}:{ok}"),
            _ => "other".into(),
        })
        .collect()
}

#[test]
fn a_burst_of_one_kind_and_session_is_one_job() {
    let burst = vec![
        Job::Props(1),
        Job::Playback(1),
        Job::Props(1),
        Job::Props(2),
        Job::Playback(1),
        Job::Props(1),
    ];
    assert_eq!(
        names(&coalesce(burst)),
        ["props2", "playback1", "props1"],
        "the latest of each, in order of arrival"
    );
}

#[test]
fn other_sessions_and_kinds_do_not_replace_each_other() {
    let burst = vec![
        Job::Props(1),
        Job::Props(2),
        Job::Playback(1),
        Job::Sessions,
        Job::Current,
    ];
    assert_eq!(
        names(&coalesce(burst)),
        ["props1", "props2", "playback1", "sessions", "current"]
    );
}

#[test]
fn a_timeline_burst_keeps_the_latest_arrival() {
    let burst = vec![
        Job::Timeline { id: 3, arrived: 10 },
        Job::Timeline { id: 4, arrived: 11 },
        Job::Timeline { id: 3, arrived: 12 },
    ];
    assert_eq!(names(&coalesce(burst)), ["timeline4@11", "timeline3@12"]);
}

#[test]
fn settings_calls_keep_the_last_value() {
    let burst = vec![
        Job::TimelineWanted(true),
        Job::Shown(Some(1)),
        Job::CoverPx {
            small: Some(20),
            big: None,
        },
        Job::TimelineWanted(false),
        Job::Shown(Some(2)),
        Job::CoverPx {
            small: Some(40),
            big: Some(272),
        },
        Job::Refresh,
        Job::Refresh,
    ];
    assert_eq!(
        names(&coalesce(burst)),
        [
            "wanted:false",
            "shown:Some(2)",
            "px:Some(40)/Some(272)",
            "refresh"
        ]
    );
}

#[test]
fn commands_are_never_merged_and_keep_their_order() {
    let burst = vec![
        Job::Command {
            id: 1,
            command: Command::Shuffle(true),
        },
        Job::Command {
            id: 1,
            command: Command::Shuffle(false),
        },
        Job::Command {
            id: 1,
            command: Command::Repeat(Repeat::List),
        },
        Job::CommandDone {
            id: 1,
            what: "next",
            ok: true,
        },
        Job::CommandDone {
            id: 1,
            what: "next",
            ok: true,
        },
    ];
    assert_eq!(
        names(&coalesce(burst)),
        [
            "command1:Shuffle(true)",
            "command1:Shuffle(false)",
            "command1:Repeat(List)",
            "done1:next:true",
            "done1:next:true"
        ]
    );
}

#[test]
fn a_stop_ends_the_list() {
    let burst = vec![Job::Props(1), Job::Stop, Job::Props(2), Job::Sessions];
    assert_eq!(names(&coalesce(burst)), ["props1", "stop"]);
    assert!(coalesce(Vec::new()).is_empty());
}
