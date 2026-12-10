use super::bridge::News;
use super::keys::focus_order;
use super::model::Pill;
use super::*;
use dbb_win::display::{topology::Modes, Brightness, Hdr, Topology};
use dbb_win::text::TextStyle;
use std::cell::RefCell;
use std::rc::Rc;

/// What the fake system holds and what the popover did to it.
#[derive(Default)]
struct World {
    displays: Vec<Monitor>,
    topology: Option<Topology>,
    remote: bool,
    brightness: Vec<(String, Brightness)>,
    modes: Option<Modes>,
    pending: bool,
    /// The item is off in the settings (`top_bar.display`).
    off: bool,
    news: News,
    switching: Vec<TargetId>,
    expects: bool,
    log: Vec<String>,
    /// A display change, a colour event or an HDR outcome came: the next read takes a new snapshot.
    stale: bool,
    /// How many snapshots were taken.
    snapshots: usize,
    /// Displays whose DDC worker a display change ended (`ddc::stop_all`); a read starts it again.
    untracked: Vec<TargetId>,
}

type Shared = Rc<RefCell<World>>;

struct Fake(Shared);

impl World {
    /// What the app does on a display change: the snapshot is stale and every DDC worker is gone.
    fn display_change(&mut self) {
        self.stale = true;
        self.untracked = self.displays.iter().map(|d| d.target).collect();
    }
}

impl Host for Fake {
    fn snapshot_stale(&self) -> bool {
        std::mem::take(&mut self.0.borrow_mut().stale)
    }
    fn tracked(&self, d: &Monitor) -> bool {
        !self.0.borrow().untracked.contains(&d.target)
    }
    fn snapshot(&self, bar: Option<isize>) -> Snapshot {
        let mut w = self.0.borrow_mut();
        w.snapshots += 1;
        let mut displays = w.displays.clone();
        model::bar_first(&mut displays, bar);
        Snapshot {
            displays,
            topology: w.topology,
            remote: w.remote,
        }
    }
    fn brightness(&self, d: &Monitor) -> Brightness {
        let w = self.0.borrow();
        if w.untracked.contains(&d.target) {
            // No worker: the row has nothing to show but the cached level.
            return Brightness::Checking { cached: None };
        }
        w.brightness
            .iter()
            .find(|(p, _)| *p == d.path)
            .map_or(Brightness::Checking { cached: None }, |(_, b)| *b)
    }
    fn read(&self, d: &Monitor) {
        let mut w = self.0.borrow_mut();
        w.untracked.retain(|t| *t != d.target);
        w.log.push(format!("read {}", d.name));
    }
    fn write(&self, d: &Monitor, percent: u8) -> bool {
        let mut w = self.0.borrow_mut();
        w.log.push(format!("write {} {percent}", d.name));
        true
    }
    fn modes(&self) -> Option<Modes> {
        self.0.borrow().modes
    }
    fn busy(&self) -> bool {
        self.0.borrow().pending
    }
    fn item_on(&self) -> bool {
        !self.0.borrow().off
    }
    fn news(&self) -> News {
        std::mem::take(&mut self.0.borrow_mut().news)
    }
    fn switching(&self, d: &Monitor) -> bool {
        self.0.borrow().switching.contains(&d.target)
    }
    fn expects_change(&self) -> bool {
        self.0.borrow().expects
    }
    fn validate(&self) {
        self.0.borrow_mut().log.push("validate".into());
    }
    fn set_mode(&self, mode: Topology) {
        self.0.borrow_mut().log.push(format!("mode {mode:?}"));
    }
    fn set_hdr(&self, d: &Monitor, on: bool) {
        self.0.borrow_mut().log.push(format!("hdr {} {on}", d.name));
    }
    fn settings(&self) {
        self.0.borrow_mut().log.push("settings".into());
    }
    fn session(&self, open: bool, displays: &[Monitor]) {
        self.0
            .borrow_mut()
            .log
            .push(format!("session {open} {}", displays.len()));
    }
    fn watch(&self, displays: &[Monitor]) -> Option<colour::Watch> {
        self.0
            .borrow_mut()
            .log
            .push(format!("watch {}", displays.len()));
        None
    }
}

