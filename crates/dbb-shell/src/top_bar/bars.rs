//! The state of the top bars and what they do (docs/shell-design.md 6.4, package W7b).
//!
//! [`TopBars`] holds, per monitor, the front app, the hover state and the last layout, plus the one clock text all bars
//! share. The app (`app.rs`) owns one and forwards to it: `layout` where it used to lay a bar out, `sync_fronts` when the
//! window model reports a front app change, `refresh` after the look or the settings changed, and `on_message` for the
//! messages and timers of [`owns_message`]. Everything is event driven: the clock redraws once a minute (once a second
//! with seconds) from a one-shot timer aligned to the boundary; hover and clicks come from the input windows.

use std::collections::HashMap;

use dbb_config::Settings;
use dbb_glass::{Alpha, Fill, RectF};
use dbb_win::{
    glyph::{self, Glyph},
    text,
};
use windows::Win32::{
    Foundation::HWND,
    UI::WindowsAndMessaging::{KillTimer, SetTimer, WM_TIMER},
};

use super::compose::{self, Area, Frame, Inputs, Item, Measure};
use super::input::{self, Button};
use super::menus::{self, Anchor, AppTarget};
use super::{style, system};
use crate::appbar::Placed;
use crate::apps::{AppId, Hwnd, Model};
use crate::bar::window::BarWindow;
use crate::bar::Rect;
use crate::clock::{self, Locale};
use crate::glass_window::{GlassWindow, Look, QuadSpec, TextSpec};
use crate::monitors::MonitorDesc;
use crate::msgs;

/// The time or the locale changed (`WM_TIMECHANGE`, `WM_SETTINGCHANGE` "intl"): the app posts it. Well above the
/// `msgs` block (1 to 8) and the dock's block (`dock::wm`, 0x40 to 0x46).
pub const WM_APP_CLOCK: u32 = windows::Win32::UI::WindowsAndMessaging::WM_APP + 0x60;
/// The clock's one-shot timer (timer ids: `msgs` 1 and 2, the dock 0x40).
pub const TIMER_CLOCK: usize = 0x60;
/// The one-shot timer of the Start check.
pub const TIMER_START: usize = 0x61;

// Slots in the window's content model (`glass_window::content`): text labels, image and quads each have their own.
const TEXT_MONOGRAM: usize = 0;
const TEXT_NAME: usize = 1;
const TEXT_TITLE: usize = 2;
const TEXT_CLOCK: usize = 3;
/// Quad slots 0 to 3 are the plates, in [`ITEMS`] order.
const QUAD_BELL: usize = 4;
const IMAGE_BELL: usize = 0;
/// Plates under text and glyphs (glass pieces sit at 0 and up, content at 100 and up).
const Z_PLATE: i32 = 100;
const Z_CONTENT: i32 = 110;

const ITEMS: [Item; 4] = [Item::Monogram, Item::AppName, Item::Clock, Item::Bell];

/// Whether `msg` (with the `wParam` of a `WM_TIMER`) is one of the top bar's. Mouse input is not: it arrives as the
/// forwarded input message and the app routes it to [`TopBars::on_mouse`].
pub fn owns_message(msg: u32, wp: usize) -> bool {
    msg == WM_APP_CLOCK || (msg == WM_TIMER && (wp == TIMER_CLOCK || wp == TIMER_START))
}

/// Text widths from GDI.
struct Gdi;

impl Measure for Gdi {
    fn image(&self, line: &str, style: text::TextStyle) -> Option<[i32; 2]> {
        text::measure(line, style).ok().map(|m| [m.size[0] as i32, m.size[1] as i32])
    }
}

/// The front app of a monitor as the bar shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FrontView {
    pub app: AppId,
    /// Its most recently active window on this monitor.
    pub window: Hwnd,
    pub name: String,
    pub title: String,
}

/// What a click does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Action {
    Start,
    DbbMenu,
    AppMenu,
    Notifications,
}

/// The click table (`shell-design.md` 6.4): monogram left Start, right the dbb menu; app name the app menu; clock and
/// bell the notification centre (the clock gets the calendar popover in M1.5, W12).
fn action(button: Button, item: Item) -> Option<Action> {
    match (button, item) {
        (Button::Left, Item::Monogram) => Some(Action::Start),
        (Button::Right, Item::Monogram) => Some(Action::DbbMenu),
        (Button::Left, Item::AppName) => Some(Action::AppMenu),
        (Button::Left, Item::Clock | Item::Bell) => Some(Action::Notifications),
        _ => None,
    }
}

/// Where a bar is: its window and the strip, as the last layout put them.
#[derive(Clone, Copy, Debug)]
struct Geometry {
    window: Rect,
    strip_h: i32,
    /// The layout DPI (`bar::ui_dpi`).
    dpi: u32,
}

