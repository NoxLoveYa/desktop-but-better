use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::time::UNIX_EPOCH;

use super::*;
use crate::popup::Event;
use dbb_win::text::TextStyle;

mod keys;
mod layout;
mod pointer;
mod text;
mod updates;

thread_local! {
    static SENT: RefCell<Vec<Pick>> = const { RefCell::new(Vec::new()) };
    static SHIFT: Cell<bool> = const { Cell::new(false) };
}

fn hooks() -> Hooks {
    SENT.with(|s| s.borrow_mut().clear());
    SHIFT.with(|s| s.set(false));
    Hooks {
        deliver: |p| SENT.with(|s| s.borrow_mut().push(p)),
        shift: || SHIFT.with(Cell::get),
        drag: || (4, 4),
    }
}

/// The picks delivered since the last call.
fn sent() -> Vec<Pick> {
    SENT.with(|s| std::mem::take(&mut *s.borrow_mut()))
}

/// Half an em per character, no GDI.
fn fixed_measure(s: &str, style: &TextStyle) -> (i32, i32) {
    (
        s.chars().count() as i32 * style.px as i32 / 2 + 4,
        style.px as i32 + 5,
    )
}

fn work() -> Rect {
    Rect {
        left: 0,
        top: 0,
        right: 1920,
        bottom: 1080 - 60,
    }
}

fn entry(i: usize) -> Entry {
    Entry {
        name: format!("file{i}.txt"),
        path: PathBuf::from(format!("C:\\dl\\file{i}.txt")),
        created: UNIX_EPOCH,
        modified: UNIX_EPOCH,
        attrs: 0,
        is_dir: false,
    }
}

fn listed(n: usize, total: Option<usize>) -> Contents {
    Contents::Listed(Listing {
        entries: (0..n).map(entry).collect(),
        total,
    })
}

fn stack_of(contents: Contents, dpi: u32) -> Stack {
    let anchor = Anchor::Above(Rect {
        left: 900,
        top: 1000,
        right: 960,
        bottom: 1060,
    });
    let snapshot = Snapshot {
        name: "Downloads".to_owned(),
        folder: PathBuf::from("C:\\dl"),
        contents,
    };
    Stack::with(anchor, work(), dpi, snapshot, hooks(), None, fixed_measure)
}

fn stack(n: usize) -> Stack {
    stack_of(listed(n, None), 96)
}

/// The screen point of the middle of cell `i`.
fn at(s: &Stack, i: usize) -> (i32, i32) {
    let [x, y] = s.layout.cells[i].centre();
    (s.glass.left + x as i32, s.glass.top + y as i32)
}

/// The screen point of the middle of the footer link.
fn footer_at(s: &Stack) -> (i32, i32) {
    let [x, y] = s.layout.link.centre();
    (s.glass.left + x as i32, s.glass.top + y as i32)
}

/// What the host does with a reply that closes: tells the content.
fn finish(s: &mut Stack, r: Reply) -> Reply {
    if r.close {
        s.closed(CloseReason::Content);
    }
    r
}

fn click(s: &mut Stack, (x, y): (i32, i32), primary: bool) -> Reply {
    s.event(Event::MouseDown { x, y, primary });
    let r = s.event(Event::MouseUp { x, y, primary });
    finish(s, r)
}

fn key(s: &mut Stack, vk: u32) -> Reply {
    let r = s.event(Event::Key(vk));
    finish(s, r)
}
