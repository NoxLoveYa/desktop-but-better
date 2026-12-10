//! The mouse over a bar: hover and click, the gestures on the tray icons in the bar, the wheel and what a click does.

use dbb_config::Settings;
use windows::Win32::Foundation::HWND;

use super::media_state::{button_command, tip_line as media_tip_line, TipTimer, TIP_DWELL_MS};
use super::platform::{double_click_ms, kill_timer, open_start, set_capture, set_timer, tick_ms};
use super::present::present;
use super::{action, Action, TopBars, TIMER_TRAY_DWELL};
use crate::bar::window::BarWindow;
use crate::bar::Rect;
use crate::msgs;
use crate::top_bar::compose::{Frame, Item};
use crate::top_bar::input::{self, Button};
use crate::top_bar::menus::{self, Anchor, AppTarget};
use crate::top_bar::tray_motion::live;
use crate::top_bar::tray_row::{self, Dwell};
use crate::top_bar::{system, tip};
use crate::tray::Delivery;
use crate::volume;

/// The tip's distance under the bar, at 100 %.
pub(super) const TIP_GAP: i32 = 3;

impl TopBars {
    /// A mouse message of an input window, as the window forwards it (`window`: the low 32 bits of its handle, `msg`
    /// the mouse message, `lparam` its position). Returns `false` when the window is not a top bar's, so the caller
    /// can offer it to the dock.
    pub fn on_mouse(
        &mut self,
        window: u32,
        msg: u32,
        lparam: isize,
        bars: &mut [BarWindow],
        settings: &Settings,
    ) -> bool {
        let Some((device, st)) = self
            .states
            .iter_mut()
            .find(|(_, s)| s.input as usize as u32 == window)
        else {
            return false;
        };
        let Some(event) = input::decode(msg, lparam) else {
            return true;
        };
        match event {
            input::Pointer::Move(x, y)
            | input::Pointer::Down(_, x, y)
            | input::Pointer::Up(_, x, y) => st.pos = Some((x, y)),
            input::Pointer::Leave => st.pos = None,
            input::Pointer::Wheel(_) | input::Pointer::Cancel => {}
        }
        let Some(frame) = st.frame.as_ref() else {
            return true;
        };
        let before = st.pointer.hover;
        // While the tray row moves its icons and the media item that slides with it are not under the pointer: nothing is
        // hovered or clicked mid-slide.
        let moving = st.motion.running();
        let (was_drag, input) = (st.pointer.dragging(), st.input);
        let outcome = st.pointer.apply(event, |x, y| {
            frame.item_at(x, y).filter(|i| live(*i, moving))
        });
        let (after, now_drag) = (st.pointer.hover, st.pointer.dragging());
        if after != Some(Item::Volume) {
            // A notch is not added up across two visits of the item.
            self.wheel.reset();
        }
        if after != Some(Item::MediaVolume) {
            self.media_wheel.reset();
        }
        // A drag on the media item's slider keeps the pointer while the button is held, wherever it goes.
        if was_drag != now_drag {
            set_capture(input, now_drag);
        }
        let device = device.clone();
        self.act_on(&device, (before, after), outcome, bars, settings);
        true
    }

    /// What an event did on bar `device` (`hover`: the item under the pointer before and after it): hover follow-ups, the
    /// redraw, the wheel, the slider's drag and the click.
    fn act_on(
        &mut self,
        device: &str,
        hover: (Option<Item>, Option<Item>),
        outcome: input::Outcome,
        bars: &mut [BarWindow],
        settings: &Settings,
    ) {
        if hover.0 != hover.1 {
            self.hover_moved(device, hover.0, hover.1);
        }
        if outcome.redraw {
            if let (Some(bar), Some(st)) = (
                bars.iter_mut().find(|b| b.device == device),
                self.states.get_mut(device),
            ) {
                present(
                    st,
                    bar,
                    settings,
                    &self.clock_text,
                    self.fronts.get(device),
                    &self.status,
                );
            }
        }
        if let Some((Item::Volume, delta)) = outcome.wheel {
            self.wheel_volume(delta, bars, settings);
        }
        if let Some(x) = outcome.drag {
            self.slide_volume(device, x, bars, settings);
        }
        if let Some((Item::MediaVolume, delta)) = outcome.wheel {
            self.wheel_media_volume(delta, bars, settings);
        }
        if let Some((button, item)) = outcome.click {
            if item == Item::MediaInfo {
                self.media_tip_click();
            }
            if item == Item::Microphone {
                self.mic_tip_click();
            }
            match (item, action(button, item)) {
                (Item::TrayIcon(n), _) => self.tray_click(device, button, usize::from(n)),
                (_, Some(Action::TrayToggle)) => self.toggle_tray(device, bars, settings),
                // Draws the bars (the glyph flips at once): `on_mouse` has what that needs.
                (_, Some(Action::MicMute)) => self.toggle_mic(bars, settings),
                (_, Some(a)) => self.run(a, device, item),
                (_, None) => {}
            }
        }
    }

