//! Whether, and which, window animations the mirror plays.
//!
//! Two inputs:
//!
//! * [`AnimOptions`]: what the owner of the mirror asks for: on or off, which [`Kind`]s
//!   ([`KindSwitches`]: open, hide and close by default, the measured-but-not-yet-accepted
//!   minimise, restore, maximise and restore-down off), and how the ticks are paced.
//! * The person's two animation settings (`SPI_GETANIMATION`, "Animate windows when minimizing and
//!   maximizing", and `SPI_GETCLIENTAREAANIMATION`, "Animation effects"). They are read once when
//!   a tracker starts and again when the mirror window receives `WM_SETTINGCHANGE` for one of them
//!   ([`on_setting_change`]); never per frame, never written.
//!
//! Which of the two settings switches which DWM animation off is not measured, so the rule is the
//! cautious one: the animator plays animations only while **both** are on. With one off it plays
//! nothing, which leaves the mirror popping windows in and out; playing an animation DWM does not
//! play would be a visible error on the bar.

use std::{
    ffi::c_void,
    sync::atomic::{AtomicBool, AtomicU64, Ordering},
};

use windows::{
    core::BOOL,
    Win32::UI::WindowsAndMessaging::{
        SystemParametersInfoW, ANIMATIONINFO, SPI_GETANIMATION, SPI_GETCLIENTAREAANIMATION,
        SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS,
    },
};

use super::Kind;

/// `WM_SETTINGCHANGE` `wParam` of a change of `SPI_SETANIMATION`.
pub const SPI_SETANIMATION: usize = 0x0049;
/// `WM_SETTINGCHANGE` `wParam` of a change of `SPI_SETCLIENTAREAANIMATION`.
pub const SPI_SETCLIENTAREAANIMATION: usize = 0x1043;

/// The common lead of the poses, in compositor frames: the poses are evaluated this long after the
/// compositor's tick, plus the trim of each kind ([`Kind::lead_trim_frames`]). Calibrated with the
/// spike's `--test anim` (280 Hz uncapped, then the 60 fps cap on a 240 Hz monitor).
pub const DEFAULT_LEAD_FRAMES: f64 = 1.5;

/// How far ahead of the tick the poses are evaluated.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Lead {
    /// A constant in compositor frames (the product today; the spike's lead sweep, `--anim-lead F`).
    Fixed { frames: f64 },
    /// The landing latency measured on this mirror ([`super::latency::LatencyEstimate`]) plus `offset_ms`,
    /// the constant between the mirror frame's capture time and the curves' time base, fitted by the anim
    /// gate. `seed_frames` until the first burst has given an estimate. Implemented, not selected by
    /// default (LC4).
    Measured { offset_ms: f64, seed_frames: f64 },
}

/// The lead the product uses: the fixed one.
pub const DEFAULT_LEAD: Lead = Lead::Fixed {
    frames: DEFAULT_LEAD_FRAMES,
};

/// Which animation kinds play.
///
/// Every kind is on by default. Minimise, restore, maximise and restore-down miss their numeric
/// gate (LB2b-4, single-frame steps under the blur) but the owner approved them by eye
/// (2026-12-04); one switch each turns a kind off.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct KindSwitches {
    /// The first show of a framed window.
    pub open: bool,
    /// `SW_HIDE` of a window in the set.
    pub hide: bool,
    /// `DestroyWindow` of a window in the set.
    pub close: bool,
    /// A window shrinking into its taskbar button.
    pub minimize: bool,
    /// A window growing out of its taskbar button.
    pub restore: bool,
    /// A window morphing to its maximised rectangle.
    pub maximize: bool,
    /// A window morphing back from its maximised rectangle.
    pub restore_down: bool,
}

impl Default for KindSwitches {
    fn default() -> Self {
        Self {
            open: true,
            hide: true,
            close: true,
            minimize: true,
            restore: true,
            maximize: true,
            restore_down: true,
        }
    }
}

impl KindSwitches {
    /// Every kind on (the default).
    pub fn all() -> Self {
        Self::default()
    }

    /// Every kind off.
    pub fn none() -> Self {
        Self {
            open: false,
            hide: false,
            close: false,
            minimize: false,
            restore: false,
            maximize: false,
            restore_down: false,
        }
    }

    /// Whether `kind` plays.
    pub fn allows(&self, kind: Kind) -> bool {
        match kind {
            Kind::Open => self.open,
            Kind::Hide => self.hide,
            Kind::Close => self.close,
            Kind::Minimize => self.minimize,
            Kind::Restore => self.restore,
            Kind::Maximize => self.maximize,
            Kind::RestoreDown => self.restore_down,
        }
    }

