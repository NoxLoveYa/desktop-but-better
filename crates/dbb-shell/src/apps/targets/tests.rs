use super::*;

fn path_of(t: Option<Target>) -> Option<String> {
    t?.path
}

#[test]
fn an_identity_gives_its_own_target_and_a_process_gives_none() {
    let aumid = target_of(&AppId::Aumid("a!b".into())).expect("a target");
    assert_eq!(aumid.aumid.as_deref(), Some("a!b"));
    assert_eq!(
        path_of(target_of(&AppId::Path("c:\\a.exe".into()))).as_deref(),
        Some("c:\\a.exe")
    );
    assert_eq!(target_of(&AppId::Process(3)), None);
}

#[test]
fn a_target_with_a_path_is_not_asked_for_the_image() {
    let t = Target::from_path("c:\\a.exe");
    let got = with_image_path(Some(t.clone()), || panic!("the image is not needed"));
    assert_eq!(got, Some(t));
}

#[test]
fn an_aumid_without_a_path_takes_the_image_of_the_window() {
    let t = Target::from_aumid("valve.steam.client");
    let got = with_image_path(Some(t), || Some("c:\\steam.exe".into())).expect("a target");
    assert_eq!(got.aumid.as_deref(), Some("valve.steam.client"));
    assert_eq!(got.path.as_deref(), Some("c:\\steam.exe"));
}

#[test]
fn a_process_only_identity_is_drawn_from_its_image_or_not_at_all() {
    assert_eq!(
        path_of(with_image_path(None, || Some("c:\\p.exe".into()))).as_deref(),
        Some("c:\\p.exe")
    );
    assert_eq!(with_image_path(None, || None), None);
}

#[test]
fn an_aumid_whose_image_cannot_be_read_keeps_its_aumid() {
    let t = Target::from_aumid("a!b");
    assert_eq!(with_image_path(Some(t.clone()), || None), Some(t));
}