struct BarState {
    /// The input window whose mouse messages are ours.
    input: isize,
    geometry: Option<Geometry>,
    pointer: input::State,
    /// What `frame` was made from.
    key: Option<Inputs>,
    frame: Option<Frame>,
    /// Pixel size of the bell image in the window, 0 when none.
    bell_px: u32,
}

/// All top bars.
#[derive(Default)]
pub struct TopBars {
    states: HashMap<String, BarState>,
    /// The front app of every monitor as of the last [`TopBars::sync_fronts`]; a bar that is made again (hot-plug,
    /// `top_bar.enabled` toggled) shows its monitor's front app at once.
    fronts: HashMap<String, FrontView>,
    names: super::names::Names,
    clock_text: String,
}

impl TopBars {
    pub fn new() -> Self {
        Self::default()
    }

    /// Reserves the strip on `monitor`, then puts the bar window and its islands in it and draws the content.
    pub fn layout(&mut self, bar: &mut BarWindow, monitor: &MonitorDesc, settings: &Settings) -> Placed {
        // Everything of the bar is laid out at the monitor's DPI times `ui.scale`.
        let dpi = crate::bar::ui_dpi(monitor.dpi, settings.ui.scale);
        // At a small `ui.scale` the text keeps its minimum size, so the strip grows to hold it.
        let thickness = super::strip_thickness(settings.top_bar.height_px, dpi).max(super::compose::min_strip_h(dpi, &Gdi));
        let placed = crate::bar::reserve(bar, monitor.rect, thickness, true);
        let Placed::Strip { rect: strip, .. } = placed else { return placed };

        let st = self.states.entry(bar.device.clone()).or_insert_with(|| BarState {
            input: 0,
            geometry: None,
            pointer: input::State::default(),
            key: None,
            frame: None,
            bell_px: 0,
        });
        // A bar that was made again (monitor unplugged and back) has new windows: its old hover state means nothing.
        let input_hwnd = bar.hwnds()[1];
        if st.input != input_hwnd {
            st.input = input_hwnd;
            st.pointer = input::State::default();
        }
        st.geometry = Some(Geometry { window: super::window_rect(strip, dpi), strip_h: thickness, dpi });
        self.clock_text = clock::now_text(&settings.clock, &Locale::user());
        present(st, bar, settings, &self.clock_text, self.fronts.get(&bar.device));
        arm_clock(settings);
        placed
    }

    /// A bar went away: forget it, and stop the clock timer with the last one.
    pub fn forget(&mut self, device: &str) {
        self.states.remove(device);
        if self.states.is_empty() {
            kill_timer(TIMER_CLOCK);
            kill_timer(TIMER_START);
        }
    }

    /// Draws every laid-out bar again from its state: the look, the settings or the clock changed.
    pub fn refresh(&mut self, bars: &mut [BarWindow], settings: &Settings) {
        for bar in bars {
            if let Some(st) = self.states.get_mut(&bar.device) {
                present(st, bar, settings, &self.clock_text, self.fronts.get(&bar.device));
            }
        }
    }

    /// `top_bar.*` or `clock.*` changed: new clock text and timer, then every bar again.
    pub fn on_settings(&mut self, bars: &mut [BarWindow], settings: &Settings) {
        self.clock_text = clock::now_text(&settings.clock, &Locale::user());
        arm_clock(settings);
        self.refresh(bars, settings);
    }

    /// The window model's front apps or titles changed (`Delta::front`), or bars were made: every monitor takes the
    /// front app of its own (`Model::front_on`), and the bars whose front app changed are drawn again.
    pub fn sync_fronts(&mut self, bars: &mut [BarWindow], settings: &Settings, model: &Model, monitors: &[MonitorDesc]) {
        for m in monitors {
            match self.front_of(model, &m.device) {
                Some(front) => {
                    self.fronts.insert(m.device.clone(), front);
                }
                None => {
                    self.fronts.remove(&m.device);
                }
            }
        }
        // The bars compare what they drew with what they would draw: unchanged ones cost a comparison.
        self.refresh(bars, settings);
    }

    fn front_of(&mut self, model: &Model, device: &str) -> Option<FrontView> {
        let f = model.front_on(device)?;
        let name = self.names.name(&f.app, f.hwnd);
        Some(FrontView { app: f.app, window: f.hwnd, name, title: f.title })
    }

    /// One of [`owns_message`]'s messages.
    pub fn on_message(&mut self, msg: u32, wp: usize, bars: &mut [BarWindow], settings: &Settings) {
        match msg {
            WM_APP_CLOCK => self.on_clock(bars, settings),
            WM_TIMER if wp == TIMER_CLOCK => self.on_clock(bars, settings),
            WM_TIMER if wp == TIMER_START => {
                kill_timer(TIMER_START);
                system::finish_start();
            }
            _ => {}
        }
    }

