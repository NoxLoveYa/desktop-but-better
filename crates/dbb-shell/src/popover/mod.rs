//! Popovers (docs/visual-design.md 4, docs/shell-design.md 9, W12): small glass popups that are not menus, on the same
//! `popup::Host` as the menus (foreground while open, Esc and an outside click close, the foreground goes back). Same
//! glass, font, scale and palette as the menus (`menu::style`).
//!
//! ```text
//! calendar.rs   Calendar    the clock's popover: month grid in the locale's week, today in the accent, previous/next
//! about.rs      About       name, version, licence, links to CREDITS.md and the source
//! volume.rs     Volume      the volume item's popover: mute, slider, output devices, link to the sound settings
//! network.rs    Network     the network item's popover: the connection, the Wi-Fi networks in range, link to the settings
//! battery.rs    Battery     the battery item's popover: level, time left, power mode, energy saver, link to the settings
//! tray.rs       Tray        the tray chevron's popover: the icons of the background apps (`top_bar.tray`, `crate::tray`)
//! pin.rs        Pin<C>      the pin button of every popover and the `P` key: pinned, a popover stays open (see below)
//! ```
//!
//! # Pinning
//!
//! Every popover is opened as a [`pin::Pin`] around its content: a small button at the right end of its first row (each
//! layout leaves the room, `pin_box`) and the `P` key pin it. A pinned popover leaves the popup host's active slot for the
//! list of pinned popups (`popup`): it stays on screen, live, without taking the foreground, and opening a menu or
//! another popover leaves it open; its bar item (or Esc after a click on it) closes it. The pin again unpins it: it is a
//! normal popover then, which an outside click closes. Asking for a widget that is pinned closes it ([`open`]). Not
//! saved: a restart starts with none, except `--pin-popover` (`app::DevOpts`).
//!
//! # Flow
//!
//! Like a menu, a popover is only **asked for**: [`submit`] keeps the [`Request`] and posts [`WM_APP_POPOVER_OPEN`] to the
//! app window (the asker runs inside a handler that has `App` borrowed; the composition host and the look live in
//! `App`). The app's turn of the loop calls [`take_pending`] and [`open`]. Nothing is posted or drawn while no popover is
//! open: an open one only draws on input, and the calendar's one timer fires at midnight.

pub mod about;
pub mod battery;
pub mod calendar;
pub mod network;
pub mod pin;
pub mod tray;
pub mod volume;

use std::cell::RefCell;
use std::path::PathBuf;

use dbb_glass::RectF;
use dbb_win::{
    backdrop::Rect,
    text::{self, TextStyle},
};
use windows::Win32::{
    Foundation::{HWND, LPARAM, WPARAM},
    UI::WindowsAndMessaging::{PostMessageW, WM_APP},
};

use crate::glass_window::{GlassWindow, Look, Paint, TextSpec};
use crate::menu::style::{self, Hc};
use crate::msgs;
use crate::popup::{self, screen, Plan};
pub use crate::popup::{Anchor, Context};

/// Posted to the app window by [`submit`]. Clear of `msgs` (1 to 10), `menu::WM_APP_MENU` (+40), the dock (+0x40 to
/// +0x46), the clock (+0x60, +0x61), the menu request (+0x70) and the popover request (+0x72).
pub const WM_APP_POPOVER_OPEN: u32 = WM_APP + 0x72;
/// Posted to the app window when the system time or time zone changed: an open popover reads the date again.
pub const WM_APP_POPOVER_TIME: u32 = WM_APP + 0x73;

/// Virtual-key codes the popovers answer.
pub(crate) const VK_RETURN: u32 = 0x0D;
pub(crate) const VK_ESCAPE: u32 = 0x1B;
pub(crate) const VK_SPACE: u32 = 0x20;
pub(crate) const VK_PRIOR: u32 = 0x21;
pub(crate) const VK_NEXT: u32 = 0x22;
pub(crate) const VK_END: u32 = 0x23;
pub(crate) const VK_HOME: u32 = 0x24;
pub(crate) const VK_LEFT: u32 = 0x25;
pub(crate) const VK_UP: u32 = 0x26;
pub(crate) const VK_RIGHT: u32 = 0x27;
pub(crate) const VK_DOWN: u32 = 0x28;
pub(crate) const VK_TAB: u32 = 0x09;

