//! Enter: what the selection does (§8.3), and the usage records (§4.1).

use crate::catalog::{Entry, Kind};
use crate::intent::{Intent, Target};
use crate::nav::EnterResult;
use crate::view::{Focus, FooterItem, Row};

use super::refusal;
use super::{Outcome, Session};

/// Keys whose picks are recorded: apps, Settings pages, Control Panel items and places. Never files, never actions.
fn is_pick_key(key: &str) -> bool {
    ["app:", "set:", "cpl:", "place:"]
        .iter()
        .any(|p| key.starts_with(p))
}

impl Session {
    /// Enter, with Ctrl (open the file's location) and Shift (run as administrator) already told apart.
    ///
    /// Two guards come first. The Enter right after the armed row vanished is ignored. A plain Enter on the armed row
    /// before the confirm delay has passed is ignored too, whatever the row: it is the Enter that opened the panel
    /// or a double press, not a decision.
    pub(super) fn enter_key(&mut self, ctrl: bool, shift: bool, now_ms: u64, o: &mut Outcome) {
        if std::mem::take(&mut self.ignore_enter) {
            return;
        }
        let selected = self.nav.focus();
        if !ctrl && selected.is_some_and(|f| self.confirms_too_soon(f, now_ms)) {
            return;
        }
        if ctrl {
            self.nav.disarm();
            self.ctrl_enter(shift, o);
        } else if shift && self.target_row().is_some_and(|r| r.kind == Kind::Window) {
            self.open_new_window(o);
        } else {
            // `Nav::enter` finds the arming the second Enter needs: it is not ended before.
            self.activate(now_ms, o);
        }
    }

    /// Enter or a click on the selection. A power row or a program that needs a second Enter is armed by the first
    /// one (a program with windows is asked to close then); an elevated program only gets a note.
    pub(super) fn activate(&mut self, now_ms: u64, o: &mut Outcome) {
        if self.refuse_elevated() {
            return;
        }
        match self.nav.enter(&self.rows, now_ms) {
            EnterResult::Armed => {
                self.armed_at = Some(now_ms);
                self.armed_process(o);
            }
            EnterResult::Nothing => {}
            EnterResult::Act => self.act_on_selection(o),
        }
    }

    fn act_on_selection(&mut self, o: &mut Outcome) {
        match self.nav.focus() {
            Some(Focus::Row(i)) => {
                if let Some(row) = self.rows.get(i).cloned() {
                    self.act_row(&row, o);
                }
            }
            Some(Focus::Tile(i)) => {
                if let Some(tile) = self.pins.get(i) {
                    o.intents = self.open_intents(&tile.key, tile.launch.clone());
                    o.close = true;
                }
            }
            Some(Focus::Footer(FooterItem::WindowsStart)) => {
                o.intents.push(Intent::WindowsStart);
                o.close = true;
            }
            Some(Focus::Footer(item)) => self.open_menu(Focus::Footer(item)),
            Some(Focus::Field) | None => {}
        }
    }

    fn act_row(&mut self, row: &Row, o: &mut Outcome) {
        match row.kind {
            Kind::Calc => {
                if let Some(a) = &self.answer {
                    o.intents.push(Intent::Copy {
                        text: a.text.clone(),
                    });
                }
            }
            Kind::Action => {
                self.act_power(&row.key, o);
                return;
            }
            Kind::App | Kind::Setting | Kind::ControlPanel | Kind::Place => {
                let Some(entry) = self.entry(&row.key) else {
                    return;
                };
                o.intents = self.open_intents(&entry.key, entry.launch.clone());
            }
            Kind::File | Kind::Recent => {
                let Some(path) = row.key.strip_prefix("file:") else {
                    return;
                };
                o.intents.push(Intent::Open {
                    key: row.key.clone(),
                    launch: Target::Path(path.to_owned()),
                });
            }
            // These set `close` themselves: a window switches, a command and the web open, a program stays listed.
            Kind::Window => return self.act_window(row, o),
            Kind::Command => return self.act_command(row, false, o),
            Kind::Process => return self.act_process(row, o),
            Kind::Web => return self.act_web(o),
        }
        o.close = true;
    }

    /// A power row's second Enter. The "anyway" twin is the forced action, reported on its own; its key counts only
    /// while it is this session's refusal row.
    fn act_power(&self, key: &str, o: &mut Outcome) {
        let Some(power) = refusal::power_of(key) else {
            return;
        };
        if refusal::anyway_power(key).is_some() {
            if !self.refusal.is_some_and(|r| r.row().key == key) {
                return;
            }
            o.forced_power = Some(power);
        } else {
            o.intents.push(Intent::Power(power));
        }
        o.close = true;
    }

    /// Ctrl+Enter (`admin` false): select the file in Explorer; Ctrl+Shift+Enter: run the app as administrator.
    /// Files, apps with a path and pins only (never Control Panel items or places, which carry no file to locate).
    pub(super) fn locate(&self, admin: bool, o: &mut Outcome) {
        let path = match self.nav.focus() {
            Some(Focus::Row(i)) => self.rows.get(i).and_then(|r| self.row_path(r, admin)),
            Some(Focus::Tile(i)) => self.pins.get(i).and_then(|t| t.admin_path.clone()),
            _ => None,
        };
        let Some(path) = path else {
            return;
        };
        o.intents.push(if admin {
            Intent::RunAsAdmin { path }
        } else {
            Intent::Locate { path }
        });
        o.close = true;
    }

    /// The file a row stands for: its own path (files only for "locate") or an app's target.
    fn row_path(&self, row: &Row, admin: bool) -> Option<String> {
        match row.kind {
            Kind::File | Kind::Recent if !admin => row.key.strip_prefix("file:").map(str::to_owned),
            Kind::App => self.entry(&row.key)?.admin_path.clone(),
            _ => None,
        }
    }

    /// The catalog entry of a row key.
    pub(super) fn entry(&self, key: &str) -> Option<&Entry> {
        self.catalog.entries.iter().find(|e| e.key == key)
    }

    /// Opening `key`: a usage record (apps, Settings pages, Control Panel items; with the history on) and the open.
    pub(super) fn open_intents(&self, key: &str, launch: Target) -> Vec<Intent> {
        let mut intents = Vec::new();
        if self.facts.history && is_pick_key(key) {
            intents.push(Intent::Picked {
                query: self.folded.text.clone(),
                key: key.to_owned(),
            });
        }
        intents.push(Intent::Open {
            key: key.to_owned(),
            launch,
        });
        intents
    }
}