    /// The minute (or second) turned, or the system time or locale changed: new text, redraw only if it differs, and the
    /// next one-shot timer.
    fn on_clock(&mut self, bars: &mut [BarWindow], settings: &Settings) {
        let text = clock::now_text(&settings.clock, &Locale::user());
        if text != self.clock_text {
            self.clock_text = text;
            self.refresh(bars, settings);
        }
        arm_clock(settings);
    }

    /// A mouse message of an input window, as the window forwards it (`window`: the low 32 bits of its handle, `msg`
    /// the mouse message, `lparam` its position). Returns `false` when the window is not a top bar's, so the caller
    /// can offer it to the dock.
    pub fn on_mouse(&mut self, window: u32, msg: u32, lparam: isize, bars: &mut [BarWindow], settings: &Settings) -> bool {
        let Some((device, st)) = self.states.iter_mut().find(|(_, s)| s.input as usize as u32 == window) else { return false };
        let Some(event) = input::decode(msg, lparam) else { return true };
        let Some(frame) = st.frame.as_ref() else { return true };
        let outcome = st.pointer.apply(event, |x, y| frame.item_at(x, y));
        let device = device.clone();
        if outcome.redraw {
            if let (Some(bar), Some(st)) = (bars.iter_mut().find(|b| b.device == device), self.states.get_mut(&device)) {
                present(st, bar, settings, &self.clock_text, self.fronts.get(&device));
            }
        }
        if let Some((button, item)) = outcome.click {
            if let Some(a) = action(button, item) {
                self.run(a, &device, item);
            }
        }
        true
    }

    fn run(&mut self, a: Action, device: &str, item: Item) {
        let owner = msgs::app_hwnd();
        match a {
            Action::Start => {
                if system::open_start() == system::StartOutcome::Posted {
                    set_timer(TIMER_START, system::START_CHECK_MS);
                }
            }
            Action::Notifications => {
                system::open_notification_centre();
            }
            Action::DbbMenu | Action::AppMenu => {
                let Some(st) = self.states.get(device) else { return };
                let (Some(g), Some(area)) = (st.geometry, st.frame.as_ref().and_then(|f| f.area(item))) else { return };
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
                    (_, Some(f)) => menus::open_app_menu(anchor, AppTarget { app: f.app.clone(), window: f.window, name: f.name.clone() }, owner),
                    _ => {}
                }
            }
        }
    }
}

// --- drawing ----------------------------------------------------------------------------------------------------------

/// Lays the bar out from its state (when something it depends on changed), draws the content into the window and places
/// the islands.
fn present(st: &mut BarState, bar: &mut BarWindow, settings: &Settings, clock_text: &str, front: Option<&FrontView>) {
    let Some(g) = st.geometry else { return };
    let (name, title) = compose::left_text(front.map(|f| f.name.as_str()), front.map(|f| f.title.as_str()), settings.top_bar.window_title);
    let inputs = Inputs {
        window_w: g.window.width(),
        strip_h: g.strip_h,
        dpi: g.dpi,
        name,
        title,
        clock: clock_text.to_string(),
        bell: settings.top_bar.notification_icon,
    };
    if st.key.as_ref() != Some(&inputs) {
        st.frame = Some(compose::compose(&inputs, &Gdi));
        st.key = Some(inputs);
    }
    let Some(frame) = st.frame.as_ref() else { return };
    let look = *bar.glass().look();
    paint(bar.glass(), frame, &mut st.bell_px, st.pointer, &look);
    if let Err(e) = bar.place(g.window, &frame.pieces) {
        log::warn!("top bar on {}: {e}", bar.device);
    }
}

fn rect_f(r: Rect) -> RectF {
    RectF { x: r.left as f32, y: r.top as f32, w: r.width() as f32, h: r.height() as f32 }
}