/// Stacking above the glass (the glass sits at 0): plates under icons under text, as in the menus.
pub(crate) const Z_PLATE: i32 = 100;
pub(crate) const Z_MARK: i32 = 110;
pub(crate) const Z_ICON: i32 = 120;
pub(crate) const Z_TEXT: i32 = 130;

/// The accent of the settings window (`dbb-settings` theme), straight RGBA, and the ink on it.
const ACCENT: [f32; 4] = [0x3d as f32 / 255.0, 0x7b as f32 / 255.0, 1.0, 1.0];
const ON_ACCENT: [f32; 4] = [1.0, 1.0, 1.0, 1.0];

/// What a popover is asked to show.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Request {
    /// The month calendar under the clock.
    Calendar { anchor: Anchor },
    /// Name, version, licence and links, under the dbb menu's item.
    About { anchor: Anchor },
    /// Mute, slider and output devices, under the volume item.
    Volume { anchor: Anchor },
    /// The connection and the Wi-Fi networks in range, under the network item.
    Network { anchor: Anchor },
    /// The level, the time left and the power mode, under the battery item.
    Battery { anchor: Anchor },
    /// The icons of the background apps, under the tray chevron.
    Tray { anchor: Anchor },
}

impl Request {
    pub fn anchor(&self) -> Anchor {
        match *self {
            Request::Calendar { anchor }
            | Request::About { anchor }
            | Request::Volume { anchor }
            | Request::Network { anchor }
            | Request::Battery { anchor }
            | Request::Tray { anchor } => anchor,
        }
    }

    /// The widget's name in the pinned list (and on the `--pin-popover` command line).
    pub fn id(&self) -> &'static str {
        match self {
            Request::Calendar { .. } => "calendar",
            Request::About { .. } => "about",
            Request::Volume { .. } => "volume",
            Request::Network { .. } => "network",
            Request::Battery { .. } => "battery",
            Request::Tray { .. } => "tray",
        }
    }
}

thread_local! {
    static PENDING: RefCell<Option<Request>> = const { RefCell::new(None) };
    /// The latest request of each widget (its anchor) and what it was made from, to make a pinned popover again when its
    /// monitor changed scale or work area, or the high-contrast theme changed.
    static LAST: RefCell<Vec<Made>> = const { RefCell::new(Vec::new()) };
}

/// Keeps `request` (the latest wins) and wakes the app window. UI thread only.
pub fn submit(request: Request) {
    PENDING.with(|p| *p.borrow_mut() = Some(request));
    let app = msgs::app_hwnd();
    if app != 0 {
        // SAFETY: a plain call; a window that is gone makes it fail, which is fine.
        let _ = unsafe {
            PostMessageW(
                Some(HWND(app as *mut _)),
                WM_APP_POPOVER_OPEN,
                WPARAM(0),
                LPARAM(0),
            )
        };
    }
}

/// Wakes the app window to tell an open popover that the time changed (posted: `WM_TIMECHANGE` is sent, and the sender
/// may be waiting for us). Nothing happens when no popup is open.
pub fn post_time_changed() {
    let app = msgs::app_hwnd();
    if app != 0 && popup::any_open() {
        // SAFETY: a plain call; a window that is gone makes it fail, which is fine.
        let _ = unsafe {
            PostMessageW(
                Some(HWND(app as *mut _)),
                WM_APP_POPOVER_TIME,
                WPARAM(0),
                LPARAM(0),
            )
        };
    }
}

/// A request is waiting for the app window to open it (a menu row asked for a popover that is not open yet).
pub fn has_pending() -> bool {
    PENDING.with(|p| p.borrow().is_some())
}

pub fn take_pending() -> Option<Request> {
    PENDING.with(|p| p.borrow_mut().take())
}

/// Opens the popover `request` asks for, on the monitor its anchor is on; closes the active popup that is open (pinned
/// popups stay). Asking for a widget that is pinned closes that popover instead (and gives back the foreground a menu
/// left for it). `version`: what the About popover shows.
pub fn open(ctx: &Context<'_>, request: Request, version: &str) -> Result<(), String> {
    if toggles_pinned(request.id(), popup::close_pinned, popup::return_handover) {
        return Ok(());
    }
    open_as(ctx, request, version, false, &[])
}