    /// The same switches with `kind` set to `on`.
    pub fn with(mut self, kind: Kind, on: bool) -> Self {
        match kind {
            Kind::Open => self.open = on,
            Kind::Hide => self.hide = on,
            Kind::Close => self.close = on,
            Kind::Minimize => self.minimize = on,
            Kind::Restore => self.restore = on,
            Kind::Maximize => self.maximize = on,
            Kind::RestoreDown => self.restore_down = on,
        }
        self
    }

    /// Whether any of the maximise and restore-down morphs plays.
    pub fn morphs(&self) -> bool {
        self.maximize || self.restore_down
    }
}

/// What the owner of the mirror asks of the animator.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AnimOptions {
    /// Master switch. Off, nothing plays and no clock thread is started (the spike's negative
    /// control: its acceptance test must fail without the synthesis).
    pub enabled: bool,
    /// Which kinds play.
    pub kinds: KindSwitches,
    /// At most this many ticks per second: the glass's frame cap, since the bar never shows more
    /// and every tick makes DWM produce a mirror frame. 0: one tick per compositor frame.
    pub fps_cap: u32,
    /// How far ahead of the tick the poses are evaluated: an update made at a tick reaches the screen
    /// in a later frame.
    pub lead: Lead,
}

impl Default for AnimOptions {
    fn default() -> Self {
        Self {
            enabled: true,
            kinds: KindSwitches::default(),
            fps_cap: 60,
            lead: DEFAULT_LEAD,
        }
    }
}

impl AnimOptions {
    /// Whether anything plays now: the master switch and the user's two settings.
    pub fn active(&self) -> bool {
        self.enabled && os_allows()
    }

    /// Whether `kind` plays now.
    pub fn plays(&self, kind: Kind) -> bool {
        self.active() && self.kinds.allows(kind)
    }

    /// The lead in 100 ns units for a compositor frame of `frame_ms` and the current landing estimate
    /// (100 ns), if any. A fixed lead ignores the estimate.
    pub fn lead_100ns(&self, frame_ms: f64, landing: Option<i64>) -> i64 {
        let frames = |f: f64| (f * frame_ms * 10_000.0).round() as i64;
        match self.lead {
            Lead::Fixed { frames: f } => frames(f),
            Lead::Measured {
                offset_ms,
                seed_frames,
            } => match landing {
                Some(l) => l + (offset_ms * 10_000.0).round() as i64,
                None => frames(seed_frames),
            },
        }
    }
}

/// The compositor frame of a display with `refresh_hz` (0 counts as 1 Hz: no division by zero).
pub fn frame_ms(refresh_hz: u32) -> f64 {
    1000.0 / f64::from(refresh_hz.max(1))
}

/// The two animation switches of the user's settings, read (never written). `None`: the query
/// failed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AnimationSettings {
    /// `SPI_GETANIMATION.iMinAnimate`: "Animate windows when minimizing and maximizing".
    pub min_animate: Option<bool>,
    /// `SPI_GETCLIENTAREAANIMATION`: "Animation effects".
    pub client_area: Option<bool>,
}

impl AnimationSettings {
    /// Reads both settings now.
    pub fn read() -> Self {
        let mut info = ANIMATIONINFO {
            cbSize: std::mem::size_of::<ANIMATIONINFO>() as u32,
            iMinAnimate: 0,
        };
        // SAFETY: `info` is a live local with `cbSize` set; the call only writes through it.
        let min_animate = unsafe {
            SystemParametersInfoW(
                SPI_GETANIMATION,
                info.cbSize,
                Some(&mut info as *mut ANIMATIONINFO as *mut c_void),
                SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
            )
        }
        .ok()
        .map(|()| info.iMinAnimate != 0);
        let mut client = BOOL(0);
        // SAFETY: `client` is a live `BOOL`, which is what the query writes.
        let client_area = unsafe {
            SystemParametersInfoW(
                SPI_GETCLIENTAREAANIMATION,
                0,
                Some(&mut client as *mut BOOL as *mut c_void),
                SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
            )
        }
        .ok()
        .map(|()| client.as_bool());
        Self {
            min_animate,
            client_area,
        }
    }

    /// `iMinAnimate=1 clientArea=1`, or `?` for a value that could not be read.
    pub fn describe(&self) -> String {
        let text = |v: Option<bool>| v.map_or("?".to_string(), |b| u8::from(b).to_string());
        format!(
            "SPI_GETANIMATION.iMinAnimate={} SPI_GETCLIENTAREAANIMATION={}",
            text(self.min_animate),
            text(self.client_area)
        )
    }
}

/// The user's settings, as last read. One value per process: it mirrors an operating-system
/// setting, not state of one mirror.
static OS_ALLOWS: AtomicBool = AtomicBool::new(true);
static READS: AtomicU64 = AtomicU64::new(0);

