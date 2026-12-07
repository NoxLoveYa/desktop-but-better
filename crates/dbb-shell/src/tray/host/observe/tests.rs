use std::path::PathBuf;

use dbb_win::tray::payload::synth::{build, Spec};
use dbb_win::tray::payload::{self, Nid, NIF_GUID, NIF_ICON, NIF_MESSAGE};
use dbb_win::tray::table::{key_of, IconKey};

use super::cache::{self, ensure, file_name, is_copy_name};
use super::own::{is_own_forward, push_bounded};
use super::plan::{follow, plan, Follow, Plan, Skip};
use super::sha256::sha256;
use super::stamps::{next_stamp, Stamps, MAX_KEYS};

mod live;

fn hex(d: &[u8]) -> String {
    d.iter().map(|b| format!("{b:02x}")).collect()
}

fn nid(spec: Spec) -> Nid {
    payload::parse(&build(&spec)).unwrap().nid
}

fn key(hwnd: isize, uid: u32) -> IconKey {
    key_of(&nid(Spec {
        hwnd,
        uid,
        ..Spec::default()
    }))
}

/// A folder of its own under the system's temp folder, removed when the test ends.
struct Scratch(PathBuf);

impl Scratch {
    fn new(tag: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("dbb-observe-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

// --- our own forwards ---------------------------------------------------------------------------------------------------

#[test]
fn a_report_equal_to_a_forward_in_progress_is_ours_and_any_other_is_not() {
    let stack = vec![vec![1u8, 2, 3], vec![9u8; 40]];
    assert!(is_own_forward(&stack, &[1, 2, 3]));
    assert!(is_own_forward(&stack, &[9u8; 40]), "the nested one too");
    assert!(!is_own_forward(&stack, &[1, 2]), "a prefix is another call");
    assert!(!is_own_forward(&stack, &[1, 2, 3, 4]));
    assert!(!is_own_forward(&stack, &[]));
    assert!(
        !is_own_forward(&[], &[1, 2, 3]),
        "no forward in flight: nothing is ours"
    );
}

#[test]
fn the_stack_of_forwards_is_as_deep_as_the_host_can_nest_and_no_deeper() {
    let mut stack = Vec::new();
    for i in 0..super::super::forward::MAX_FORWARD_DEPTH {
        assert!(push_bounded(&mut stack, vec![i as u8]), "forward {i}");
    }
    assert!(
        !push_bounded(&mut stack, vec![99]),
        "a third would never be sent"
    );
    assert_eq!(
        stack.len(),
        super::super::forward::MAX_FORWARD_DEPTH as usize
    );
}

#[test]
fn a_forward_is_on_the_stack_until_its_guard_is_dropped_and_only_for_a_tray_call() {
    use windows::Win32::Foundation::LPARAM;
    use windows::Win32::System::DataExchange::COPYDATASTRUCT;
    // Bytes no other test sends (the stack is shared by every host of the process).
    let bytes = [0xD0u8, 0x0D, 0xF0, 0x0D, 0x42, 0x17];
    let cds = |dw: usize, data: &[u8]| COPYDATASTRUCT {
        dwData: dw,
        cbData: data.len() as u32,
        lpData: data.as_ptr() as *mut _,
    };
    let call = cds(1, &bytes);
    let guard = super::push_forward(LPARAM(&call as *const _ as isize));
    assert!(guard.is_some());
    assert!(super::own::reported_is_ours(&bytes));
    drop(guard);
    assert!(
        !super::own::reported_is_ours(&bytes),
        "popped when the send returned"
    );
    for refused in [cds(0, &bytes), cds(3, &bytes), cds(1, &[])] {
        assert!(
            super::push_forward(LPARAM(&refused as *const _ as isize)).is_none(),
            "dwData {} size {}",
            refused.dwData,
            refused.cbData
        );
    }
    assert!(super::push_forward(LPARAM(0)).is_none());
}

// --- the order of the two inputs ----------------------------------------------------------------------------------------

#[test]
fn stamps_never_go_back() {
    let (a, b, c) = (next_stamp(), next_stamp(), next_stamp());
    assert!(a < b && b < c);
}

#[test]
fn a_report_older_than_a_call_that_reached_us_is_stale_and_a_newer_one_is_not() {
    let mut s = Stamps::default();
    let icon = key(0x100, 1);
    assert!(
        !s.is_stale(&icon, 5),
        "no direct call of this icon: the report counts"
    );
    // The app answers TaskbarCreated with a delete (lands on explorer, reported: stamp 5) and an add (lands on us: stamp 6).
    s.note_direct(icon.clone(), 6);
    assert!(
        s.is_stale(&icon, 5),
        "the late delete must not remove the fresh icon"
    );
    assert!(!s.is_stale(&icon, 6), "the same stamp is not older");
    assert!(!s.is_stale(&icon, 7), "a report made after the direct call");
    assert!(
        !s.is_stale(&key(0x100, 2), 1),
        "another icon is not affected"
    );
    s.note_direct(icon.clone(), 3);
    assert!(
        s.is_stale(&icon, 5),
        "a smaller stamp never lowers the last one"
    );
}

#[test]
fn a_guid_icon_is_one_key_whatever_window_names_it() {
    let by_guid = |hwnd| {
        key_of(&nid(Spec {
            hwnd,
            uid: 1,
            flags: NIF_MESSAGE | NIF_ICON | NIF_GUID,
            guid: [7; 16],
            ..Spec::default()
        }))
    };
    assert_eq!(by_guid(0x10), by_guid(0x20));
    let mut s = Stamps::default();
    s.note_direct(by_guid(0x10), 9);
    assert!(s.is_stale(&by_guid(0x20), 4));
}

#[test]
fn the_last_calls_of_at_most_256_icons_are_remembered_the_oldest_first_forgotten() {
    let mut s = Stamps::default();
    for i in 0..MAX_KEYS as u32 + 10 {
        s.note_direct(key(0x100, i), 1000 + u64::from(i));
    }
    assert_eq!(s.len(), MAX_KEYS);
    assert!(!s.is_stale(&key(0x100, 0), 1), "the oldest was forgotten");
    assert!(
        s.is_stale(&key(0x100, MAX_KEYS as u32 + 9), 1),
        "the newest is kept"
    );
    // A call of an icon that is already known moves it to the newest, so it outlives the ones that came before it.
    let mut s = Stamps::default();
    for i in 0..MAX_KEYS as u32 {
        s.note_direct(key(0x200, i), 10);
    }
    s.note_direct(key(0x200, 0), 11);
    s.note_direct(key(0x200, 9999), 12);
    assert!(s.is_stale(&key(0x200, 0), 1), "refreshed, so kept");
    assert!(
        !s.is_stale(&key(0x200, 1), 1),
        "the oldest untouched one went"
    );
}

// --- the hook's lifecycle decisions -------------------------------------------------------------------------------------

#[test]
fn the_hook_is_put_on_explorers_tray_thread_unless_dbb_runs_elevated_or_there_is_none() {
    assert_eq!(plan(false, false, None, 1234), Plan::Install { tid: 1234 });
    assert_eq!(plan(true, false, None, 1234), Plan::Skip(Skip::Elevated));
    assert_eq!(
        plan(false, false, None, 0),
        Plan::Skip(Skip::NoExplorerTray)
    );
    assert_eq!(
        plan(true, false, None, 0),
        Plan::Skip(Skip::Elevated),
        "elevated first: it is the reason worth the log line"
    );
}

#[test]
fn an_isolated_host_hooks_only_the_thread_a_test_names() {
    assert_eq!(plan(false, true, None, 1234), Plan::Skip(Skip::Isolated));
    assert_eq!(plan(false, true, Some(0), 1234), Plan::Skip(Skip::Isolated));
    assert_eq!(plan(false, true, Some(77), 0), Plan::Install { tid: 77 });
    assert_eq!(
        plan(true, true, Some(77), 0),
        Plan::Skip(Skip::Elevated),
        "never while elevated, tests included"
    );
}

#[test]
fn the_hook_follows_explorer_to_a_new_tray_thread_and_keeps_what_it_has_when_there_is_none() {
    let hooked = (0x5040a, 1111);
    assert_eq!(
        follow((0, 0), hooked),
        Follow::Install { tid: 1111 },
        "the first one"
    );
    assert_eq!(follow(hooked, hooked), Follow::Keep, "the same explorer");
    assert_eq!(
        follow(hooked, (0x6050b, 2222)),
        Follow::Install { tid: 2222 },
        "explorer restarted"
    );
    assert_eq!(
        follow(hooked, (0x6050b, 1111)),
        Follow::Install { tid: 1111 },
        "a new window on a reused thread id is a new explorer"
    );
    assert_eq!(
        follow(hooked, (0, 0)),
        Follow::Keep,
        "no tray window just now: nothing to hook, the old hook stays"
    );
}

#[test]
fn the_skip_reasons_read_as_sentences_for_the_log() {
    assert!(Skip::Elevated.to_string().contains("elevated"));
    assert!(Skip::NoExplorerTray.to_string().contains("no tray window"));
}

// --- the DLL's copy -----------------------------------------------------------------------------------------------------

#[test]
fn sha256_matches_the_published_vectors() {
    assert_eq!(
        hex(&sha256(b"")),
        "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
    );
    assert_eq!(
        hex(&sha256(b"abc")),
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
    // 56 bytes: the padding spills into a second block.
    assert_eq!(
        hex(&sha256(
            b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq"
        )),
        "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1"
    );
    // A million `a`: many blocks.
    assert_eq!(
        hex(&sha256(&vec![b'a'; 1_000_000])),
        "cdc76e5c9914fb9281a1c7e284d73e67f1809a48a497200e046d39ccc7112cd0"
    );
}

#[test]
fn the_copys_name_is_the_first_sixteen_hex_digits_of_the_content_hash() {
    let name = file_name(&sha256(b"abc"));
    assert_eq!(name, "dbb_trayhook-ba7816bf8f01cfea.dll");
    assert!(is_copy_name(&name));
    for not in [
        "dbb_trayhook.dll",
        "dbb_trayhook-ba7816bf8f01cfe.dll",
        "dbb_trayhook-ba7816bf8f01cfea0.dll",
        "dbb_trayhook-ba7816bf8f01cfeg.dll",
        "other-ba7816bf8f01cfea.dll",
        "dbb_trayhook-ba7816bf8f01cfea.dll.tmp1",
    ] {
        assert!(!is_copy_name(not), "{not}");
    }
}

#[test]
fn the_dll_is_copied_once_under_its_hash_and_older_copies_go() {
    let tmp = Scratch::new("copy");
    let src = tmp.0.join("src.dll");
    let dir = tmp.0.join("hook");
    std::fs::write(&src, b"first build of the hook").unwrap();
    let first = ensure(&src, &dir).unwrap();
    assert_eq!(first.parent().unwrap(), dir);
    assert_eq!(std::fs::read(&first).unwrap(), b"first build of the hook");
    assert_eq!(
        ensure(&src, &dir).unwrap(),
        first,
        "the same content: the same copy"
    );

    // A new build has a new name; the old copy is deleted, and so is the leftover of a write that died.
    std::fs::write(dir.join("dbb_trayhook-0123456789abcdef.dll.tmp77"), b"x").unwrap();
    std::fs::write(dir.join("unrelated.txt"), b"mine").unwrap();
    std::fs::write(&src, b"second build of the hook").unwrap();
    let second = ensure(&src, &dir).unwrap();
    assert_ne!(second, first);
    assert!(!first.exists(), "the old copy is gone");
    assert!(!dir.join("dbb_trayhook-0123456789abcdef.dll.tmp77").exists());
    assert!(
        dir.join("unrelated.txt").exists(),
        "nothing else is touched"
    );
}

#[test]
fn a_damaged_copy_under_the_right_name_is_replaced_not_loaded() {
    let tmp = Scratch::new("damaged");
    let src = tmp.0.join("src.dll");
    let dir = tmp.0.join("hook");
    std::fs::write(&src, b"the real hook").unwrap();
    let copy = ensure(&src, &dir).unwrap();
    std::fs::write(&copy, b"planted").unwrap();
    let again = ensure(&src, &dir).unwrap();
    assert_eq!(again, copy);
    assert_eq!(std::fs::read(&copy).unwrap(), b"the real hook");
}

#[test]
fn a_missing_empty_or_oversized_dll_is_an_error_and_makes_no_copy() {
    let tmp = Scratch::new("bad");
    let dir = tmp.0.join("hook");
    assert!(ensure(&tmp.0.join("nope.dll"), &dir).is_err());
    let empty = tmp.0.join("empty.dll");
    std::fs::write(&empty, b"").unwrap();
    assert!(ensure(&empty, &dir).is_err());
    let big = tmp.0.join("big.dll");
    std::fs::write(&big, vec![0u8; 4 * 1024 * 1024 + 1]).unwrap();
    assert!(ensure(&big, &dir).is_err());
    assert!(!dir.exists(), "nothing was copied");
}

#[test]
fn the_dll_is_looked_for_next_to_the_program_and_its_copies_in_the_settings_folder() {
    let shipped = cache::shipped_dll().unwrap();
    assert_eq!(shipped.file_name().unwrap(), "dbb_trayhook.dll");
    assert_eq!(shipped.parent(), std::env::current_exe().unwrap().parent());
    assert_eq!(dbb_trayhook::HOOK_EXPORT, "dbb_tray_hook");
}
