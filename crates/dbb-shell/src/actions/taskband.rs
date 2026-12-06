//! The pins of the Windows taskbar in the taskbar's own order, and packaged apps too.
//!
//! Where explorer keeps them [U: undocumented, found by reading this PC's registry]: `HKCU\Software\Microsoft\Windows\
//! CurrentVersion\Explorer\Taskband`, value `FavoritesResolve`. It is a run of records, each `u32 size` and then a
//! complete shell link (`size` bytes, the format `lnk.rs` reads), one record per pin, left to right on the taskbar.
//! A classic app's record carries its AUMID in the property store, and its ID list ends in the name of the `.lnk` in
//! `...\User Pinned\TaskBar` (or `...\ImplicitAppShortcuts\<hash>`), which has the target path; a packaged app
//! (Arc, Dia, Terminal) has an AUMID, `Package_hash!App`, and no file at all, which is why the `.lnk` folder alone
//! misses it. The sibling value `Favorites` holds the same pins as bare ID lists; it is not read.
//!
//! The pure part ([`parse_records`], [`pins_from`]) is unit-tested; [`read_value`] is the registry call.

use std::path::{Path, PathBuf};

use dbb_config::Pin;
use windows::{
    core::w,
    Win32::{
        Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS},
        System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_BINARY},
    },
};

use super::lnk::{self, ParsedLink};
use super::pins;

/// A record is a few KB; a megabyte is not one. The whole value is capped too.
const MAX_RECORD: usize = 1 << 20;

/// The links of the `FavoritesResolve` value, in pin order. A record that is not a shell link is skipped; a size that
/// does not fit ends the run.
pub fn parse_records(bytes: &[u8]) -> Vec<ParsedLink> {
    let mut out = Vec::new();
    let mut pos = 0usize;
    while let Some(size) = bytes
        .get(pos..pos + 4)
        .and_then(|s| s.try_into().ok())
        .map(u32::from_le_bytes)
    {
        let size = size as usize;
        let start = pos + 4;
        let Some(record) = bytes
            .get(start..start.saturating_add(size))
            .filter(|_| size > 0 && size <= MAX_RECORD)
        else {
            break;
        };
        if let Some(link) = lnk::parse(record) {
            out.push(link);
        }
        pos = start + size;
    }
    out
}

/// The raw `FavoritesResolve` value. `Ok(None)` when the value (or the key) does not exist, so a PC that never pinned
/// anything is told apart from a read that failed.
pub fn read_value() -> Result<Option<Vec<u8>>, String> {
    let key = w!(r"Software\Microsoft\Windows\CurrentVersion\Explorer\Taskband");
    let name = w!("FavoritesResolve");
    let mut len = 0u32;
    // SAFETY: the first call only asks for the size; the buffer of the second is `len` bytes, as the call is told.
    unsafe {
        let r = RegGetValueW(
            HKEY_CURRENT_USER,
            key,
            name,
            RRF_RT_REG_BINARY,
            None,
            None,
            Some(&mut len),
        );
        if r == ERROR_FILE_NOT_FOUND {
            return Ok(None);
        }
        if r != ERROR_SUCCESS {
            return Err(format!("RegGetValueW: error {}", r.0));
        }
        let mut buf = vec![0u8; len as usize];
        let r = RegGetValueW(
            HKEY_CURRENT_USER,
            key,
            name,
            RRF_RT_REG_BINARY,
            None,
            Some(buf.as_mut_ptr().cast()),
            Some(&mut len),
        );
        if r != ERROR_SUCCESS {
            return Err(format!("RegGetValueW: error {}", r.0));
        }
        buf.truncate(len as usize);
        Ok(Some(buf))
    }
}

/// A `.lnk` of a taskbar folder.
#[derive(Clone, Debug)]
pub struct FileLink {
    pub path: PathBuf,
    pub link: ParsedLink,
}

