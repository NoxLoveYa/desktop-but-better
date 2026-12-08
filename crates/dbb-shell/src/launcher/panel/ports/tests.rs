use super::*;

#[test]
fn ctrl_counts_only_without_alt_so_altgr_is_not_ctrl() {
    // (ctrl down, alt down): AltGr is the last pair, as Windows reports it (Ctrl and Alt together).
    for (ctrl, alt, expected) in [
        (false, false, false),
        (true, false, true),
        (false, true, false),
        (true, true, false),
    ] {
        assert_eq!(
            ctrl_without_alt(ctrl, alt),
            expected,
            "ctrl {ctrl} alt {alt}"
        );
    }
}

#[test]
fn one_paste_worker_runs_at_a_time_and_its_text_is_taken_once() {
    let slot = Paste::default();
    assert!(!slot.has_text());
    assert!(slot.begin(), "the first press starts a worker");
    assert!(!slot.begin(), "a held key starts no more while it reads");
    slot.finish(Some("hello".to_owned()));
    assert!(slot.has_text());
    assert_eq!(slot.take().as_deref(), Some("hello"));
    assert_eq!(slot.take(), None, "taken once");
    assert!(
        slot.begin(),
        "the worker is done: the next press starts one"
    );
}

#[test]
fn a_worker_that_panics_still_frees_the_slot() {
    let slot = PasteSlot::default();
    assert!(slot.begin());
    let worker = Worker(Arc::clone(&slot));
    let ended = std::thread::spawn(move || {
        let _worker = worker;
        panic!("the clipboard's owner broke the read");
    })
    .join();
    assert!(ended.is_err());
    assert!(!slot.has_text());
    assert!(slot.begin(), "the next press starts a worker");
}

#[test]
fn a_worker_that_ends_well_keeps_the_text_it_left() {
    let slot = PasteSlot::default();
    assert!(slot.begin());
    let worker = Worker(Arc::clone(&slot));
    worker.0.finish(Some("hello".to_owned()));
    drop(worker);
    assert_eq!(slot.take().as_deref(), Some("hello"));
    assert!(slot.begin());
}

#[test]
fn a_clipboard_without_text_leaves_nothing_and_frees_the_slot() {
    let slot = Paste::default();
    assert!(slot.begin());
    slot.finish(None);
    assert!(!slot.has_text());
    assert!(slot.begin());
}