    // --- the tray icons in the bar ------------------------------------------------------------------------------------

    /// The screen rectangle of an item's plate on bar `device`, with that bar's monitor.
    pub(super) fn plate_on_screen(&self, device: &str, item: Item) -> Option<(Rect, Rect)> {
        let st = self.states.get(device)?;
        let (g, area) = (st.geometry?, st.frame.as_ref()?.area(item)?);
        let rect = Rect {
            left: g.window.left + area.left,
            top: g.window.top + area.top,
            right: g.window.left + area.right,
            bottom: g.window.top + area.bottom,
        };
        Some((rect, g.monitor))
    }

    /// The horizontal screen span `(left, right)` of an item's slot on bar `device`, where the layout put it now; `None`
    /// when the bar does not show the item. For the dev popover anchors (`--open-popover`).
    pub(crate) fn item_span(&self, device: &str, item: Item) -> Option<(i32, i32)> {
        self.plate_on_screen(device, item)
            .map(|(r, _)| (r.left, r.right))
    }

    /// The screen `y` of the bottom edge of bar `device`'s strip.
    fn bar_bottom(&self, device: &str) -> Option<i32> {
        let g = self.states.get(device)?.geometry?;
        Some(g.window.top + g.strip_h)
    }

    /// Posts `events` to tray icon `i` of the list, with the icon's place in the bar as the anchor (`(0, 0)` when the icon is
    /// not drawn any more: only a `NIN_POPUPCLOSE` can come to one). Returns `true` when something was posted.
    pub(super) fn tray_send(&self, device: &str, i: usize, events: Vec<u32>) -> bool {
        let Some(v) = self.status.tray.as_ref().and_then(|t| t.icons.get(i)) else {
            return false;
        };
        // The bar's bottom edge, not the plate's: the taskbar is reported at the top, so the menu goes below the point.
        let anchor = self
            .plate_on_screen(device, Item::TrayIcon(i as u16))
            .zip(self.bar_bottom(device))
            .map_or((0, 0), |((r, _), bottom)| tray_row::app_anchor(r, bottom));
        let d = Delivery {
            hwnd: v.hwnd,
            pid: v.pid,
            callback_msg: v.callback_msg,
            uid: v.uid,
            version: v.version,
            events,
            anchor,
        };
        // The app asks for its icon's rectangle (`Shell_NotifyIconGetRect`) after the click: it is the one on this bar.
        if d.wants_foreground() {
            crate::tray::rects::prefer(device);
        }
        crate::tray::deliver(&d) > 0
    }

    /// The pointer moved onto tray icon `to` of bar `device`, or off the icons (`to` is any other item or none): the icon is
    /// told (`WM_MOUSEMOVE`, `NIN_POPUPCLOSE`), its tip waits for the dwell, and a tip that is up goes.
    pub(super) fn tray_hover(&mut self, device: &str, to: Option<Item>) {
        let Some(view) = self.status.tray.as_ref() else {
            return;
        };
        let on = match to {
            Some(Item::TrayIcon(n)) => Some(usize::from(n)),
            _ => None,
        };
        // The same icon again (the bars were drawn again under a pointer that did not move): its tip stays.
        if self.gestures.is_on(&view.icons, on) {
            return;
        }
        let hover = self.gestures.hover_to(&view.icons, on);
        tip::hide(HWND(msgs::app_hwnd() as *mut _));
        for (i, events) in hover.send {
            self.tray_send(device, i, events);
        }
        self.tray_device = on.map(|_| device.to_string());
        if hover.dwell {
            set_timer(TIMER_TRAY_DWELL, crate::popover::tray::HOVER_DWELL_MS);
        } else {
            kill_timer(TIMER_TRAY_DWELL);
        }
    }

    /// The hovered item of bar `device` changed from `before` to `after`: the tray icons and the media item's tip follow.
    fn hover_moved(&mut self, device: &str, before: Option<Item>, after: Option<Item>) {
        let tray = |i: Option<Item>| matches!(i, Some(Item::TrayIcon(_)));
        if tray(before) || tray(after) {
            self.tray_hover(device, after);
        }
        // After the tray's, which may stop the shared dwell timer for an item that is not its own.
        if before == Some(Item::MediaInfo) || after == Some(Item::MediaInfo) {
            self.media_hover(device, after);
        }
        // After the media item's, which stops the shared dwell timer for an item that is not its own.
        if before == Some(Item::Microphone) || after == Some(Item::Microphone) {
            self.mic_hover(device, after);
        }
    }

