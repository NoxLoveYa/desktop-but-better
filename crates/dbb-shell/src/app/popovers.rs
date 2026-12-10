//! Menus, popovers and the audio, network, battery and tray items of the top bars.

use crate::apps::Tracker;
use crate::bar::Rect;
use crate::guard::GuardLink;
use crate::msgs;
use crate::top_bar::compose::Item;
use windows::Win32::UI::WindowsAndMessaging::{KillTimer, SetTimer};

use super::{App, DevPopover};

impl App {
    /// The window model changed its front apps or titles (`Delta::front`) or bars were laid out: every top bar shows the
    /// front app of its monitor. Called by the owner of the window tracker (W7a) with its model.
    #[allow(dead_code)] // first caller: the dock's tracker handler (W7a)
    pub(crate) fn sync_top_fronts(&mut self, model: &crate::apps::Model) {
        self.top
            .sync_fronts(&mut self.top_bars, &self.settings, model, &self.monitors);
    }

    /// A bar or the dock asked for a menu: build it from the settings and the window model and open it.
    pub(super) fn on_menu_open(&mut self) {
        let Some(pending) = crate::menus::take_pending() else {
            return;
        };
        // A menu opens: a hover preview does not stay under it.
        self.dock_ui.hover_close(&mut self.docks);
        // Titles of windows that are not in front are not followed event by event: read them now, for the window list.
        if let Some(delta) = self.apps.as_mut().map(Tracker::refresh_titles) {
            if delta.front {
                self.sync_fronts();
            }
        }
        let model = self.apps.as_ref().map(Tracker::model);
        let guarded = self.guard.is_some();
        let Some(opened) = crate::menus::build(pending, &self.settings, model, guarded) else {
            self.dock_ui.menu_closed(&mut self.docks);
            return;
        };
        let look = self.popup_look(opened.anchor);
        let ctx = crate::menu::Context {
            host: &self.host,
            look,
        };
        let hands_over = opened.hands_over();
        match crate::menu::open(&ctx, opened.model, opened.anchor, self.hwnd, hands_over) {
            Ok(()) => crate::menus::set_active(Some(opened.ctx)),
            Err(e) => {
                crate::menus::set_active(None);
                self.dock_ui.menu_closed(&mut self.docks);
                log::warn!("menu: {e}");
            }
        }
    }

    /// The user picked row `id` of the open menu.
    pub(super) fn on_menu_pick(&mut self, id: u32) {
        let Some(ctx) = crate::menus::take_active() else {
            return;
        };
        crate::menus::perform(crate::menus::resolve(id, &ctx, &self.settings));
    }

    /// The clock or the dbb menu's About row asked for a popover: open it.
    pub(super) fn on_popover_open(&mut self) {
        let Some(request) = crate::popover::take_pending() else {
            return;
        };
        if let crate::popover::Request::Preview { .. } = request {
            self.open_preview(request);
            return;
        }
        // Any other popover is a window the user asked for: a hover preview under it goes.
        self.dock_ui.hover_close(&mut self.docks);
        self.open_popover(request);
    }

    /// The dock's hover preview (`Request::Preview`): pinned, never activating. It replaces the preview that is open.
    fn open_preview(&mut self, request: crate::popover::Request) {
        let look = self.popup_look(request.anchor());
        let ctx = crate::popover::Context {
            host: &self.host,
            look,
        };
        if let Err(e) = crate::popover::open(&ctx, request, env!("CARGO_PKG_VERSION")) {
            log::warn!("window preview: {e}");
            // Nothing is on screen: the dock goes back to rest.
            self.dock_ui.hover_close(&mut self.docks);
        }
    }

    pub(super) fn open_popover(&mut self, request: crate::popover::Request) {
        self.open_popover_as(request, false);
    }

    /// `pinned`: opens pinned at once (`--pin-popover`).
    pub(super) fn open_popover_as(&mut self, request: crate::popover::Request, pinned: bool) {
        let look = self.popup_look(request.anchor());
        let ctx = crate::popover::Context {
            host: &self.host,
            look,
        };
        let version = env!("CARGO_PKG_VERSION");
        // A pinned popover on a monitor with a fullscreen app starts hidden.
        let result = if pinned {
            crate::popover::open_pinned(&ctx, request, version, &self.fullscreen_devices())
        } else {
            crate::popover::open(&ctx, request, version)
        };
        if let Err(e) = result {
            log::warn!("popover: {e}");
            // The menu that asked for it left the foreground to be handed over: nobody will take it, so give it back.
            crate::popup::return_handover();
            // No popup will close later: an auto-hiding dock that the menu held open lets go.
            self.dock_ui.menu_closed(&mut self.docks);
        }
    }