fn display(n: u32, name: &str, hdr: Hdr) -> Monitor {
    Monitor {
        target: TargetId {
            adapter: (0, 0),
            id: n,
        },
        device: format!("\\\\.\\DISPLAY{n}"),
        monitor: n as isize * 0x10,
        name: name.to_string(),
        path: format!("path-{n}"),
        internal: false,
        primary: n == 1,
        hdr,
    }
}

fn modes(valid: &[Topology]) -> Modes {
    let mut m = Modes::default();
    for t in valid {
        m.set(*t, true);
    }
    m
}

/// Half an em per character: no GDI (measuring on parallel test threads is not stable).
fn fixed_measure(s: &str, style: &TextStyle) -> (i32, i32) {
    (
        s.chars().count() as i32 * style.px as i32 / 2 + 4,
        style.px as i32 + 5,
    )
}

fn work() -> Rect {
    Rect {
        left: 0,
        top: 37,
        right: 1920,
        bottom: 1080 - 85,
    }
}

fn anchor() -> Anchor {
    Anchor::Below(Rect {
        left: 1700,
        top: 5,
        right: 1730,
        bottom: 32,
    })
}

/// A popover over a fake world with `displays`; every one answers `Level(50)`.
fn world(displays: Vec<Monitor>) -> Shared {
    let brightness = displays
        .iter()
        .map(|d| (d.path.clone(), Brightness::Level { percent: 50 }))
        .collect();
    Rc::new(RefCell::new(World {
        displays,
        topology: Some(Topology::Extend),
        brightness,
        ..World::default()
    }))
}

fn popover_in(w: &Shared) -> Display {
    Display::with(
        anchor(),
        work(),
        96,
        Box::new(Fake(w.clone())),
        fixed_measure,
    )
}

fn two_displays() -> (Display, Shared) {
    let w = world(vec![
        display(1, "Dell U2723QE", Hdr::Off),
        display(2, "LG 27GL850", Hdr::Unsupported),
    ]);
    w.borrow_mut().modes = Some(modes(&[
        Topology::Internal,
        Topology::Clone,
        Topology::Extend,
        Topology::External,
    ]));
    let p = popover_in(&w);
    (p, w)
}

fn log(w: &Shared) -> Vec<String> {
    std::mem::take(&mut w.borrow_mut().log)
}

/// Glass pixels of a box's middle, as screen pixels.
fn screen(p: &Display, r: IRect) -> (i32, i32) {
    let [x, y] = r.centre();
    (p.glass.left + x as i32, p.glass.top + y as i32)
}

/// Clicks the box pick finds in the layout.
fn click_layout(p: &mut Display, pick: impl FnOnce(&Layout) -> IRect) -> Reply {
    let r = pick(&p.layout);
    click(p, r)
}

fn click(p: &mut Display, r: IRect) -> Reply {
    let (x, y) = screen(p, r);
    p.event(Event::MouseDown {
        x,
        y,
        primary: true,
    });
    p.event(Event::MouseUp {
        x,
        y,
        primary: true,
    })
}

#[test]
fn the_fake_world_opens_with_every_control_on_the_focus_ring() {
    let (p, _) = two_displays();
    let order = focus_order(&p.model);
    // Two sliders, the one pill-less display, the enabled non-current modes, the settings row.
    assert_eq!(
        order,
        [
            Target::Slider(0),
            Target::Slider(1),
            Target::Pill(0),
            Target::Mode(0),
            Target::Mode(1),
            Target::Mode(3),
            Target::Settings
        ]
    );
    assert_eq!(p.model.displays[0].pill, Some(Pill::Off));
}

mod keys;
mod layout;
mod pointer;
mod session;
