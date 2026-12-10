use dbb_launcher::catalog::Tile;
use dbb_launcher::intent::PinList;
use dbb_win::session::PowerError;

use super::*;
use crate::launcher::sources::Msg;
use crate::launcher::testutil::{Call, FakeIndex, FakeRunner, TempDir};

/// Everything an intent may touch, over the fakes.
struct Rig {
    runner: FakeRunner,
    index: FakeIndex,
    mail: Arc<Mailbox>,
    history: History,
    pins: Pins,
    power: PowerState,
    cmd: State,
    generation: u64,
    search_on: bool,
    dir: TempDir,
}

impl Rig {
    fn new() -> Self {
        let dir = TempDir::new("act");
        let mut history = History::new(Some(dir.path("launcher-history.json")));
        history.apply(true, true);
        let mut pins = Pins::new(Some(dir.path("settings.json")));
        pins.apply(&dbb_config::Settings::default());
        Self {
            runner: FakeRunner::new(),
            index: FakeIndex::default(),
            mail: Mailbox::new(|| true),
            history,
            pins,
            power: PowerState::default(),
            cmd: State {
                on: true,
                ..State::default()
            },
            generation: 0,
            search_on: true,
            dir,
        }
    }

    fn run(&mut self, intent: Intent) -> Option<AppRequest> {
        let mut cx = Ctx {
            runner: &self.runner,
            mail: &self.mail,
            history: &mut self.history,
            pins: &mut self.pins,
            power: &mut self.power,
            index: self.search_on.then_some(&self.index as &dyn FileIndex),
            query_generation: &mut self.generation,
            cmd: &mut self.cmd,
            day: 100,
            now: Instant::now(),
            tick: 7,
        };
        run(&mut cx, intent)
    }

    fn calls(&self) -> Vec<Call> {
        self.runner.calls()
    }
}

fn open(key: &str, launch: Target) -> Intent {
    Intent::Open {
        key: key.into(),
        launch,
    }
}

#[test]
fn an_apps_folder_id_is_opened_only_as_an_apps_folder_item() {
    let mut rig = Rig::new();
    for id in [
        "Microsoft.WindowsCalculator_8wekyb3d8bbwe!App",
        r"C:\Windows\notepad.exe",
        "https://example.com/",
        r"{1AC14E77}\app\app.exe",
    ] {
        rig.run(open(&format!("app:{id}"), Target::AppsFolder(id.into())));
    }
    for call in rig.calls() {
        let Call::Launch(target) = call else {
            panic!("not a launch: {call:?}");
        };
        assert!(target.aumid.is_some(), "{target:?}");
        assert_eq!(target.path, None, "an id is never a path");
        assert_eq!(target.args, None);
    }
    assert_eq!(rig.calls().len(), 4);
}

#[test]
fn a_path_and_a_control_panel_parsing_name_open_by_path() {
    let mut rig = Rig::new();
    let cpl =
        "::{26EE0668-A00A-44D7-9371-BEB064C98683}\\0\\::{74246BFC-4C96-11D0-ABEF-0020AF6B0B7A}";
    rig.run(open(
        "file:C:\\a\\b.txt",
        Target::Path(r"C:\a\b.txt".into()),
    ));
    rig.run(open(&format!("cpl:{cpl}"), Target::Path(cpl.into())));
    assert_eq!(
        rig.calls(),
        vec![
            Call::Launch(LaunchTarget::from_path(r"C:\a\b.txt")),
            Call::Launch(LaunchTarget::from_path(cpl)),
        ]
    );
}

#[test]
fn only_an_app_is_launched_as_an_app_like_the_docks_click() {
    let mut rig = Rig::new();
    rig.run(open(
        r"app:C:\Tools\tool.exe",
        Target::Path(r"C:\Tools\tool.exe".into()),
    ));
    rig.run(open(
        "app:Contoso.C_abc!App",
        Target::AppsFolder("Contoso.C_abc!App".into()),
    ));
    rig.run(open(r"file:C:\a\b.txt", Target::Path(r"C:\a\b.txt".into())));
    rig.run(open("cpl:::{A}", Target::Path("::{A}".into())));
    rig.run(open("set:x", Target::Uri("ms-settings:display".into())));
    rig.run(Intent::AccountSettings);
    assert_eq!(
        *rig.runner.launched_as_app.borrow(),
        [true, true, false, false, false, false]
    );
}

