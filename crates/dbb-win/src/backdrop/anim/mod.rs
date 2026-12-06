//! The window animations of DWM, played on the thumbnails of the mirror.
//!
//! DWM draws a thumbnail of a window without the window's open, hide, close, minimise, restore,
//! maximise and restore-down animations, so the tracker ([`super::tracker`]) plays them itself: for
//! every window with a running animation it asks [`Animator::pose_of`] for the pose (scale about a
//! point, opacity, or a morphing rectangle) at the time of the next compositor frame and lays the
//! thumbnail out with the answer. Nothing in this file calls Windows.
//!
//! * [`Animation`]: one window, one [`Kind`], the time of the Win32 call that started it, the
//!   window rectangle at that time, the DPI scale.
//! * The scale is about [`Animation::anchor`]: the centre of the window rectangle plus the measured
//!   offset of [`curves`], scaled by `dpi / 96`.
//! * [`Animator`]: the running animations. A window is animated while it has an entry; an entry that
//!   is over is handed back by [`Animator::expire`].
//!
//! Pieces: [`curves`] and `measured` (the data), [`pose`] (the integer layout of a pose), [`clock`]
//! (the thread that ticks once per compositor frame, only while an animation runs), [`settings`]
//! (which kinds play, and the user's two animation settings), [`eligibility`] (which windows DWM
//! animates at all), [`probe`] and [`latency`] (how long an update takes to show up in the mirror's
//! own capture, measured per animation burst; the lead can follow it, see `settings::Lead`).

pub mod clock;
pub mod curves;
pub mod eligibility;
pub mod latency;
mod measured;
mod pose;
pub mod probe;
pub mod settings;

pub use pose::Pose;

use super::geometry::Rect;
use curves::{curves_for, Anchor, Event, EventCurves};
/// The events this animator plays: open, hide, close (LB2b-3), minimise, restore, maximise and
/// restore-down (LB2b-4). Snap needs the keyboard to be measured and is not played.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// The first show of a window: fades in and grows to its size.
    Open,
    /// `SW_HIDE`: fades out and shrinks a little; DWM keeps the window's thumbnail drawn.
    Hide,
    /// `DestroyWindow`: the same as `Hide`; DWM blanks the thumbnail 174 ms after the call.
    Close,
    /// `EVENT_SYSTEM_MINIMIZESTART`: shrinks about the taskbar button and vanishes in one frame; DWM keeps
    /// the thumbnail drawn.
    Minimize,
    /// `EVENT_SYSTEM_MINIMIZEEND`: grows from the taskbar button, no fade.
    Restore,
    /// The window became zoomed: its rectangle morphs from the old one to the maximised one.
    Maximize,
    /// The window stopped being zoomed: the morph backwards.
    RestoreDown,
}

impl Kind {
    pub fn event(self) -> Event {
        match self {
            Kind::Open => Event::Open,
            Kind::Hide => Event::Hide,
            Kind::Close => Event::Close,
            Kind::Minimize => Event::Minimize,
            Kind::Restore => Event::Restore,
            Kind::Maximize => Event::Maximize,
            Kind::RestoreDown => Event::RestoreDown,
        }
    }

    /// The window leaves: its thumbnail has to stay in the list, at its old place in the z-order, until
    /// the animation is over (a minimised window is not in the window list either).
    pub fn is_exit(self) -> bool {
        matches!(self, Kind::Hide | Kind::Close | Kind::Minimize)
    }

    /// How many compositor frames this kind's poses are evaluated ahead of the common lead
    /// (`thumb_tracker::DEFAULT_LEAD_FRAMES`), calibrated by `--test anim --anim-events open,hide,close`:
    /// the frame in which an update shows depends on the pipeline, and the curves of the three kinds were
    /// fitted from frames whose timestamps do not all sit at the same place in it. With the common lead
    /// of 1.5 frames the paired offsets of `anim_compare` (which state of the screen a mirror frame is
    /// closest to: one frame earlier, the same, one frame later) balance for an open at 1.5 frames, for a
    /// hide at 1.4 and for a close at 1.25. The calibration is the shipped one: the 60 fps cap, a 240 Hz
    /// monitor (frame 4.17 ms); the earlier one (280 Hz, uncapped) gave 2.25, 1.75 and 1.25. Whether the
    /// differences are frames or milliseconds is not known.
    pub fn lead_trim_frames(self) -> f64 {
        match self {
            Kind::Open => 0.0,
            Kind::Hide => -0.1,
            Kind::Close => -0.25,
            // Found from the boxes of the mirror and the screen (spike README, "LB2b-4 results").
            Kind::Minimize => 0.5,
            Kind::Restore => 0.6,
            Kind::Maximize | Kind::RestoreDown => 0.0,
        }
    }
}

