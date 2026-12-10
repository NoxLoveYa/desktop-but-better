//! The display popover (`docs/display-item.md`, `docs/visual-design.md` 4): one brightness slider per monitor, an HDR pill
//! for each monitor that has HDR, the four display modes (what Win+P offers) and a "Display settings…" row. The
//! confirmation that follows a mode change is [`confirm`].
//!
//! The state comes from `dbb_win::display` and the app's end of the service (`crate::display`) through [`Host`]: the
//! snapshot when the popover opens and again when a display change, a colour event or an HDR outcome made it stale; every
//! other `external_changed` (the app calls it after each worker outcome) reads the workers' state only. What the popover
//! changes goes to the workers as jobs and mailbox writes, never a blocking call.
//! While it is open the DDC workers stay, the panel's event query runs and `DisplayInformation` tells it about HDR
//! changes made elsewhere ([`dbb_win::display::colour`]). The popover closes in `external_changed` when the item is off.
//!
//! The slider answers a press anywhere on its band and a drag (the popup host captures the mouse), the wheel over it and
//! the keys of [`keys`]. The boxes ([`Layout`]), the [`Model`] and the answers to input are pure and unit-tested; the system
//! is injected.

use dbb_glass::{Alpha, RectF};
use dbb_win::{
    backdrop::Rect,
    display::{colour, topology::Win32Error, Display as Monitor, Snapshot, TargetId},
    glyph::{self, Glyph},
};

use super::{
    accent, measure, pin::Pinnable, plan as plan_of, IRect, Measurer, VK_DOWN, VK_END, VK_ESCAPE,
    VK_HOME, VK_LEFT, VK_NEXT, VK_PRIOR, VK_RETURN, VK_RIGHT, VK_SPACE, VK_TAB, VK_UP,
};
use crate::display::ModeFailure;
use crate::glass_window::{GlassWindow, Look, QuadSpec};
use crate::menu::style::{self, faded, px, Hc};
use crate::popup::{place, screen, Anchor, CloseReason, Content, Event, Plan, Reply, TimerRequest};
use crate::volume::Wheel;

mod bridge;
mod confirm;
mod host;
mod input;
mod keys;
mod layout;
mod model;
mod paint;

pub use confirm::Confirm;

use host::{Host, Live};
use layout::{DisplaySpec, Layout, Spec, Target, Widths};
use model::{Inputs, Model, Slider, MAX_DISPLAYS};
use paint::Ink;

const TITLE: &str = "Displays";
const SETTINGS_LABEL: &str = "Display settings…";

// Sizes at 100 % scale, in device pixels [U: taste]; the glass, its radius, its film, the row height and the text sizes
// are the menus'.
const MIN_W: i32 = 300;
const MAX_W: i32 = 400;
const TITLE_H: i32 = 32;
const SLIDER_ROW_H: i32 = 36;
const PILL_H: i32 = 24;
const GAP: i32 = 8;
const TRACK_MIN_W: i32 = 120;
const TRACK_H: i32 = 4;
const THUMB: i32 = 16;

// Slots of the window's content model (the pin button's are 900 and up).
const QUAD_PLATE: usize = 0;
const QUAD_CHECK: usize = 1; // 4 slots
const QUAD_SEP: usize = 5; // 6 slots
const QUAD_DISPLAY: usize = 16;
const QUAD_STRIDE: usize = 5;
const QUAD_PILL: usize = 0;
const QUAD_TRACK: usize = 1;
const QUAD_FILL: usize = 2;
const QUAD_THUMB: usize = 3;
const QUAD_SUN: usize = 4;
const IMAGE_CHECK: usize = 0;
const IMAGE_SUN: usize = 1;
const TEXT_TITLE: usize = 0;
const TEXT_INTRO: usize = 1;
const TEXT_MODE_HEADER: usize = 2;
const TEXT_SETTINGS: usize = 3;
const TEXT_MODE_LINE: usize = 4;
const TEXT_MODE: usize = 5; // 4 slots
const TEXT_DISPLAY: usize = 10;
const TEXT_STRIDE: usize = 6;
const TEXT_NAME: usize = 0;
const TEXT_MAIN: usize = 1;
const TEXT_PILL: usize = 2;
const TEXT_PERCENT: usize = 3;
const TEXT_LINE: usize = 4;
const TEXT_NOTE: usize = 5;

