//! The panel as a `popup::Content`: the window plan, the paint, and the host's questions. What the input does is in
//! `events`, what a session call's outcome does is in `outcome`.

use std::collections::HashSet;

use dbb_glass::RectF;
use dbb_launcher::catalog::Doc;
use dbb_launcher::layout::{self, Geometry, RectI};
use dbb_launcher::session::Session;
use dbb_launcher::view::Focus;
use dbb_win::backdrop::Rect;

use super::drag::Drag;
use super::fieldview::{byte_of, first_visible};
use super::geo::{plan_of, rect_of};
use super::link::{self, Data, Work};
use super::motion::{Motion, Pose};
use super::paint::{px, Cx, IconSource, Painter, Surface, QUERY_PX, ROW_PAD};
use super::ports::Ports;
use super::wake::Wake;
use crate::glass_window::{GlassWindow, Look};
use crate::menu::style::{menu_palette, system_hc, Hc, Palette};
use crate::popup::{CloseReason, Content, Event, Plan, Reply, TimerRequest};

/// What the left button went down on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Press {
    Control(Focus),
    Menu(usize),
}

/// Where the query's text is drawn: the first visible byte, the caret and the selection in pixels from the text's left.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct FieldView {
    pub start: usize,
    pub caret_x: i32,
    pub selection: Option<(i32, i32)>,
}

/// What a panel is made of.
pub(super) struct Parts {
    pub session: Session,
    pub data: Data,
    pub work: RectI,
    pub dpi: u32,
    pub ports: Ports,
    pub icons: Box<dyn IconSource>,
    pub painter: Painter,
    /// The open number the hook gave (`flush_typeahead`); `None` for an open the hook did not make.
    pub seq: Option<u32>,
    pub animate: bool,
}

pub(super) struct Panel {
    pub(super) session: Session,
    pub(super) ports: Ports,
    pub(super) seq: Option<u32>,
    pub(super) work: RectI,
    pub(super) dpi: u32,
    pub(super) plan: Plan,
    /// The layout of the session's current view.
    pub(super) geo: Geometry,
    hc: Hc,
    pub(super) motion: Motion,
    pub(super) drag: Drag,
    pub(super) wake: Wake,
    painter: Painter,
    icons: Box<dyn IconSource>,
    /// What the session was given last (`apply_data` passes on only the differences).
    pub(super) applied: Data,
    folders: HashSet<String>,
    pub(super) field: FieldView,
    pub(super) caret_on: bool,
    /// The caret needs drawing again (it came on with a key).
    pub(super) caret_dirty: bool,
    pub(super) last_input: u64,
    pub(super) blink_ms: Option<u32>,
    pub(super) pressed: Option<Press>,
    /// Wheel units not yet a whole notch.
    pub(super) wheel: i32,
    pub(super) first_paint: bool,
    /// The work area and scale of the monitor the panel is moving to (`follow`).
    pub(super) dest: Option<(RectI, u32)>,
    /// The DPI the panel's window is about to change to by a move to another monitor (`follow`): the one
    /// `WM_DPICHANGED` that says so is the move's own and does not close the panel.
    pub(super) expected_dpi: Option<u32>,
    /// A pick left the foreground to what it opened.
    pub(super) gives_fg: bool,
    /// The clock the session last got: its timer counts from it.
    pub(super) last_clock: u64,
}

/// The paths of the folders among `docs` (their icon is the folder glyph).
fn folders_of(data: &Data) -> HashSet<String> {
    let files = data.files.iter().flat_map(|(_, docs)| docs.iter());
    data.recent
        .iter()
        .chain(files)
        .filter(|d: &&Doc| d.is_folder)
        .map(|d| d.path.clone())
        .collect()
}

impl Panel {
    pub(super) fn new(p: Parts) -> Self {
        let geo = layout::layout(p.session.view(), p.work, p.dpi);
        let plan = plan_of(&geo, p.dpi);
        let blink_ms = (p.ports.caret_blink_ms)();
        let folders = folders_of(&p.data);
        let mut panel = Self {
            session: p.session,
            seq: p.seq,
            work: p.work,
            dpi: p.dpi,
            plan,
            geo,
            hc: system_hc(),
            motion: Motion::new(p.animate),
            drag: Drag::new(px(4, p.dpi)),
            wake: Wake::default(),
            painter: p.painter,
            icons: p.icons,
            applied: p.data,
            folders,
            field: FieldView::default(),
            caret_on: true,
            caret_dirty: false,
            last_input: 0,
            blink_ms,
            pressed: None,
            wheel: 0,
            first_paint: true,
            dest: None,
            expected_dpi: None,
            gives_fg: false,
            last_clock: 0,
            ports: p.ports,
        };
        panel.refresh();
        panel
    }

