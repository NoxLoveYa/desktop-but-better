use super::*;

const PRI: &str = r"C:\Windows\SystemResources\S\S.pri";
const REF: &str = "ms-resource://Windows.UI.SettingsAppThreshold/SearchResources/Page/Description";

#[test]
fn index_file_names() {
    assert!(is_index_file(
        "AllSystemSettings_{5D052938-DA98-4B1B-A76C-774B04A1E887}.xml"
    ));
    assert!(is_index_file("allsystemsettings_x.XML"));
    assert!(!is_index_file("AllSystemSettings_.xml"));
    assert!(!is_index_file("AllSystemSettings_x.xml.bak"));
    assert!(!is_index_file("Other_x.xml"));
    assert!(!is_index_file("日本語日本語日本語日本語日本語.xml"));
}

#[test]
fn pri_form_replaces_the_pri_part() {
    assert_eq!(
        pri_form(&format!("@{{windows?{REF}}}"), PRI),
        Some(format!("@{{{PRI}?{REF}}}"))
    );
    assert_eq!(
        pri_form(&format!("  @{{x.pri?{REF}}} "), PRI),
        Some(format!("@{{{PRI}?{REF}}}"))
    );
}

#[test]
fn pri_form_wraps_a_bare_resource() {
    assert_eq!(
        pri_form("ms-resource:Name", PRI),
        Some(format!("@{{{PRI}?ms-resource:Name}}"))
    );
}

#[test]
fn pri_form_rejects_other_shapes() {
    assert_eq!(pri_form("Display", PRI), None);
    assert_eq!(pri_form("@%windir%\\x.dll,-12", PRI), None);
    assert_eq!(pri_form("@{windows}", PRI), None);
    assert_eq!(pri_form("@{windows?other}", PRI), None);
    assert_eq!(pri_form("", PRI), None);
}

const WIN: &str = r"C:\WINDOWS";

#[test]
fn vet_passes_package_and_resource_references() {
    let pkg = format!("@{{windows?{REF}}}");
    assert_eq!(vet(&pkg, WIN), Some(pkg.clone()));
    assert_eq!(
        vet("ms-resource:Name", WIN),
        Some("ms-resource:Name".into())
    );
}

#[test]
fn vet_allows_files_under_the_windows_directory() {
    let ok = r"@C:\Windows\System32\shell32.dll,-21770";
    assert_eq!(vet(ok, WIN), Some(ok.into()));
    assert_eq!(
        vet(r"@c:/windows/system32/x.dll,-1", WIN),
        Some("@c:/windows/system32/x.dll,-1".into())
    );
    // A bare module name is found by the system's own search.
    assert_eq!(vet("@shell32.dll,-5", WIN), Some("@shell32.dll,-5".into()));
}

