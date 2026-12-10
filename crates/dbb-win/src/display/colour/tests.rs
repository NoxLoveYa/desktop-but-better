use super::*;
use crate::display::{Hdr, TargetId};

fn display(monitor: isize) -> Display {
    Display {
        target: TargetId {
            adapter: (0, 0),
            id: monitor as u32,
        },
        device: String::new(),
        monitor,
        name: String::new(),
        path: String::new(),
        internal: false,
        primary: false,
        hdr: Hdr::Off,
    }
}

#[test]
fn each_monitor_is_watched_once_and_a_source_without_one_not_at_all() {
    let shown = [display(0x30), display(0), display(0x10), display(0x30)];
    assert_eq!(
        monitors_of(&shown),
        [0x30, 0x10],
        "duplicate mode: one monitor"
    );
    assert!(monitors_of(&[]).is_empty());
    assert!(monitors_of(&[display(0)]).is_empty());
}

#[test]
fn no_monitors_make_an_empty_watch() {
    let notify: Notify = std::sync::Arc::new(|| {});
    let w = watch(&[], &notify);
    assert!(w.is_empty());
    assert_eq!(w.len(), 0);
}
