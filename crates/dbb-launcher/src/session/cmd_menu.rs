//! The context menus of the rows of open windows, the `>` mode, the kill mode and the web search
//! (`docs/launcher-extras.md` §2.4, §3.2, §3.3.3).

use crate::catalog::Kind;
use crate::intent::Intent;
use crate::prefix::Mode;
use crate::view::{MenuItem, Row};
use crate::web;

use super::menu::item;
use super::modes::RUN_KEY;
use super::Session;

impl Session {
    /// The menu of a window, command, program or web row; empty for any other kind.
    pub(super) fn command_items(&self, row: &Row) -> Vec<MenuItem> {
        match row.kind {
            Kind::Window => self.window_items(row),
            Kind::Command => self.run_items(row),
            Kind::Process => self.process_items(row),
            Kind::Web => self.web_items(),
            _ => Vec::new(),
        }
    }

    /// Switch to, Close window (disabled for an elevated window), Open a new window (when the app is known).
    fn window_items(&self, row: &Row) -> Vec<MenuItem> {
        let Some(w) = self.window_of(&row.key) else {
            return Vec::new();
        };
        let close = Intent::CloseWindow { hwnd: w.hwnd };
        let mut items = vec![
            item("Switch to", Intent::Switch { hwnd: w.hwnd }, true),
            if w.elevated {
                item("Close window (needs administrator)", close, false)
            } else {
                item("Close window", close, true)
            },
        ];
        let entry = w.app_key.as_deref().and_then(|key| self.entry(key));
        if let Some(e) = entry {
            let open = Intent::Open {
                key: e.key.clone(),
                launch: e.launch.clone(),
            };
            items.push(item("Open a new window", open, true));
        }
        items
    }

    /// Run, Run as administrator, and for a history line Remove from history.
    fn run_items(&self, row: &Row) -> Vec<MenuItem> {
        let line = if row.key == RUN_KEY {
            match self.mode() {
                Mode::Run(arg) => arg.trim().to_owned(),
                _ => return Vec::new(),
            }
        } else {
            row.title.clone()
        };
        let run = |admin| Intent::Run {
            line: line.clone(),
            admin,
        };
        let mut items = vec![
            item("Run", run(false), true),
            item("Run as administrator", run(true), true),
        ];
        if row.key.starts_with("run:h:") {
            let forget = Intent::ForgetRun { line: line.clone() };
            items.push(item("Remove from history", forget, true));
        }
        items
    }

    /// End (asks the windows to close), End now (one pick forces: the menu is the confirmation), Open file location.
    /// An elevated program has only the Windows prompt.
    fn process_items(&self, row: &Row) -> Vec<MenuItem> {
        let Some(p) = self.proc_item(&row.key) else {
            return Vec::new();
        };
        let end = |force| Intent::EndProcesses {
            procs: p.procs.clone(),
            force,
        };
        let mut items = if p.elevated {
            let intent = Intent::EndElevated {
                procs: p.procs.clone(),
            };
            vec![item("End (asks for administrator)", intent, true)]
        } else {
            vec![
                item("End", end(false), true),
                item("End now", end(true), true),
            ]
        };
        let locate = Intent::Locate {
            path: p.path.clone().unwrap_or_default(),
        };
        items.push(item("Open file location", locate, p.path.is_some()));
        items
    }

    /// Search the web with the engine's results page.
    fn web_items(&self) -> Vec<MenuItem> {
        match self.mode() {
            Mode::Web(arg) if !arg.is_empty() => {
                let url = web::url(self.facts.engine, arg);
                vec![item("Search the web", Intent::OpenUrl { url }, true)]
            }
            _ => Vec::new(),
        }
    }
}
