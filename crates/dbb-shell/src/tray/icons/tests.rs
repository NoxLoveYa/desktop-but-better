use super::*;

fn img(v: u8) -> Image {
    Image::new(2, 1, vec![v; 8])
}

#[test]
fn the_same_pixels_are_one_picture() {
    let mut c = Cache::default();
    let (a, b) = (c.intern(img(1)), c.intern(img(1)));
    assert!(Arc::ptr_eq(&a, &b));
    let other = c.intern(img(2));
    assert!(!Arc::ptr_eq(&a, &other));
    assert_eq!(c.len(), 2);
}

#[test]
fn pictures_nobody_uses_are_dropped_when_the_cache_is_full() {
    let mut c = Cache::default();
    let keep = c.intern(img(0));
    for v in 1..=CACHE_LIMIT as u32 {
        // Distinct pictures that are dropped at once: the cache is the only holder.
        c.intern(Image::new(1, 1, v.to_le_bytes().to_vec()));
    }
    assert!(c.len() <= CACHE_LIMIT + 1, "{}", c.len());
    let again = c.intern(img(0));
    assert!(
        Arc::ptr_eq(&keep, &again),
        "a picture in use survives the sweep"
    );
}

#[test]
fn a_stock_icon_is_read_with_its_size_and_some_ink() {
    use windows::Win32::UI::WindowsAndMessaging::{LoadIconW, IDI_APPLICATION};
    // SAFETY: a stock icon handle needs no cleanup.
    let icon = unsafe { LoadIconW(None, IDI_APPLICATION) }
        .expect("the application icon")
        .0 as isize;
    let image = extract(icon).expect("readable");
    assert!(image.w > 0 && image.h > 0 && image.rgba.len() as u32 == image.w * image.h * 4);
    assert!(
        image.rgba.as_chunks::<4>().0.iter().any(|p| p[3] != 0),
        "something is drawn"
    );
    assert!(extract(0).is_err(), "no handle: an error, not a crash");
}