#[test]
fn vet_expands_windir_from_the_real_directory_not_the_environment() {
    assert_eq!(
        vet(r"@%SystemRoot%\system32\x.dll,-3", WIN),
        Some(r"@C:\WINDOWS\system32\x.dll,-3".into())
    );
    assert_eq!(
        vet(r"@%windir%\x.dll,-3", r"C:\WINDOWS\"),
        Some(r"@C:\WINDOWS\x.dll,-3".into())
    );
    assert_eq!(vet(r"@%TEMP%\x.dll,-3", WIN), None);
    assert_eq!(vet(r"@%SystemRoot%\%X%\x.dll,-3", WIN), None);
}

#[test]
fn vet_refuses_files_outside_the_windows_directory() {
    assert_eq!(vet(r"@C:\Users\me\evil.dll,-1", WIN), None);
    assert_eq!(vet(r"@C:\WindowsEvil\x.dll,-1", WIN), None);
    assert_eq!(vet(r"@C:\Windows\..\Users\evil.dll,-1", WIN), None);
    assert_eq!(vet(r"@\\server\share\x.dll,-1", WIN), None);
    assert_eq!(vet(r"@\\?\C:\Windows\x.dll,-1", WIN), None);
    assert_eq!(vet(r"@sub\x.dll,-1", WIN), None);
    assert_eq!(vet(r"@C:x.dll,-1", WIN), None);
    assert_eq!(vet("@x.dll", WIN), None);
    assert_eq!(vet("@,-1", WIN), None);
}

#[test]
fn an_untrusted_name_may_be_a_package_reference_or_a_file_under_system32() {
    let pkg = format!("@{{windows?{REF}}}");
    assert_eq!(vet_untrusted(&pkg, WIN), Some(pkg.clone()));
    for ok in [
        r"@C:\Windows\System32\shell32.dll,-21770",
        r"@c:/windows/system32/x.dll,-1",
        r"@%SystemRoot%\System32\AudioSes.dll,-203",
        r"@%windir%\SYSTEM32\x.dll,-3",
    ] {
        assert!(vet_untrusted(ok, WIN).is_some(), "{ok}");
    }
}

#[test]
fn an_untrusted_name_is_refused_for_a_bare_file_or_a_folder_users_can_write_to() {
    for bad in [
        "@foo.dll,-1",
        "@shell32.dll,-5",
        r"@C:\Windows\Temp\x.dll,-1",
        r"@C:\Windows\x.dll,-1",
        r"@C:\Windows\System32x\x.dll,-1",
        r"@C:\Windows\System32\..\Temp\x.dll,-1",
        r"@C:\Users\me\evil.dll,-1",
        r"@sub\x.dll,-1",
        r"@..\x.dll,-1",
        r"@%TEMP%\System32\x.dll,-1",
        r"@@C:\Windows\System32\a.dll,-1@b.dll,-2",
        "ms-resource:Name",
        "Display",
    ] {
        assert_eq!(vet_untrusted(bad, WIN), None, "{bad}");
    }
}

#[test]
fn vet_refuses_multi_reference_strings() {
    assert_eq!(vet(r"@@C:\Windows\a.dll,-1@C:\Windows\b.dll,-2", WIN), None);
    assert_eq!(vet(r"@a.dll,-1@b.dll,-2", WIN), None);
}

#[test]
fn resolve_of_a_plain_word_is_none_or_never_panics() {
    // A string that is not indirect has no `.pri` form; the call must simply return.
    let _ = resolve("not an indirect string");
    let _ = resolve("");
}

/// The `@{...}` strings of one index file, found by a plain scan (the real parser is `dbb_launcher::settings_index`).
fn sample_strings(text: &str, n: usize) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = text;
    while out.len() < n {
        let Some(start) = rest.find("@{") else { break };
        let tail = &rest[start..];
        let Some(end) = tail.find('}') else { break };
        out.push(tail[..=end].to_string());
        rest = &tail[end + 1..];
    }
    out
}

/// Live: counts the index files and resolves a sample of their strings. Run with `--ignored`.
#[test]
#[ignore = "reads the Settings index files and the system resources"]
fn live_files_and_resolved_ratio() {
    let files = files();
    println!("settings_pages: {} index file(s)", files.len());
    let Some(first) = files.first() else { return };
    let text = std::fs::read_to_string(first).expect("index file");
    let sample = sample_strings(&text, 300);
    let start = std::time::Instant::now();
    let (mut direct, mut any) = (0, 0);
    for s in &sample {
        direct += usize::from(load(s).is_some());
        any += usize::from(resolve(s).is_some());
    }
    println!(
        "settings_pages: sample {} resolved directly {} with fallback {} ({:.0}%) in {:?}",
        sample.len(),
        direct,
        any,
        100.0 * any as f64 / sample.len().max(1) as f64,
        start.elapsed()
    );
    if let Some(s) = sample.iter().find_map(|s| resolve(s)) {
        println!(
            "settings_pages: first resolved length {}",
            s.chars().count()
        );
    }
}
