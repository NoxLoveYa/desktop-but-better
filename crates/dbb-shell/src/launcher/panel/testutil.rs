//! Fakes for the panel's tests: ports that count their calls, a surface that records what was drawn, icons that are
//! never ready, a launcher core that logs its calls, and a panel built from them. No window, no clock, no clipboard.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

use dbb_glass::{Alpha, RectF};
use dbb_launcher::catalog::{Catalog, Doc, Entry, Facts, Kind, Tile};
use dbb_launcher::fold::fold;
use dbb_launcher::intent::{Intent, Power, Target};
use dbb_launcher::layout::RectI;
use dbb_launcher::session::Session;
use dbb_launcher::usage::Usage;
use dbb_win::backdrop::Rect;
use dbb_win::text::TextStyle;

use super::content::{Panel, Parts};
use super::link::{Core, Data};
use super::paint::{IconSource, Painter, Surface};
use super::ports::Ports;
use super::texts::{Raster, Texts};
use crate::apps::icons::IconImage;
use crate::glass_window::QuadSpec;
use crate::launcher::AppRequest;
use crate::menu::style::{palette, Hc};

pub(super) const WORK: RectI = RectI::new(0, 0, 1920, 1080);
pub(super) const DPI: u32 = 96;
/// A second monitor to the right of the first, at 150 % scale.
pub(super) const WORK_B: RectI = RectI::new(1920, 0, 4480, 1400);
pub(super) const DPI_B: u32 = 144;

/// The two test monitors: the work area and DPI at a screen point.
fn work_area_at(x: i32, _: i32) -> Option<(Rect, u32)> {
    let (work, dpi) = if x < WORK.right {
        (WORK, DPI)
    } else {
        (WORK_B, DPI_B)
    };
    Some((super::geo::rect_of(work), dpi))
}

/// The handle of the monitor at a point: 1 for the first monitor, 2 for the second.
fn monitor_at(x: i32, _: i32) -> Option<isize> {
    Some(if x < WORK.right { 1 } else { 2 })
}

/// What the fake ports were asked, per test thread.
#[derive(Default)]
pub(super) struct Calls {
    /// `(open number, the panel took the foreground)` of each flush.
    pub flush: Vec<(u32, bool)>,
    pub panel_open: Vec<bool>,
    pub double_click: usize,
    pub paste: usize,
    pub allowed: usize,
    /// The key being handled is a replayed one.
    pub replayed: bool,
    /// The windows the panel brought to the front, in order; and whether the ladder worked.
    pub switched: Vec<i64>,
    pub switch_failed: bool,
    pub ctrl: bool,
    pub shift: bool,
    /// A button is down over one of our windows.
    pub press_on_ours: bool,
}

thread_local! {
    static CALLS: RefCell<Calls> = RefCell::default();
}

pub(super) fn calls<R>(f: impl FnOnce(&mut Calls) -> R) -> R {
    CALLS.with_borrow_mut(f)
}

/// The ports of a test: a clock the test moves, and the system calls counted in [`Calls`].
pub(super) fn ports(clock: &Rc<Cell<u64>>, blink: Option<u32>) -> Ports {
    thread_local! {
        static BLINK: Cell<Option<u32>> = const { Cell::new(None) };
    }
    BLINK.set(blink);
    let clock = Rc::clone(clock);
    Ports {
        now_ms: Box::new(move || clock.get()),
        double_click_ms: || {
            calls(|c| c.double_click += 1);
            500
        },
        caret_blink_ms: || BLINK.get(),
        ctrl_down: || calls(|c| c.ctrl),
        shift_down: || calls(|c| c.shift),
        panel_open: |open| calls(|c| c.panel_open.push(open)),
        flush_typeahead: |seq, to_panel| calls(|c| c.flush.push((seq, to_panel))),
        allow_foreground: || calls(|c| c.allowed += 1),
        replayed: || calls(|c| c.replayed),
        switch_to: |hwnd| {
            calls(|c| {
                c.switched.push(hwnd);
                !c.switch_failed
            })
        },
        decompose: |c| c.to_string(),
        // Ten pixels a character.
        text_width: |s, _| s.chars().count() as i32 * 10,
        client_animations: || true,
        paste: |_| calls(|c| c.paste += 1),
        press_on_ours: || calls(|c| c.press_on_ours),
        work_area_at,
        monitor_at,
    }
}