    /// The pinned popovers follow the monitors and fullscreen apps (`popup::sync_pinned`): one on a monitor that is gone
    /// closes, one on a monitor with a fullscreen app is hidden until it ends.
    pub(super) fn sync_pinned(&self) {
        let present: Vec<String> = self.monitors.iter().map(|m| m.device.clone()).collect();
        crate::popup::sync_pinned(&present, &self.fullscreen_devices());
    }

    /// The devices with a fullscreen app that hides the bars.
    pub(super) fn fullscreen_devices(&self) -> Vec<String> {
        self.fullscreen
            .iter()
            .filter(|(_, s)| s.hidden())
            .map(|(device, _)| device.clone())
            .collect()
    }

    /// The monitors or the high-contrast theme changed (resolution, scale, arrangement, work area, colours): pinned
    /// popovers on a monitor that is gone close; the ones whose monitor changed scale or work area, or that were built
    /// with other high-contrast colours, are made again (the others are left alone).
    pub(super) fn refresh_pinned(&mut self) {
        if crate::popup::pinned_ids().is_empty() {
            return;
        }
        self.sync_pinned();
        let look = self.popup_look_now();
        let ctx = crate::popover::Context {
            host: &self.host,
            look,
        };
        crate::popover::relayout_pinned(
            &ctx,
            env!("CARGO_PKG_VERSION"),
            &self.fullscreen_devices(),
        );
        self.sync_pinned();
    }

    /// `--open-popover` and `--pin-popover`: opens `kind` under where its bar item is, on the first top bar (desktop
    /// checks), `pinned` or as a normal popover.
    pub(super) fn open_dev_popover(&mut self, kind: DevPopover, pinned: bool) {
        let Some(bar) = self.top_bars.first_mut() else {
            log::warn!("--open-popover/--pin-popover: no top bar");
            return;
        };
        let strip = bar.glass().rect();
        let device = bar.device.clone();
        // The items that sit left of the microphone move with it (it comes and goes): their real slot, else the guess.
        let slot =
            |item: Item, guess: (i32, i32)| self.top.item_span(&device, item).unwrap_or(guess);
        let (left, right) = match kind {
            DevPopover::Calendar => (strip.right - 140, strip.right - 10),
            DevPopover::About => (strip.left + 10, strip.left + 50),
            // The right group from the edge inwards, with the typical plate widths at 100 % (a glyph plus 14 px; the bell
            // 30, the keyboard text about 30, the battery with its percentage about 62, the stats about 110), every item on:
            // bell, keyboard, battery, network, Bluetooth, speaker, microphone, display, stats, then the tray row and the
            // media item. The microphone, display and media item use their real slot when they are shown; the rest are
            // rough places for the debugging flags: the real ones move with the texts and the items that are off.
            DevPopover::Keyboard => (strip.right - 68, strip.right - 38),
            DevPopover::Battery => (strip.right - 130, strip.right - 68),
            DevPopover::Network => (strip.right - 162, strip.right - 130),
            DevPopover::Bluetooth => (strip.right - 194, strip.right - 162),
            DevPopover::Volume => (strip.right - 226, strip.right - 194),
            DevPopover::Microphone => {
                slot(Item::Microphone, (strip.right - 258, strip.right - 226))
            }
            DevPopover::Display => slot(Item::Display, (strip.right - 290, strip.right - 258)),
            DevPopover::Stats => (strip.right - 400, strip.right - 290),
            DevPopover::Tray => (strip.right - 432, strip.right - 400),
            // The media item is the innermost of the right group, left of the tray row.
            DevPopover::Media => slot(Item::MediaInfo, (strip.right - 600, strip.right - 440)),
        };
        let item = Rect {
            left,
            top: strip.top + 4,
            right,
            bottom: strip.bottom - 4,
        };
        let (below, centred) = (
            crate::popup::Anchor::Below(item),
            crate::popup::Anchor::BelowCentred(item),
        );
        self.open_popover_as(
            match kind {
                DevPopover::Calendar => crate::popover::Request::Calendar { anchor: centred },
                DevPopover::About => crate::popover::Request::About { anchor: below },
                DevPopover::Volume => crate::popover::Request::Volume { anchor: centred },
                DevPopover::Microphone => crate::popover::Request::Microphone { anchor: centred },
                DevPopover::Network => crate::popover::Request::Network { anchor: centred },
                DevPopover::Battery => crate::popover::Request::Battery { anchor: centred },
                DevPopover::Tray => crate::popover::Request::Tray { anchor: centred },
                DevPopover::Display => crate::popover::Request::Display { anchor: centred },
                DevPopover::Keyboard => crate::popover::Request::Keyboard { anchor: centred },
                DevPopover::Bluetooth => crate::popover::Request::Bluetooth { anchor: centred },
                DevPopover::Stats => crate::popover::Request::Stats { anchor: centred },
                DevPopover::Media => crate::popover::Request::Media { anchor: centred },
            },
            pinned,
        );
    }

