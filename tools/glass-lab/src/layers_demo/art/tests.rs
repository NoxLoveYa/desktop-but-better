use super::*;

#[test]
fn icons_have_transparent_corners_and_an_opaque_body() {
    for index in 0..5 {
        let icon = icon_rgba(index, 56);
        assert_eq!(icon.len(), 56 * 56 * 4);
        assert_eq!(icon[3], 0, "corner pixel of icon {index}");
        let centre = (28 * 56 + 28) * 4;
        assert_eq!(icon[centre + 3], 255, "centre pixel of icon {index}");
    }
}

#[test]
fn the_label_is_ink_or_nothing_and_stays_off_the_border() {
    let [w, h] = LABEL_SIZE;
    let label = label_rgba();
    let mut lit = 0;
    for (i, px) in label.as_chunks::<4>().0.iter().enumerate() {
        assert!(*px == LABEL_INK || *px == [0; 4], "pixel {i} is {px:?}");
        if px[3] == 255 {
            lit += 1;
            let (x, y) = (i as u32 % w, i as u32 / w);
            assert!((1..w - 1).contains(&x) && (1..h - 1).contains(&y));
        }
    }
    assert!(lit > 300, "{lit} lit pixels");
}

#[test]
fn the_stripes_are_opaque() {
    assert!(stripes_rgba(30, 20)
        .as_chunks::<4>()
        .0
        .iter()
        .all(|px| px[3] == 255));
}