pub(super) fn facts() -> Facts {
    Facts {
        updates_pending: false,
        file_search: false,
        recent: true,
        history: true,
        decimal: '.',
        now_day: 100,
        apps_loaded: true,
        ..Facts::default()
    }
}

pub(super) fn entry(key: &str, kind: Kind, name: &str, launch: Target) -> Entry {
    Entry {
        key: key.to_owned(),
        kind,
        name: name.to_owned(),
        folded: fold(name),
        keywords: Vec::new(),
        detail: String::new(),
        launch,
        admin_path: None,
    }
}

pub(super) fn catalog() -> Arc<Catalog> {
    let mut entries = vec![
        entry(
            "app:notepad",
            Kind::App,
            "Notepad",
            Target::AppsFolder("id.notepad".into()),
        ),
        entry(
            "app:paint",
            Kind::App,
            "Paint",
            Target::AppsFolder("id.paint".into()),
        ),
        entry(
            "app:edge",
            Kind::App,
            "Edge",
            Target::AppsFolder("id.edge".into()),
        ),
        entry(
            "app:excel",
            Kind::App,
            "Excel",
            Target::AppsFolder("id.excel".into()),
        ),
        entry(
            "app:explorer",
            Kind::App,
            "Explorer",
            Target::AppsFolder("id.explorer".into()),
        ),
    ];
    entries.extend(dbb_launcher::actions::entries());
    Arc::new(Catalog { entries })
}

pub(super) fn tile(name: &str) -> Tile {
    Tile {
        key: format!("app:{name}"),
        name: name.to_owned(),
        launch: Target::AppsFolder(format!("id.{name}")),
        admin_path: None,
    }
}

pub(super) fn doc(path: &str, is_folder: bool) -> Doc {
    Doc {
        path: path.to_owned(),
        name: path.rsplit('\\').next().unwrap_or(path).to_owned(),
        folder: "C:\\Docs".to_owned(),
        type_text: String::new(),
        modified: 0,
        is_folder,
    }
}

pub(super) fn data(pins: Vec<Tile>, facts: Facts) -> Data {
    Data {
        catalog: catalog(),
        pins,
        recent: Vec::new(),
        files: None,
        facts,
        user: "Ada Lovelace".to_owned(),
        windows: Vec::new(),
        procs: None,
        run_words: None,
    }
}

/// A text raster of ten pixels a character, sixteen high.
pub(super) fn fake_raster(s: &str, _: TextStyle) -> Option<Raster> {
    let w = s.chars().count() as u32 * 10;
    Some(Raster {
        rgba: vec![255; (w * 16 * 4) as usize],
        size: [w, 16],
    })
}

pub(super) struct NoIcons;

impl IconSource for NoIcons {
    fn app(&mut self, _: &Target, _: u32) -> Option<Arc<IconImage>> {
        None
    }

    fn file_type(&mut self, _: &str, _: u32) -> Option<Arc<IconImage>> {
        None
    }
}

/// A surface that remembers what it was given.
#[derive(Default)]
pub(super) struct Rec {
    pub glass: Vec<RectF>,
    pub bounds: Vec<Option<RectF>>,
    pub holds: Vec<bool>,
    pub quads: HashMap<usize, QuadSpec>,
    pub images: HashMap<usize, [u32; 2]>,
}

impl Surface for Rec {
    fn glass(&mut self, rect: RectF, _: f32) {
        self.glass.push(rect);
    }

