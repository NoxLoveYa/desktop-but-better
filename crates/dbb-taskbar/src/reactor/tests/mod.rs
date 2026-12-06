mod reveal;
mod sweeps;
mod ui_wait;

use super::*;
use crate::os::Taskbar;
use crate::policy::Timings;
use crate::state::{self, StateFile};
use crate::sweep::{Identity, Started};
use crate::Error;
use std::cell::RefCell;
use std::rc::Rc;

struct World {
    visible: Vec<bool>,
    autohide: bool,
    ignore_set: bool,
    invalidations: u32,
    get_states: u32,
    sets: u32,
    file: Option<String>,
    /// Explorer is slow: a hide stays queued (window still visible) until `flush`.
    lag: bool,
    queued: Vec<usize>,
    /// `focus_taskbar` calls.
    focused: u32,
    /// The monitor point of each `focus_taskbar` call.
    focus_points: Vec<Option<Point>>,
    /// What `foreground_surface` reads.
    fg: Surface,
}

type W = Rc<RefCell<World>>;

/// Explorer works through the queued hides.
fn flush(w: &W) {
    let mut w = w.borrow_mut();
    for i in std::mem::take(&mut w.queued) {
        w.visible[i] = false;
    }
}

struct FakeShell {
    w: W,
    cache: Vec<Taskbar>,
}

impl Shell for FakeShell {
    fn taskbars(&mut self) -> &[Taskbar] {
        let n = self.w.borrow().visible.len();
        self.cache = (0..n)
            .map(|i| Taskbar {
                hwnd: 0x100 + i as isize,
                is_primary: i == 0,
            })
            .collect();
        &self.cache
    }
    fn invalidate(&mut self) {
        self.w.borrow_mut().invalidations += 1;
    }
    fn is_visible(&self, t: &Taskbar) -> bool {
        self.w.borrow().visible[(t.hwnd - 0x100) as usize]
    }
    fn is_hung(&self, _t: &Taskbar) -> bool {
        false
    }
    fn autohide(&self) -> Option<bool> {
        let mut w = self.w.borrow_mut();
        w.get_states += 1;
        Some(w.autohide)
    }
    fn set_autohide(&self, on: bool) -> Result<()> {
        let mut w = self.w.borrow_mut();
        w.sets += 1;
        if !w.ignore_set {
            w.autohide = on;
        }
        Ok(())
    }
    fn hide_async(&self, t: &Taskbar) -> Result<()> {
        let mut w = self.w.borrow_mut();
        let i = (t.hwnd - 0x100) as usize;
        if w.lag {
            w.queued.push(i);
        } else {
            w.visible[i] = false;
        }
        Ok(())
    }
    fn show_async(&self, t: &Taskbar) -> Result<()> {
        self.w.borrow_mut().visible[(t.hwnd - 0x100) as usize] = true;
        Ok(())
    }
    fn taskbar_is_foreground(&self) -> bool {
        false
    }
    fn move_focus_to_desktop(&self) -> Result<()> {
        Ok(())
    }
    fn focus_taskbar(&self, point: Option<Point>) -> Result<()> {
        let mut w = self.w.borrow_mut();
        w.focused += 1;
        w.focus_points.push(point);
        Ok(())
    }
    fn foreground_surface(&self) -> Surface {
        self.w.borrow().fg
    }
}

struct FakeStore(W);

impl StateStore for FakeStore {
    fn read(&self) -> Result<Option<String>> {
        Ok(self.0.borrow().file.clone())
    }
    fn write(&self, s: &StateFile) -> Result<()> {
        self.0.borrow_mut().file = Some(state::serialize(s));
        Ok(())
    }
    fn delete(&self) -> Result<()> {
        self.0.borrow_mut().file = None;
        Ok(())
    }
}

fn world(autohide: bool, taskbars: usize) -> W {
    Rc::new(RefCell::new(World {
        visible: vec![true; taskbars],
        autohide,
        ignore_set: false,
        invalidations: 0,
        get_states: 0,
        sets: 0,
        file: None,
        lag: false,
        queued: vec![],
        focused: 0,
        focus_points: Vec::new(),
        fg: Surface::Ignored,
    }))
}

fn reactor(w: &W) -> Reactor<FakeShell, FakeStore> {
    let shell = FakeShell {
        w: w.clone(),
        cache: vec![],
    };
    let started = Guard::start(
        shell,
        FakeStore(w.clone()),
        Timings::default(),
        Identity { pid: 1, created: 2 },
        |_| None,
    );
    match started {
        Ok(Started::Guard(g)) => Reactor::new(g),
        _ => panic!("expected a guard"),
    }
}

fn all_hidden(w: &W) -> bool {
    w.borrow().visible.iter().all(|v| !v)
}

/// A guard that hid the taskbar (auto-hide on, windows hidden), 3.6 tests start from here.
fn hidden_guard(w: &W) -> Reactor<FakeShell, FakeStore> {
    let mut r = reactor(w);
    r.start();
    r.handle(Event::Sweep, 1000);
    r.handle(Event::Timer, 1300);
    r.handle(Event::Timer, 3300);
    assert!(all_hidden(w) && r.next_deadline().is_none());
    r
}
