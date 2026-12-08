use super::*;
use crate::settings_fallback;

/// Eight real entries of this PC's `AllSystemSettings_*.xml`, in the three shapes (page nodes, `PageID`, `DeepLink`),
/// trimmed of glyph lines. Two entries repeat a page and title of another on purpose.
const SAMPLE: &str = include_str!("sample.xml");

const PKG: &str = "@{windows?ms-resource://Windows.UI.SettingsAppThreshold/SearchResources";

fn find<'a>(pages: &'a [RawPage], uri: &str, title: &str) -> Option<&'a RawPage> {
    pages.iter().find(|p| p.uri == uri && p.title == title)
}

#[test]
fn sample_parses_to_the_distinct_pages() {
    let pages = parse(SAMPLE);
    let got: Vec<(&str, &str)> = pages
        .iter()
        .map(|p| (p.uri.as_str(), p.title.as_str()))
        .collect();
    let battery =
        |suffix: &str| format!("{PKG}/BatterySaver_UsagePage_AppsBreakdown{suffix}/Description}}");
    let cortana =
        format!("{PKG}/CortanaSettingsPageGroupWindowsSearch_IndexerPerformance/Description}}");
    let expect: Vec<(String, String)> = vec![
        ("SettingsPagePowerAndBattery".into(), battery("-2")),
        ("SettingsPagePowerAndBattery".into(), battery("")),
        ("SettingsPageSearchIndex".into(), cortana.clone()),
        ("SettingsPageRationalizedSearchSettings".into(), cortana),
        (
            "AccountProtection".into(),
            "@{Microsoft.SecHealthUI_8wekyb3d8bbwe?ms-resource://Microsoft.SecHealthUI/Resources/AccountTileMenuEntryAndTitle}"
                .into(),
        ),
        ("Microsoft.ActionCenter".into(), "@shell32.dll,-24410".into()),
        (
            "%windir%\\system32\\rundll32.exe shell32.dll,Control_RunDLL %windir%\\system32\\cscui.dll".into(),
            "@shell32.dll,-24202".into(),
        ),
    ];
    let expect: Vec<(&str, &str)> = expect
        .iter()
        .map(|(a, b)| (a.as_str(), b.as_str()))
        .collect();
    assert_eq!(got, expect);
}

#[test]
fn page_node_and_page_id_shapes_agree() {
    // the sample holds the same entry in both shapes; they collapse into one page
    let pages = parse(SAMPLE);
    let battery = format!("{PKG}/BatterySaver_UsagePage_AppsBreakdown/Description}}");
    let hits = pages
        .iter()
        .filter(|p| p.uri == "SettingsPagePowerAndBattery" && p.title == battery)
        .count();
    assert_eq!(hits, 1);
    let both = |xml: &str| {
        parse(xml)
            .into_iter()
            .map(|p| (p.uri, p.title))
            .collect::<Vec<_>>()
    };
    let node = "<SearchableContent><SettingIdentity><SettingPaths><Path><Node Type=\"Group\">G</Node>\
                <Node Type=\"Page\">P1</Node></Path></SettingPaths></SettingIdentity>\
                <SettingInformation><Description>T</Description></SettingInformation></SearchableContent>";
    let id = "<SearchableContent><SettingIdentity><SettingPaths><Path><PageID>P1</PageID><GroupID>G</GroupID></Path>\
              </SettingPaths></SettingIdentity><SettingInformation><Description>T</Description></SettingInformation>\
              </SearchableContent>";
    assert_eq!(both(node), both(id));
    assert_eq!(both(node), [("P1".to_string(), "T".to_string())]);
}

#[test]
fn an_entry_with_two_paths_gives_a_page_for_each() {
    let pages = parse(SAMPLE);
    let title =
        format!("{PKG}/CortanaSettingsPageGroupWindowsSearch_IndexerPerformance/Description}}");
    let a = find(&pages, "SettingsPageSearchIndex", &title).unwrap();
    let b = find(&pages, "SettingsPageRationalizedSearchSettings", &title).unwrap();
    assert_eq!(a.keywords, b.keywords);
}

#[test]
fn keywords_are_split_into_their_strings() {
    let pages = parse(SAMPLE);
    let battery = find(
        &pages,
        "SettingsPagePowerAndBattery",
        &format!("{PKG}/BatterySaver_UsagePage_AppsBreakdown/Description}}"),
    );
    assert_eq!(
        battery.unwrap().keywords,
        [format!(
            "{PKG}/BatterySaver_UsagePage_AppsBreakdown/HighKeywords}}"
        )]
    );
    let cpl = pages.iter().find(|p| p.uri.contains("cscui.dll")).unwrap();
    assert_eq!(cpl.keywords, ["@shell32.dll,-25070", "@shell32.dll,-25220"]);
    let action = pages
        .iter()
        .find(|p| p.uri == "Microsoft.ActionCenter")
        .unwrap();
    assert_eq!(action.keywords, ["@shell32.dll,-25453"]);
}

