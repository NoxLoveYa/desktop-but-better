use super::*;

#[test]
fn modifiers_map_to_flags_and_never_repeat() {
    assert_eq!(Modifiers::default().flags(), MOD_NOREPEAT);
    let all = Modifiers {
        ctrl: true,
        alt: true,
        shift: true,
        win: true,
    };
    assert_eq!(
        all.flags(),
        MOD_NOREPEAT | MOD_CONTROL | MOD_ALT | MOD_SHIFT | MOD_WIN
    );
    let ctrl_alt = Modifiers {
        ctrl: true,
        alt: true,
        ..Default::default()
    };
    assert_eq!(ctrl_alt.flags(), MOD_NOREPEAT | MOD_CONTROL | MOD_ALT);
}
