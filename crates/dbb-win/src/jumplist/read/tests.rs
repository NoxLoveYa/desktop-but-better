use std::{cell::RefCell, path::PathBuf};

use windows::{
    core::{Interface, HSTRING},
    Win32::{
        System::Com::{
            CoCreateInstance, CoInitializeEx, IPersistFile, StructuredStorage::StgCreateDocfile,
            CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, STGM, STGM_CREATE, STGM_READWRITE,
            STGM_SHARE_EXCLUSIVE,
        },
        UI::Shell::{IShellLinkW, ShellLink},
    },
};

use super::*;

#[test]
fn same_name_ignores_case() {
    assert!(same_name(r"C:\Docs\Été.TXT", r"c:\docs\été.txt"));
    assert!(!same_name(r"C:\Docs\a.txt", r"C:\Docs\b.txt"));
}

/// A fake list: the name each object reports and whether removing it fails.
struct Fake {
    name: Option<&'static str>,
    fails: bool,
}

fn fakes() -> Vec<Fake> {
    vec![
        Fake {
            name: Some(r"C:\a.txt"),
            fails: false,
        },
        Fake {
            name: None,
            fails: false,
        },
        Fake {
            name: Some(r"C:\B.txt"),
            fails: false,
        },
        Fake {
            name: Some(r"c:\b.TXT"),
            fails: false,
        },
    ]
}

#[test]
fn remove_matching_removes_only_the_named_item() {
    let list = fakes();
    let removed = RefCell::new(Vec::new());
    let n = remove_matching(
        &list,
        r"C:\a.txt",
        |f| f.name.map(String::from),
        |f| {
            removed.borrow_mut().push(f.name);
            Ok::<(), ()>(())
        },
    );
    assert_eq!(n, Ok(1));
    assert_eq!(*removed.borrow(), vec![Some(r"C:\a.txt")]);
}

#[test]
fn remove_matching_removes_every_case_variant_and_counts_them() {
    let list = fakes();
    let n = remove_matching(
        &list,
        r"C:\b.txt",
        |f| f.name.map(String::from),
        |_| Ok::<(), ()>(()),
    );
    assert_eq!(n, Ok(2));
}

#[test]
fn remove_matching_with_no_match_removes_nothing() {
    let list = fakes();
    let calls = RefCell::new(0);
    let n = remove_matching(
        &list,
        r"C:\none.txt",
        |f| f.name.map(String::from),
        |_| {
            *calls.borrow_mut() += 1;
            Ok::<(), ()>(())
        },
    );
    assert_eq!(n, Ok(0));
    assert_eq!(*calls.borrow(), 0);
    let empty: [Fake; 0] = [];
    assert_eq!(
        remove_matching(&empty, "x", |_| None, |_| Ok::<(), ()>(())),
        Ok(0)
    );
}

#[test]
fn remove_matching_stops_at_the_first_failure() {
    let mut list = fakes();
    list[0].fails = true;
    list[2].name = Some(r"C:\a.txt");
    let calls = RefCell::new(0);
    let n = remove_matching(
        &list,
        r"C:\a.txt",
        |f| f.name.map(String::from),
        |f| {
            *calls.borrow_mut() += 1;
            if f.fails {
                Err("denied")
            } else {
                Ok(())
            }
        },
    );
    assert_eq!(n, Err("denied"));
    assert_eq!(*calls.borrow(), 1);
}

#[test]
fn indirect_strings_are_told_from_text() {
    assert!(link::is_indirect("@shell32.dll,-21770"));
    assert!(link::is_indirect(
        "@{Microsoft.Foo_1.0_x64__abc?ms-resource://X/Y}"
    ));
    assert!(link::is_indirect("MS-RESOURCE:Title"));
    assert!(!link::is_indirect("Most visited"));
    assert!(!link::is_indirect(""));
}

#[test]
fn an_indirect_title_is_resolved_and_kept_when_that_fails() {
    assert_eq!(
        link::resolve_with("@x,-1".into(), |_| Some("Tasks".into())),
        "Tasks"
    );
    assert_eq!(link::resolve_with("@x,-1".into(), |_| None), "@x,-1");
    assert_eq!(
        link::resolve_with("@x,-1".into(), |_| Some("  ".into())),
        "@x,-1"
    );
    assert_eq!(
        link::resolve_with("Plain".into(), |_| Some("no".into())),
        "Plain"
    );
}

fn init_com() {
    // SAFETY: a plain call; each test thread joins its own apartment and never leaves it.
    let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
}

fn temp(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("dbb-jl1-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// The bytes of a shell link to `target` with `args`, as a `.lnk` file holds them.
fn lnk_bytes(dir: &std::path::Path, target: &str, args: &str) -> Vec<u8> {
    let path = dir.join("made.lnk");
    // SAFETY: plain COM calls on interfaces owned here.
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).unwrap();
        link.SetPath(&HSTRING::from(target)).unwrap();
        link.SetArguments(&HSTRING::from(args)).unwrap();
        let file: IPersistFile = link.cast().unwrap();
        file.Save(&HSTRING::from(path.as_os_str()), true).unwrap();
    }
    std::fs::read(path).unwrap()
}

