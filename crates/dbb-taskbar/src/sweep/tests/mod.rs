mod end_session;
mod guard;
mod restore;
mod retry;
mod watchdog;

use super::*;
use crate::os::Taskbar;
use crate::policy::Timings;
use crate::{Error, RestoreOutcome};
use std::cell::RefCell;
use std::rc::Rc;

#[derive(Debug, Clone, PartialEq, Eq)]
enum Ev {
    GetState,
    SetAutohide(bool),
    Hide(isize),
    Show(isize),
    Focus,
    StateWrite { restore: bool },
    StateDelete,
}

struct Win {
    tb: Taskbar,
    visible: bool,
}

struct World {
    events: Vec<Ev>,
    autohide: bool,
    windows: Vec<Win>,
    hung: bool,
    foreground_taskbar: bool,
    /// A policy that ignores our write.
    ignore_set: bool,
    /// `ABM_GETSTATE` fails (explorer did not answer): `autohide()` is `None`.
    fail_get: bool,
    /// `ABM_SETSTATE` fails (explorer did not take the message).
    fail_set: bool,
    /// `ShowWindowAsync` fails (window gone).
    fail_hide: bool,
    file: Option<String>,
    fail_state_write: bool,
}

type W = Rc<RefCell<World>>;

fn world(autohide: bool, taskbars: usize) -> W {
    let windows = (0..taskbars)
        .map(|i| Win {
            tb: Taskbar {
                hwnd: 0x100 + i as isize,
                is_primary: i == 0,
            },
            visible: true,
        })
        .collect();
    Rc::new(RefCell::new(World {
        events: vec![],
        autohide,
        windows,
        hung: false,
        foreground_taskbar: false,
        ignore_set: false,
        fail_get: false,
        fail_set: false,
        fail_hide: false,
        file: None,
        fail_state_write: false,
    }))
}

struct FakeShell {
    w: W,
    cache: Vec<Taskbar>,
}

impl FakeShell {
    fn new(w: &W) -> Self {
        Self {
            w: w.clone(),
            cache: vec![],
        }
    }
}

impl Shell for FakeShell {
    fn taskbars(&mut self) -> &[Taskbar] {
        self.cache = self
            .w
            .borrow()
            .windows
            .iter()
            .map(|x| x.tb.clone())
            .collect();
        &self.cache
    }
    fn invalidate(&mut self) {}
    fn is_visible(&self, t: &Taskbar) -> bool {
        self.w
            .borrow()
            .windows
            .iter()
            .any(|x| x.tb == *t && x.visible)
    }
    fn is_hung(&self, _t: &Taskbar) -> bool {
        self.w.borrow().hung
    }
    fn autohide(&self) -> Option<bool> {
        let mut w = self.w.borrow_mut();
        if w.windows.is_empty() {
            return None;
        }
        w.events.push(Ev::GetState);
        if w.fail_get {
            return None;
        }
        Some(w.autohide)
    }
    fn set_autohide(&self, on: bool) -> Result<()> {
        let mut w = self.w.borrow_mut();
        w.events.push(Ev::SetAutohide(on));
        if w.fail_set {
            return Err(Error::Os {
                code: 0,
                op: "ABM_SETSTATE (no answer)",
            });
        }
        if !w.ignore_set {
            w.autohide = on;
        }
        Ok(())
    }
    fn hide_async(&self, t: &Taskbar) -> Result<()> {
        let mut w = self.w.borrow_mut();
        w.events.push(Ev::Hide(t.hwnd));
        if w.fail_hide {
            return Err(Error::Os {
                code: 1400,
                op: "ShowWindowAsync",
            });
        }
        for x in w.windows.iter_mut().filter(|x| x.tb == *t) {
            x.visible = false;
        }
        Ok(())
    }
    fn show_async(&self, t: &Taskbar) -> Result<()> {
        let mut w = self.w.borrow_mut();
        w.events.push(Ev::Show(t.hwnd));
        for x in w.windows.iter_mut().filter(|x| x.tb == *t) {
            x.visible = true;
        }
        Ok(())
    }
    fn taskbar_is_foreground(&self) -> bool {
        self.w.borrow().foreground_taskbar
    }
    fn move_focus_to_desktop(&self) -> Result<()> {
        let mut w = self.w.borrow_mut();
        w.events.push(Ev::Focus);
        w.foreground_taskbar = false;
        Ok(())
    }
    fn focus_taskbar(&self, _point: Option<crate::reveal::Point>) -> Result<()> {
        Ok(())
    }
    fn foreground_surface(&self) -> crate::reveal::Surface {
        crate::reveal::Surface::Ignored
    }
}

struct FakeStore(W);

impl StateStore for FakeStore {
    fn read(&self) -> Result<Option<String>> {
        Ok(self.0.borrow().file.clone())
    }
    fn write(&self, s: &StateFile) -> Result<()> {
        let mut w = self.0.borrow_mut();
        if w.fail_state_write {
            return Err(Error::StateFile("disk full".into()));
        }
        w.events.push(Ev::StateWrite {
            restore: s.restore_autohide,
        });
        w.file = Some(state::serialize(s));
        Ok(())
    }
    fn delete(&self) -> Result<()> {
        let mut w = self.0.borrow_mut();
        w.events.push(Ev::StateDelete);
        w.file = None;
        Ok(())
    }
}

const ME: Identity = Identity {
    pid: 10,
    created: 99,
};

fn start(w: &W) -> Box<Guard<FakeShell, FakeStore>> {
    match Guard::start(
        FakeShell::new(w),
        FakeStore(w.clone()),
        Timings::default(),
        ME,
        |_| None,
    )
    .unwrap()
    {
        Started::Guard(g) => g,
        _ => panic!("expected a guard"),
    }
}

fn take(w: &W) -> Vec<Ev> {
    std::mem::take(&mut w.borrow_mut().events)
}

fn count(evs: &[Ev], f: impl Fn(&Ev) -> bool) -> usize {
    evs.iter().filter(|e| f(e)).count()
}

fn pos(evs: &[Ev], e: &Ev) -> usize {
    evs.iter()
        .position(|x| x == e)
        .unwrap_or_else(|| panic!("{e:?} not in {evs:?}"))
}

fn put_file(w: &W, restore: bool) {
    w.borrow_mut().file = Some(state::serialize(&StateFile {
        pid: 5,
        pid_created: 7,
        restore_autohide: restore,
    }));
}

fn add_taskbar(w: &W) {
    w.borrow_mut().windows.push(Win {
        tb: Taskbar {
            hwnd: 0x100,
            is_primary: true,
        },
        visible: false,
    });
}

// --- FileStore ---

#[test]
fn file_store_round_trip_atomic_and_idempotent_delete() {
    let dir = std::env::temp_dir().join(format!("dbb-taskbar-test-{}", std::process::id()));
    let store = FileStore::new(dir.join("sub").join("taskbar-state.txt"));
    assert_eq!(store.read().unwrap(), None);
    let a = StateFile {
        pid: 1,
        pid_created: 2,
        restore_autohide: true,
    };
    store.write(&a).unwrap();
    store
        .write(&StateFile {
            restore_autohide: false,
            ..a
        })
        .unwrap(); // replaces
    assert!(
        !state::parse(&store.read().unwrap().unwrap())
            .unwrap()
            .restore_autohide
    );
    assert!(!store.path().with_extension("txt.tmp").exists());
    store.delete().unwrap();
    store.delete().unwrap();
    assert_eq!(store.read().unwrap(), None);
    let _ = std::fs::remove_dir_all(dir);
}