    /// The panel's milliseconds: what the session's clock is.
    pub(super) fn now(&self) -> u64 {
        (self.ports.now_ms)()
    }

    /// The layout and the field's view for the session's current view.
    pub(super) fn refresh(&mut self) {
        self.geo = layout::layout(self.session.view(), self.work, self.dpi);
        self.field = self.field_view();
    }

    fn field_view(&self) -> FieldView {
        let v = self.session.view();
        let size = px(QUERY_PX as i32, self.dpi).max(1) as u32;
        let width = |s: &str| (self.ports.text_width)(s, size);
        let caret_w = self.geo.caret_rect(0).width();
        let avail = self.geo.field().right - self.geo.text_left() - px(ROW_PAD, self.dpi) - caret_w;
        let (caret, anchor) = (byte_of(&v.query, v.caret), byte_of(&v.query, v.anchor));
        let start = first_visible(&v.query, caret, self.field.start, avail, &width);
        let at = |b: usize| width(&v.query[start..b.max(start)]);
        let caret_x = at(caret);
        let selection = (anchor != caret).then(|| {
            let a = at(anchor);
            (a.min(caret_x), a.max(caret_x))
        });
        FieldView {
            start,
            caret_x,
            selection,
        }
    }

    /// The caret's rectangle on the screen.
    pub(super) fn caret_rect(&self) -> RectI {
        self.geo.caret_rect(self.field.caret_x)
    }

    /// The control (a tile) under a screen point.
    pub(super) fn tile_at(&self, x: i32, y: i32) -> Option<usize> {
        match self.geo.hit(x, y) {
            Some(Focus::Tile(i)) => Some(i),
            _ => None,
        }
    }

    /// Paints everything into `s`: the glass rules of §8.2.2 first (once per open), then the content. `glass` is the
    /// maximum glass in window pixels (the plan's), `pal` the palette of the window's look.
    pub(super) fn paint_on(&mut self, s: &mut dyn Surface, glass: RectF, pal: Palette) {
        let pose = self.motion.pose();
        let max = self.geo.max_glass();
        let shift = [glass.x - max.left as f32, glass.y - max.top as f32];
        s.glass(
            glass_now(self.geo.glass(), max, shift, pose),
            px(layout::RADIUS, self.dpi) as f32 * pose.scale,
        );
        if std::mem::take(&mut self.first_paint) {
            // §8.2.2 rules 2 and 3, once per open: blur and region at the maximum, scheme held after the hand-over.
            // After the first glass: the window has no piece 0 to pin before it.
            s.bounds(Some(glass));
            s.hold_scheme(true);
            crate::trace::launcher::event("first paint (option B glass)");
        }
        let places = self
            .drag
            .places(self.session.view().tiles.len(), &|i| self.geo.tile_rect(i));
        let caret = (self.caret_on && !self.motion.closing() && !self.motion.in_transit())
            .then(|| self.caret_rect());
        let cx = Cx {
            view: self.session.view(),
            geo: &self.geo,
            pal,
            dpi: self.dpi,
            shift,
            fade: pose.fade,
            text_start: self.field.start,
            caret,
            selection: self.field.selection,
            tiles: &places,
            pressed: match self.pressed {
                Some(Press::Control(f)) => Some(f),
                _ => None,
            },
            menu_pressed: match self.pressed {
                Some(Press::Menu(i)) => Some(i),
                _ => None,
            },
            folders: &self.folders,
        };
        self.painter.paint(s, &mut *self.icons, &cx);
        crate::trace::launcher::drawn();
    }

    /// The panel draws its glyphs with `rasterize` from now on.
    #[cfg(test)]
    pub(super) fn set_rasterize(
        &mut self,
        rasterize: fn(dbb_win::glyph::Glyph, u32) -> Option<dbb_win::glyph::GlyphImage>,
    ) {
        self.painter.set_rasterize(rasterize);
    }