#[test]
fn split_indirect_shapes() {
    assert!(split_indirect("").is_empty());
    assert!(split_indirect("  @@ ").is_empty());
    assert_eq!(split_indirect("@a.dll,-1"), ["@a.dll,-1"]);
    assert_eq!(
        split_indirect("@@a.dll,-1@b.dll,-2"),
        ["@a.dll,-1", "@b.dll,-2"]
    );
    assert_eq!(
        split_indirect("@{p?ms-resource://p/x} @{q?ms-resource://q/y}@c.dll,-3"),
        [
            "@{p?ms-resource://p/x}",
            "@{q?ms-resource://q/y}",
            "@c.dll,-3"
        ]
    );
    assert_eq!(split_indirect("plain words"), ["plain words"]);
    assert_eq!(split_indirect("@{unterminated"), ["@{unterminated"]);
}

#[test]
fn a_repeated_page_and_title_merges_keywords() {
    let entry = |kw: &str| {
        format!(
            "<SearchableContent><ApplicationInformation><DeepLink>Microsoft.Sound</DeepLink></ApplicationInformation>\
             <SettingInformation><Description>@a.dll,-1</Description><Keywords>{kw}</Keywords></SettingInformation>\
             </SearchableContent>"
        )
    };
    let xml = format!(
        "<PCSettings>{}{}</PCSettings>",
        entry("@a.dll,-2"),
        entry("@@a.dll,-2@a.dll,-3")
    );
    let pages = parse(&xml);
    assert_eq!(pages.len(), 1);
    assert_eq!(pages[0].keywords, ["@a.dll,-2", "@a.dll,-3"]);
}

#[test]
fn unknown_shapes_are_skipped_not_errors() {
    let good = "<SearchableContent><ApplicationInformation><DeepLink>Microsoft.Mouse</DeepLink></ApplicationInformation>\
                <SettingInformation><Description>@a.dll,-9</Description></SettingInformation></SearchableContent>";
    let cases = [
        "",
        "not xml at all",
        "<PCSettings></PCSettings>",
        "<SearchableContent>",                                            // no end tag
        "<SearchableContent><Description>T</Description></SearchableContent>", // no page
        "<SearchableContent><DeepLink>X</DeepLink></SearchableContent>",       // no title
        "<SearchableContent><DeepLink>X</DeepLink><Description>   </Description></SearchableContent>",
        "<SearchableContent><DeepLink>None</DeepLink><Description>T</Description></SearchableContent>",
        "<SearchableContent><DeepLink/><Description>T</Description></SearchableContent>",
        "<SearchableContent><SettingPaths><Path><Node Type=\"Group\">G</Node></Path></SettingPaths>\
         <Description>T</Description></SearchableContent>",
        "<SearchableContentX><DeepLink>X</DeepLink><Description>T</Description></SearchableContentX>",
        "<SearchableContent><Description>T</Description><DeepLink>X</DeepLink",    // cut inside a tag
        "\u{feff}<<<>>>&&;;</>",
    ];
    for bad in cases {
        assert!(parse(bad).is_empty(), "{bad:?}");
        // a bad entry gives no page and never panics, with a good entry after it
        let pages = parse(&format!("{bad}{good}"));
        assert!(pages.len() <= 1, "{bad:?}");
    }
    let pages = parse(&format!(
        "<SearchableContent><DeepLink>X</DeepLink></SearchableContent>{good}"
    ));
    assert_eq!(pages.len(), 1);
    assert_eq!(pages[0].uri, "Microsoft.Mouse");
}

#[test]
fn a_bom_and_entities_are_handled() {
    let xml = "\u{feff}<?xml version=\"1.0\"?><PCSettings><SearchableContent>\
               <ApplicationInformation><DeepLink>a&amp;b&#x41;&#66;&bogus;&lt;</DeepLink></ApplicationInformation>\
               <SettingInformation><Description> T &quot;x&quot; </Description></SettingInformation>\
               </SearchableContent></PCSettings>";
    let pages = parse(xml);
    assert_eq!(pages.len(), 1);
    assert_eq!(pages[0].uri, "a&bAB&bogus;<");
    assert_eq!(pages[0].title, "T \"x\"");
}

#[test]
fn bare_ampersands_decode_in_linear_time() {
    // a `;` at the very end used to be searched for again from every `&`
    let raw = format!("{};", "&".repeat(80_000));
    let start = std::time::Instant::now();
    assert_eq!(text(&raw), raw);
    assert!(start.elapsed().as_millis() < 500, "{:?}", start.elapsed());
    assert_eq!(text(&"&".repeat(80_000)), "&".repeat(80_000));
    // the `;` is looked for in the next 10 bytes only
    assert_eq!(text("&#x00001F4;"), "\u{1f4}");
    assert_eq!(text("&#x000001F4;"), "&#x000001F4;");
    assert_eq!(text("&amp;&lt;&gt;&quot;&apos;"), "&<>\"'");
    assert_eq!(text("&é;"), "&é;");
}

