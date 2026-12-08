use super::*;

#[test]
fn known_page_ids_and_deep_links_match_their_built_in_page() {
    assert_eq!(
        match_page("SettingsPagePowerAndBattery"),
        Some("ms-settings:powersleep")
    );
    assert_eq!(match_page("Microsoft.System"), Some("ms-settings:about"));
    assert_eq!(
        match_page("SettingsPageNetworkWiFi"),
        Some("ms-settings:network-wifi")
    );
}

#[test]
fn matching_ignores_case_and_surrounding_space() {
    assert_eq!(
        match_page("  settingspagepowerandbattery "),
        Some("ms-settings:powersleep")
    );
}

#[test]
fn an_ms_settings_id_matches_the_page_with_that_uri() {
    assert_eq!(match_page("MS-SETTINGS:about"), Some("ms-settings:about"));
    assert_eq!(match_page("ms-settings:no-such-page"), None);
}

#[test]
fn unknown_ids_and_commands_match_nothing() {
    for id in [
        "",
        "SettingsPageNoSuchThing",
        r"%windir%\system32\rundll32.exe shell32.dll,Control_RunDLL inetcpl.cpl,,0",
        "shell:::{F02C1A0D-BE21-4350-88B0-7367FC96EF3C}",
        "{6E6DDBCB-9C89-434B-A994-D5F22239523B}",
    ] {
        assert_eq!(match_page(id), None, "{id}");
    }
}

#[test]
fn every_table_target_is_a_built_in_page() {
    for (id, uri) in MATCHES {
        assert_eq!(match_page(id), Some(*uri), "{id}");
    }
}

#[test]
fn the_table_has_no_id_twice() {
    for (i, (a, _)) in MATCHES.iter().enumerate() {
        assert!(
            MATCHES[i + 1..]
                .iter()
                .all(|(b, _)| !a.eq_ignore_ascii_case(b)),
            "{a} is listed twice"
        );
    }
}