/// One running animation of one window.
#[derive(Clone, Debug, PartialEq)]
pub struct Animation {
    /// The window (HWND as an integer).
    pub hwnd: isize,
    /// Which animation.
    pub kind: Kind,
    /// When the Win32 call that started it was made (`win::qpc_100ns` units): the hook's time minus
    /// the measured delay from the call to the event. Later than now is allowed (a clock that is a
    /// little ahead); the animation then holds its first pose.
    pub t0: i64,
    /// `GetWindowRect` of the window when the animation started (the rectangle of a destroyed window
    /// cannot be asked any more).
    pub rect: Rect,
    /// `dpi / 96` of the window.
    pub dpi_scale: f32,
    /// The windows that were below this one in the z-order when it left, the nearest first (an exit
    /// animation keeps its slot directly above the first of them that is in the thumbnail list, or at
    /// the bottom when none is). Empty for a window that arrives.
    pub under: Vec<isize>,
    /// Maximise and restore-down: the window's visible frame before the change (`rect` is the window rectangle
    /// after it, `visible` its visible frame).
    pub from: Option<Rect>,
    /// Maximise and restore-down: the window's visible frame after the change.
    pub visible: Option<Rect>,
    /// Minimise and restore: the point the window shrinks to and grows from (the taskbar button),
    /// virtual-desktop pixels. `None`: the centre of `rect`.
    pub button: Option<(f32, f32)>,
}

impl Animation {
    /// The measured curves of this animation's event.
    pub fn curves(&self) -> &'static EventCurves {
        curves_for(self.kind.event())
    }

    /// Milliseconds since the call at time `now`.
    pub fn elapsed_ms(&self, now: i64) -> f32 {
        (now - self.t0) as f32 / 10_000.0
    }

    /// The point the scale is about: the centre of the window rectangle plus the measured offset
    /// (96 DPI pixels, scaled with the window's DPI).
    pub fn anchor(&self) -> (f32, f32) {
        let centre = (
            (self.rect.left + self.rect.right) as f32 / 2.0,
            (self.rect.top + self.rect.bottom) as f32 / 2.0,
        );
        match self.curves().anchor {
            Anchor::WindowCentre { dx, dy } => (
                centre.0 + dx * self.dpi_scale,
                centre.1 + dy * self.dpi_scale,
            ),
            Anchor::TaskbarButton => self.button.unwrap_or(centre),
            Anchor::None => centre,
        }
    }

    /// The pose at time `now`.
    pub fn pose_at(&self, now: i64) -> Pose {
        let t = self.elapsed_ms(now);
        let curves = self.curves();
        // A window that shows in one frame some time after the call: nothing before.
        let hidden = curves.appears_ms.is_some_and(|a| t < a);
        let to = self.visible.unwrap_or(self.rect);
        let frame = curves.morph_progress(t).map(|p| {
            let from = self.from.unwrap_or(to);
            let edge = |a: i32, b: i32| a as f32 + (b - a) as f32 * p;
            [
                edge(from.left, to.left),
                edge(from.top, to.top),
                edge(from.right, to.right),
                edge(from.bottom, to.bottom),
            ]
        });
        let crop = [
            (to.left - self.rect.left).max(0),
            (to.top - self.rect.top).max(0),
            (self.rect.right - to.right).max(0),
            (self.rect.bottom - to.bottom).max(0),
        ];
        Pose {
            scale: curves.scale.map_or(1.0, |c| c.value_at(t)),
            anchor: self.anchor(),
            opacity: if hidden {
                0.0
            } else {
                curves.opacity.map_or(1.0, |c| c.value_at(t))
            },
            frame,
            crop: if frame.is_some() { crop } else { [0; 4] },
        }
    }

    /// Milliseconds after the call at which the animation is over: the latest of its fade, its scale and
    /// its morph for a window that arrives; the end of the fade for one that leaves (a window at opacity 0
    /// is gone, whatever its scale still does), the frame it vanishes in for a minimised one.
    pub fn end_ms(&self) -> f32 {
        let c = self.curves();
        let fade = c.opacity.map_or(0.0, |o| o.end_ms());
        let scale = c.scale.map_or(0.0, |s| s.end_ms());
        let morph = c.morph_end_ms().unwrap_or(0.0);
        if self.kind.is_exit() {
            c.vanishes_ms.unwrap_or(fade)
        } else {
            fade.max(scale).max(morph)
        }
    }

    /// Whether the animation is over at time `now`.
    pub fn is_over(&self, now: i64) -> bool {
        self.elapsed_ms(now) >= self.end_ms()
    }
}

