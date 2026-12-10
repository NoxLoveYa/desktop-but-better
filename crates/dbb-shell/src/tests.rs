use super::*;

fn args(list: &[&str]) -> Result<Command, String> {
    parse_args(list.iter().map(|s| s.to_string()))
}

#[test]
fn no_arguments_launch_the_guard() {
    assert_eq!(args(&[]), Ok(Command::Launch));
}

#[test]
fn the_two_modes() {
    assert_eq!(
        args(&["--standalone"]),
        Ok(Command::Run(Mode::Standalone, DevOpts::default()))
    );
    assert_eq!(
        args(&["--guard", "263720"]),
        Ok(Command::Run(Mode::Guard(263720), DevOpts::default()))
    );
}

#[test]
fn standalone_takes_the_development_options() {
    let dev = DevOpts {
        only_monitor: Some(monitors::Only::Secondary),
        run_secs: Some(20),
        ..DevOpts::default()
    };
    assert_eq!(
        args(&[
            "--standalone",
            "--only-monitor",
            "secondary",
            "--run-secs",
            "20"
        ]),
        Ok(Command::Run(Mode::Standalone, dev))
    );
    let dev = DevOpts {
        only_monitor: Some(monitors::Only::Device("DISPLAY2".into())),
        ..DevOpts::default()
    };
    assert_eq!(
        args(&["--standalone", "--only-monitor", "DISPLAY2"]),
        Ok(Command::Run(Mode::Standalone, dev))
    );
    let dev = DevOpts {
        sim_cursor: vec![(2, monitors::Only::Secondary), (8, monitors::Only::Primary)],
        ..DevOpts::default()
    };
    assert_eq!(
        args(&["--standalone", "--sim-cursor", "secondary@2,primary@8"]),
        Ok(Command::Run(Mode::Standalone, dev))
    );
    assert!(args(&["--standalone", "--sim-cursor", "secondary"]).is_err());
    assert!(args(&["--guard", "1", "--sim-cursor", "primary@1"]).is_err());
    let dev = DevOpts {
        show_label: Some(2),
        ..DevOpts::default()
    };
    assert_eq!(
        args(&["--standalone", "--show-label", "2"]),
        Ok(Command::Run(Mode::Standalone, dev))
    );
    assert!(args(&["--standalone", "--show-label", "x"]).is_err());
    let dev = DevOpts {
        open_popover: Some(app::DevPopover::About),
        ..DevOpts::default()
    };
    assert_eq!(
        args(&["--standalone", "--open-popover", "about"]),
        Ok(Command::Run(Mode::Standalone, dev))
    );
    let dev = DevOpts {
        open_popover: Some(app::DevPopover::Volume),
        ..DevOpts::default()
    };
    assert_eq!(
        args(&["--standalone", "--open-popover", "volume"]),
        Ok(Command::Run(Mode::Standalone, dev))
    );
    let dev = DevOpts {
        open_popover: Some(app::DevPopover::Network),
        ..DevOpts::default()
    };
    assert_eq!(
        args(&["--standalone", "--open-popover", "network"]),
        Ok(Command::Run(Mode::Standalone, dev))
    );
    let dev = DevOpts {
        open_popover: Some(app::DevPopover::Battery),
        ..DevOpts::default()
    };
    assert_eq!(
        args(&["--standalone", "--open-popover", "battery"]),
        Ok(Command::Run(Mode::Standalone, dev))
    );
    let dev = DevOpts {
        open_popover: Some(app::DevPopover::Display),
        ..DevOpts::default()
    };
    assert_eq!(
        args(&["--standalone", "--open-popover", "display"]),
        Ok(Command::Run(Mode::Standalone, dev))
    );
    let dev = DevOpts {
        pin_popovers: vec![app::DevPopover::Display],
        ..DevOpts::default()
    };
    assert_eq!(
        args(&["--guard", "3", "--pin-popover", "display"]),
        Ok(Command::Run(Mode::Guard(3), dev))
    );
    assert!(args(&["--standalone", "--open-popover", "menu"]).is_err());
    assert!(args(&["--guard", "1", "--open-popover", "about"]).is_err());
    assert!(args(&["--standalone", "--only-monitor"]).is_err());
    assert!(args(&["--standalone", "--run-secs", "0"]).is_err());
    assert!(args(&["--standalone", "--run-secs", "x"]).is_err());
    let dev = DevOpts {
        only_monitor: Some(monitors::Only::Device("DISPLAY2".into())),
        simulate_removal: Some(5),
        ..DevOpts::default()
    };
    assert_eq!(
        args(&[
            "--standalone",
            "--only-monitor",
            "DISPLAY2",
            "--simulate-removal",
            "5"
        ]),
        Ok(Command::Run(Mode::Standalone, dev))
    );
    assert!(args(&["--standalone", "--simulate-removal", "0"]).is_err());
    assert!(args(&["--guard", "1", "--simulate-removal", "5"]).is_err());
    assert!(args(&["--guard", "1", "--only-monitor", "primary"]).is_err());
}

