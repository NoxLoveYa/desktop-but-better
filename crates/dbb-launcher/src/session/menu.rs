//! The menu levels: the context menu per kind, the power menu and the account menu (§6, §7, §7.1).

use crate::catalog::{Kind, Tile};
use crate::intent::{Intent, PinList, Power, Target};
use crate::view::{Focus, FooterItem, Menu, MenuItem, Row};

use super::input::{VK_DOWN, VK_END, VK_ESCAPE, VK_HOME, VK_LEFT, VK_RETURN, VK_UP};
use super::{Outcome, Session};

pub(super) fn item(label: &str, intent: Intent, enabled: bool) -> MenuItem {
    MenuItem {
        label: label.to_owned(),
        intent,
        enabled,
    }
}

/// Whether a menu pick leaves the panel open: pins are written and come back as `set_pins`; a closed window, an
/// ended program and a forgotten run line show in the list at once.
fn keeps_panel(intent: &Intent) -> bool {
    matches!(
        intent,
        Intent::SetPin { .. }
            | Intent::MovePin { .. }
            | Intent::Picked { .. }
            | Intent::CloseWindow { .. }
            | Intent::EndProcesses { .. }
            | Intent::ForgetRun { .. }
    )
}

/// What the app rows of a menu need: the pin's data and the path of the program.
struct App<'a> {
    key: &'a str,
    name: &'a str,
    launch: &'a Target,
    path: Option<&'a str>,
}

impl Session {
    /// The menu of the selection (Shift+F10, the Menu key).
    pub(super) fn open_menu_for_selection(&mut self) {
        if let Some(f) = self.nav.focus() {
            self.open_menu(f);
        }
    }

    /// Opens the menu of `f`, when it has one.
    pub(super) fn open_menu(&mut self, f: Focus) {
        let items = match f {
            Focus::Footer(FooterItem::Power) => self.power_items(),
            Focus::Footer(FooterItem::Account) => account_items(),
            Focus::Footer(FooterItem::WindowsStart) | Focus::Field => Vec::new(),
            Focus::Row(i) => self
                .rows
                .get(i)
                .map(|r| self.row_items(r))
                .unwrap_or_default(),
            Focus::Tile(i) => self
                .pins
                .get(i)
                .map(|t| self.tile_items(t))
                .unwrap_or_default(),
        };
        if !items.is_empty() {
            let selected = items.iter().position(|m| m.enabled);
            self.view.menu = Some(Menu {
                anchor: f,
                items,
                selected,
            });
        }
    }

    pub(super) fn close_menu(&mut self) {
        self.view.menu = None;
    }

    /// The menu's pointer: the item under it is the selected one.
    pub fn menu_hover(&mut self, item: Option<usize>) -> Outcome {
        self.run(|s, _| {
            if let (Some(i), Some(menu)) = (item, s.view.menu.as_mut()) {
                if menu.items.get(i).is_some_and(|m| m.enabled) {
                    menu.selected = Some(i);
                }
            }
        })
    }

    /// A click on a menu item (`Geometry::menu_hit`): it acts, and the menu closes.
    pub fn menu_click(&mut self, item: usize) -> Outcome {
        self.run(|s, o| s.menu_pick(item, o))
    }

    /// A key while a menu is open: the arrows walk it, Enter picks, Esc and Left leave it.
    pub(super) fn menu_key(&mut self, vk: u32, o: &mut Outcome) {
        let Some(menu) = self.view.menu.as_mut() else {
            return;
        };
        let enabled: Vec<usize> = (0..menu.items.len())
            .filter(|i| menu.items[*i].enabled)
            .collect();
        let at = menu
            .selected
            .and_then(|s| enabled.iter().position(|i| *i == s));
        let to = match vk {
            VK_UP => at.map_or(enabled.len().checked_sub(1), |a| Some(a.saturating_sub(1))),
            VK_DOWN => at.map_or(Some(0), |a| {
                Some((a + 1).min(enabled.len().saturating_sub(1)))
            }),
            VK_HOME => Some(0),
            VK_END => enabled.len().checked_sub(1),
            VK_RETURN => return self.pick_selected(o),
            VK_ESCAPE | VK_LEFT => return self.close_menu(),
            _ => return,
        };
        if let Some(i) = to.and_then(|t| enabled.get(t)) {
            menu.selected = Some(*i);
        }
    }

    fn pick_selected(&mut self, o: &mut Outcome) {
        if let Some(i) = self.view.menu.as_ref().and_then(|m| m.selected) {
            self.menu_pick(i, o);
        }
    }

    /// Acts on item `i` and closes the menu. One pick acts: the menu is the confirmation (§7).
    fn menu_pick(&mut self, i: usize, o: &mut Outcome) {
        let Some(item) = self
            .view
            .menu
            .take()
            .and_then(|m| m.items.into_iter().nth(i))
        else {
            return;
        };
        if !item.enabled {
            return;
        }
        o.close = !keeps_panel(&item.intent);
        match item.intent {
            Intent::Open { key, launch } => o.intents = self.open_intents(&key, launch),
            Intent::ForgetRun { line } => {
                self.usage.forget_run(&line);
                self.rebuild(false);
                o.intents.push(Intent::ForgetRun { line });
            }
            other => o.intents.push(other),
        }
    }