    /// As the real `Content` does: there is no piece to pin until a glass has been set.
    fn bounds(&mut self, bounds: Option<RectF>) {
        if !self.glass.is_empty() {
            self.bounds.push(bounds);
        }
    }

    fn hold_scheme(&mut self, hold: bool) {
        self.holds.push(hold);
    }

    fn quad(&mut self, slot: usize, quad: QuadSpec) {
        self.quads.insert(slot, quad);
    }

    fn clear_quad(&mut self, slot: usize) {
        self.quads.remove(&slot);
    }

    fn image(&mut self, slot: usize, _: &[u8], size: [u32; 2], _: Alpha) {
        self.images.insert(slot, size);
    }

    fn clear_image(&mut self, slot: usize) {
        self.images.remove(&slot);
    }
}

/// What a panel is built from in a test.
#[derive(Clone)]
pub(super) struct Spec {
    pub animate: bool,
    pub blink: Option<u32>,
    pub pins: Vec<Tile>,
    pub facts: Facts,
    pub seq: Option<u32>,
}

impl Default for Spec {
    fn default() -> Self {
        Self {
            animate: false,
            blink: None,
            pins: Vec::new(),
            facts: facts(),
            seq: Some(7),
        }
    }
}

pub(super) struct Fixture {
    pub panel: Panel,
    pub clock: Rc<Cell<u64>>,
}

impl Fixture {
    pub(super) fn new(spec: Spec) -> Self {
        let clock = Rc::new(Cell::new(0));
        let data = data(spec.pins.clone(), spec.facts);
        let ports = ports(&clock, spec.blink);
        let mut session = Session::new(
            Arc::clone(&data.catalog),
            data.pins.clone(),
            data.recent.clone(),
            data.user.clone(),
            data.facts,
        );
        session.set_viewport(WORK, DPI);
        session.set_usage(&Usage::default());
        Self {
            panel: Panel::new(Parts {
                session,
                data,
                work: WORK,
                dpi: DPI,
                ports,
                icons: Box::new(NoIcons),
                painter: Painter::new(Texts::with(fake_raster)),
                seq: spec.seq,
                animate: spec.animate,
            }),
            clock,
        }
    }

    pub(super) fn at(&self, ms: u64) {
        self.clock.set(ms);
    }

    /// The palette a paint of the panel uses.
    pub(super) fn paint(&mut self, rec: &mut Rec) {
        let glass = self.glass_in_window();
        let pal = palette(&crate::glass_window::Look::default(), &hc());
        self.panel.paint_on(rec, glass, pal);
    }

    /// The maximum glass in window pixels, as the host gives it.
    pub(super) fn glass_in_window(&mut self) -> RectF {
        use crate::popup::Content;
        self.panel.plan()[0].glass_in_window()
    }
}

fn hc() -> Hc {
    Hc {
        text: [1.0; 4],
        highlight: [0.0, 0.0, 1.0, 1.0],
        highlight_text: [1.0; 4],
        gray: [0.5; 4],
    }
}

/// A launcher core that logs what the panel asked.
#[derive(Default)]
pub(super) struct FakeCore {
    pub log: Vec<String>,
    pub executed: Vec<Intent>,
    pub forced: Vec<Power>,
    pub closed: usize,
    pub answer: Option<AppRequest>,
}

impl Core for FakeCore {
    fn execute(&mut self, intent: Intent) -> Option<AppRequest> {
        self.log.push(format!("execute {intent:?}"));
        let answer = matches!(intent, Intent::WindowsStart)
            .then(|| self.answer.clone())
            .flatten();
        self.executed.push(intent);
        answer
    }

    fn execute_anyway(&mut self, power: Power) -> bool {
        self.log.push(format!("anyway {power:?}"));
        self.forced.push(power);
        true
    }

    fn panel_closed(&mut self) {
        self.log.push("closed".to_owned());
        self.closed += 1;
    }
}
