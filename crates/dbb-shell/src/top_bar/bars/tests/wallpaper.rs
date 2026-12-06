use super::*;

use dbb_win::wallpaper;

fn picture(name: &str, luma: f32) -> Sample {
    Sample::Picture {
        luma,
        path: format!(r"C:\x\native-wallpaper\{name}").into(),
        position: wallpaper::Position::Fill,
    }
}

#[test]
fn the_layer_wins_when_it_answers_and_names_only_the_file() {
    let mut given = None;
    let r = select(picture("black.bmp", 0.0), |f| {
        given = f.map(Path::to_path_buf);
        Some(0.13)
    });
    assert_eq!(
        r,
        Reading::Layer {
            luma: 0.13,
            file: Some("black.bmp".into())
        }
    );
    assert_eq!(r.luma(), Some(0.13));
    assert!(given.is_some_and(|p| p.ends_with("black.bmp")));
}

#[test]
fn the_file_stays_when_the_layer_has_no_answer() {
    let file = picture("sky.jpg", 0.62);
    let r = select(file.clone(), |f| {
        assert!(f.is_some_and(|p| p.ends_with("sky.jpg")));
        None
    });
    assert_eq!(r, Reading::File(file));
    assert_eq!(r.luma(), Some(0.62));
}

#[test]
fn a_wallpaper_without_a_file_can_still_take_the_layer() {
    // A solid colour or an unreadable file: the layer is asked without a path (it decides by the window tree).
    let r = select(Sample::Colour { luma: 0.0 }, |f| {
        assert!(f.is_none());
        Some(0.4)
    });
    assert_eq!(
        r,
        Reading::Layer {
            luma: 0.4,
            file: None
        }
    );
    let r = select(Sample::Unavailable("x".into()), |_| None);
    assert_eq!(r, Reading::File(Sample::Unavailable("x".into())));
    assert_eq!(r.luma(), None);
}