pub struct Display {
    host: Box<dyn Host>,
    /// The last snapshot (`snapshot`), cut to [`MAX_DISPLAYS`].
    snap: Option<Snapshot>,
    /// The displays the rows show (the snapshot's, the bar's own monitor first).
    displays: Vec<Monitor>,
    model: Model,
    layout: Layout,
    anchor: Anchor,
    work: Rect,
    /// The glass rectangle on the screen.
    glass: Rect,
    dpi: u32,
    hc: Hc,
    /// The `HMONITOR` of the bar that opened the popover.
    bar: Option<isize>,
    hover: Option<Target>,
    focus: Option<Target>,
    /// The target a press went down on (a click needs the release on it).
    pressed: Option<Target>,
    /// The display whose slider is held: moves set its brightness.
    dragging: Option<usize>,
    /// News came while a slider was held and was not read: the end of the drag reads it.
    reload_skipped: bool,
    /// The level the user put on each slider (kept when a monitor stops answering).
    shown: Vec<(TargetId, u8)>,
    /// The failure of the last mode switch, shown once under the mode rows.
    mode_error: Option<(ModeFailure, Win32Error)>,
    /// Displays whose HDR write failed, shown once.
    hdr_failed: Vec<TargetId>,
    /// The size the sun's image holds, and whether the check mark is uploaded.
    sun_uploaded: Option<u32>,
    check_uploaded: bool,
    wheel: Wheel,
    /// Between `opened` and `closed`.
    session: bool,
    watch: Option<colour::Watch>,
    measure: Measurer,
}

impl Display {
    /// The popover under `anchor` on the monitor with work area `work`, showing the system's state now.
    pub fn new(anchor: Anchor, work: Rect, dpi: u32) -> Self {
        Self::with(anchor, work, dpi, Box::new(Live), measure)
    }

    fn with(anchor: Anchor, work: Rect, dpi: u32, host: Box<dyn Host>, measure: Measurer) -> Self {
        let (x, y) = screen::anchor_point(anchor);
        let mut me = Self {
            host,
            snap: None,
            displays: Vec::new(),
            model: Model::default(),
            layout: Layout::new(dpi, Widths::default(), &Spec::default()),
            anchor,
            work,
            glass: work,
            dpi,
            hc: style::system_hc(),
            bar: screen::monitor_at(x, y),
            hover: None,
            focus: None,
            pressed: None,
            dragging: None,
            reload_skipped: false,
            shown: Vec::new(),
            mode_error: None,
            hdr_failed: Vec::new(),
            sun_uploaded: None,
            check_uploaded: false,
            wheel: Wheel::default(),
            session: false,
            watch: None,
            measure,
        };
        me.reload();
        me
    }

    /// Reads the system again after news; the popover closes when the item went off.
    pub(super) fn refresh(&mut self) -> Reply {
        self.reload_skipped = false;
        // The item went off (`top_bar.display`): there is nothing to control any more.
        if !self.host.item_on() {
            return Reply {
                redraw: false,
                close: true,
                timer: TimerRequest::Keep,
            };
        }
        reply(self.reload())
    }

    /// Reads the system again. `true` when what is shown changed (the layout and the place are made again).
    fn reload(&mut self) -> bool {
        // The outcomes first: an HDR outcome makes the snapshot stale.
        let news = self.host.news();
        self.mode_error = news.mode_error.or(self.mode_error);
        for target in news.hdr_failed {
            if !self.hdr_failed.contains(&target) {
                self.hdr_failed.push(target);
            }
        }
        let mut snap = self.snapshot();
        let model = self.build_model(&snap);
        // A remote session has nothing to start: no displays are kept.
        if model.intro.is_some() {
            snap.displays.clear();
        }
        let new_displays = monitors(&snap.displays) != monitors(&self.displays);
        // A display change ended the DDC workers (`App::display_monitors_changed`): the monitors that stayed read again.
        if self.session && !new_displays {
            self.read_untracked();
        }
        if model == self.model && snap.displays == self.displays {
            return false;
        }
        self.displays = snap.displays;
        for row in &model.displays {
            if let Slider::Level(p) = row.slider {
                self.remember_level(row.target, p);
            }
        }
        if spec_of(&model) != spec_of(&self.model) {
            self.hover = None;
            self.pressed = None;
        }
        self.model = model;
        self.focus = self
            .focus
            .filter(|f| keys::focus_order(&self.model).contains(f));
        self.relayout();
        if new_displays && self.session {
            self.start_session();
        }
        true
    }

