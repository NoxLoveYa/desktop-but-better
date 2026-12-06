use super::super::lnk::tests::LinkBuilder;
use super::*;

fn env(_: &str) -> Option<String> {
    None
}

fn no_name(_: &str) -> Option<String> {
    None
}

/// `FavoritesResolve` as Windows lays it out: `u32 size`, the link.
fn value(links: &[Vec<u8>]) -> Vec<u8> {
    links
        .iter()
        .flat_map(|l| {
            (l.len() as u32)
                .to_le_bytes()
                .into_iter()
                .chain(l.iter().copied())
        })
        .collect()
}

fn record(
    file: Option<&'static str>,
    aumid: Option<&'static str>,
    path: Option<&'static str>,
) -> Vec<u8> {
    LinkBuilder {
        id_list: true,
        id_file: file,
        aumid,
        local_path: path,
        unicode_info: true,
        ..Default::default()
    }
    .build()
}

fn file(name: &str, link: ParsedLink) -> FileLink {
    FileLink {
        path: PathBuf::from(format!(r"C:\pins\{name}")),
        link,
    }
}

fn parsed(links: &[Vec<u8>]) -> Vec<ParsedLink> {
    parse_records(&value(links))
}

#[test]
fn records_come_out_in_order_and_junk_ends_the_run() {
    let recs = parsed(&[
        record(Some("A.lnk"), Some("A.App"), None),
        record(None, Some("Pkg_8we!App"), None),
        record(Some("C.lnk"), None, Some(r"C:\c\c.exe")),
    ]);
    let aumids: Vec<_> = recs.iter().map(|r| r.aumid.as_deref()).collect();
    assert_eq!(aumids, [Some("A.App"), Some("Pkg_8we!App"), None]);
    assert!(recs[0]
        .list_file
        .as_deref()
        .is_some_and(|f| f.ends_with("A.lnk")));
    assert_eq!(recs[1].list_file, None);
    assert_eq!(recs[2].target.as_deref(), Some(r"C:\c\c.exe"));

    // A record that is no link is skipped; a size that runs past the end stops the run; a zero size too.
    let mut bytes = value(&[record(None, Some("A.App"), None)]);
    bytes.extend(5u32.to_le_bytes());
    bytes.extend(b"xxxxx");
    bytes.extend(value(&[record(None, Some("B.App"), None)]));
    assert_eq!(parse_records(&bytes).len(), 2);
    bytes.extend(1_000_000u32.to_le_bytes());
    bytes.extend(b"short");
    assert_eq!(parse_records(&bytes).len(), 2);
    assert!(parse_records(&0u32.to_le_bytes()).is_empty());
    assert!(parse_records(&[]).is_empty());
    assert!(parse_records(&[1, 2]).is_empty());
}

#[test]
fn a_record_is_completed_from_its_file_by_name_or_by_aumid() {
    let recs = parsed(&[
        record(Some("Spotify.lnk"), None, None),
        record(Some("Steam.lnk"), Some("Valve.Steam.Client"), None),
        record(Some("Gone.lnk"), Some("Other.App"), None),
    ]);
    let files = [
        file(
            "Spotify.lnk",
            ParsedLink {
                target: Some(r"C:\s\Spotify.exe".into()),
                args: Some("-x".into()),
                ..Default::default()
            },
        ),
        file(
            "Steam.lnk",
            ParsedLink {
                target: Some(r"C:\Steam\steam.exe".into()),
                ..Default::default()
            },
        ),
        file(
            "Renamed.lnk",
            ParsedLink {
                target: Some(r"C:\o\other.exe".into()),
                aumid: Some("other.app".into()),
                ..Default::default()
            },
        ),
    ];
    let pins = pins_from(&recs, &files, &env, &no_name);
    assert_eq!(pins.len(), 3);
    assert_eq!(
        pins[0],
        Pin {
            path: Some(r"C:\s\Spotify.exe".into()),
            args: Some("-x".into()),
            name: Some("Spotify".into()),
            aumid: None
        }
    );
    assert_eq!(pins[1].aumid.as_deref(), Some("Valve.Steam.Client"));
    assert_eq!(pins[1].path.as_deref(), Some(r"C:\Steam\steam.exe"));
    assert_eq!(pins[1].name.as_deref(), Some("Steam"));
    // The listed name matches no file; the AUMID finds the file that has it.
    assert_eq!(
        (pins[2].aumid.as_deref(), pins[2].path.as_deref()),
        (Some("Other.App"), Some(r"C:\o\other.exe"))
    );
}