#[test]
fn attribute_names_match_whole() {
    assert!(attr_is(" Type=\"Page\"", "Type", "Page"));
    assert!(attr_is(" Type='Page'", "Type", "Page"));
    assert!(attr_is(" Id=\"1\"  Type = \"Page\" ", "Type", "Page"));
    assert!(!attr_is(" SubType=\"Page\"", "Type", "Page"));
    assert!(!attr_is(" Type=\"PageX\"", "Type", "Page"));
    assert!(!attr_is(" Type=\"Group\" Other=\"Page\"", "Type", "Page"));
    assert!(!attr_is(" Type=Page", "Type", "Page"));
    assert!(!attr_is("", "Type", "Page"));
    let xml = "<SearchableContent><SettingPaths><Path><Node SubType=\"Page\">no</Node>\
               <Node Type=\"Page\">yes</Node></Path></SettingPaths>\
               <Description>T</Description></SearchableContent>";
    let pages = parse(xml);
    assert_eq!(pages.len(), 1);
    assert_eq!(pages[0].uri, "yes");
}

#[test]
fn element_names_match_whole() {
    // `Path` does not match `PathX` or `SettingPaths`; `Keywords` does not match `HighKeywords`
    let xml = "<SearchableContent><SettingPaths><PathX><Node Type=\"Page\">no</Node></PathX>\
               <Path><Node Type=\"Page\">yes</Node></Path></SettingPaths>\
               <Description>T</Description><HighKeywords>@h.dll,-1</HighKeywords>\
               <Keywords>@k.dll,-2</Keywords></SearchableContent>";
    let pages = parse(xml);
    assert_eq!(pages.len(), 1);
    assert_eq!(pages[0].uri, "yes");
    assert_eq!(pages[0].keywords, ["@h.dll,-1", "@k.dll,-2"]);
}

#[test]
fn fallback_has_at_least_forty_distinct_ms_settings_pages() {
    let pages = settings_fallback::pages();
    assert!(pages.len() >= 40, "{}", pages.len());
    let mut seen = std::collections::HashSet::new();
    for (uri, name, keywords) in pages {
        assert!(
            uri.starts_with("ms-settings:") && uri.len() > "ms-settings:".len(),
            "{uri}"
        );
        assert!(
            uri[12..]
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-'),
            "{uri}"
        );
        assert!(!name.trim().is_empty(), "{uri}");
        assert!(!keywords.is_empty(), "{uri}");
        assert!(
            keywords
                .iter()
                .all(|k| !k.is_empty() && *k == k.to_lowercase()),
            "{uri}"
        );
        assert!(seen.insert(*uri), "duplicate {uri}");
    }
    for key in [
        "display",
        "sound",
        "bluetooth",
        "windowsupdate",
        "about",
        "defaultapps",
    ] {
        assert!(
            pages
                .iter()
                .any(|(u, ..)| *u == format!("ms-settings:{key}")),
            "{key}"
        );
    }
}

#[test]
fn fallback_names_and_one_entry_per_windows_11_page() {
    let name = |uri: &str| {
        settings_fallback::pages()
            .iter()
            .find(|p| p.0 == uri)
            .map(|p| p.1)
    };
    assert_eq!(name("ms-settings:powersleep"), Some("Power & battery"));
    assert_eq!(name("ms-settings:backup"), Some("Windows Backup"));
    assert_eq!(name("ms-settings:apps-volume"), Some("Volume mixer"));
    assert_eq!(name("ms-settings:regionformatting"), None);
    let region = settings_fallback::pages()
        .iter()
        .find(|p| p.0 == "ms-settings:regionlanguage")
        .unwrap();
    for word in ["region", "currency", "keyboard layout"] {
        assert!(region.2.contains(&word), "{word}");
    }
    for uri in ["ms-settings:devices-touchpad", "ms-settings:network-wifi"] {
        assert!(name(uri).is_some(), "{uri}");
    }
}

/// Reads this PC's real files (read only, opens nothing): run with `--ignored --nocapture`.
#[test]
#[ignore]
fn live_files_on_this_pc() {
    let dir = std::path::Path::new(&std::env::var("WINDIR").unwrap())
        .join("ImmersiveControlPanel/Settings");
    for file in std::fs::read_dir(dir).unwrap().flatten() {
        let name = file.file_name().to_string_lossy().into_owned();
        if !name.starts_with("AllSystemSettings_") {
            continue;
        }
        let xml = std::fs::read_to_string(file.path()).unwrap();
        let start = std::time::Instant::now();
        let pages = parse(&xml);
        let ms = start.elapsed().as_secs_f64() * 1000.0;
        let ms_settings = pages
            .iter()
            .filter(|p| p.uri.starts_with("ms-settings:"))
            .count();
        let kw: usize = pages.iter().map(|p| p.keywords.len()).sum();
        println!(
            "{name}: {} bytes, {} pages, {ms_settings} ms-settings, {kw} keywords, {ms:.1} ms",
            xml.len(),
            pages.len()
        );
    }
}
