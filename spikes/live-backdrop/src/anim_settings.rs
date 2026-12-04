//! LB2b-3: whether the animator plays DWM's window animations at all.
//!
//! The person's two animation settings (`SPI_GETANIMATION`, "Animate windows when minimizing and
//! maximizing", and `SPI_GETCLIENTAREAANIMATION`, "Animation effects") are read once at start and
//! again when a window of ours receives `WM_SETTINGCHANGE` for one of them (the mirror window's
//! window procedure forwards it here); they are never read per frame and never written.
//!
//! Which of the two switches which DWM animation off is not measured (the README's "settings matrix" is
//! open), so the rule is the cautious one: the animator plays the animations only while **both** are
//! on. With one off it plays nothing, which leaves the mirror at its LB2b-1 behaviour (windows pop in
//! and out); playing an animation DWM does not play would be a visible error on the bar.
//!
//! `LB_ANIM=0` switches the animator off whatever the settings say: the negative control of
//! `--test anim` (the acceptance test must fail without the synthesis).

use std::sync::{
    atomic::{AtomicBool, AtomicU64, Ordering},
    OnceLock,
};

use crate::sys::win::AnimationSettings;

/// `WM_SETTINGCHANGE` `wParam` of a change of the two settings.
pub const SPI_SETANIMATION: usize = 0x0049;
pub const SPI_SETCLIENTAREAANIMATION: usize = 0x1043;

static ENABLED: AtomicBool = AtomicBool::new(true);
static READS: AtomicU64 = AtomicU64::new(0);

/// The rule: both settings on (a setting that cannot be read counts as on: the Windows default).
pub fn decide(settings: AnimationSettings) -> bool {
    settings.min_animate != Some(false) && settings.client_area != Some(false)
}

/// Reads the settings now.
pub fn refresh() {
    ENABLED.store(decide(AnimationSettings::read()), Ordering::SeqCst);
    READS.fetch_add(1, Ordering::SeqCst);
}

/// A `WM_SETTINGCHANGE` arrived with `wparam`: re-reads for the two settings, ignores the rest (the
/// broadcast also carries theme and policy changes).
pub fn on_setting_change(wparam: usize) {
    if matches!(wparam, SPI_SETANIMATION | SPI_SETCLIENTAREAANIMATION) {
        refresh();
    }
}

/// `LB_ANIM=0`, read once.
fn forced_off() -> bool {
    static OFF: OnceLock<bool> = OnceLock::new();
    *OFF.get_or_init(|| std::env::var("LB_ANIM").is_ok_and(|v| v == "0"))
}

/// Whether the animator plays animations now.
pub fn enabled() -> bool {
    !forced_off() && ENABLED.load(Ordering::SeqCst)
}

/// How many times the settings were read (the test checks it does not grow per frame).
pub fn reads() -> u64 {
    READS.load(Ordering::SeqCst)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settings(min_animate: Option<bool>, client_area: Option<bool>) -> AnimationSettings {
        AnimationSettings { min_animate, client_area }
    }

    #[test]
    fn animations_play_only_while_both_settings_are_on() {
        assert!(decide(settings(Some(true), Some(true))));
        assert!(!decide(settings(Some(false), Some(true))));
        assert!(!decide(settings(Some(true), Some(false))));
        assert!(!decide(settings(Some(false), Some(false))));
        // A setting that cannot be read is the Windows default: on.
        assert!(decide(settings(None, None)));
        assert!(decide(settings(Some(true), None)));
        assert!(!decide(settings(None, Some(false))));
    }

    #[test]
    fn only_the_two_settings_make_a_read() {
        let before = reads();
        on_setting_change(0);
        on_setting_change(0x0001);
        assert_eq!(reads(), before);
        on_setting_change(SPI_SETANIMATION);
        on_setting_change(SPI_SETCLIENTAREAANIMATION);
        assert_eq!(reads(), before + 2);
    }
}