    /// The pointer moved onto the media item's cover and text of bar `device`, or off it (`to` is any other item or none):
    /// the tip waits for the dwell (docs/media-player.md 5.3), and a tip that is up goes.
    fn media_hover(&mut self, device: &str, to: Option<Item>) {
        match self.media_tip.hover(device, to == Some(Item::MediaInfo)) {
            TipTimer::Keep => {}
            TipTimer::Arm => set_timer(TIMER_TRAY_DWELL, TIP_DWELL_MS),
            TipTimer::Stop => {
                tip::hide(HWND(msgs::app_hwnd() as *mut _));
                // A tray icon the pointer went onto has armed its own dwell on this timer.
                if !matches!(to, Some(Item::TrayIcon(_))) {
                    kill_timer(TIMER_TRAY_DWELL);
                }
            }
        }
    }

    /// The media item was clicked: the tip, up or not yet, does not show for this visit.
    fn media_tip_click(&mut self) {
        if self.media_tip.click() {
            tip::hide(HWND(msgs::app_hwnd() as *mut _));
            kill_timer(TIMER_TRAY_DWELL);
        }
    }

    /// The pointer rested on the media item: its tip shows in a label under it.
    fn on_media_dwell(&mut self, device: &str) {
        let Some(((plate, monitor), text)) = self
            .plate_on_screen(device, Item::MediaInfo)
            .zip(media_tip_line())
        else {
            return;
        };
        let dpi = self
            .states
            .get(device)
            .and_then(|s| s.geometry)
            .map_or(96, |g| g.dpi);
        let (cx, y) = tray_row::anchor_of(plate);
        tip::show(
            HWND(msgs::app_hwnd() as *mut _),
            &text,
            cx,
            y + crate::bar::scale(TIP_GAP, dpi),
            monitor.left,
            monitor.right,
            dpi,
        );
        self.media_tip.show(&text);
    }

    /// The pointer rested on its tray icon: a version 4 icon that draws its own pop-up is sent `NIN_POPUPOPEN`; any other with a
    /// tip gets the tip in a label under it. On the media item, its tip shows instead.
    pub(super) fn on_tray_dwell(&mut self) {
        if let Some(device) = self.media_tip.dwell() {
            self.on_media_dwell(&device);
            return;
        }
        if let Some(device) = self.mic_tip.dwell() {
            self.on_mic_dwell(&device);
            return;
        }
        let (Some(view), Some(device)) = (self.status.tray.as_ref(), self.tray_device.clone())
        else {
            return;
        };
        match self.gestures.dwell(&view.icons) {
            Dwell::None => {}
            Dwell::Popup(i, events) => {
                self.tray_send(&device, i, events);
            }
            Dwell::Tip(i) => {
                let Some(((plate, monitor), v)) = self
                    .plate_on_screen(&device, Item::TrayIcon(i as u16))
                    .zip(view.icons.get(i))
                else {
                    return;
                };
                let dpi = self
                    .states
                    .get(&device)
                    .and_then(|s| s.geometry)
                    .map_or(96, |g| g.dpi);
                let (cx, y) = tray_row::anchor_of(plate);
                let text = crate::popover::tray::tip_line(&v.tip);
                tip::show(
                    HWND(msgs::app_hwnd() as *mut _),
                    &text,
                    cx,
                    y + crate::bar::scale(TIP_GAP, dpi),
                    monitor.left,
                    monitor.right,
                    dpi,
                );
            }
        }
    }

    /// A click on tray icon `n` of bar `device`: the app is told, synchronously in this turn (it is allowed to take the
    /// foreground first, `tray::deliver`), and the tip goes.
    fn tray_click(&mut self, device: &str, button: Button, n: usize) {
        tip::hide(HWND(msgs::app_hwnd() as *mut _));
        kill_timer(TIMER_TRAY_DWELL);
        let Some(view) = self.status.tray.as_ref() else {
            return;
        };
        let (now, double) = (tick_ms(), double_click_ms());
        let Some(events) = self
            .gestures
            .click(&view.icons, n, button == Button::Left, now, double)
        else {
            return;
        };
        self.tray_send(device, n, events);
    }