#[test]
fn only_an_ms_settings_uri_is_opened() {
    let mut rig = Rig::new();
    rig.run(open(
        "set:ms-settings:display",
        Target::Uri("ms-settings:display".into()),
    ));
    rig.run(open("set:x", Target::Uri("MS-SETTINGS:about".into())));
    assert_eq!(rig.calls().len(), 2);
    for refused in [
        "SettingsPagePowerAndBattery",
        r"%windir%\system32\rundll32.exe shell32.dll,Control_RunDLL inetcpl.cpl,,0",
        "rundll32.exe shell32.dll,Control_RunDLL",
        "https://example.com/",
        "shell:Downloads",
        "ms-settingsx:display",
        "",
    ] {
        rig.run(open("set:x", Target::Uri(refused.into())));
    }
    assert_eq!(rig.calls().len(), 2, "nothing else reached the launcher");
}

#[test]
fn an_empty_target_is_never_opened() {
    let mut rig = Rig::new();
    // An action entry carries an empty path and is not meant to be opened.
    rig.run(open("act:lock", Target::Path(String::new())));
    rig.run(open("app:", Target::AppsFolder("  ".into())));
    assert!(rig.calls().is_empty());
}

#[test]
fn a_pin_with_arguments_opens_with_them() {
    let mut rig = Rig::new();
    let mut settings = dbb_config::Settings::default();
    settings.launcher.pinned = Some(vec![dbb_config::Pin {
        aumid: None,
        path: Some(r"C:\x\chrome.exe".into()),
        args: Some("--profile 2".into()),
        name: Some("Chrome".into()),
    }]);
    rig.pins.apply(&settings);
    rig.run(open(
        r"app:C:\x\chrome.exe",
        Target::Path(r"C:\x\chrome.exe".into()),
    ));
    let calls = rig.calls();
    let [Call::Launch(target)] = &calls[..] else {
        panic!("one launch expected");
    };
    assert_eq!(target.args.as_deref(), Some("--profile 2"));
}

#[test]
fn locate_selects_a_file_in_explorer_and_refuses_what_is_not_a_file_path() {
    let mut rig = Rig::new();
    rig.run(Intent::Locate {
        path: r"C:\a\b.txt".into(),
    });
    for refused in [
        "https://example.com/a",
        "::{26EE0668}",
        "shell:Downloads",
        r"\\?\C:\x",
    ] {
        rig.run(Intent::Locate {
            path: refused.into(),
        });
    }
    assert_eq!(rig.calls(), vec![Call::Reveal(r"C:\a\b.txt".into())]);
}

#[test]
fn run_as_administrator_takes_file_paths_only() {
    let mut rig = Rig::new();
    rig.run(Intent::RunAsAdmin {
        path: r"C:\Tools\tool.exe".into(),
    });
    for refused in [
        "Microsoft.Calc!App",
        "ms-settings:display",
        "https://example.com/x.exe",
        "",
    ] {
        rig.run(Intent::RunAsAdmin {
            path: refused.into(),
        });
    }
    assert_eq!(
        rig.calls(),
        vec![Call::Elevated(LaunchTarget::from_path(
            r"C:\Tools\tool.exe"
        ))]
    );
}

#[test]
fn copy_goes_to_the_clipboard_runner() {
    let mut rig = Rig::new();
    rig.run(Intent::Copy { text: "14".into() });
    assert_eq!(rig.calls(), vec![Call::Copy("14".into())]);
}

#[test]
fn account_settings_open_the_your_info_page() {
    let mut rig = Rig::new();
    rig.run(Intent::AccountSettings);
    assert_eq!(
        rig.calls(),
        vec![Call::Launch(LaunchTarget::from_path(
            "ms-settings:yourinfo"
        ))]
    );
}

#[test]
fn windows_start_comes_back_to_the_app_and_runs_nothing() {
    let mut rig = Rig::new();
    assert_eq!(
        rig.run(Intent::WindowsStart),
        Some(AppRequest::WindowsStart)
    );
    assert!(rig.calls().is_empty());
}

#[test]
fn every_power_intent_runs_its_plain_action_and_none_forces() {
    let pairs = [
        (Power::Lock, PowerAction::Lock),
        (Power::Sleep, PowerAction::Sleep),
        (Power::SignOut, PowerAction::SignOut),
        (Power::Restart, PowerAction::Restart),
        (Power::ShutDown, PowerAction::ShutDown),
        (Power::UpdateRestart, PowerAction::UpdateRestart),
        (Power::UpdateShutDown, PowerAction::UpdateShutDown),
    ];
    for (power, action) in pairs {
        let mut rig = Rig::new();
        assert_eq!(rig.run(Intent::Power(power)), None);
        assert_eq!(rig.calls(), vec![Call::Power(action)]);
        assert!(!action.forces_others());
    }
}

#[test]
fn a_power_intent_while_the_panel_is_open_waits_for_the_close() {
    let mut rig = Rig::new();
    rig.power.opened(Instant::now());
    rig.run(Intent::Power(Power::Restart));
    assert!(rig.calls().is_empty());
    let (power, action) = rig.power.closed().expect("queued");
    run_power(&rig.runner, &rig.mail, power, action);
    assert_eq!(rig.calls(), vec![Call::Power(PowerAction::Restart)]);
}