#[test]
fn the_keyboard_bluetooth_and_stats_popovers_can_be_opened_and_pinned_from_the_command_line() {
    for (name, kind) in [
        ("keyboard", app::DevPopover::Keyboard),
        ("bluetooth", app::DevPopover::Bluetooth),
        ("stats", app::DevPopover::Stats),
    ] {
        let dev = DevOpts {
            pin_popovers: vec![kind],
            ..DevOpts::default()
        };
        assert_eq!(
            args(&["--guard", "3", "--pin-popover", name]),
            Ok(Command::Run(Mode::Guard(3), dev)),
            "--pin-popover {name}"
        );
        let dev = DevOpts {
            open_popover: Some(kind),
            ..DevOpts::default()
        };
        assert_eq!(
            args(&["--standalone", "--open-popover", name]),
            Ok(Command::Run(Mode::Standalone, dev)),
            "--open-popover {name}"
        );
    }
}

#[test]
fn pin_popover_is_repeatable_and_works_standalone_and_under_the_guard() {
    use app::DevPopover::{Battery, Calendar, Volume};
    let dev = DevOpts {
        pin_popovers: vec![Calendar, Volume],
        ..DevOpts::default()
    };
    assert_eq!(
        args(&[
            "--standalone",
            "--pin-popover",
            "calendar",
            "--pin-popover",
            "volume"
        ]),
        Ok(Command::Run(Mode::Standalone, dev.clone()))
    );
    assert_eq!(
        args(&[
            "--guard",
            "7",
            "--pin-popover",
            "calendar",
            "--pin-popover",
            "volume"
        ]),
        Ok(Command::Run(Mode::Guard(7), dev))
    );
    // A repeat is one pin; all five widgets are known; the other development options mix in (standalone only).
    let dev = DevOpts {
        pin_popovers: vec![Battery],
        ..DevOpts::default()
    };
    assert_eq!(
        args(&[
            "--standalone",
            "--pin-popover",
            "battery",
            "--pin-popover",
            "battery"
        ]),
        Ok(Command::Run(Mode::Standalone, dev))
    );
    for name in [
        "calendar", "volume", "network", "battery", "about", "tray", "media",
    ] {
        assert!(
            args(&["--standalone", "--pin-popover", name]).is_ok(),
            "{name}"
        );
    }
    let dev = DevOpts {
        pin_popovers: vec![Calendar],
        run_secs: Some(20),
        ..DevOpts::default()
    };
    assert_eq!(
        args(&[
            "--standalone",
            "--pin-popover",
            "calendar",
            "--run-secs",
            "20"
        ]),
        Ok(Command::Run(Mode::Standalone, dev))
    );
    assert!(args(&[
        "--guard",
        "7",
        "--pin-popover",
        "calendar",
        "--run-secs",
        "20"
    ])
    .is_err());
    assert!(args(&["--standalone", "--pin-popover", "menu"]).is_err());
    assert!(args(&["--standalone", "--pin-popover"]).is_err());
}

#[test]
fn bad_command_lines_are_errors() {
    assert!(args(&["--guard"]).is_err());
    assert!(args(&["--guard", "abc"]).is_err());
    assert!(args(&["--standalone", "--guard", "1"]).is_err());
    assert!(args(&["--nope"]).is_err());
}