/// Puts the content of `frame` into the window's model: text, hover plates, the bell. The window draws it with the
/// islands; labels are rasterised again only when their text or style changed.
fn paint(glass: &mut GlassWindow, frame: &Frame, bell_px: &mut u32, pointer: input::State, look: &Look) {
    let rgb = style::text_rgb(look);
    let colour = [rgb[0], rgb[1], rgb[2], 1.0];
    let labels = [
        (TEXT_MONOGRAM, &frame.monogram),
        (TEXT_NAME, &frame.name),
        (TEXT_TITLE, &frame.title),
        (TEXT_CLOCK, &frame.clock),
    ];
    for (slot, label) in labels {
        let Some(l) = label else {
            glass.clear_text(slot);
            continue;
        };
        let spec = TextSpec {
            text: &l.text,
            style: l.style,
            origin: l.origin,
            colour,
            z: Z_CONTENT,
            opacity: l.opacity,
            shadow_colour: [0.0; 4],
        };
        if let Err(e) = glass.set_text(slot, &spec) {
            log::debug!("top bar text {slot} ({:?}): {e}", l.text);
            glass.clear_text(slot);
        }
    }

    let pressed = pointer.pressed_item();
    for (slot, item) in ITEMS.into_iter().enumerate() {
        let lit = pointer.hover == Some(item) || pressed == Some(item);
        match frame.areas.iter().find(|a: &&Area| a.item == item) {
            Some(a) if lit => glass.set_quad(
                slot,
                QuadSpec {
                    z: Z_PLATE,
                    rect: rect_f(a.rect),
                    radius: a.rect.height() as f32 / 2.0,
                    fill: Fill::Solid(style::plate_rgba(look, pressed == Some(item))),
                    image: None,
                    opacity: 1.0,
                },
            ),
            _ => glass.clear_quad(slot),
        }
    }

    match frame.bell {
        Some(r) => {
            let px = r.width().max(1) as u32;
            if *bell_px != px {
                match glyph::rasterize(Glyph::Bell, px) {
                    Some(img) => match glass.set_image(IMAGE_BELL, &img.rgba, img.size[0], img.size[1], Alpha::Straight) {
                        Ok(()) => *bell_px = px,
                        Err(e) => log::warn!("top bar bell: {e}"),
                    },
                    None => log::warn!("top bar bell: no glyph at {px} px"),
                }
            }
            glass.set_quad(
                QUAD_BELL,
                QuadSpec {
                    z: Z_CONTENT,
                    rect: rect_f(r),
                    radius: 0.0,
                    fill: Fill::Solid(colour),
                    image: Some(IMAGE_BELL),
                    opacity: 1.0,
                },
            );
        }
        None => {
            glass.clear_quad(QUAD_BELL);
            glass.clear_image(IMAGE_BELL);
            *bell_px = 0;
        }
    }
}

// --- timers -----------------------------------------------------------------------------------------------------------

fn set_timer(id: usize, ms: u32) {
    let app = msgs::app_hwnd();
    if app != 0 {
        // SAFETY: our own window; setting the same id again restarts the timer, which is what a one-shot re-arm wants.
        unsafe { SetTimer(Some(HWND(app as *mut _)), id, ms, None) };
    }
}

fn kill_timer(id: usize) {
    let app = msgs::app_hwnd();
    if app != 0 {
        // SAFETY: our own window and timer id; killing a timer that does not exist is an error value only.
        let _ = unsafe { KillTimer(Some(HWND(app as *mut _)), id) };
    }
}

/// The next clock tick: just after the next minute (second) boundary.
fn arm_clock(settings: &Settings) {
    set_timer(TIMER_CLOCK, clock::ms_until_next_tick_now(&settings.clock));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_click_table() {
        use Button::{Left, Right};
        assert_eq!(action(Left, Item::Monogram), Some(Action::Start));
        assert_eq!(action(Right, Item::Monogram), Some(Action::DbbMenu));
        assert_eq!(action(Left, Item::AppName), Some(Action::AppMenu));
        assert_eq!(action(Right, Item::AppName), None);
        assert_eq!(action(Left, Item::Clock), Some(Action::Notifications));
        assert_eq!(action(Left, Item::Bell), Some(Action::Notifications));
        assert_eq!(action(Right, Item::Bell), None);
    }

    #[test]
    fn the_messages_of_the_top_bar_are_recognised() {
        assert!(owns_message(WM_APP_CLOCK, 0));
        assert!(owns_message(WM_TIMER, TIMER_CLOCK) && owns_message(WM_TIMER, TIMER_START));
        assert!(!owns_message(WM_TIMER, 1) && !owns_message(WM_TIMER, 2));
        assert!(!owns_message(msgs::WM_APP_SYSTEM, TIMER_CLOCK));
    }

    #[test]
    fn the_ids_do_not_clash_with_the_skeleton_or_the_dock() {
        for taken in [msgs::WM_APP_ABN, msgs::WM_APP_APPBAR, msgs::WM_APP_MONITORS, msgs::WM_APP_FULLSCREEN, msgs::WM_APP_QUIT, msgs::WM_APP_SYSTEM, msgs::WM_APP_TASKBAR, msgs::WM_APP_RESTART] {
            assert!(taken != WM_APP_CLOCK);
        }
        assert!(!crate::dock::wm::owns(WM_APP_CLOCK));
        for taken in [msgs::TIMER_RELAYOUT, msgs::TIMER_FULLSCREEN_RESTORE, crate::dock::wm::TIMER_STARTING] {
            assert!(taken != TIMER_CLOCK && taken != TIMER_START);
        }
    }

    #[test]
    fn forgetting_a_bar_that_never_existed_is_harmless() {
        let mut t = TopBars::new();
        t.forget("\\\\.\\DISPLAY9");
        assert!(t.states.is_empty());
    }
}