    /// The audio worker reported a change: the speaker on the bars and an open volume popover follow.
    pub(super) fn on_audio(&mut self) {
        msgs::take_audio();
        self.top.on_audio(&mut self.top_bars, &self.settings);
        crate::popup::content_changed();
    }

    /// `top_bar.volume` decides whether the audio worker runs: nothing listens to Core Audio while the item is off.
    /// `top_bar.volume_switch` (the kill switch of the device switch) is handed over first: the worker reads it when it
    /// starts, and a running one is told when it changes.
    pub(super) fn sync_audio(&mut self) {
        dbb_win::audio::set_switch_enabled(self.settings.top_bar.volume_switch);
        if self.settings.top_bar.volume {
            crate::volume::start();
        } else {
            crate::volume::stop();
        }
        self.top.on_audio(&mut self.top_bars, &self.settings);
        // An open volume popover closes when the item went off (it sees the device is gone).
        crate::popup::content_changed();
    }

    /// The microphone worker reported a change (the mute, an app that starts or stops capturing, a device, the level while
    /// the popover is open): the item on the bars and an open microphone popover follow.
    pub(super) fn on_mic(&mut self) {
        msgs::take_mic();
        self.top.on_mic(&mut self.top_bars, &self.settings);
        crate::popup::content_changed();
    }

    /// The mute hotkey: the same toggle as a left click on the item.
    pub(super) fn on_mic_hotkey(&mut self) {
        crate::microphone::toggle_muted();
        self.on_mic();
    }

    /// `top_bar.microphone` decides whether the microphone worker runs and the mute hotkey is registered: nothing listens
    /// to capture devices and no key is held while the item is off. The ignore list, the show mode and the hotkey text are
    /// read here too (a running worker takes the new list at once). An open microphone popover is told (it closes when
    /// there is no state left).
    pub(super) fn sync_microphone(&mut self) {
        let top = &self.settings.top_bar;
        let hotkey = if top.microphone {
            top.microphone_hotkey.as_str()
        } else {
            ""
        };
        crate::microphone::sync_hotkey(msgs::app_hwnd(), hotkey);
        if top.microphone {
            crate::microphone::start(&self.settings);
        } else {
            crate::microphone::stop();
        }
        self.top.on_mic(&mut self.top_bars, &self.settings);
        crate::popup::content_changed();
    }

    /// The network worker reported a change: the glyph on the bars and an open network popover follow.
    pub(super) fn on_network(&mut self) {
        msgs::take_network();
        self.top.on_network(&mut self.top_bars, &self.settings);
        crate::popup::content_changed();
    }

    /// `top_bar.network` decides whether the network worker runs: nothing listens to the network while the item is off.
    /// An open network popover is told too (it closes when there is no state left).
    pub(super) fn sync_network(&mut self) {
        if self.settings.top_bar.network {
            crate::network::start();
        } else {
            crate::network::stop();
        }
        self.top.on_network(&mut self.top_bars, &self.settings);
        crate::popup::content_changed();
    }

    /// The power state changed (a power broadcast, or the power mode callback): the item on the bars and an open battery
    /// popover follow. Cheap while the machine has no battery: two `GetSystemPowerStatus` calls and a comparison (nothing is registered).
    pub(super) fn on_battery(&mut self) {
        self.listen_battery();
        self.top.on_battery(&mut self.top_bars, &self.settings);
        crate::popup::content_changed();
    }

    /// The battery notifications and the power mode callback run while `top_bar.battery` is on and the machine has a
    /// battery (`battery::listens`); `PBT_APMPOWERSTATUSCHANGE` needs no registration and comes here when a battery
    /// appears or goes away. Both calls are harmless when the state is the wanted one already.
    fn listen_battery(&mut self) {
        let listen =
            crate::battery::listens(self.settings.top_bar.battery, &dbb_win::power::status());
        if let Some(t) = &mut self.triggers {
            t.set_battery(listen);
        }
        if listen {
            crate::battery::start();
        } else {
            crate::battery::stop();
        }
    }

