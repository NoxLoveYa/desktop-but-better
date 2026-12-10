//! layout-probe (spike S1, docs/status-items-extra.md 4.2 to 4.5 and 8): which signals fire when another
//! process changes the keyboard layout, what the TSF list costs, and how a pick reaches another app.
//!
//!   layout-probe list                                  TSF list, fallback list, names, timing (read only)
//!   layout-probe watch                                 K1/K2/K3/K8 signals and the foreground's layout until Ctrl+C
//!   layout-probe switch [--after 3] post|tsf <index>   applies entry <index> of `list` to the app in front after N s
//!
//! `list` and `watch` only read and listen: no input, no foreground, no window shown. `switch` changes the layout
//! of the app you click, on purpose.

#[macro_use]
mod clock;
mod list;
mod names;
mod pump;
mod read;
mod sink;
mod switch;
mod watch;
mod win;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let result = match args.first().map(String::as_str) {
        Some("list") => list::run(),
        Some("watch") => watch::run(),
        Some("switch") => switch::parse(&args[1..]).and_then(switch::run),
        _ => Err(
            "usage: layout-probe list | watch | switch [--after <secs>] post|tsf <index>".into(),
        ),
    };
    if let Err(e) = result {
        eprintln!("error: {e}");
        std::process::exit(1);
    }
}