    /// Sleep; the update rows only while updates are pending; Restart, Shut down; then Sign out, Lock.
    fn power_items(&self) -> Vec<MenuItem> {
        let mut items = vec![item("Sleep", Intent::Power(Power::Sleep), true)];
        if self.facts.updates_pending {
            items.push(item(
                "Update and restart",
                Intent::Power(Power::UpdateRestart),
                true,
            ));
            items.push(item(
                "Update and shut down",
                Intent::Power(Power::UpdateShutDown),
                true,
            ));
        }
        items.push(item("Restart", Intent::Power(Power::Restart), true));
        items.push(item("Shut down", Intent::Power(Power::ShutDown), true));
        items.push(item("Sign out", Intent::Power(Power::SignOut), true));
        items.push(item("Lock", Intent::Power(Power::Lock), true));
        items
    }

    fn row_items(&self, row: &Row) -> Vec<MenuItem> {
        match row.kind {
            Kind::App => match self.entry(&row.key) {
                Some(e) => self.app_items(&App {
                    key: &e.key,
                    name: &e.name,
                    launch: &e.launch,
                    path: e.admin_path.as_deref(),
                }),
                None => Vec::new(),
            },
            // Settings pages, Control Panel items and places: Open only (no admin, no location, no pins).
            Kind::Setting | Kind::ControlPanel | Kind::Place => match self.entry(&row.key) {
                Some(e) => vec![item(
                    "Open",
                    Intent::Open {
                        key: e.key.clone(),
                        launch: e.launch.clone(),
                    },
                    true,
                )],
                None => Vec::new(),
            },
            Kind::File | Kind::Recent => file_items(&row.key),
            Kind::Calc => self.answer.iter().map(|a| copy_item(&a.text)).collect(),
            // A power row acts through Enter (the "anyway" twin must never run plain): no menu.
            Kind::Action => Vec::new(),
            Kind::Window | Kind::Command | Kind::Process | Kind::Web => self.command_items(row),
        }
    }

    fn tile_items(&self, t: &Tile) -> Vec<MenuItem> {
        self.app_items(&App {
            key: &t.key,
            name: &t.name,
            launch: &t.launch,
            path: t.admin_path.as_deref(),
        })
    }

    /// Open, run as administrator, open file location, and the pin rows (apps only, §6).
    fn app_items(&self, app: &App) -> Vec<MenuItem> {
        let open = Intent::Open {
            key: app.key.to_owned(),
            launch: app.launch.clone(),
        };
        let path = |admin: bool| {
            let path = app.path.unwrap_or_default().to_owned();
            if admin {
                Intent::RunAsAdmin { path }
            } else {
                Intent::Locate { path }
            }
        };
        let mut items = vec![
            item("Open", open, true),
            item("Run as administrator", path(true), app.path.is_some()),
            item("Open file location", path(false), app.path.is_some()),
        ];
        items.push(self.pin_item(app, PinList::Launcher));
        items.push(self.pin_item(app, PinList::Dock));
        items
    }

    /// "Pin to launcher" or "Unpin from launcher" (and the dock's twin), by whether the key is pinned there.
    fn pin_item(&self, app: &App, list: PinList) -> MenuItem {
        let pinned = match list {
            PinList::Launcher => self.pins.iter().any(|t| t.key == app.key),
            PinList::Dock => self.dock_keys.iter().any(|k| k == app.key),
        };
        let place = match list {
            PinList::Launcher => "launcher",
            PinList::Dock => "dock",
        };
        let tile = Tile {
            key: app.key.to_owned(),
            name: app.name.to_owned(),
            launch: app.launch.clone(),
            admin_path: app.path.map(str::to_owned),
        };
        let label = if pinned {
            format!("Unpin from {place}")
        } else {
            format!("Pin to {place}")
        };
        item(
            &label,
            Intent::SetPin {
                list,
                tile,
                on: !pinned,
            },
            true,
        )
    }
}

fn copy_item(text: &str) -> MenuItem {
    item(
        "Copy",
        Intent::Copy {
            text: text.to_owned(),
        },
        true,
    )
}

/// Account settings, Lock, Sign out (§7).
fn account_items() -> Vec<MenuItem> {
    vec![
        item("Account settings", Intent::AccountSettings, true),
        item("Lock", Intent::Power(Power::Lock), true),
        item("Sign out", Intent::Power(Power::SignOut), true),
    ]
}

/// Open and open file location for a file row (`key` is `file:<path>`).
fn file_items(key: &str) -> Vec<MenuItem> {
    let Some(path) = key.strip_prefix("file:") else {
        return Vec::new();
    };
    vec![
        item(
            "Open",
            Intent::Open {
                key: key.to_owned(),
                launch: Target::Path(path.to_owned()),
            },
            true,
        ),
        item(
            "Open file location",
            Intent::Locate {
                path: path.to_owned(),
            },
            true,
        ),
    ]
}