/// The running animations, at most one per window.
#[derive(Debug, Default)]
pub struct Animator {
    running: Vec<Animation>,
    /// One compositor frame in 100 ns units; the per-kind lead trim (`Kind::lead_trim_frames`) is applied
    /// to the evaluation time in frames of this length (0: no trim).
    frame_100ns: i64,
}

impl Animator {
    /// An animator for a display whose compositor frame is `frame_ms` long.
    pub fn new(frame_ms: f64) -> Self {
        Self {
            running: Vec::new(),
            frame_100ns: (frame_ms * 10_000.0).round() as i64,
        }
    }

    /// The evaluation time for animation `a` when the update shows at `at`: the kind's trim added.
    fn shifted(&self, a: &Animation, at: i64) -> i64 {
        at + (a.kind.lead_trim_frames() * self.frame_100ns as f64).round() as i64
    }

    /// Starts `animation`, replacing one the window already has.
    pub fn start(&mut self, animation: Animation) {
        self.running.retain(|a| a.hwnd != animation.hwnd);
        self.running.push(animation);
    }

    /// Whether no animation runs.
    /// Whether no animation runs.
    pub fn is_empty(&self) -> bool {
        self.running.is_empty()
    }

    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.running.len()
    }

    /// The running animation of hwnd.
    /// The running animation of hwnd.
    pub fn get(&self, hwnd: isize) -> Option<&Animation> {
        self.running.iter().find(|a| a.hwnd == hwnd)
    }

    /// Whether hwnd has a running exit animation.
    /// Whether hwnd has a running exit animation.
    pub fn is_exiting(&self, hwnd: isize) -> bool {
        self.get(hwnd).is_some_and(|a| a.kind.is_exit())
    }

    /// Every running exit animation.
    /// Every running exit animation.
    pub fn exiting(&self) -> impl Iterator<Item = &Animation> {
        self.running.iter().filter(|a| a.kind.is_exit())
    }

    /// The pose of `hwnd` for an update that shows at `at`, `None` when it has no running animation.
    pub fn pose_of(&self, hwnd: isize, at: i64) -> Option<Pose> {
        self.get(hwnd).map(|a| a.pose_at(self.shifted(a, at)))
    }

    /// Makes the running animation of `hwnd` one of another kind, keeping its start (`DestroyWindow` hides
    /// the window first: the animation started by that `Hide` is the close; the two curves are nearly
    /// the same, the close one is the one measured for `DestroyWindow`). False when it has none.
    pub fn retarget(&mut self, hwnd: isize, kind: Kind) -> bool {
        match self.running.iter_mut().find(|a| a.hwnd == hwnd) {
            Some(a) => {
                a.kind = kind;
                true
            }
            None => false,
        }
    }

    /// Moves the start of the animation of `hwnd` (a later event is the time its curves count from).
    pub fn retime(&mut self, hwnd: isize, t0: i64) {
        if let Some(a) = self.running.iter_mut().find(|a| a.hwnd == hwnd) {
            a.t0 = t0;
        }
    }

    /// Stops the animation of `hwnd` (its window came back, or its thumbnail is gone).
    pub fn cancel(&mut self, hwnd: isize) -> Option<Animation> {
        let i = self.running.iter().position(|a| a.hwnd == hwnd)?;
        Some(self.running.remove(i))
    }

    /// Removes and returns the animations that are over for an update that shows at `at`.
    pub fn expire(&mut self, at: i64) -> Vec<Animation> {
        // No allocation on a tick where nothing ends (`Vec::new` allocates on the first push); the order
        // of the others is kept (`merge_exiting` relies on it).
        let mut over = Vec::new();
        let mut i = 0;
        while i < self.running.len() {
            if self.running[i].is_over(self.shifted(&self.running[i], at)) {
                over.push(self.running.remove(i));
            } else {
                i += 1;
            }
        }
        over
    }

    /// Stops every animation.
    /// Stops every animation.
    pub fn clear(&mut self) {
        self.running.clear();
    }
}

#[cfg(test)]
mod tests;
