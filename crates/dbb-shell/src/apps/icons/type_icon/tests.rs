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
    // ASCII only: the registry's extensions are, and a letter outside it never names a type.
    assert_eq!(ext("Ünï"), None);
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

/// A `w` by `h` image of BGRA pixels, transparent but for the pixels in `lit` (x, y).
fn image_with(w: u32, h: u32, lit: &[(u32, u32)]) -> Vec<u8> {
    let mut pixels = vec![0; (w * h * 4) as usize];
    for &(x, y) in lit {
        pixels[((y * w + x) * 4 + 3) as usize] = 255;
    }
    pixels
}

#[test]
fn the_box_is_the_pixels_that_are_not_transparent() {
    assert_eq!(opaque_box(&image_with(8, 8, &[]), 8, 8), None);
    assert_eq!(opaque_box(&[], 0, 0), None);
    assert_eq!(
        opaque_box(&image_with(8, 8, &[(3, 2)]), 8, 8),
        Some((3, 2, 4, 3))
    );
    let two = image_with(8, 8, &[(1, 5), (6, 2)]);
    assert_eq!(opaque_box(&two, 8, 8), Some((1, 2, 7, 6)));
    // Colour without alpha is no picture.
    let mut ghost = image_with(4, 4, &[]);
    ghost[0] = 200;
    assert_eq!(opaque_box(&ghost, 4, 4), None);
}

#[test]
fn a_small_picture_in_the_corner_of_a_jumbo_image_is_told_apart() {
    // The picture of a 32 px type in the corner of a 256 px image.
    let corner = image_with(256, 256, &[(0, 0), (31, 31), (47, 47)]);
    assert!(in_corner(&corner, 256, 256));
    // One pixel past the corner on either side, or a picture in the middle: a real jumbo picture.
    assert!(!in_corner(
        &image_with(256, 256, &[(0, 0), (48, 10)]),
        256,
        256
    ));
    assert!(!in_corner(
        &image_with(256, 256, &[(0, 0), (10, 48)]),
        256,
        256
    ));
    assert!(!in_corner(&image_with(256, 256, &[(100, 100)]), 256, 256));
    // An empty image is not read again; an image that is no larger than the corner has no corner.
    assert!(!in_corner(&image_with(256, 256, &[]), 256, 256));
    assert!(!in_corner(&image_with(48, 48, &[(1, 1)]), 48, 48));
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
        (".txt", 96),
        (".docx", 96),
        (".png", 256),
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
                let bounds = opaque_box(&i.rgba, i.w, i.h);
                println!(
                    "{ext} at {px}: {}x{}, {opaque} opaque px, box {bounds:?}, {ms:.1} ms",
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

#[test]
fn the_folder_key_is_one_key_per_size_and_never_a_type_a_path_or_an_app() {
    let f = IconKey::folder(32);
    assert_eq!(f, IconKey::folder(32));
    assert_ne!(f, IconKey::folder(48));
    assert_ne!(Some(f.clone()), IconKey::for_type("folder", 32));
    assert_eq!(f.type_ext(), None);
}