fn destlist_bytes(entries: &[(u32, i32, &str)]) -> Vec<u8> {
    let mut b = vec![0u8; 32];
    b[0..4].copy_from_slice(&3u32.to_le_bytes());
    b[4..8].copy_from_slice(&(entries.len() as u32).to_le_bytes());
    for (number, pin, path) in entries {
        let units: Vec<u16> = path.encode_utf16().collect();
        let mut e = vec![0u8; 130 + units.len() * 2 + 4];
        e[88..92].copy_from_slice(&number.to_le_bytes());
        e[108..112].copy_from_slice(&(*pin as u32).to_le_bytes());
        e[128..130].copy_from_slice(&(units.len() as u16).to_le_bytes());
        for (i, u) in units.iter().enumerate() {
            e[130 + i * 2..132 + i * 2].copy_from_slice(&u.to_le_bytes());
        }
        b.extend(e);
    }
    b
}

/// A compound file at `path` with the given streams.
fn write_compound(path: &std::path::Path, streams: &[(&str, &[u8])]) {
    // SAFETY: plain COM calls on interfaces owned here.
    unsafe {
        let storage = StgCreateDocfile(
            &HSTRING::from(path.as_os_str()),
            STGM(STGM_CREATE.0 | STGM_READWRITE.0 | STGM_SHARE_EXCLUSIVE.0),
            None,
        )
        .unwrap();
        for (name, data) in streams {
            let stream = storage
                .CreateStream(
                    &HSTRING::from(*name),
                    STGM(STGM_READWRITE.0 | STGM_SHARE_EXCLUSIVE.0),
                    0,
                    0,
                )
                .unwrap();
            stream
                .Write(data.as_ptr().cast(), data.len() as u32, None)
                .ok()
                .unwrap();
        }
        storage.Commit(Default::default()).unwrap();
    }
}

