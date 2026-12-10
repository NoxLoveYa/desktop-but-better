use std::time::Instant;

use dbb_launcher::catalog::Engine;
use dbb_win::process::ProcInfo;

use super::*;
use crate::apps::AppId;
use crate::launcher::act::{run as run_intent, Ctx};
use crate::launcher::commands::run::RunError;
use crate::launcher::commands::{Owners, State};
use crate::launcher::history::History;
use crate::launcher::pins::Pins;
use crate::launcher::power::PowerState;
use crate::launcher::sources::Mailbox;
use crate::launcher::testutil::{Call, FakeRunner, FakeWinEnv, TempDir};

struct Rig {
    runner: FakeRunner,
    mail: Arc<Mailbox>,
    history: History,
    pins: Pins,
    power: PowerState,
    cmd: State,
    generation: u64,
    _dir: TempDir,
}

impl Rig {
    fn new() -> Self {
        let dir = TempDir::new("extras");
        let mut history = History::new(Some(dir.path("launcher-history.json")));
        history.apply(true, true);
        let mut pins = Pins::new(Some(dir.path("settings.json")));
        pins.apply(&dbb_config::Settings::default());
        Self {
            runner: FakeRunner::new(),
            mail: Mailbox::new(|| true),
            history,
            pins,
            power: PowerState::default(),
            cmd: State {
                on: true,
                ..State::default()
            },
            generation: 0,
            _dir: dir,
        }
    }

    fn run(&mut self, intent: Intent) {
        let mut cx = Ctx {
            runner: &self.runner,
            mail: &self.mail,
            history: &mut self.history,
            pins: &mut self.pins,
            power: &mut self.power,
            index: None,
            query_generation: &mut self.generation,
            cmd: &mut self.cmd,
            day: 100,
            now: Instant::now(),
            tick: 4_242,
        };
        run_intent(&mut cx, intent);
    }

    fn calls(&self) -> Vec<Call> {
        self.runner.calls()
    }

    /// The listing the kill mode shows, and the windows of pid 100.
    fn list(&mut self, procs: Vec<ProcInfo>) {
        let token = self.cmd.procs.begin();
        self.cmd.procs.answered(token, procs);
    }
}

fn proc(pid: u32, image: &str, elevated: bool) -> ProcInfo {
    ProcInfo {
        pid,
        created: u64::from(pid) * 10,
        image: image.into(),
        path: Some(format!(r"C:\apps\{image}")),
        description: None,
        memory: None,
        elevated,
    }
}

fn r(pid: u32) -> ProcRef {
    ProcRef {
        pid,
        created: u64::from(pid) * 10,
    }
}

fn pipe(rig: &Rig) -> Vec<String> {
    rig.mail
        .drain()
        .into_iter()
        .map(|m| match m {
            Msg::Ran { line, tick, result } => format!("ran {line} {tick} {result:?}"),
            Msg::Ended { refused } => format!("ended {refused:?}"),
            Msg::Procs { answer, .. } => format!("procs {}", answer.map_or(0, |l| l.len())),
            other => format!("{other:?}"),
        })
        .collect()
}

#[test]
fn closing_a_window_posts_the_close_and_a_switch_never_reaches_the_runner() {
    let mut rig = Rig::new();
    rig.run(Intent::CloseWindow { hwnd: 77 });
    rig.run(Intent::Switch { hwnd: 77 });
    assert_eq!(rig.calls(), [Call::Close(77)]);
}

