use super::*;
use std::time::{Duration, Instant};

#[test]
fn the_aumid_wins_over_the_path() {
    assert_eq!(
        resolve(Some("Foo.Bar"), Some("C:\\x.exe"), 7, "Foo"),
        AppId::Aumid("foo.bar".into())
    );
}

#[test]
fn the_path_is_used_without_an_aumid_or_with_an_empty_one() {
    assert_eq!(
        resolve(None, Some("C:\\X.EXE"), 7, ""),
        AppId::Path("c:\\x.exe".into())
    );
    assert_eq!(
        resolve(Some("  "), Some("C:\\X.EXE"), 7, ""),
        AppId::Path("c:\\x.exe".into())
    );
}

#[test]
fn the_process_is_the_last_resort() {
    assert_eq!(resolve(None, None, 7, ""), AppId::Process(7));
    assert_eq!(resolve(Some(""), Some(""), 7, ""), AppId::Process(7));
}

#[test]
fn an_explorer_folder_window_is_file_explorer_whatever_it_reports() {
    let exe = Some(r"C:\Windows\explorer.exe");
    for class in ["CabinetWClass", "ExploreWClass"] {
        for aumid in [
            None,
            Some(""),
            Some("Microsoft.Windows.Explorer"),
            Some("{1AC14E77-02E7-4E5D-B744-2EB1AE5198B7}\\explorer.exe"),
        ] {
            assert_eq!(
                resolve(aumid, exe, 7, class),
                AppId::explorer(),
                "{class} {aumid:?}"
            );
        }
    }
    // The class alone is not enough: the image must be explorer.exe.
    assert_eq!(
        resolve(None, Some(r"C:\x\other.exe"), 7, "CabinetWClass"),
        AppId::Path(r"c:\x\other.exe".into())
    );
    assert_eq!(resolve(None, None, 7, "CabinetWClass"), AppId::Process(7));
    // Other windows of explorer.exe (the desktop, popups) keep their image identity.
    assert_eq!(
        resolve(None, exe, 7, "Progman"),
        AppId::Path(r"c:\windows\explorer.exe".into())
    );
    assert_eq!(
        resolve(None, exe, 7, "#32770"),
        AppId::Path(r"c:\windows\explorer.exe".into())
    );
}

#[test]
fn a_window_that_is_gone_has_no_facts() {
    assert!(candidate(1, 0).is_none());
    assert!(read(1, 0, None).is_none());
    assert_eq!(title(1), "");
    assert!(image_path(0xFFFF_FFF0).is_none());
}

/// Read-only dump of every top-level window of a process whose image path contains `DBB_DIAG_EXE` (default
/// `WindowsApps`): class, title, styles, AUMID, cloaking, and what `resolve` makes of it.
/// `cargo test -p dbb-shell windows_dry_run -- --ignored --nocapture`
#[test]
#[ignore = "reads the windows of this PC"]
fn windows_dry_run() {
    use windows::Win32::{
        Foundation::LPARAM,
        System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED},
        UI::WindowsAndMessaging::EnumWindows,
    };
    unsafe extern "system" fn collect(h: HWND, lp: LPARAM) -> windows::core::BOOL {
        // SAFETY: `lp` is the `&mut Vec<isize>` below, alive for the whole call.
        unsafe { &mut *(lp.0 as *mut Vec<isize>) }.push(h.0 as isize);
        windows::core::BOOL(1)
    }
    let needle = std::env::var("DBB_DIAG_EXE")
        .unwrap_or_else(|_| "WindowsApps".into())
        .to_lowercase();
    // SAFETY: COM for the property store; never uninitialised (the test process ends).
    let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
    let mut list: Vec<isize> = Vec::new();
    // SAFETY: the callback only pushes into `list`.
    let _ = unsafe { EnumWindows(Some(collect), LPARAM(&mut list as *mut Vec<isize> as isize)) };
    for h in list {
        let w = hwnd(h);
        let pid = process_id(w);
        let Some(image) = image_path(pid) else {
            continue;
        };
        if !image.to_lowercase().contains(&needle) {
            continue;
        }
        let cand = candidate(h, 0).unwrap_or_default();
        let class = class_name(w);
        let (a, proc_a) = (aumid(w), process_aumid(pid));
        let a = a.or_else(|| proc_a.clone());
        // SAFETY: plain calls.
        let (owner, ex) = unsafe {
            (
                GetWindow(w, GW_OWNER).map(|o| o.0 as isize).unwrap_or(0),
                GetWindowLongPtrW(w, GWL_EXSTYLE) as u32,
            )
        };
        println!(
            "hwnd={h:#x} pid={pid} class={class:?} title={:?} visible={} cloaked={} owner={owner:#x} ex={ex:#x} counts={}\n    image={image}\n    window aumid={:?} process aumid={proc_a:?}\n    resolve={:?}",
            title(h),
            cand.visible,
            cand.cloaked,
            cand.counts(),
            aumid(w),
            resolve(a.as_deref(), Some(&image), pid, &class),
        );
    }
}
#[test]
fn a_window_that_is_gone_answers_at_once_with_no_aumid() {
    let t = Instant::now();
    // Not a window: no process, so no thread is started.
    assert_eq!(
        window_aumid_probe(HWND(0x7E57_0003 as *mut _)),
        Aumid::Found(None)
    );
    assert_eq!(window_aumid(HWND(0x7E57_0003 as *mut _)), None);
    assert!(t.elapsed() < Duration::from_secs(1));
}

#[test]
fn a_classic_process_has_no_package_aumid() {
    assert_eq!(process_aumid(std::process::id()), None);
    assert_eq!(process_aumid(0xFFFF_FFF0), None);
}

#[test]
fn our_own_process_has_an_image_path() {
    let p = image_path(std::process::id()).expect("own image path");
    assert!(p.to_lowercase().ends_with(".exe"));
}