#[test]
fn the_answer_of_a_power_call_comes_back_through_the_mailbox() {
    let mut rig = Rig::new();
    *rig.runner.power_answer.borrow_mut() = Err(PowerError::OthersSignedIn);
    rig.run(Intent::Power(Power::ShutDown));
    let mut msgs = rig.mail.drain();
    assert_eq!(msgs.len(), 1);
    match msgs.remove(0) {
        Msg::Power { action, result } => {
            assert_eq!(action, Power::ShutDown);
            assert_eq!(result, Err(PowerError::OthersSignedIn));
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_plain_power_intent_forgets_an_old_refusal() {
    let mut rig = Rig::new();
    let t0 = Instant::now();
    let refusal = crate::launcher::power::Refusal {
        action: Power::Restart,
        kind: crate::launcher::power::RefusalKind::OthersSignedIn,
        text: String::new(),
    };
    rig.power.refused(refusal, t0);
    rig.run(Intent::Power(Power::Restart));
    assert_eq!(rig.power.take_anyway(Power::Restart, t0), None);
}

fn tile(path: &str) -> Tile {
    Tile {
        key: format!("app:{path}"),
        name: "T".into(),
        launch: Target::Path(path.into()),
        admin_path: Some(path.into()),
    }
}

#[test]
fn pin_intents_write_the_settings_file() {
    let mut rig = Rig::new();
    let file = rig.dir.path("settings.json");
    let pinned = |file: &std::path::Path| dbb_config::load(file).unwrap().settings;
    rig.run(Intent::SetPin {
        list: PinList::Launcher,
        tile: tile(r"C:\a.exe"),
        on: true,
    });
    rig.run(Intent::SetPin {
        list: PinList::Launcher,
        tile: tile(r"C:\b.exe"),
        on: true,
    });
    rig.run(Intent::MovePin { from: 1, to: 0 });
    let own = pinned(&file).launcher.pinned.unwrap();
    assert_eq!(own[0].path.as_deref(), Some(r"C:\b.exe"));
    assert_eq!(own[1].path.as_deref(), Some(r"C:\a.exe"));
    rig.run(Intent::SetPin {
        list: PinList::Dock,
        tile: tile(r"C:\a.exe"),
        on: true,
    });
    assert_eq!(pinned(&file).dock.pinned.len(), 1);
    assert_eq!(rig.pins.tiles().len(), 2);
    assert!(rig.calls().is_empty(), "pinning launches nothing");
}

#[test]
fn a_pick_is_recorded_with_its_folded_query() {
    let mut rig = Rig::new();
    rig.run(Intent::Picked {
        query: "Café".into(),
        key: "app:cafe".into(),
    });
    assert_eq!(rig.history.usage().learned("cafe"), Some("app:cafe"));
    assert!(rig.history.deadline().is_some());
}

#[test]
fn a_pick_of_a_file_is_never_recorded() {
    let mut rig = Rig::new();
    rig.run(Intent::Picked {
        query: "plan".into(),
        key: r"file:C:\secret\plan.docx".into(),
    });
    assert!(rig.history.usage().is_empty());
    assert_eq!(rig.history.deadline(), None);
}

#[test]
fn nothing_is_recorded_while_the_history_is_off() {
    let mut rig = Rig::new();
    rig.history.apply(true, false);
    rig.run(Intent::Picked {
        query: "n".into(),
        key: "app:notepad".into(),
    });
    assert!(rig.history.usage().is_empty());
}

fn query(generation: u64, sql: &str) -> Intent {
    Intent::FileQuery {
        generation,
        sql: sql.into(),
    }
}

#[test]
fn a_file_query_reaches_the_index_and_the_newest_generation_is_remembered() {
    let mut rig = Rig::new();
    rig.run(query(7, "SELECT TOP 6 1"));
    rig.run(query(5, "SELECT TOP 6 2"));
    rig.run(query(9, "SELECT TOP 6 3"));
    assert_eq!(rig.generation, 9);
    let asked: Vec<u64> = rig.index.queries.borrow().iter().map(|(g, _)| *g).collect();
    assert_eq!(asked, [7, 5, 9], "the index orders its own requests");
}

#[test]
fn a_file_query_is_dropped_while_file_search_is_off_or_when_it_is_empty_or_huge() {
    let mut rig = Rig::new();
    rig.search_on = false;
    rig.run(query(1, "SELECT TOP 6 1"));
    rig.search_on = true;
    rig.run(query(2, ""));
    rig.run(query(3, &"x".repeat(MAX_SQL_BYTES + 1)));
    assert!(rig.index.queries.borrow().is_empty());
    assert_eq!(rig.generation, 0);
}
