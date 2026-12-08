use super::*;
use crate::apps::icons::IconKey;

#[test]
fn the_type_key_is_the_normalised_extension_and_the_size() {
    let key = |e: &str| IconKey::for_type(e, 32);
    assert!(key("docx").is_some());
    for same in [".docx", ".DOCX", " .Docx ", "DocX"] {
        assert_eq!(key(same), key("docx"), "{same:?}");
    }
    assert_ne!(key("docx"), key("doc"));
    assert_ne!(IconKey::for_type("docx", 32), IconKey::for_type("docx", 48));
    assert_eq!(key("docx").unwrap().type_ext(), Some(".docx"));
    let ext = |e: &str| key(e).and_then(|k| k.type_ext().map(str::to_string));
    assert_eq!(ext("c++").as_deref(), Some(".c++"));
    assert_eq!(ext("7z").as_deref(), Some(".7z"));
    assert_eq!(ext("Ünï").as_deref(), Some(".ünï"));
}

#[test]
fn nothing_that_is_not_an_extension_makes_a_key() {
    // Empty, a second dot, separators, a drive or stream colon, wildcards, spaces inside, control characters and a
    // name too long: none reaches the shell, so the key never names a path.
    let long = "a".repeat(33);
    for bad in [
        "",
        " ",
        ".",
        "..",
        "tar.gz",
        "a/b",
        "a\\b",
        "c:",
        "a:b",
        "*",
        "a?",
        "a b",
        "a\0b",
        "a\nb",
        "..\\..\\x",
        "\\\\server\\share",
        long.as_str(),
    ] {
        assert_eq!(IconKey::for_type(bad, 32), None, "{bad:?}");
    }
    let longest = "a".repeat(32);
    assert!(IconKey::for_type(&longest, 32).is_some());
}

#[test]
fn a_type_key_is_never_the_key_of_a_path_or_an_app() {
    use crate::apps::launch::Target;
    let by_type = IconKey::for_type("docx", 32).unwrap();
    // Even a path that spells the same text is another key: the kind is part of the identity.
    let spelled = IconKey::new(&Target::from_path("type:.docx"), 32).unwrap();
    assert_ne!(by_type, spelled);
    assert_eq!(spelled.type_ext(), None);
    assert_eq!(
        IconKey::new(&Target::from_aumid("A!B"), 32)
            .unwrap()
            .type_ext(),
        None
    );
}

#[test]
fn the_image_list_is_the_smallest_that_is_big_enough() {
    let sizes = [
        (0, SHIL_SMALL),
        (16, SHIL_SMALL),
        (17, SHIL_LARGE),
        (32, SHIL_LARGE),
    ];
    for (px, list) in sizes {
        assert_eq!(list_for(px), list, "{px}");
    }
    for (px, list) in [
        (33, SHIL_EXTRALARGE),
        (48, SHIL_EXTRALARGE),
        (49, SHIL_JUMBO),
        (256, SHIL_JUMBO),
        (4000, SHIL_JUMBO),
    ] {
        assert_eq!(list_for(px), list, "{px}");
    }
}

#[test]
fn the_mask_gives_the_alpha_of_an_icon_that_has_none() {
    // Two pixels: the first is the icon (black in the mask), the second shows through (white).
    let mut bgra = [10, 20, 30, 0, 40, 50, 60, 0];
    let mask = [0, 0, 0, 0, 255, 255, 255, 0];
    mask_to_alpha(&mut bgra, &mask);
    assert_eq!(bgra, [10, 20, 30, 255, 0, 0, 0, 0]);
}

/// Reads the shell's icons for a few extensions: no window, no file, nothing launched. Run with
/// `-- --ignored the_shell_has_icons_for_common_extensions`.
#[test]
#[ignore = "asks the shell for icons"]
fn the_shell_has_icons_for_common_extensions() {
    // SAFETY: balanced below; the shell's image list wants COM on the thread.
    let com = unsafe {
        windows::Win32::System::Com::CoInitializeEx(
            None,
            windows::Win32::System::Com::COINIT_APARTMENTTHREADED,
        )
    }
    .is_ok();
    for (ext, px) in [
        (".txt", 24),
        (".docx", 32),
        (".png", 48),
        (".zip", 96),
        (".zzzzq", 32),
    ] {
        let started = std::time::Instant::now();
        let image = render_type(ext, px);
        let ms = started.elapsed().as_secs_f64() * 1000.0;
        match &image {
            Some(i) => {
                let opaque = i
                    .rgba
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .filter(|p| p[3] == 255)
                    .count();
                println!(
                    "{ext} at {px}: {}x{}, {opaque} opaque px, {ms:.1} ms",
                    i.w, i.h
                );
            }
            None => println!("{ext} at {px}: none, {ms:.1} ms"),
        }
    }
    if com {
        // SAFETY: pairs with the successful `CoInitializeEx` above.
        unsafe { windows::Win32::System::Com::CoUninitialize() };
    }
}