    /// The system's state: a new snapshot at the first read and when a display change, a colour event or an HDR outcome
    /// made it stale; the one taken before otherwise. A brightness notification only changes the model, so it costs no
    /// call into the display configuration.
    fn snapshot(&mut self) -> Snapshot {
        if self.host.snapshot_stale() {
            self.snap = None;
        }
        let (host, bar) = (&self.host, self.bar);
        self.snap
            .get_or_insert_with(|| {
                let mut snap = host.snapshot(bar);
                snap.displays.truncate(MAX_DISPLAYS);
                snap
            })
            .clone()
    }

    /// Reads again every display whose brightness has no worker.
    fn read_untracked(&self) {
        for d in self.displays.iter().filter(|d| !self.host.tracked(d)) {
            self.host.read(d);
        }
    }

    fn build_model(&self, snap: &Snapshot) -> Model {
        let host = &self.host;
        let brightness: Vec<_> = snap.displays.iter().map(|d| host.brightness(d)).collect();
        let shown: Vec<_> = snap
            .displays
            .iter()
            .map(|d| self.level_of(d.target))
            .collect();
        let switching: Vec<_> = snap.displays.iter().map(|d| host.switching(d)).collect();
        Model::build(
            snap,
            &Inputs {
                brightness: &brightness,
                shown: &shown,
                switching: &switching,
                hdr_failed: &self.hdr_failed,
                modes: host.modes(),
                revert_pending: host.busy(),
                mode_error: self.mode_error,
            },
        )
    }

    fn level_of(&self, target: TargetId) -> Option<u8> {
        self.shown
            .iter()
            .find(|(t, _)| *t == target)
            .map(|(_, p)| *p)
    }

    fn remember_level(&mut self, target: TargetId, percent: u8) {
        match self.shown.iter_mut().find(|(t, _)| *t == target) {
            Some(entry) => entry.1 = percent,
            None => self.shown.push((target, percent)),
        }
    }

    fn relayout(&mut self) {
        self.layout = layout_of(&self.model, self.dpi, self.measure);
        self.glass = place::place(
            self.anchor,
            (self.layout.w, self.layout.h),
            self.work,
            px(style::ANCHOR_GAP, self.dpi),
        );
    }

    /// The popover is on screen: the workers, the panel's events and the colour events start; every display is read.
    fn start_session(&mut self) {
        if self.displays.is_empty() {
            return;
        }
        self.session = true;
        self.host.session(true, &self.displays);
        for d in &self.displays {
            self.host.read(d);
        }
        self.host.validate();
        self.watch = self.host.watch(&self.displays);
    }

    /// The control under a screen point, when it takes input: a slider that moves, a pill that clicks, a mode row that
    /// is enabled, the settings row.
    fn target_at(&self, x: i32, y: i32) -> Option<Target> {
        let hit = self
            .layout
            .target_at(x - self.glass.left, y - self.glass.top)?;
        keys::focus_order(&self.model).contains(&hit).then_some(hit)
    }

    /// Uploads the sun (when its size changed) and the check mark (once per window).
    fn set_glyphs(&mut self, win: &mut GlassWindow) {
        let sun = px(style::ICON, self.dpi).max(1) as u32;
        if self.sun_uploaded != Some(sun) {
            if let Some(img) = glyph::rasterize(Glyph::Sun, sun) {
                match win.set_image(IMAGE_SUN, &img.rgba, sun, sun, Alpha::Straight) {
                    Ok(()) => self.sun_uploaded = Some(sun),
                    Err(e) => log::warn!("display popover: sun glyph: {e}"),
                }
            }
        }
        if !self.check_uploaded {
            if let Some(img) = glyph::rasterize(Glyph::Check, sun) {
                match win.set_image(IMAGE_CHECK, &img.rgba, sun, sun, Alpha::Straight) {
                    Ok(()) => self.check_uploaded = true,
                    Err(e) => log::warn!("display popover: check mark: {e}"),
                }
            }
        }
    }
}

/// The `HMONITOR`s of some displays, in order.
fn monitors(displays: &[Monitor]) -> Vec<isize> {
    displays.iter().map(|d| d.monitor).collect()
}