/// The rule: both settings on (a setting that cannot be read counts as on: the Windows default).
pub fn decide(settings: AnimationSettings) -> bool {
    settings.min_animate != Some(false) && settings.client_area != Some(false)
}

/// Reads the settings now.
pub fn refresh() {
    OS_ALLOWS.store(decide(AnimationSettings::read()), Ordering::SeqCst);
    READS.fetch_add(1, Ordering::SeqCst);
}

/// A `WM_SETTINGCHANGE` arrived with `wparam`: re-reads for the two settings, ignores the rest (the
/// broadcast also carries theme and policy changes).
pub fn on_setting_change(wparam: usize) {
    if is_animation_setting(wparam) {
        refresh();
    }
}

/// Whether a WM_SETTINGCHANGE wParam names one of the two animation settings.
pub fn is_animation_setting(wparam: usize) -> bool {
    matches!(wparam, SPI_SETANIMATION | SPI_SETCLIENTAREAANIMATION)
}

/// Whether the user's settings allow animations, as last read.
pub fn os_allows() -> bool {
    OS_ALLOWS.load(Ordering::SeqCst)
}

/// How many times the settings were read (a test checks it does not grow per frame).
pub fn reads() -> u64 {
    READS.load(Ordering::SeqCst)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settings(min_animate: Option<bool>, client_area: Option<bool>) -> AnimationSettings {
        AnimationSettings {
            min_animate,
            client_area,
        }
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
        assert!(!is_animation_setting(0) && !is_animation_setting(0x0001));
        assert!(
            is_animation_setting(SPI_SETANIMATION)
                && is_animation_setting(SPI_SETCLIENTAREAANIMATION)
        );
        let before = reads();
        on_setting_change(SPI_SETANIMATION);
        assert!(reads() > before);
    }

    #[test]
    fn every_kind_plays_by_default_and_each_can_be_switched_off() {
        let kinds = KindSwitches::default();
        for k in [
            Kind::Open,
            Kind::Hide,
            Kind::Close,
            Kind::Minimize,
            Kind::Restore,
            Kind::Maximize,
            Kind::RestoreDown,
        ] {
            assert!(kinds.allows(k), "{k:?}");
            assert!(KindSwitches::all().allows(k), "{k:?}");
            assert!(!kinds.with(k, false).allows(k), "{k:?}");
            assert!(!KindSwitches::none().allows(k), "{k:?}");
        }
        assert!(kinds.morphs() && !KindSwitches::none().morphs());
        assert!(KindSwitches::none().with(Kind::Maximize, true).morphs());
        assert!(!KindSwitches::none().allows(Kind::Open));
    }

    #[test]
    fn the_master_switch_wins_over_the_kinds() {
        let off = AnimOptions {
            enabled: false,
            ..AnimOptions::default()
        };
        assert!(!off.active() && !off.plays(Kind::Open));
    }

    #[test]
    fn the_lead_is_in_compositor_frames() {
        let options = AnimOptions {
            lead: Lead::Fixed { frames: 1.0 },
            ..AnimOptions::default()
        };
        assert_eq!(options.lead_100ns(1000.0 / 280.0, None), 35_714);
        assert!((frame_ms(144) - 6.944).abs() < 1e-3);
        // A display that reports no refresh rate is not a division by zero.
        assert!(frame_ms(0).is_finite());
    }

    #[test]
    fn the_product_lead_is_the_fixed_constant_and_ignores_an_estimate() {
        let options = AnimOptions::default();
        assert_eq!(
            options.lead,
            Lead::Fixed {
                frames: DEFAULT_LEAD_FRAMES
            }
        );
        assert_eq!(DEFAULT_LEAD_FRAMES, 1.5);
        let frame = 1000.0 / 240.0;
        let fixed = options.lead_100ns(frame, None);
        assert_eq!(fixed, 62_500);
        assert_eq!(options.lead_100ns(frame, Some(123_456)), fixed);
        // A refresh rate of 0 counts as 1 Hz through `frame_ms`: finite, no division by zero.
        assert!(options.lead_100ns(frame_ms(0), None) > 0);
    }

    #[test]
    fn a_measured_lead_is_the_seed_until_an_estimate_exists_and_then_the_estimate_plus_the_offset()
    {
        let options = AnimOptions {
            lead: Lead::Measured {
                offset_ms: -9.0,
                seed_frames: -1.0,
            },
            ..AnimOptions::default()
        };
        let frame = 4.0;
        assert_eq!(options.lead_100ns(frame, None), -40_000);
        // 12 ms estimated landing, minus 9 ms of offset.
        assert_eq!(options.lead_100ns(frame, Some(120_000)), 30_000);
        assert!(
            options.lead_100ns(frame_ms(0), None) < 0,
            "a zero refresh rate is the 1 Hz frame, not a division by zero"
        );
    }
}
