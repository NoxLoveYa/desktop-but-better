use super::*;

#[test]
fn the_fallback_is_the_image_name_without_exe() {
    let id = AppId::Path("c:\\windows\\notepad.exe".into());
    assert_eq!(fallback(&id, Some("C:\\Windows\\notepad.exe")), "Notepad");
    assert_eq!(fallback(&id, None), "Notepad");
    assert_eq!(
        fallback(&AppId::Process(4), Some("C:\\x\\my.tool.EXE")),
        "My.tool"
    );
    assert_eq!(
        fallback(&AppId::Process(4), Some("C:\\x\\README")),
        "README"
    );
}

#[test]
fn the_fallback_of_an_aumid_is_its_last_part() {
    assert_eq!(
        fallback(&AppId::Aumid("microsoft.windows.explorer".into()), None),
        "Explorer"
    );
    assert_eq!(
        fallback(
            &AppId::Aumid("microsoft.windowscalculator_8wekyb3d8bbwe!app".into()),
            None
        ),
        "App"
    );
    assert_eq!(fallback(&AppId::Aumid("solo".into()), None), "Solo");
}

#[test]
fn an_unknown_process_is_just_app() {
    assert_eq!(fallback(&AppId::Process(9), None), "App");
}

#[test]
fn an_empty_aumid_has_no_name() {
    assert_eq!(apps_folder_name(""), None);
    assert_eq!(apps_folder_name("  "), None);
}

#[test]
fn names_are_trimmed_and_blank_ones_dropped() {
    assert_eq!(clean("  Notepad \r\n").as_deref(), Some("Notepad"));
    assert_eq!(clean("   "), None);
}

#[test]
fn a_system_image_has_a_file_description() {
    let d = file_description("C:\\Windows\\System32\\notepad.exe")
        .expect("notepad has a version resource");
    assert!(!d.is_empty());
}

#[test]
fn our_own_image_carries_its_file_description() {
    // `build.rs` embeds the version resource; Windows' own parser must read it back.
    let exe = std::env::current_exe().expect("the test executable");
    assert_eq!(
        file_description(&exe.to_string_lossy()).as_deref(),
        Some("dbb shell")
    );
}

#[test]
fn a_missing_image_has_none_and_the_name_falls_back_once() {
    assert!(file_description("C:\\no\\such\\file.exe").is_none());
    let mut names = Names::default();
    let id = AppId::Path("c:\\no\\such\\tool.exe".into());
    // The first ask answers at once with the plain name and leaves the resolving to the worker.
    assert_eq!(names.name(&id, 1), "Tool");
    assert!(
        names.cache.is_empty() && names.asked.contains(&id),
        "not cached before the worker answers"
    );
    // Asked again before the answer: still one request.
    assert_eq!(names.name(&id, 1), "Tool");
    let started = std::time::Instant::now();
    while !names.take_ready() {
        assert!(
            started.elapsed() < std::time::Duration::from_secs(10),
            "the worker never answered"
        );
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert_eq!(
        (names.cache.get(&id).map(String::as_str), names.asked.len()),
        (Some("Tool"), 0)
    );
    assert_eq!(names.name(&id, 1), "Tool");
    assert!(!names.take_ready(), "nothing more to take");
}
