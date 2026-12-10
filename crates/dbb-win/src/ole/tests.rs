use std::{
    fs,
    path::{Path, PathBuf},
};

use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED};

use super::{drag, drop_kind, effect_for, has_files, paths_of, DropEffect, DropZones, ZoneKind};
use dbb_glass::Rect;

fn rect(x: i32, y: i32, w: u32, h: u32) -> Rect {
    Rect { x, y, w, h }
}

fn zones() -> DropZones {
    DropZones {
        zones: vec![
            (rect(100, 50, 40, 40), ZoneKind::Bin),
            (rect(0, 0, 1920, 4), ZoneKind::Reveal),
        ],
    }
}

#[test]
fn bin_with_files_moves() {
    assert_eq!(
        effect_for(&zones(), (110, 60), true),
        (Some(ZoneKind::Bin), DropEffect::Move)
    );
}

#[test]
fn bin_without_files_refuses() {
    assert_eq!(
        effect_for(&zones(), (110, 60), false),
        (Some(ZoneKind::Bin), DropEffect::None)
    );
}

#[test]
fn reveal_zone_never_accepts() {
    assert_eq!(
        effect_for(&zones(), (500, 2), true),
        (Some(ZoneKind::Reveal), DropEffect::None)
    );
}

#[test]
fn outside_every_zone_refuses() {
    assert_eq!(
        effect_for(&zones(), (500, 500), true),
        (None, DropEffect::None)
    );
    assert_eq!(
        effect_for(&DropZones::default(), (0, 0), true),
        (None, DropEffect::None)
    );
}

#[test]
fn zone_edges_are_left_top_inclusive_right_bottom_exclusive() {
    let z = zones();
    assert_eq!(z.at(100, 50), Some(ZoneKind::Bin));
    assert_eq!(z.at(139, 89), Some(ZoneKind::Bin));
    assert_eq!(z.at(140, 89), None);
    assert_eq!(z.at(139, 90), None);
    assert_eq!(z.at(99, 50), None);
}

#[test]
fn first_zone_wins_when_zones_overlap() {
    let z = DropZones {
        zones: vec![
            (rect(0, 0, 10, 10), ZoneKind::Bin),
            (rect(0, 0, 10, 10), ZoneKind::Reveal),
        ],
    };
    assert_eq!(z.at(5, 5), Some(ZoneKind::Bin));
}

#[test]
fn negative_origin_zones_work() {
    let z = DropZones {
        zones: vec![(rect(-1920, 0, 1920, 4), ZoneKind::Reveal)],
    };
    assert_eq!(z.at(-1, 3), Some(ZoneKind::Reveal));
    assert_eq!(z.at(0, 3), None);
}

#[test]
fn effect_raw_round_trip_and_priority() {
    for e in [
        DropEffect::None,
        DropEffect::Copy,
        DropEffect::Move,
        DropEffect::Link,
    ] {
        assert_eq!(DropEffect::from_raw(e.raw()), e);
    }
    assert_eq!(DropEffect::from_raw(1 | 2 | 4), DropEffect::Move);
    assert_eq!(DropEffect::from_raw(1 | 4), DropEffect::Copy);
    assert_eq!(DropEffect::from_raw(0x8000_0000), DropEffect::None);
}

#[test]
fn fit_follows_what_the_source_allows() {
    assert_eq!(DropEffect::Move.fit(1 | 2 | 4), DropEffect::Move);
    // A copy-only source gets no cursor over the bin: no Move to Copy fallback.
    assert_eq!(DropEffect::Move.fit(1), DropEffect::None);
    assert_eq!(DropEffect::Move.fit(4), DropEffect::None);
    assert_eq!(DropEffect::Move.fit(1 | 4), DropEffect::None);
    assert_eq!(DropEffect::Copy.fit(1), DropEffect::Copy);
    assert_eq!(DropEffect::Copy.fit(2), DropEffect::None);
    assert_eq!(DropEffect::Link.fit(4), DropEffect::Link);
    assert_eq!(DropEffect::None.fit(7), DropEffect::None);
    assert_eq!(DropEffect::Link.fit(1), DropEffect::None);
}