#[test]
fn pinned_reads_the_links_of_the_pinned_entries_in_pin_order() {
    init_com();
    let dir = temp("pinned");
    let first = lnk_bytes(&dir, r"C:\Windows\notepad.exe", "one");
    let second = lnk_bytes(&dir, r"C:\Windows\notepad.exe", "two");
    let list = destlist_bytes(&[
        (1, -1, "unpinned"),
        (0x10, 1, "second"),
        (2, 0, "first"),
        (3, 2, "gone"),
    ]);
    let file = dir.join("test.automaticDestinations-ms");
    // Stream 3 is missing on purpose: its entry is left out.
    write_compound(
        &file,
        &[
            ("DestList", &list),
            ("2", &first),
            ("10", &second),
            ("1", &first),
        ],
    );
    let items = pinned(&file).unwrap();
    let args: Vec<Option<&str>> = items.iter().map(|d| d.args.as_deref()).collect();
    assert_eq!(args, vec![Some("one"), Some("two")]);
    assert!(items.iter().all(|d| !d.label.is_empty()));
    assert!(items
        .iter()
        .all(|d| same_name(&d.parsing_name, r"C:\Windows\notepad.exe")));
    assert_eq!(items[0].ext.as_deref(), Some(".exe"));
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn pinned_refuses_a_destlist_that_fails_its_checks() {
    init_com();
    let dir = temp("badlist");
    let mut list = destlist_bytes(&[(1, 0, "x")]);
    list[0] = 9;
    let file = dir.join("bad.automaticDestinations-ms");
    write_compound(&file, &[("DestList", &list)]);
    assert!(matches!(
        pinned(&file),
        Err(Error::Destlist(destlist::Error::Version(9)))
    ));
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn pinned_refuses_what_is_not_a_compound_file_or_not_there() {
    init_com();
    let dir = temp("notcompound");
    let file = dir.join("junk.automaticDestinations-ms");
    std::fs::write(&file, b"this is not a compound file").unwrap();
    assert!(pinned(&file).is_err());
    assert!(pinned(&dir.join("absent.automaticDestinations-ms")).is_err());
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn custom_loads_the_links_of_every_whole_category() {
    init_com();
    let dir = temp("custom");
    let link = lnk_bytes(&dir, r"C:\Windows\notepad.exe", "--new");
    let entry = [crate::jumplist::custom::SHELL_LINK_CLSID.as_slice(), &link].concat();
    let footer = crate::jumplist::custom::FOOTER.to_le_bytes();
    let name: Vec<u8> = "Mine".encode_utf16().flat_map(u16::to_le_bytes).collect();
    let bytes = [
        &[2, 0, 0, 0, 2, 0, 0, 0, 0, 0, 0, 0][..],
        &[0, 0, 0, 0, 4, 0],
        &name,
        &[1, 0, 0, 0],
        &entry,
        &footer,
        &[2, 0, 0, 0, 1, 0, 0, 0],
        &entry,
        &footer,
    ]
    .concat();
    let file = dir.join("x.customDestinations-ms");
    std::fs::write(&file, &bytes).unwrap();
    let list = custom(&file).unwrap();
    assert!(list.whole);
    assert_eq!(list.sections.len(), 2);
    assert_eq!(list.sections[0].title, "Mine");
    assert_eq!(list.sections[1].kind, custom_file::Kind::Tasks);
    for s in &list.sections {
        assert_eq!(s.items.len(), 1);
        assert_eq!(s.items[0].args.as_deref(), Some("--new"));
    }
    // A cut file keeps the whole first category.
    std::fs::write(&file, &bytes[..bytes.len() - 10]).unwrap();
    let cut = custom(&file).unwrap();
    assert!(!cut.whole);
    assert_eq!(cut.sections.len(), 1);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn custom_falls_back_to_the_class_id_scan_when_no_category_is_whole() {
    init_com();
    let dir = temp("scan");
    let link = lnk_bytes(&dir, r"C:\Windows\notepad.exe", "--scan");
    let entry = [crate::jumplist::custom::SHELL_LINK_CLSID.as_slice(), &link].concat();
    let file = dir.join("y.customDestinations-ms");
    std::fs::write(&file, [&[1, 2, 3, 4][..], &entry].concat()).unwrap();
    let list = custom(&file).unwrap();
    assert!(!list.whole);
    assert_eq!(list.sections.len(), 1);
    assert_eq!(list.sections[0].kind, custom_file::Kind::Tasks);
    assert_eq!(list.sections[0].title, "");
    assert_eq!(list.sections[0].items[0].args.as_deref(), Some("--scan"));
    std::fs::write(&file, [0u8; 64]).unwrap();
    assert_eq!(custom(&file).unwrap().sections.len(), 0);
    let _ = std::fs::remove_dir_all(dir);
}

/// Machine test, read-only: the owner's own jump list files go through the real parsers. Prints counts and section
/// names only; never a file path or an item name. Run with `cargo test -p dbb-win jumplist -- --ignored --nocapture`.
#[test]
#[ignore = "reads the owner's jump list files"]
fn machine_every_jump_list_file_of_this_pc_parses() {
    use crate::jumplist::appid::{directory, Part};
    init_com();
    let count = |part: Part, ext: &str| -> Vec<PathBuf> {
        let Some(dir) = directory(part) else {
            return Vec::new();
        };
        let mut v: Vec<PathBuf> = std::fs::read_dir(dir)
            .map(|d| d.flatten().map(|e| e.path()).collect())
            .unwrap_or_default();
        v.retain(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case(ext)));
        v
    };
    let autos = count(Part::Automatic, "automaticDestinations-ms");
    let customs = count(Part::Custom, "customDestinations-ms");
    let (mut ok, mut bad, mut with_pins, mut pins) = (0, 0, 0, 0);
    let mut versions = std::collections::BTreeMap::new();
    for f in &autos {
        match pinned(f) {
            Ok(items) => {
                ok += 1;
                if !items.is_empty() {
                    with_pins += 1;
                    pins += items.len();
                }
            }
            Err(e) => {
                bad += 1;
                *versions.entry(e.to_string()).or_insert(0) += 1;
            }
        }
    }
    println!(
        "automatic: {} files, {ok} parsed, {bad} refused, {with_pins} with pins, {pins} pinned items; refusals {versions:?}",
        autos.len()
    );
    let (mut whole, mut partial, mut fallback, mut errs) = (0, 0, 0, 0);
    let (mut kinds, mut links) = (std::collections::BTreeMap::new(), 0);
    for f in &customs {
        match custom(f) {
            Ok(list) if list.whole => whole += 1,
            Ok(list)
                if list
                    .sections
                    .iter()
                    .any(|s| s.kind != custom_file::Kind::Tasks || !s.title.is_empty()) =>
            {
                partial += 1
            }
            Ok(_) => fallback += 1,
            Err(_) => errs += 1,
        }
        if let Ok(list) = custom(f) {
            for s in &list.sections {
                let k = match s.kind {
                    custom_file::Kind::Custom(_) => "custom",
                    custom_file::Kind::Known(Known::Recent) => "recent",
                    custom_file::Kind::Known(Known::Frequent) => "frequent",
                    custom_file::Kind::Tasks => "tasks",
                    custom_file::Kind::Empty => "empty",
                };
                *kinds.entry(k).or_insert(0) += 1;
                links += s.items.len();
            }
        }
    }
    println!(
        "custom: {} files, {whole} whole, {partial} partial, {fallback} scan only, {errs} unreadable; sections {kinds:?}, {links} links",
        customs.len()
    );
    for kind in [Known::Recent, Known::Frequent] {
        let started = std::time::Instant::now();
        match documents(crate::jumplist::appid::EXPLORER, kind, 20) {
            Ok(items) => println!(
                "documents {kind:?} of Explorer: {} items in {:?}",
                items.len(),
                started.elapsed()
            ),
            Err(e) => println!("documents {kind:?} of Explorer failed: {e}"),
        }
    }
}
