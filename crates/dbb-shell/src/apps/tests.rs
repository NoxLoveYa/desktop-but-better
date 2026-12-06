use super::*;

#[test]
fn ids_are_normalised() {
    assert_eq!(
        AppId::from_aumid("  Microsoft.Windows.Explorer "),
        Some(AppId::Aumid("microsoft.windows.explorer".into()))
    );
    assert_eq!(AppId::from_aumid("  "), None);
    assert_eq!(
        AppId::from_path("C:/Program Files/App.EXE"),
        Some(AppId::Path("c:\\program files\\app.exe".into()))
    );
    assert_eq!(AppId::from_path(""), None);
}

#[test]
fn a_squirrel_version_folder_is_the_same_app_as_its_stub() {
    let window = AppId::from_path(r"C:\Users\Me\AppData\Local\Discord\app-1.0.9271\Discord.exe");
    let pin = AppId::from_path(r"C:\Users\Me\AppData\Local\Discord\Discord.exe");
    assert_eq!(window, pin);
    // Only a version folder directly above the image counts.
    for p in [
        r"c:\a\app-x\b.exe",
        r"c:\a\app-\b.exe",
        r"c:\a\app-1.0\sub\b.exe",
        r"app-1.0\b.exe",
        r"c:\a\myapp-1.0\b.exe",
    ] {
        assert_eq!(AppId::from_path(p), Some(AppId::Path(p.to_string())), "{p}");
    }
}

#[test]
fn explorer_has_one_id_and_its_image_is_recognised_in_any_spelling() {
    assert_eq!(
        AppId::explorer(),
        AppId::from_aumid("Microsoft.Windows.Explorer").unwrap()
    );
    for p in [
        r"C:\Windows\explorer.exe",
        "c:/windows/Explorer.EXE",
        r"\\?\C:\Windows\EXPLORER.EXE",
        "explorer.exe",
        " C:\\Windows\\explorer.exe ",
    ] {
        assert!(AppId::is_explorer_image(p), "{p}");
    }
    for p in [
        "",
        r"C:\Windows\notexplorer.exe",
        r"C:\x\explorer.exe.bak",
        r"C:\explorer.exe\other.exe",
        r"C:\Windows\explorer",
    ] {
        assert!(!AppId::is_explorer_image(p), "{p}");
    }
}

#[test]
fn keys_round_trip() {
    for id in [
        AppId::Aumid("a.b!c".into()),
        AppId::Path("c:\\x\\y.exe".into()),
        AppId::Process(42),
    ] {
        assert_eq!(AppId::parse_key(&id.key()), Some(id));
    }
    assert_eq!(AppId::parse_key("nonsense"), None);
    assert_eq!(AppId::parse_key("pid:x"), None);
    assert_eq!(AppId::parse_key("aumid:"), None);
}

#[test]
fn deltas_merge() {
    let mut d = Delta::default();
    assert!(!d.any());
    d.merge(Delta {
        dock: true,
        front: false,
    });
    d.merge(Delta {
        dock: false,
        front: true,
    });
    assert_eq!(
        d,
        Delta {
            dock: true,
            front: true
        }
    );
}