const COPY: u32 = 1;
const MOVE: u32 = 2;
const LINK: u32 = 4;

#[test]
fn drop_on_the_bin_needs_a_move_the_source_allows() {
    let z = zones();
    assert_eq!(
        drop_kind(&z, (110, 60), true, COPY | MOVE | LINK),
        Some(ZoneKind::Bin)
    );
    assert_eq!(drop_kind(&z, (110, 60), true, MOVE), Some(ZoneKind::Bin));
}

#[test]
fn copy_only_source_gets_no_drop() {
    assert_eq!(drop_kind(&zones(), (110, 60), true, COPY), None);
}

#[test]
fn link_only_or_nothing_allowed_gets_no_drop() {
    assert_eq!(drop_kind(&zones(), (110, 60), true, LINK), None);
    assert_eq!(drop_kind(&zones(), (110, 60), true, 0), None);
}

#[test]
fn drop_outside_a_zone_or_on_reveal_or_without_paths_is_refused() {
    let z = zones();
    assert_eq!(drop_kind(&z, (500, 500), true, MOVE), None);
    assert_eq!(drop_kind(&z, (500, 2), true, MOVE), None);
    assert_eq!(drop_kind(&z, (110, 60), false, MOVE), None);
}

#[test]
fn common_parent_accepts_one_folder_only() {
    let a = vec![PathBuf::from(r"C:\x\a.txt"), PathBuf::from(r"C:\x\b.txt")];
    assert_eq!(
        drag::common_parent(&a).unwrap(),
        std::path::Path::new(r"C:\x")
    );
    let mixed = vec![PathBuf::from(r"C:\x\a.txt"), PathBuf::from(r"C:\y\b.txt")];
    assert!(drag::common_parent(&mixed).is_err());
    assert!(drag::common_parent(&[]).is_err());
    assert!(drag::common_parent(&[PathBuf::from("a.txt")]).is_err());
}

/// COM for the test thread (the shell data object needs an apartment); uninitialised at the end of the test.
struct Com;

impl Com {
    fn new() -> Self {
        // SAFETY: plain COM call; a repeated or conflicting init on the thread only returns a code.
        let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        Self
    }
}

impl Drop for Com {
    fn drop(&mut self) {
        // SAFETY: balances the call in `new`.
        unsafe { CoUninitialize() };
    }
}

/// A temp folder with two files, removed at the end.
struct Dir(PathBuf);

impl Dir {
    fn new(tag: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("dbb-ole-{tag}-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("one.txt"), b"1").unwrap();
        fs::write(dir.join("two.txt"), b"2").unwrap();
        Self(dir)
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// The same file named through any spelling (8.3 names, case, `\\?\`).
fn canon(p: &Path) -> PathBuf {
    p.canonicalize().unwrap()
}

#[test]
fn paths_of_a_shell_data_object_names_the_files() {
    let _com = Com::new();
    let dir = Dir::new("paths");
    let files = vec![dir.0.join("one.txt"), dir.0.join("two.txt")];
    let data = drag::data_object_for(&files).expect("data object");
    assert!(has_files(&data));
    let got: Vec<PathBuf> = paths_of(&data).iter().map(|p| canon(p)).collect();
    assert_eq!(got, files.iter().map(|p| canon(p)).collect::<Vec<_>>());
}

#[test]
fn paths_of_one_file() {
    let _com = Com::new();
    let dir = Dir::new("single");
    let file = dir.0.join("two.txt");
    let data = drag::data_object_for(std::slice::from_ref(&file)).expect("data object");
    assert_eq!(
        paths_of(&data).iter().map(|p| canon(p)).collect::<Vec<_>>(),
        vec![canon(&file)]
    );
}

#[test]
fn data_object_refuses_files_of_two_folders() {
    let _com = Com::new();
    let a = Dir::new("a");
    let b = Dir::new("b");
    assert!(drag::data_object_for(&[a.0.join("one.txt"), b.0.join("one.txt")]).is_err());
}

#[test]
fn data_object_for_a_missing_file_fails() {
    let _com = Com::new();
    let dir = Dir::new("missing");
    assert!(drag::data_object_for(&[dir.0.join("nope.txt")]).is_err());
}
