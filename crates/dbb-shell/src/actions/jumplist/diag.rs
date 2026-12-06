//! Read-only diagnostic on the real jump list files of this PC. Prints only the tasks of the Arc and Dia files and of
//! any task whose AUMID contains `DBB_DIAG_AUMID` (default `TheBrowserCompany`); never the tasks of other apps.
//! `cargo test -p dbb-shell jump_list_dry_run -- --ignored --nocapture`

use windows::{
    core::Interface,
    Win32::{
        Storage::EnhancedStorage::{PKEY_AppUserModel_ID, PKEY_Title},
        System::Com::{
            CoCreateInstance, CoTaskMemFree, IPersistStream,
            StructuredStorage::{PropVariantToStringAlloc, PROPVARIANT},
            CLSCTX_INPROC_SERVER,
        },
        UI::Shell::{
            IShellLinkW, PropertiesSystem::IPropertyStore, SHCreateMemStream, ShellLink,
            SLGP_RAWPATH,
        },
    },
};

use super::read::{link_ranges, read_capped, SHELL_LINK_CLSID};
use crate::actions::exec::Apartment;

fn wide(buf: &[u16]) -> String {
    let n = buf.iter().position(|&u| u == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..n])
}

fn text(store: &IPropertyStore, key: &windows::Win32::Foundation::PROPERTYKEY) -> String {
    // SAFETY: the value and the allocated string are released here.
    unsafe {
        let Ok(v) = store.GetValue(key) else {
            return "<no value>".into();
        };
        let v: PROPVARIANT = v;
        match PropVariantToStringAlloc(&v) {
            Ok(p) => {
                let s = p.to_string().unwrap_or_default();
                CoTaskMemFree(Some(p.0 as *const _));
                format!("{s:?}")
            }
            Err(e) => format!("<not a string: {e}>"),
        }
    }
}

/// Loads one link and describes it, or says why it did not load.
fn describe(data: &[u8]) -> (String, String) {
    // SAFETY: plain COM calls on interfaces owned here.
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).unwrap();
        let persist: IPersistStream = link.cast().unwrap();
        let stream = SHCreateMemStream(Some(data)).unwrap();
        if let Err(e) = persist.Load(&stream) {
            return (String::new(), format!("LOAD FAILED {e}"));
        }
        let store: IPropertyStore = link.cast().unwrap();
        let (mut raw, mut plain, mut args, mut dir) =
            ([0u16; 1024], [0u16; 1024], [0u16; 2048], [0u16; 1024]);
        let r_raw = link.GetPath(&mut raw, std::ptr::null_mut(), SLGP_RAWPATH.0 as u32);
        let r_plain = link.GetPath(&mut plain, std::ptr::null_mut(), 0);
        let _ = link.GetArguments(&mut args);
        let _ = link.GetWorkingDirectory(&mut dir);
        let aumid = text(&store, &PKEY_AppUserModel_ID);
        if std::env::var_os("DBB_DIAG_PROPS").is_some() && aumid.contains("Arc") {
            for i in 0..store.GetCount().unwrap_or(0) {
                let mut key = windows::Win32::Foundation::PROPERTYKEY::default();
                if store.GetAt(i, &mut key).is_ok() {
                    println!(
                        "    prop {:?}/{} = {}",
                        key.fmtid,
                        key.pid,
                        text(&store, &key)
                    );
                }
            }
        }
        let line = format!(
            "title={} args={:?} raw_path={:?} ({:?}) expanded_path={:?} ({:?}) aumid={aumid} dir={:?}",
            text(&store, &PKEY_Title),
            wide(&args),
            wide(&raw),
            r_raw,
            wide(&plain),
            r_plain,
            wide(&dir),
        );
        (aumid, line)
    }
}

#[test]
#[ignore = "reads the jump lists of this PC"]
fn jump_list_dry_run() {
    let _com = Apartment::enter();
    let appdata = std::env::var("APPDATA").unwrap();
    let dir = std::path::Path::new(&appdata).join(r"Microsoft\Windows\Recent\CustomDestinations");
    let needle = std::env::var("DBB_DIAG_AUMID").unwrap_or_else(|_| "TheBrowserCompany".into());
    // The pick of the real tasks for Arc's pin AUMID (and, case changed, for what a running app may report).
    let tasks = super::read::tasks_in(&dir);
    for aumid in [
        "TheBrowserCompany.Arc_ttt1ap7aakyb4!Arc",
        "thebrowsercompany.arc_ttt1ap7aakyb4!arc",
    ] {
        let picked =
            super::pick::pick_new_window(&tasks, Some(aumid), None, super::read::load_indirect);
        println!("pick for {aumid}: {:?}", picked.map(|t| t.describe()));
    }
    let mut files: Vec<_> = std::fs::read_dir(&dir)
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .collect();
    files.sort();
    for f in files {
        let name = f.file_name().unwrap().to_string_lossy().into_owned();
        let own = name.starts_with("6621474059a32a67") || name.starts_with("e8b03189f280c6a9");
        let bytes = read_capped(&f).unwrap();
        let clsids = bytes.windows(16).filter(|w| *w == SHELL_LINK_CLSID).count();
        let ranges = link_ranges(&bytes);
        let mut loaded = 0;
        let mut lines = Vec::new();
        for (from, to) in &ranges {
            let (aumid, line) = describe(&bytes[*from..*to]);
            if !line.starts_with("LOAD FAILED") {
                loaded += 1;
            }
            if own || aumid.contains(&needle) {
                lines.push(format!("  [{from}..{to}] {line}"));
            }
        }
        if own || !lines.is_empty() {
            println!(
                "{name}: {} bytes, {clsids} CLSIDs, {} entries, {loaded} loaded",
                bytes.len(),
                ranges.len()
            );
            lines.iter().for_each(|l| println!("{l}"));
        }
    }
}
