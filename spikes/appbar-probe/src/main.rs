//! Spike S1b (docs/shell-design.md 9): measures what W4a needs to know about app-bar reservations.
//! Probe windows never activate and no input is sent. Every command ends with its reservations removed (a leftover
//! stale reservation is reported); the taskbar auto-hide value is restored.
//!
//! appbar-probe <command> [--dpi pmv2|system|unaware] [--autohide-taskbar] [--mon N] [--edge top|bottom] [--size PX]
//!                        [--moves N] [--activate] [--secs N]
//! commands: info | reserve | kill | fullscreen | autohide | move | restart-explorer | hold | restore-autohide

mod calc;
mod os;
mod scen;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let opt = |name: &str| args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)).cloned();
    let has = |name: &str| args.iter().any(|a| a == name);
    let num = |name: &str, d: usize| opt(name).and_then(|v| v.parse().ok()).unwrap_or(d);
    os::set_dpi(opt("--dpi").as_deref().unwrap_or("pmv2"));
    let mons = os::monitors();
    let cmd = args.first().map(String::as_str).unwrap_or("info");

    // `--autohide-taskbar`: run the command with explorer's taskbar in auto-hide (the state the guard puts it in).
    let _guard = (has("--autohide-taskbar") && cmd != "autohide").then(scen::AutohideGuard::set_on);

    match cmd {
        "info" => scen::info(&mons),
        "reserve" => scen::reserve(&mons),
        "kill" => scen::kill(&mons, num("--mon", 0)),
        "fullscreen" => scen::fullscreen(&mons, num("--mon", 1), has("--activate")),
        "autohide" => scen::autohide(&mons),
        "move" => scen::moves(&mons, num("--moves", 4)),
        "restart-explorer" => scen::restart_explorer(&mons),
        "hold" => scen::hold(
            &mons,
            num("--mon", 0),
            if opt("--edge").as_deref() == Some("top") { calc::Edge::Top } else { calc::Edge::Bottom },
            num("--size", 85) as i32,
            num("--secs", 60) as u64,
        ),
        "restore-autohide" => scen::restore_autohide(),
        other => {
            eprintln!("unknown command {other}");
            std::process::exit(2);
        }
    }
}
