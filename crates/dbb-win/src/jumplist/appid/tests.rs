use windows::core::GUID;

use super::*;

const PROGRAM_FILES: GUID = GUID::from_u128(0x905e63b6_c1bf_494e_b29c_65b732d3d21a);
const PROGRAM_FILES_X86: GUID = GUID::from_u128(0x7c5a40ef_a0fb_4bfc_874a_c0f2e0b9fa8e);
const SYSTEM: GUID = GUID::from_u128(0x1ac14e77_02e7_4e5d_b744_2eb1ae5198b7);
const WINDOWS: GUID = GUID::from_u128(0xf38bf404_1d43_42f2_9305_67de0b28fc23);
const USER_PROGRAMS: GUID = GUID::from_u128(0x5cd7aee2_2219_4a67_b85d_6c9ce15660cb);
const LOCAL_APP_DATA: GUID = GUID::from_u128(0xf1b32785_6fba_4fcf_9d55_7b8e7f157091);

fn folders() -> Vec<(GUID, String)> {
    vec![
        (PROGRAM_FILES, r"C:\Program Files".into()),
        (PROGRAM_FILES_X86, r"C:\Program Files (x86)".into()),
        (SYSTEM, r"C:\Windows\System32".into()),
        (WINDOWS, r"C:\Windows".into()),
        (USER_PROGRAMS, r"C:\Users\Me\AppData\Local\Programs".into()),
        (LOCAL_APP_DATA, r"C:\Users\Me\AppData\Local".into()),
    ]
}

/// D9: Explorer's AppID and the jump list file the owner's PC has for it.
#[test]
fn hash_matches_the_file_of_explorer_on_the_owners_pc() {
    assert_eq!(hash(EXPLORER), "f01b4d95cf55d32a");
}

#[test]
fn hash_ignores_the_case_of_the_app_id() {
    assert_eq!(hash("microsoft.windows.explorer"), hash(EXPLORER));
    assert_eq!(hash("MICROSOFT.WINDOWS.EXPLORER"), hash(EXPLORER));
}

#[test]
fn hash_is_16_lower_case_hex_digits_and_differs_per_app() {
    let h = hash("{6D809377-6AF0-444B-8957-A3773F02200E}\\Notepad++\\notepad++.exe");
    assert_eq!(h.len(), 16);
    assert!(h
        .chars()
        .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase()));
    assert_ne!(h, hash(EXPLORER));
    assert_eq!(hash(""), "ffffffffffffffff");
}

#[test]
fn implicit_replaces_program_files_with_its_guid() {
    let id = implicit(r"C:\Program Files\Notepad++\notepad++.exe", &folders());
    assert_eq!(
        id.as_deref(),
        Some(r"{905E63B6-C1BF-494E-B29C-65B732D3D21A}\Notepad++\notepad++.exe")
    );
}

#[test]
fn implicit_tells_x86_from_x64_program_files() {
    let id = implicit(r"C:\Program Files (x86)\Tool\tool.exe", &folders());
    assert_eq!(
        id.as_deref(),
        Some(r"{7C5A40EF-A0FB-4BFC-874A-C0F2E0B9FA8E}\Tool\tool.exe")
    );
}

#[test]
fn implicit_prefers_the_longest_folder() {
    let id = implicit(r"C:\Windows\System32\cmd.exe", &folders());
    assert_eq!(
        id.as_deref(),
        Some(r"{1AC14E77-02E7-4E5D-B744-2EB1AE5198B7}\cmd.exe")
    );
    let id = implicit(
        r"C:\Users\Me\AppData\Local\Programs\App\app.exe",
        &folders(),
    );
    assert_eq!(
        id.as_deref(),
        Some(r"{5CD7AEE2-2219-4A67-B85D-6C9CE15660CB}\App\app.exe")
    );
}

#[test]
fn implicit_is_none_outside_every_folder() {
    assert_eq!(implicit(r"D:\tools\app.exe", &folders()), None);
    assert_eq!(implicit(r"C:\Program Filesystem\app.exe", &folders()), None);
    assert_eq!(implicit(r"C:\Program Files", &folders()), None);
    assert_eq!(implicit(r"C:\Program Files\", &folders()), None);
    assert_eq!(implicit("", &folders()), None);
}

#[test]
fn implicit_matches_the_folder_without_case_and_keeps_the_rest() {
    let id = implicit(r"c:\PROGRAM FILES\Notepad++\Notepad++.EXE", &folders());
    assert_eq!(
        id.as_deref(),
        Some(r"{905E63B6-C1BF-494E-B29C-65B732D3D21A}\Notepad++\Notepad++.EXE")
    );
}

#[test]
fn implicit_takes_forward_slashes_and_a_folder_with_a_trailing_slash() {
    let mut f = folders();
    f[0].1 = r"C:\Program Files\".into();
    let id = implicit("C:/Program Files/App/app.exe", &f);
    assert_eq!(
        id.as_deref(),
        Some(r"{905E63B6-C1BF-494E-B29C-65B732D3D21A}\App\app.exe")
    );
}

#[test]
fn implicit_does_not_split_a_multibyte_character() {
    // The folder length (2) lands inside "É": no panic, no match.
    assert_eq!(implicit("aÉ\\x.exe", &[(WINDOWS, "ab".into())]), None);
}

#[test]
fn files_are_named_by_the_hash() {
    // The Recent folder exists on every Windows install; only the file name part is checked.
    let Some(p) = file(EXPLORER, Part::Automatic) else {
        return;
    };
    assert!(p.ends_with(r"AutomaticDestinations\f01b4d95cf55d32a.automaticDestinations-ms"));
    let p = file(EXPLORER, Part::Custom).unwrap();
    assert!(p.ends_with(r"CustomDestinations\f01b4d95cf55d32a.customDestinations-ms"));
}

#[test]
fn stamp_of_a_missing_file_is_empty() {
    assert!(stamp("dbb.test.no-such-app-id.0123456789").is_empty());
    assert_eq!(
        write_time(std::path::Path::new(r"C:\no\such\file.bin")),
        None
    );
}

#[test]
fn write_time_of_an_existing_file_is_a_filetime() {
    let t = write_time(std::path::Path::new(r"C:\Windows\notepad.exe"))
        .or_else(|| write_time(std::path::Path::new(r"C:\Windows\System32\notepad.exe")));
    assert!(t.is_some_and(|t| t > 0));
}