#[test]
fn a_run_goes_to_the_runner_and_its_answer_comes_back_with_the_enter_tick() {
    let mut rig = Rig::new();
    rig.run(Intent::Run {
        line: "notepad x.txt".into(),
        admin: true,
    });
    assert_eq!(
        rig.calls(),
        [Call::RunLine {
            line: "notepad x.txt".into(),
            admin: true
        }]
    );
    assert_eq!(pipe(&rig), ["ran notepad x.txt 4242 Ok(())"]);
    *rig.runner.run_answer.borrow_mut() = Err(RunError {
        code: 2,
        file: "nosuch".into(),
    });
    rig.run(Intent::Run {
        line: "nosuch".into(),
        admin: false,
    });
    assert_eq!(
        pipe(&rig),
        [r#"ran nosuch 4242 Err(RunError { code: 2, file: "nosuch" })"#]
    );
}

#[test]
fn a_forgotten_run_leaves_the_history() {
    let mut rig = Rig::new();
    rig.history.record_run("notepad", Instant::now());
    rig.history.record_run("cmd", Instant::now());
    rig.run(Intent::ForgetRun {
        line: "NOTEPAD".into(),
    });
    assert_eq!(rig.history.usage().runs(), ["cmd"]);
}

#[test]
fn only_a_search_url_opens_and_it_opens_through_the_runner() {
    let mut rig = Rig::new();
    let url = web::url(Engine::DuckDuckGo, "a b&c");
    rig.run(Intent::OpenUrl { url: url.clone() });
    assert_eq!(
        rig.calls(),
        [Call::Execute(
            Line {
                file: url,
                ..Line::default()
            },
            "web search"
        )]
    );
    for refused in [
        "http://duckduckgo.com/?q=x",
        "file:///C:/Windows/notepad.exe",
        "https://evil.example/?q=x",
        "https://duckduckgo.com/?q=x&y=z",
        "https://duckduckgo.com/?q=a b",
        "",
    ] {
        rig.run(Intent::OpenUrl {
            url: refused.into(),
        });
    }
    assert_eq!(rig.calls().len(), 1, "nothing else opened");
}

#[test]
fn an_elevated_end_runs_taskkill_from_system32_for_the_listed_elevated_processes_only() {
    let mut rig = Rig::new();
    rig.list(vec![
        proc(200, "tool.exe", true),
        proc(201, "tool.exe", true),
        proc(100, "notes.exe", false),
    ]);
    rig.run(Intent::EndElevated {
        procs: vec![r(200), r(201), r(100), r(4)],
    });
    let calls = rig.calls();
    let [Call::Execute(line, what)] = calls.as_slice() else {
        panic!("one hidden elevated line expected, got {calls:?}");
    };
    assert_eq!(line.file, r"C:\Windows\System32\taskkill.exe");
    assert_eq!(line.args.as_deref(), Some("/F /PID 200 /PID 201"));
    assert!(line.elevated && line.hidden);
    assert_eq!(*what, "elevated end");
}

#[test]
fn an_elevated_end_without_a_system_folder_or_a_listed_process_does_nothing() {
    let mut rig = Rig::new();
    rig.run(Intent::EndElevated {
        procs: vec![r(200)],
    });
    rig.list(vec![proc(200, "tool.exe", true)]);
    *rig.runner.system_dir.borrow_mut() = None;
    rig.run(Intent::EndElevated {
        procs: vec![r(200)],
    });
    assert!(rig.calls().is_empty());
}

#[test]
fn the_first_end_closes_the_windows_of_the_programs_and_the_second_ends_them() {
    let mut rig = Rig::new();
    rig.list(vec![
        proc(100, "notes.exe", false),
        proc(101, "notes.exe", false),
    ]);
    let mut env = FakeWinEnv::default();
    env.pids.insert(11, vec![100]);
    env.pids.insert(12, vec![101]);
    let entries = ["a", "b"].map(|n| crate::apps::SwitchEntry {
        hwnd: if n == "a" { 11 } else { 12 },
        app: AppId::from_path(&format!(r"C:\apps\{n}.exe")).unwrap(),
        title: String::new(),
        monitor: String::new(),
        minimized: false,
    });
    rig.cmd
        .procs
        .set_owners(Owners::collect(&entries, &mut env));
    rig.run(Intent::EndProcesses {
        procs: vec![r(100), r(101)],
        force: false,
    });
    assert_eq!(rig.calls(), [Call::Close(11), Call::Close(12)]);
    assert!(pipe(&rig).is_empty(), "nothing is read after a close");

    *rig.runner.end_refused.borrow_mut() = vec![r(101)];
    *rig.runner.end_list.borrow_mut() = vec![proc(101, "notes.exe", false)];
    rig.run(Intent::EndProcesses {
        procs: vec![r(100), r(101)],
        force: true,
    });
    assert_eq!(rig.calls().last(), Some(&Call::End(vec![r(100), r(101)])));
    assert_eq!(
        pipe(&rig),
        ["ended [ProcRef { pid: 101, created: 1010 }]", "procs 1"]
    );
}

#[test]
fn the_command_intents_do_nothing_while_the_commands_are_off() {
    let mut rig = Rig::new();
    rig.cmd.on = false;
    rig.list(vec![proc(200, "tool.exe", true)]);
    rig.run(Intent::Run {
        line: "cmd".into(),
        admin: false,
    });
    rig.run(Intent::EndProcesses {
        procs: vec![r(200)],
        force: true,
    });
    rig.run(Intent::EndElevated {
        procs: vec![r(200)],
    });
    rig.run(Intent::OpenUrl {
        url: web::url(Engine::Google, "x"),
    });
    assert!(rig.calls().is_empty());
    assert!(pipe(&rig).is_empty());
    rig.run(Intent::CloseWindow { hwnd: 5 });
    assert_eq!(
        rig.calls(),
        [Call::Close(5)],
        "windows are a separate setting"
    );
}