/// The shape of a model: what room the layout makes.
fn spec_of(model: &Model) -> Spec {
    Spec {
        intro: model.intro.is_some(),
        displays: model
            .displays
            .iter()
            .map(|d| DisplaySpec {
                pill: d.pill.is_some(),
                track: d.slider.has_track(),
                note: d.note.is_some(),
            })
            .collect(),
        modes: model.modes.len(),
        mode_line: model.mode_line.is_some(),
    }
}

/// The widths the layout needs from the text of `model`.
fn widths_of(model: &Model, dpi: u32, measure: Measurer) -> Widths {
    let s = style::styles(dpi);
    let (label, hint) = (s.label, s.hint);
    let w = |text: &str| measure(text, &label).0;
    let gap = px(GAP, dpi);
    let max = |it: &mut dyn Iterator<Item = i32>| it.max().unwrap_or(0);
    let name = max(&mut model.displays.iter().map(|d| {
        w(&d.name)
            + if d.main {
                gap + measure(model::MAIN_LABEL, &hint).0
            } else {
                0
            }
    }));
    let lines = max(&mut model
        .intro
        .into_iter()
        .map(w)
        .chain(model.displays.iter().filter_map(|d| d.note).map(w))
        .chain(model.mode_line.iter().map(|l| w(l)))
        .chain(
            model
                .displays
                .iter()
                .any(|d| d.slider == Slider::Unsupported)
                .then(|| w(model::UNSUPPORTED_LINE)),
        ));
    Widths {
        percent: max(&mut [model::CHECKING, model::NO_ANSWER, "100%"]
            .into_iter()
            .map(w)),
        name,
        pill: measure(model::HDR_LABEL, &hint).0,
        rows: max(&mut model
            .modes
            .iter()
            .map(|m| w(m.label))
            .chain([w(SETTINGS_LABEL)])),
        lines,
    }
}

fn layout_of(model: &Model, dpi: u32, measure: Measurer) -> Layout {
    Layout::new(dpi, widths_of(model, dpi, measure), &spec_of(model))
}

fn reply(redraw: bool) -> Reply {
    Reply {
        redraw,
        close: false,
        timer: TimerRequest::Keep,
    }
}

impl Content for Display {
    fn max_levels(&self) -> usize {
        1
    }

    fn plan(&mut self) -> Vec<Plan> {
        vec![plan_of(self.glass, self.dpi)]
    }

    fn paint(&mut self, level: usize, win: &mut GlassWindow, glass: RectF, look: &Look) {
        if level != 0 {
            return;
        }
        let pal = style::palette(look, &self.hc);
        let (accent, on_accent) = accent(look, &self.hc);
        let origin = [glass.x, glass.y];
        win.set_glass(0, glass, px(style::RADIUS, self.dpi) as f32);
        self.set_glyphs(win);
        let plated = self.paint_plate(win, origin, &pal);
        self.paint_title(win, origin, &pal);
        let ink = Ink {
            origin,
            pal: &pal,
            accent: (accent, on_accent),
        };
        for i in 0..MAX_DISPLAYS {
            self.paint_display(win, i, &ink);
        }
        self.paint_separators(win, origin, &pal);
        self.paint_modes(win, origin, &pal, plated);
        self.paint_settings(win, origin, &pal, plated);
    }

    fn event(&mut self, event: Event) -> Reply {
        self.on_event(event)
    }

    fn external_changed(&mut self) -> Reply {
        // A drag owns the value while it lasts: the echo of our own change would only make the thumb jitter. The news is
        // read once when the drag ends (`end_drag`), or a display change in between would leave the sliders dead.
        if self.dragging.is_some() {
            self.reload_skipped = true;
            return Reply::IDLE;
        }
        self.refresh()
    }

    fn expects_system_change(&mut self, _: Option<u32>) -> bool {
        self.host.expects_change()
    }

    fn opened(&mut self) -> TimerRequest {
        self.start_session();
        TimerRequest::Keep
    }

    fn closed(&mut self, _: CloseReason) {
        if std::mem::take(&mut self.session) {
            self.host.session(false, &self.displays);
        }
        self.watch = None;
    }
}

impl Pinnable for Display {
    fn id(&self) -> &'static str {
        "display"
    }

    fn pin_rect(&self) -> IRect {
        self.layout.pin
    }
}

#[cfg(test)]
mod tests;