    /// The bars were laid out again (an icon came or went, the row opened or closed): what is under each pointer is looked up
    /// in the new frame, as the pointer has not moved, and an icon that is now there gets its `WM_MOUSEMOVE` (the first icon
    /// leaving shifts the slots: the same slot may hold another icon). The bars whose hover changed are drawn again.
    pub(super) fn rehover(&mut self, bars: &mut [BarWindow], settings: &Settings) {
        let devices: Vec<String> = self.states.keys().cloned().collect();
        for device in devices {
            let Some(st) = self.states.get_mut(&device) else {
                continue;
            };
            let (Some((x, y)), true) = (st.pos, st.frame.is_some()) else {
                continue;
            };
            let (now, was) = (st.item_at(x, y), st.pointer.hover);
            st.pointer.hover = now;
            self.hover_moved(&device, was, now);
            if now != was {
                if let (Some(bar), Some(st)) = (
                    bars.iter_mut().find(|b| b.device == device),
                    self.states.get_mut(&device),
                ) {
                    present(
                        st,
                        bar,
                        settings,
                        &self.clock_text,
                        self.fronts.get(&device),
                        &self.status,
                    );
                }
            }
        }
    }

    /// The wheel turned over the volume item: whole notches move the volume by [`volume::WHEEL_STEP_PERCENT`] each. The
    /// new value is set at once (`dbb_win::audio::set_volume` keeps it for the next notch) and drawn from there.
    fn wheel_volume(&mut self, delta: i32, bars: &mut [BarWindow], settings: &Settings) {
        let notches = self.wheel.push(delta);
        let state = dbb_win::audio::state();
        if notches == 0 || !state.available {
            return;
        }
        let target = volume::stepped(state.percent(), notches);
        if target != state.percent() || state.muted {
            dbb_win::audio::set_volume(target as f32 / 100.0);
            self.on_audio(bars, settings);
        }
    }

    fn run(&mut self, a: Action, device: &str, item: Item) {
        let owner = msgs::app_hwnd();
        match a {
            Action::Start => open_start(None),
            Action::Notifications => {
                system::open_notification_centre();
            }
            // Writes the settings and draws the bars: `on_mouse` does it, it has what that needs. The microphone's mute
            // draws the bars too.
            Action::TrayToggle | Action::MicMute => {}
            // The command goes to the shown session; the bar takes no focus and draws nothing in advance (the session's next
            // event does).
            Action::MediaPrevious | Action::MediaPlayPause | Action::MediaNext => {
                if let Some(c) = button_command(item) {
                    crate::media::command(c);
                }
            }
            Action::MediaPopover
            | Action::DbbMenu
            | Action::AppMenu
            | Action::Calendar
            | Action::VolumePopover
            | Action::DisplayPopover
            | Action::MicPopover
            | Action::NetworkPopover
            | Action::BluetoothPopover
            | Action::BatteryPopover
            | Action::KeyboardPopover
            | Action::StatsPopover
            | Action::TrayPopover => {
                let Some(st) = self.states.get(device) else {
                    return;
                };
                // The media popover hangs under the whole item, not under its cover and text.
                let plate = |f: &Frame| match item {
                    Item::MediaInfo => f.media.map(|m| m.island),
                    _ => f.area(item),
                };
                let (Some(g), Some(area)) = (st.geometry, st.frame.as_ref().and_then(plate)) else {
                    return;
                };
                let anchor = Anchor {
                    rect: Rect {
                        left: g.window.left + area.left,
                        top: g.window.top + area.top,
                        right: g.window.left + area.right,
                        bottom: g.window.top + area.bottom,
                    },
                    device: device.to_string(),
                    dpi: g.dpi,
                };
                match (a, self.fronts.get(device)) {
                    (Action::DbbMenu, _) => menus::open_dbb_menu(anchor, owner),
                    (Action::Calendar, _) => menus::open_calendar(anchor),
                    (Action::VolumePopover, _) => menus::open_volume(anchor),
                    (Action::DisplayPopover, _) => menus::open_display(anchor),
                    (Action::MicPopover, _) => menus::open_microphone(anchor),
                    (Action::NetworkPopover, _) => menus::open_network(anchor),
                    (Action::BluetoothPopover, _) => menus::open_bluetooth(anchor),
                    (Action::BatteryPopover, _) => menus::open_battery(anchor),
                    (Action::KeyboardPopover, _) => menus::open_keyboard(anchor),
                    (Action::StatsPopover, _) => menus::open_stats(anchor),
                    (Action::TrayPopover, _) => menus::open_tray(anchor),
                    (Action::MediaPopover, _) => menus::open_media(anchor),
                    (_, Some(f)) => menus::open_app_menu(
                        anchor,
                        AppTarget {
                            app: f.app.clone(),
                            window: f.window,
                            name: f.name.clone(),
                        },
                        owner,
                    ),
                    _ => {}
                }
            }
        }
    }
}