#[test]
fn a_classic_record_is_a_link_to_the_pins_file_and_that_target_is_not_the_apps() {
    // What this PC's registry holds: the record links to `...\TaskBar\Spotify.lnk`, whose own target is the app.
    let recs = parsed(&[
        record(None, None, Some(r"C:\pins\Spotify.lnk")),
        record(None, None, Some(r"C:\pins\Gone.lnk")),
    ]);
    assert_eq!(recs[0].target.as_deref(), Some(r"C:\pins\Spotify.lnk"));
    let files = [file(
        "Spotify.lnk",
        ParsedLink {
            target: Some(r"C:\s\Spotify.exe".into()),
            aumid: Some("Spotify.Desktop".into()),
            ..Default::default()
        },
    )];
    let pins = pins_from(&recs, &files, &env, &no_name);
    // No file for the second: nothing to start it by (a link file is never an app), so it is left out.
    assert_eq!(
        pins,
        [Pin {
            aumid: Some("Spotify.Desktop".into()),
            path: Some(r"C:\s\Spotify.exe".into()),
            name: Some("Spotify".into()),
            args: None
        }]
    );
}

#[test]
fn a_packaged_record_is_pinned_by_aumid_and_named_by_the_apps_folder() {
    // Packaged apps have no property store in the record: the AUMID is text in the ID list.
    let recs = parsed(&[
        record(Some("TheBrowserCompany.Arc_ttt1ap7aakyb4!Arc"), None, None),
        record(Some("Pkg_8wekyb3d8bbwe!Nameless"), None, None),
    ]);
    let names = |a: &str| (a.ends_with("!Arc")).then(|| "Arc".to_string());
    let pins = pins_from(&recs, &[], &env, &names);
    assert_eq!(
        pins[0],
        Pin {
            aumid: Some("TheBrowserCompany.Arc_ttt1ap7aakyb4!Arc".into()),
            name: Some("Arc".into()),
            ..Pin::default()
        }
    );
    assert_eq!(
        pins[1].name, None,
        "no name known: the dock derives one from the AUMID"
    );
}

#[test]
fn explorers_record_keeps_its_aumid_and_the_file_name_only() {
    let recs = parsed(&[record(
        Some("File Explorer.lnk"),
        Some("Microsoft.Windows.Explorer"),
        None,
    )]);
    let files = [file("File Explorer.lnk", ParsedLink::default())];
    let pins = pins_from(&recs, &files, &env, &no_name);
    assert_eq!(
        pins,
        [Pin {
            aumid: Some("Microsoft.Windows.Explorer".into()),
            name: Some("File Explorer".into()),
            ..Pin::default()
        }]
    );
}

#[test]
fn a_record_with_nothing_to_start_it_and_repeats_are_dropped() {
    let recs = parsed(&[
        record(None, None, None),
        record(None, Some("A.App"), None),
        record(None, Some("a.app"), None),
    ]);
    assert_eq!(pins_from(&recs, &[], &env, &no_name).len(), 1);
    // With a file it is pinned by the file itself.
    let recs = parsed(&[record(Some("Odd.lnk"), None, None)]);
    let pins = pins_from(
        &recs,
        &[file("Odd.lnk", ParsedLink::default())],
        &env,
        &no_name,
    );
    assert_eq!(pins[0].path.as_deref(), Some(r"C:\pins\Odd.lnk"));
}

/// Dry run on this PC: the registry value and the pins the sync would read; writes nothing.
/// `cargo test -p dbb-shell taskband_dry_run -- --ignored --nocapture`
#[test]
#[ignore = "reads the owner's registry and taskbar folders"]
fn taskband_dry_run() {
    let bytes = read_value().unwrap().expect("a Taskband value");
    let records = parse_records(&bytes);
    println!(
        "FavoritesResolve: {} bytes, {} records",
        bytes.len(),
        records.len()
    );
    for r in &records {
        println!("  {r:?}");
    }
    let base = pins::taskbar_dir().unwrap();
    let mut files = read_links(&base, false);
    files.extend(read_links(
        base.parent()
            .unwrap()
            .join("ImplicitAppShortcuts")
            .as_path(),
        true,
    ));
    println!("{} link files", files.len());
    let pins = pins_from(&records, &files, &pins::process_env, &|a| {
        crate::top_bar::names::apps_folder_name(a)
    });
    for p in &pins {
        println!("PIN {p:?}");
    }
}