/// Asking for widget `id` closes its pinned popover (`close`, true when there was one). The menu that asked left the
/// foreground to be handed over to the popup it would open; none opens, so `give_back` returns it.
fn toggles_pinned(id: &str, close: impl FnOnce(&str) -> bool, give_back: impl FnOnce()) -> bool {
    let closed = close(id);
    if closed {
        give_back();
    }
    closed
}

/// Opens the popover pinned at once (`--pin-popover`). Nothing happens when its widget is pinned already. `fullscreen`: the
/// devices with a fullscreen app; on one of them it starts hidden.
pub fn open_pinned(
    ctx: &Context<'_>,
    request: Request,
    version: &str,
    fullscreen: &[String],
) -> Result<(), String> {
    open_as(ctx, request, version, true, fullscreen)
}

/// The pinned popovers whose monitor changed scale or work area, or whose high-contrast colours changed, are made again
/// (every size, position and colour follows): each one from its latest request, pinned, hidden if a fullscreen app runs
/// on its device (`fullscreen`). The others are left alone. Call after `popup::sync_pinned` has closed the ones whose
/// monitor is gone.
pub fn relayout_pinned(ctx: &Context<'_>, version: &str, fullscreen: &[String]) {
    for id in popup::pinned_ids() {
        let Some(made) = LAST.with(|l| l.borrow().iter().find(|m| m.request.id() == id).copied())
        else {
            continue;
        };
        let (x, y) = screen::anchor_point(made.request.anchor());
        if !made.stale(screen::work_area_at(x, y), style::system_hc()) {
            continue;
        }
        popup::close_pinned(id);
        if let Err(e) = open_as(ctx, made.request, version, true, fullscreen) {
            log::warn!("popover: {id} could not be laid out again: {e}");
        }
    }
}

/// What a popover was made from, to know when it must be made again.
#[derive(Clone, Copy)]
struct Made {
    request: Request,
    /// The monitor's work area and dpi at the anchor, as measured (before any fit to the work area).
    work: Rect,
    dpi: u32,
    /// The high-contrast colours the content read when it was built.
    hc: Hc,
}

impl Made {
    /// The monitor or the high-contrast theme is not what the popover was made for. `monitor`: the work area and dpi now
    /// (`None`: unknown, nothing to compare).
    fn stale(&self, monitor: Option<(Rect, u32)>, hc: Hc) -> bool {
        self.hc != hc || monitor.is_some_and(|m| m != (self.work, self.dpi))
    }
}

fn open_as(
    ctx: &Context<'_>,
    request: Request,
    version: &str,
    pinned: bool,
    fullscreen: &[String],
) -> Result<(), String> {
    let anchor = request.anchor();
    let (x, y) = screen::anchor_point(anchor);
    let (work, mut dpi) = screen::work_area_at(x, y).ok_or("popover: no monitor at the anchor")?;
    let credits = installed_credits();
    // Read before the content is made: a change in between makes the popover stale, which is the safe side.
    let hc = style::system_hc();
    LAST.with(|l| {
        let mut last = l.borrow_mut();
        last.retain(|m| m.request.id() != request.id());
        last.push(Made {
            request,
            work,
            dpi,
            hc,
        });
    });
    let mut tries = 0;
    loop {
        let mut content: Box<dyn popup::Content> = match request {
            Request::Calendar { .. } => Box::new(pin::Pin::new(
                calendar::Calendar::new(anchor, work, dpi),
                pinned,
            )),
            Request::About { .. } => Box::new(pin::Pin::new(
                about::About::new(anchor, work, dpi, version, credits.clone()),
                pinned,
            )),
            Request::Volume { .. } => Box::new(pin::Pin::new(
                volume::Volume::new(anchor, work, dpi),
                pinned,
            )),
            Request::Network { .. } => Box::new(pin::Pin::new(
                network::Network::new(anchor, work, dpi),
                pinned,
            )),
            Request::Battery { .. } => Box::new(pin::Pin::new(
                battery::Battery::new(anchor, work, dpi),
                pinned,
            )),
            Request::Tray { .. } => {
                Box::new(pin::Pin::new(tray::Tray::new(anchor, work, dpi), pinned))
            }
        };
        // Larger than the work area (a high scale on a small screen): made again at the scale that fits.
        let fit = content.plan().first().map_or(dpi, |p| {
            fit_dpi(dpi, (p.glass.width(), p.glass.height()), work)
        });
        if fit >= dpi || tries == FIT_TRIES {
            return if pinned {
                popup::open_pinned(ctx, content, fullscreen)
            } else {
                popup::open(ctx, content)
            };
        }
        (dpi, tries) = (fit, tries + 1);
    }
}

