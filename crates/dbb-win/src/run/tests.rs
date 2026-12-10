//! Pure tests of the parsing, and live reads of this PC (`[L]`): the PATH, App Paths, the profile and system folders.

use std::{collections::HashMap, time::Instant};

use super::*;

fn env(pairs: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> {
    let map: HashMap<String, String> = pairs
        .iter()
        .map(|(k, v)| (k.to_lowercase(), (*v).to_owned()))
        .collect();
    move |name| map.get(&name.to_lowercase()).cloned()
}

#[test]
fn expand_replaces_defined_variables_only() {
    let e = env(&[("windir", "C:\\Windows"), ("appdata", "C:\\u\\AppData")]);
    assert_eq!(
        expand_with("%windir%\\notepad.exe", &e),
        "C:\\Windows\\notepad.exe"
    );
    assert_eq!(
        expand_with("%APPDATA%\\x %windir%", &e),
        "C:\\u\\AppData\\x C:\\Windows"
    );
    assert_eq!(expand_with("%nosuch%\\x", &e), "%nosuch%\\x");
    assert_eq!(expand_with("100%", &e), "100%");
    assert_eq!(expand_with("a%%b", &e), "a%%b");
    assert_eq!(expand_with("", &e), "");
    assert_eq!(expand_with("plain", &e), "plain");
}

#[test]
fn expand_env_windir_is_the_windows_directory() {
    let system = system_dir().expect("system dir");
    let windows = std::path::Path::new(&system)
        .parent()
        .expect("parent")
        .to_string_lossy()
        .into_owned();
    assert!(expand_env("%windir%").eq_ignore_ascii_case(&windows));
}

#[test]
fn path_var_splits_trims_and_unquotes() {
    assert_eq!(
        split_path_var(" C:\\a ;;\"C:\\b c\";  ;C:\\d\\"),
        ["C:\\a", "C:\\b c", "C:\\d\\"]
    );
    assert!(split_path_var("").is_empty());
}

#[test]
fn pathext_is_lowercased_with_the_dot() {
    assert_eq!(
        split_pathext(".COM;.EXE;;.Cmd; bat;."),
        [".com", ".exe", ".cmd"]
    );
}

#[test]
fn program_name_strips_a_listed_extension_only() {
    let exts = split_pathext(".EXE;.CMD");
    assert_eq!(program_name("Notepad.EXE", &exts), Some("Notepad"));
    assert_eq!(program_name("a.b.cmd", &exts), Some("a.b"));
    assert_eq!(program_name("kernel32.dll", &exts), None);
    assert_eq!(program_name("noext", &exts), None);
    assert_eq!(program_name(".exe", &exts), None);
}

#[test]
fn exists_tells_files_and_folders_from_nothing() {
    let system = system_dir().expect("system dir");
    assert!(exists(&system));
    assert!(exists(&format!("{system}\\notepad.exe")));
    assert!(!exists(&format!("{system}\\no such file.xyz")));
    assert!(!exists(""));
}

#[test]
fn the_two_folders() {
    let system = system_dir().expect("system dir");
    assert!(system.to_lowercase().ends_with("\\system32"), "{system}");
    let profile = profile_dir().expect("profile dir");
    assert!(exists(&profile), "{profile}");
}

#[test]
fn program_names_of_a_folder_the_test_makes() {
    let dir = std::env::temp_dir().join(format!("dbb-run-names-{}", std::process::id()));
    std::fs::create_dir_all(dir.join("sub.exe")).expect("make folder");
    for f in ["Tool.EXE", "script.cmd", "lib.dll", "readme.txt"] {
        std::fs::write(dir.join(f), b"").expect("make file");
    }
    let path_var = format!("{};C:\\no\\such\\folder;{}", dir.display(), dir.display());
    let mut names = program_names(&path_var, ".EXE;.CMD");
    names.sort();
    let _ = std::fs::remove_dir_all(&dir);
    // Sorted by byte value: "Tool" before "script". The folder's `sub.exe` is a folder, the duplicate folder in the
    // PATH and the missing one add nothing.
    assert_eq!(names, ["Tool", "script"]);
}

#[test]
fn program_names_skip_unc_relative_and_empty() {
    assert!(program_names("\\\\server\\share;relative\\dir;;.", ".EXE").is_empty());
}

#[test]
fn program_names_of_the_real_path() {
    let path = std::env::var("PATH").expect("PATH");
    let pathext = std::env::var("PATHEXT").unwrap_or_else(|_| ".COM;.EXE;.BAT;.CMD".to_owned());
    let start = Instant::now();
    let names = program_names(&path, &pathext);
    let took = start.elapsed();
    println!(
        "program_names(): {} names from the PATH in {took:?}",
        names.len()
    );
    let has = |n: &str| names.iter().any(|x| x.eq_ignore_ascii_case(n));
    assert!(has("notepad") && has("cmd"));
    assert!(!names
        .iter()
        .any(|n| n.to_lowercase().ends_with(".dll") || n.to_lowercase().ends_with(".exe")));
    let mut folded: Vec<String> = names.iter().map(|n| n.to_lowercase()).collect();
    folded.sort();
    folded.dedup();
    assert_eq!(folded.len(), names.len(), "no duplicates");
}

#[test]
fn app_paths_are_names_without_exe() {
    let start = Instant::now();
    let names = app_paths();
    println!(
        "app_paths(): {} names in {:?}",
        names.len(),
        start.elapsed()
    );
    assert!(!names.is_empty());
    assert!(names.iter().all(|n| !n.to_lowercase().ends_with(".exe")));
}