/// The `.lnk` files of `dir` and, when `nested`, of its sub-folders one level down (`ImplicitAppShortcuts` keeps the
/// links of pins whose app has no shortcut of its own, one folder per link). Unreadable and non-link files are skipped.
pub fn read_links(dir: &Path, nested: bool) -> Vec<FileLink> {
    let mut files: Vec<PathBuf> = Vec::new();
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    for e in entries.filter_map(Result::ok) {
        let p = e.path();
        if p.is_dir() && nested {
            if let Ok(inner) = std::fs::read_dir(&p) {
                files.extend(inner.filter_map(Result::ok).map(|e| e.path()));
            }
        } else {
            files.push(p);
        }
    }
    files.retain(|p| p.extension().is_some_and(|x| x.eq_ignore_ascii_case("lnk")) && p.is_file());
    files.sort_by_key(|p| p.file_name().map(|n| n.to_string_lossy().to_lowercase()));
    files
        .into_iter()
        .filter_map(|path| {
            let ok = std::fs::metadata(&path).is_ok_and(|m| m.len() <= MAX_RECORD as u64);
            let link = ok
                .then(|| std::fs::read(&path).ok())
                .flatten()
                .as_deref()
                .and_then(lnk::parse)?;
            Some(FileLink { path, link })
        })
        .collect()
}

/// A record of a classic app is a link to the pin's own `.lnk` file: its target is that file.
fn is_link_file(target: &str) -> bool {
    target.trim().to_ascii_lowercase().ends_with(".lnk")
}

/// The record and its file as one link: the file knows the target and the arguments; the AUMID is the file's, else the
/// record's, else the packaged AUMID found in the record's ID list.
fn merged(record: &ParsedLink, file: Option<&ParsedLink>) -> ParsedLink {
    let own = record
        .target
        .as_deref()
        .filter(|t| !is_link_file(t))
        .map(str::to_string);
    let from_file = |f: fn(&ParsedLink) -> Option<String>| file.and_then(f);
    ParsedLink {
        target: own.or_else(|| from_file(|f| f.target.clone())),
        args: record
            .args
            .clone()
            .or_else(|| from_file(|f| f.args.clone())),
        name: record
            .name
            .clone()
            .or_else(|| from_file(|f| f.name.clone())),
        aumid: record
            .aumid
            .clone()
            .or_else(|| from_file(|f| f.aumid.clone()))
            .or_else(|| record.list_aumid.clone())
            .filter(|a| !a.is_empty()),
        ..ParsedLink::default()
    }
}

/// The file `record` stands for: the one it links to, else the one whose name its ID list ends in (the list may carry
/// stray characters in front of the name, so the file name only has to be the end of the text), else the one with the
/// same AUMID.
fn file_of<'a>(record: &ParsedLink, files: &'a [FileLink]) -> Option<&'a FileLink> {
    let lower = |s: &str| s.replace('/', "\\").to_lowercase();
    let name = |f: &FileLink| {
        f.path
            .file_name()
            .map(|n| n.to_string_lossy().to_lowercase())
            .unwrap_or_default()
    };
    if let Some(t) = record
        .target
        .as_deref()
        .filter(|t| is_link_file(t))
        .map(lower)
    {
        if let Some(f) = files.iter().find(|f| lower(&f.path.to_string_lossy()) == t) {
            return Some(f);
        }
    }
    if let Some(listed) = record.list_file.as_deref().map(str::to_lowercase) {
        if let Some(f) = files
            .iter()
            .find(|f| !name(f).is_empty() && listed.ends_with(&name(f)))
        {
            return Some(f);
        }
    }
    let aumid = record
        .aumid
        .as_deref()
        .or(record.list_aumid.as_deref())
        .filter(|a| !a.is_empty())?;
    files.iter().find(|f| {
        f.link
            .aumid
            .as_deref()
            .is_some_and(|a| a.eq_ignore_ascii_case(aumid))
    })
}

/// The pins of the taskbar in its order: one per record, completed from the matching `.lnk` (target, arguments, name).
/// A packaged app without a file is named by `app_name` (the apps folder's name for its AUMID). A record with nothing
/// to start it by is left out; so is a repeat of an app already listed.
pub fn pins_from(
    records: &[ParsedLink],
    files: &[FileLink],
    env: &dyn Fn(&str) -> Option<String>,
    app_name: &dyn Fn(&str) -> Option<String>,
) -> Vec<Pin> {
    let mut out: Vec<Pin> = Vec::new();
    for record in records {
        let file = file_of(record, files);
        let link = merged(record, file.map(|f| &f.link));
        let name = file
            .and_then(|f| f.path.file_stem().map(|s| s.to_string_lossy().into_owned()))
            .or_else(|| link.aumid.as_deref().and_then(app_name))
            .filter(|n| !n.trim().is_empty());
        let Some(pin) = pins::pin_from_parts(&link, name, file.map(|f| f.path.as_path()), env)
        else {
            continue;
        };
        pins::add_pin(&mut out, pin);
    }
    out
}

#[cfg(test)]
mod tests {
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
}