    /// The image slot a glyph at `size` px was drawn with.
    #[cfg(test)]
    pub(super) fn glyph_image(&self, glyph: dbb_win::glyph::Glyph, size: u32) -> Option<usize> {
        self.painter.glyph_image(glyph, size)
    }

    /// The data the session was given changed: the folder paths follow.
    pub(super) fn set_applied(&mut self, data: Data) -> Data {
        self.folders = folders_of(&data);
        std::mem::replace(&mut self.applied, data)
    }
}

/// The glass as it is now in window pixels: the layout's rectangle, scaled about its top centre by the motion.
fn glass_now(glass: RectI, max: RectI, shift: [f32; 2], pose: Pose) -> RectF {
    let w = glass.width() as f32 * pose.scale;
    let h = glass.height() as f32 * pose.scale;
    RectF {
        x: shift[0] + glass.left as f32 + (glass.width() as f32 - w) / 2.0,
        y: shift[1] + max.top as f32,
        w,
        h,
    }
}

impl Content for Panel {
    /// The menu levels are drawn inside the panel's glass (the layout replaces the list area), so there is one window.
    fn max_levels(&self) -> usize {
        1
    }

    fn plan(&mut self) -> Vec<Plan> {
        vec![self.plan]
    }

    fn paint(&mut self, level: usize, window: &mut GlassWindow, glass: RectF, look: &Look) {
        if level != 0 {
            return;
        }
        let pal = menu_palette(look, &self.hc, crate::accent::highlight());
        // The trace counts the capture sessions of this window only (a pinned popover's are not the panel's).
        crate::trace::launcher::window(window.hwnd());
        self.paint_on(window, glass, pal);
    }

    fn event(&mut self, event: Event) -> Reply {
        self.on_event(event)
    }

    /// The app pumped the shared icon cache: the icons that arrived are drawn.
    fn time_changed(&mut self) -> Reply {
        Reply {
            redraw: true,
            ..Reply::IDLE
        }
    }

    fn external_changed(&mut self) -> Reply {
        self.on_external()
    }

    fn gives_foreground(&self) -> bool {
        self.gives_fg
    }

    fn expects_system_change(&mut self, dpi: Option<u32>) -> bool {
        self.take_expected_dpi(dpi)
    }

    /// The panel has no mouse capture at rest: the top bar and the dock hear the cursor while it is open (hover,
    /// magnification, tooltips, previews, the wheel), and a click on one closes the panel and is that bar's click too
    /// (`popup::dismiss_unheld`).
    fn holds_mouse(&self) -> bool {
        false
    }

    fn opened(&mut self) -> TimerRequest {
        let now = self.now();
        let first = self.blink_ms.map(|ms| now + u64::from(ms));
        self.last_input = now;
        self.wake.blink(first);
        self.wake.request(now)
    }

    fn foreground_result(&mut self, taken: bool) {
        if !taken {
            log::warn!("launcher: the panel did not get the foreground");
        }
        crate::trace::launcher::event(if taken {
            "foreground taken"
        } else {
            "foreground refused"
        });
        if let Some(seq) = self.seq {
            (self.ports.flush_typeahead)(seq, taken);
        }
    }

    fn closed(&mut self, reason: CloseReason) {
        // A change the last move expected and that never came must not swallow a real one later.
        self.expected_dpi = None;
        (self.ports.panel_open)(false);
        crate::trace::launcher::end();
        // Told to the fullscreen rule: whether the bars of a monitor with a game stay (`launcher::summon`).
        let keep = crate::launcher::summon::keeps_bars(
            reason,
            self.gives_fg,
            (self.ports.press_on_ours)(),
        );
        crate::launcher::summon::closed(keep);
        // Also drops the data and the paste the link held for this open: no catalog stays held while it is closed.
        link::set_open(false);
        link::push(Work::Closed);
    }

    fn wants_text(&self) -> bool {
        true
    }

    fn caret(&self) -> Option<Rect> {
        Some(rect_of(self.caret_rect()))
    }

    fn animating(&self) -> bool {
        self.motion.running() || self.drag.sliding()
    }
}
