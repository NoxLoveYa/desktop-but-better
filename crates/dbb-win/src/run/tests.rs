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
fn a_relative_path_is_read_against_the_given_folder() {
    assert_eq!(
        resolve(Some("C:\\Users\\u"), "a.txt"),
        "C:\\Users\\u\\a.txt"
    );
    assert_eq!(resolve(Some("C:\\Users\\u"), "D:\\x"), "D:\\x");
    assert_eq!(resolve(Some("C:\\Users\\u"), "\\x"), "C:\\x");
    assert_eq!(resolve(Some("C:\\Users\\u"), ""), "");
    assert_eq!(resolve(None, "a.txt"), "a.txt");
    let system = system_dir().expect("system dir");
    assert!(exists_in(Some(&system), "notepad.exe"));
    assert!(!exists_in(Some(&system), "no such file.xyz"));
    assert!(
        exists_in(Some("C:\\no such folder"), &system),
        "absolute stays"
    );
}

#[test]
fn path_is_the_machine_value_then_the_user_value_expanded() {
    let e = env(&[
        ("systemroot", "C:\\Windows"),
        ("userprofile", "C:\\Users\\u"),
    ]);
    let expand = |s: &str| expand_with(s, &e);
    assert_eq!(
        sysenv::joined(
            Some("%SystemRoot%\\system32;%SystemRoot%;"),
            Some("%USERPROFILE%\\bin"),
            expand
        )
        .as_deref(),
        Some("C:\\Windows\\system32;C:\\Windows;C:\\Users\\u\\bin")
    );
    assert_eq!(
        sysenv::joined(Some("C:\\a"), None, expand).as_deref(),
        Some("C:\\a")
    );
    assert_eq!(
        sysenv::joined(None, Some("C:\\b;"), expand).as_deref(),
        Some("C:\\b")
    );
    assert_eq!(
        sysenv::joined(Some(""), Some("C:\\b"), expand).as_deref(),
        Some("C:\\b")
    );
    assert_eq!(sysenv::joined(None, None, expand), None);
    // An undefined variable stays as typed.
    assert_eq!(
        sysenv::joined(Some("%nosuch%\\x"), None, expand).as_deref(),
        Some("%nosuch%\\x")
    );
}

#[test]
fn a_plain_variable_takes_the_users_value_over_the_machines() {
    let e = env(&[("windir", "C:\\Windows")]);
    let expand = |s: &str| expand_with(s, &e);
    let both = sysenv::overridden(Some(".COM;.EXE"), Some(".EXE;.PY"), expand);
    assert_eq!(both.as_deref(), Some(".EXE;.PY"));
    assert_eq!(
        sysenv::overridden(Some(".COM;.EXE"), None, expand).as_deref(),
        Some(".COM;.EXE")
    );
    assert_eq!(
        sysenv::overridden(Some(".COM"), Some("  "), expand).as_deref(),
        Some(".COM")
    );
    assert_eq!(sysenv::overridden(None, None, expand), None);
}

#[test]
fn the_registry_path_holds_the_system_folder() {
    let path = environment_path().expect("the registry has a Path");
    let system = system_dir().expect("system dir");
    let has = split_path_var(&path)
        .iter()
        .any(|p| p.trim_end_matches('\\').eq_ignore_ascii_case(&system));
    assert!(has, "{path}");
    let ext = environment_pathext()
        .map(|e| split_pathext(&e))
        .unwrap_or_default();
    assert!(ext.contains(&".exe".to_owned()), "{ext:?}");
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
