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
