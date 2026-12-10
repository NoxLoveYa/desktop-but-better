use windows::core::GUID;

use super::*;

const PROGRAM_FILES: GUID = GUID::from_u128(0x6D809377_6AF0_444B_8957_A3773F02200E);

fn folders() -> Vec<(GUID, String)> {
    vec![(PROGRAM_FILES, r"C:\Program Files".into())]
}

const EXE: &str = r"C:\Program Files\Notepad++\notepad++.exe";
const IMPLICIT: &str = r"{6D809377-6AF0-444B-8957-A3773F02200E}\Notepad++\notepad++.exe";

#[test]
fn order_is_explicit_then_implicit_then_apps_folder_then_the_exe() {
    let facts = Facts {
        explorer: false,
        pin_aumid: Some("Pin.Id"),
        window_aumid: Some("Window.Id"),
        link_aumid: Some("Link.Id"),
        exe: Some(EXE),
        apps_folder_name: Some("Folder.Name"),
    };
    assert_eq!(
        candidates(&facts, &folders()),
        [
            "Pin.Id",
            "Window.Id",
            "Link.Id",
            IMPLICIT,
            "Folder.Name",
            EXE
        ]
    );
}

#[test]
fn an_exe_outside_every_known_folder_has_no_implicit_id() {
    let facts = Facts {
        exe: Some(r"D:\tools\t.exe"),
        ..Facts::default()
    };
    assert_eq!(candidates(&facts, &folders()), [r"D:\tools\t.exe"]);
}

#[test]
fn repeats_and_empty_ids_are_left_out_without_regard_to_case() {
    let lower = IMPLICIT.to_lowercase();
    let facts = Facts {
        pin_aumid: Some("App.Id"),
        window_aumid: Some("app.id"),
        link_aumid: Some("  "),
        exe: Some(EXE),
        apps_folder_name: Some(&lower),
        ..Facts::default()
    };
    assert_eq!(candidates(&facts, &folders()), ["App.Id", IMPLICIT, EXE]);
}

#[test]
fn explorer_has_its_fixed_id() {
    let facts = Facts {
        explorer: true,
        window_aumid: Some("Other"),
        exe: Some(r"C:\Windows\explorer.exe"),
        ..Facts::default()
    };
    assert_eq!(
        candidates(&facts, &folders()),
        ["Microsoft.Windows.Explorer"]
    );
}

#[test]
fn nothing_known_gives_no_candidate() {
    assert!(candidates(&Facts::default(), &folders()).is_empty());
}