    /// `top_bar.battery` changed: an open battery popover is told too (it closes when the item is gone).
    pub(super) fn sync_battery(&mut self) {
        crate::battery::set_item_on(self.settings.top_bar.battery);
        self.on_battery();
    }

    /// The media worker reported a change, a source name was resolved, or the user picked another player: the bar item and an
    /// open media popover follow.
    pub(super) fn on_media(&mut self) {
        msgs::take_media();
        self.media_update(false);
    }

    /// The grace of a shown session that left (or of a title that went empty) ran out: the rule picks again.
    pub(super) fn on_media_grace(&mut self) {
        self.media_update(false);
    }

    /// `top_bar.media` decides whether the media worker runs: no thread, manager or event while it is off (the item and an
    /// open media popover go, a pinned one closes).
    pub(super) fn sync_media(&mut self) {
        if crate::media::media_enabled(&self.settings) {
            crate::media::start();
            self.sync_media_fronts();
        } else {
            crate::media::stop();
        }
        // The setting changed: the bars take the item again whatever the model says (off: they release the volume watcher).
        self.media_update(true);
    }

    /// Reads the media state and applies the rule (`media::update`), arms the one-shot for the end of a grace, and tells the
    /// bars and an open popover when something they show changed.
    fn media_update(&mut self, force: bool) {
        let update = crate::media::update();
        // SAFETY: our own window and timer id; setting it again restarts it, killing one that is not set fails, which is fine.
        unsafe {
            match update.wake_in {
                Some(ms) => {
                    SetTimer(Some(self.hwnd), msgs::TIMER_MEDIA_GRACE, ms.max(1), None);
                }
                None => {
                    let _ = KillTimer(Some(self.hwnd), msgs::TIMER_MEDIA_GRACE);
                }
            }
        }
        if update.changed || force {
            self.top.on_media(&mut self.top_bars, &self.settings);
            crate::popup::content_changed();
        }
    }

    /// The window model's apps changed: media keeps its own copy of what it reads of them, as the popover cannot reach the
    /// tracker: the running apps, for matching a media session to its app (`media::source`), and every app with its
    /// windows, for "Open <app>" (`media::app_of`). Nothing while media is off.
    pub(super) fn sync_media_fronts(&self) {
        if !crate::media::media_enabled(&self.settings) {
            return;
        }
        let apps = self
            .apps
            .as_ref()
            .map_or_else(Vec::new, |t| t.model().apps());
        let running = apps
            .iter()
            .filter(|a| a.is_running())
            .map(|a| crate::media::RunningApp { id: a.id.clone() })
            .collect();
        crate::media::set_apps(running, apps);
    }

    /// The tray host's thread reported a change (an icon came, went, changed, or its app died): the chevron on the bars and an
    /// open tray popover follow.
    pub(super) fn on_tray(&mut self) {
        msgs::take_tray();
        self.top.on_tray(&mut self.top_bars, &self.settings);
        crate::popup::content_changed();
    }

    /// `top_bar.tray` decides whether dbb hosts the notification area: on, the host window exists and apps are told to add
    /// their icons again; off, the window goes and apps add them to explorer again (`tray::sync`). Nothing runs while it is off.
    /// `sync` only asks: the host's thread makes or destroys its window and tells us ([`Self::on_tray_host`]).
    pub(super) fn sync_tray(&mut self) {
        let skip: Vec<u32> = self
            .guard
            .as_ref()
            .map(GuardLink::pid)
            .filter(|p| *p != 0)
            .into_iter()
            .collect();
        if let Some(on) = crate::tray::sync(self.settings.top_bar.tray, &skip) {
            if let Some(g) = &self.guard {
                g.tray_hosting(on);
            }
        }
        self.top.on_tray(&mut self.top_bars, &self.settings);
        crate::popup::content_changed();
    }

    /// The tray host's thread made its window (`DBB_TRAY_HOSTING` 1: if this process dies now, the guard tells the apps to go
    /// back to explorer) or is gone (0; also when it ended on its own). The lifecycle moves on, and a host that was closed
    /// while it was wanted again is started now.
    pub(super) fn on_tray_host(&mut self, gen: u64, event: u32) {
        if let Some(on) = crate::tray::on_host_event(gen, event) {
            if let Some(g) = &self.guard {
                g.tray_hosting(on);
            }
        }
        self.top.on_tray(&mut self.top_bars, &self.settings);
        crate::popup::content_changed();
    }
}