/// Most times a popover is made again to fit the work area (the text does not scale exactly with the dpi).
const FIT_TRIES: u32 = 3;
/// The scale never goes below this (a quarter of 96 dpi): under it nothing is readable and fitting is pointless.
const MIN_FIT_DPI: u32 = 24;

/// The dpi at which a popover of `size` (made at `dpi`) fits in `work`: `dpi` itself when it fits already, else `dpi`
/// reduced in proportion, a little under so that the rounding of the sizes does not leave it a pixel too large.
pub fn fit_dpi(dpi: u32, size: (i32, i32), work: Rect) -> u32 {
    let (w, h) = (size.0.max(1) as f64, size.1.max(1) as f64);
    let ratio = (f64::from(work.width()) / w).min(f64::from(work.height()) / h);
    if ratio >= 1.0 {
        return dpi;
    }
    ((f64::from(dpi) * ratio * 0.98) as u32).clamp(MIN_FIT_DPI.min(dpi), dpi)
}

/// `CREDITS.md` next to the running exe, when the install has it and something opens `.md` files (else the link goes
/// to the file in the repository, which every browser opens).
fn installed_credits() -> Option<PathBuf> {
    let file = std::env::current_exe()
        .ok()
        .map(|e| e.with_file_name("CREDITS.md"))
        .filter(|p| p.is_file())?;
    crate::actions::has_association(".md").then_some(file)
}

// --- shared pieces -----------------------------------------------------------------------------------------------

/// An integer rectangle (x, y, width, height), relative to the glass's top-left corner.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct IRect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl IRect {
    pub fn contains(&self, x: i32, y: i32) -> bool {
        x >= self.x && x < self.x + self.w && y >= self.y && y < self.y + self.h
    }

    /// The same box moved into window pixels (`origin`: the glass's top-left in the window).
    pub fn shifted(&self, origin: [f32; 2]) -> RectF {
        RectF {
            x: origin[0] + self.x as f32,
            y: origin[1] + self.y as f32,
            w: self.w as f32,
            h: self.h as f32,
        }
    }

    pub fn centre(&self) -> [f32; 2] {
        [
            self.x as f32 + self.w as f32 / 2.0,
            self.y as f32 + self.h as f32 / 2.0,
        ]
    }
}

/// What measures text for a popover's layout: [`measure`] in the product, fixed widths in the tests (GDI measuring on
/// several test threads at once is not stable).
pub type Measurer = fn(&str, &TextStyle) -> (i32, i32);

/// The padded size of `text` as an image, from GDI; a rough guess when GDI refuses.
pub fn measure(s: &str, style: &TextStyle) -> (i32, i32) {
    match text::measure(s, *style) {
        Ok(m) => (m.size[0] as i32, m.size[1] as i32),
        Err(_) => (
            s.chars().count() as i32 * style.px as i32 / 2 + 4,
            style.px as i32 + 5,
        ),
    }
}

/// Text slot `slot` with its image's top-left at `origin` (window pixels).
pub fn put_text(
    win: &mut GlassWindow,
    slot: usize,
    s: &str,
    style: TextStyle,
    origin: [f32; 2],
    colour: [f32; 4],
) {
    if s.is_empty() {
        win.clear_text(slot);
        return;
    }
    let spec = TextSpec {
        text: s,
        style,
        origin,
        colour,
        z: Z_TEXT,
        opacity: 1.0,
        shadow_colour: [0.0; 4],
    };
    if win.set_text(slot, &spec).is_err() {
        win.clear_text(slot);
    }
}

/// Text slot `slot` centred on `centre` (window pixels); `size`: the measured size of `s` in `style`.
pub fn put_text_centred(
    win: &mut GlassWindow,
    slot: usize,
    s: &str,
    style: TextStyle,
    size: (i32, i32),
    centre: [f32; 2],
    colour: [f32; 4],
) {
    let (w, h) = size;
    let origin = [
        (centre[0] - w as f32 / 2.0).round(),
        (centre[1] - h as f32 / 2.0).round(),
    ];
    put_text(win, slot, s, style, origin, colour);
}

/// The fill of "today" and the ink on it: the accent, or the system's highlight colours in high contrast.
pub fn accent(look: &Look, hc: &Hc) -> ([f32; 4], [f32; 4]) {
    if let Paint::HighContrast(_) = look.paint {
        (hc.highlight, hc.highlight_text)
    } else {
        (ACCENT, ON_ACCENT)
    }
}

/// The pin button's side, the room between it and the control left of it, and its distance from the row's right end, at
/// 100 % scale [U: taste]. The button's glyph is two thirds of its side.
pub(crate) const PIN_BTN: i32 = 24;
pub(crate) const PIN_GAP: i32 = 4;

/// The pin button at the right end of `row` (glass pixels), centred on the row's height.
pub(crate) fn pin_box(row: IRect, dpi: u32) -> IRect {
    let side = style::px(PIN_BTN, dpi);
    IRect {
        x: row.x + row.w - side,
        y: row.y + (row.h - side) / 2,
        w: side,
        h: side,
    }
}

/// The width the first row of a layout leaves for the pin button: the button and its gap.
pub(crate) fn pin_room(dpi: u32) -> i32 {
    style::px(PIN_BTN, dpi) + style::px(PIN_GAP, dpi)
}

/// The plan of a popover's one window: `glass` with the menus' corner radius and film.
pub fn plan(glass: Rect, dpi: u32) -> Plan {
    Plan {
        glass,
        radius: style::px(style::RADIUS, dpi),
        margin: style::px(style::MARGIN, dpi),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_box_contains_its_top_left_and_not_its_far_edges() {
        let r = IRect {
            x: 10,
            y: 20,
            w: 30,
            h: 40,
        };
        assert!(r.contains(10, 20) && r.contains(39, 59));
        assert!(!r.contains(40, 30) && !r.contains(20, 60) && !r.contains(9, 30));
        assert_eq!(r.centre(), [25.0, 40.0]);
        let s = r.shifted([12.0, 12.0]);
        assert_eq!((s.x, s.y, s.w, s.h), (22.0, 32.0, 30.0, 40.0));
    }

    #[test]
    fn a_popover_that_fits_keeps_its_scale_and_one_that_does_not_shrinks_to_the_work_area() {
        let work = Rect {
            left: 0,
            top: 37,
            right: 1280,
            bottom: 720 - 85,
        };
        assert_eq!(fit_dpi(96, (738, 450), work), 96, "fits");
        assert_eq!(fit_dpi(96, (1280, 598), work), 96, "exactly the work area");
        // 786 x 786 at 288 dpi in a 1280 x 598 work area: scaled by 598 / 786, a little under.
        let fit = fit_dpi(288, (786, 786), work);
        assert!(
            fit < 288 && fit >= (288.0 * 598.0 / 786.0 * 0.97) as u32,
            "{fit}"
        );
        // The width can be the one that does not fit.
        let narrow = Rect {
            left: 0,
            top: 0,
            right: 400,
            bottom: 2000,
        };
        assert!(fit_dpi(96, (800, 300), narrow) < 96);
        // Never below the floor, never above the dpi it was asked for.
        assert_eq!(fit_dpi(96, (100_000, 100_000), work), MIN_FIT_DPI);
        assert_eq!(fit_dpi(16, (100_000, 100_000), work), 16);
    }

    #[test]
    fn asking_for_a_pinned_widget_closes_it_and_gives_back_a_handed_over_foreground() {
        let mut given_back = 0;
        assert!(toggles_pinned(
            "volume",
            |id| id == "volume",
            || given_back += 1
        ));
        assert_eq!(given_back, 1, "the menu's foreground has nobody to take it");
        // Not pinned: it opens normally, which takes the handover itself.
        assert!(!toggles_pinned("volume", |_| false, || given_back += 1));
        assert_eq!(given_back, 1);
    }

    #[test]
    fn a_pinned_popover_is_made_again_only_when_its_monitor_or_the_high_contrast_colours_changed() {
        let work = Rect {
            left: 0,
            top: 37,
            right: 1920,
            bottom: 1000,
        };
        let hc = Hc {
            text: [1.0; 4],
            highlight: [0.0, 1.0, 1.0, 1.0],
            highlight_text: [0.0; 4],
            gray: [0.5; 4],
        };
        let made = Made {
            request: Request::Calendar {
                anchor: Anchor::Point { x: 1, y: 1 },
            },
            work,
            dpi: 96,
            hc,
        };
        assert!(
            !made.stale(Some((work, 96)), hc),
            "nothing changed (a monitor change elsewhere)"
        );
        assert!(
            !made.stale(None, hc),
            "the monitor is unknown: nothing to compare"
        );
        assert!(made.stale(Some((work, 144)), hc), "scale");
        assert!(
            made.stale(
                Some((
                    Rect {
                        bottom: 960,
                        ..work
                    },
                    96
                )),
                hc
            ),
            "work area (a bar was resized)"
        );
        let other = Hc {
            highlight: [1.0, 1.0, 0.0, 1.0],
            ..hc
        };
        assert!(made.stale(Some((work, 96)), other), "high-contrast theme");
    }

    #[test]
    fn a_request_hands_out_its_anchor() {
        let a = Anchor::Below(Rect {
            left: 1,
            top: 2,
            right: 3,
            bottom: 4,
        });
        assert_eq!(Request::Calendar { anchor: a }.anchor(), a);
        assert_eq!(Request::About { anchor: a }.anchor(), a);
        assert_eq!(Request::Volume { anchor: a }.anchor(), a);
        assert_eq!(Request::Network { anchor: a }.anchor(), a);
        assert_eq!(Request::Battery { anchor: a }.anchor(), a);
        assert_eq!(Request::Tray { anchor: a }.anchor(), a);
    }

    #[test]
    fn each_widget_has_its_own_pin_id_and_the_dev_flag_names_them() {
        let a = Anchor::Point { x: 1, y: 1 };
        let ids = [
            Request::Calendar { anchor: a }.id(),
            Request::About { anchor: a }.id(),
            Request::Volume { anchor: a }.id(),
            Request::Network { anchor: a }.id(),
            Request::Battery { anchor: a }.id(),
            Request::Tray { anchor: a }.id(),
        ];
        assert_eq!(
            ids,
            ["calendar", "about", "volume", "network", "battery", "tray"]
        );
        for id in ids {
            assert!(
                crate::app::DevPopover::parse(id).is_some(),
                "--pin-popover {id}"
            );
        }
    }

    #[test]
    fn the_pin_box_ends_a_row_centred_on_its_height_and_scales() {
        let row = IRect {
            x: 6,
            y: 6,
            w: 268,
            h: 44,
        };
        let pin = pin_box(row, 96);
        assert_eq!(
            pin,
            IRect {
                x: 6 + 268 - 24,
                y: 6 + (44 - 24) / 2,
                w: 24,
                h: 24
            }
        );
        assert_eq!(pin_room(96), 28);
        let big = pin_box(row, 192);
        assert_eq!((big.w, big.x + big.w), (48, row.x + row.w));
        assert_eq!(pin_room(192), 56);
    }

    #[test]
    fn the_latest_request_wins_and_is_taken_once() {
        let a = Anchor::Point { x: 1, y: 1 };
        let b = Anchor::Point { x: 2, y: 2 };
        // No app window in a test: `submit` only keeps the request.
        submit(Request::Calendar { anchor: a });
        submit(Request::About { anchor: b });
        assert_eq!(take_pending(), Some(Request::About { anchor: b }));
        assert_eq!(take_pending(), None);
    }

    #[test]
    fn today_takes_the_accent_and_high_contrast_the_system_highlight() {
        let hc = Hc {
            text: [1.0; 4],
            highlight: [0.0, 1.0, 1.0, 1.0],
            highlight_text: [0.0, 0.0, 0.0, 1.0],
            gray: [0.5; 4],
        };
        assert_eq!(accent(&Look::default(), &hc), (ACCENT, ON_ACCENT));
        let look = Look {
            paint: Paint::HighContrast([0.0; 3]),
            ..Look::default()
        };
        assert_eq!(accent(&look, &hc), (hc.highlight, hc.highlight_text));
    }
}
