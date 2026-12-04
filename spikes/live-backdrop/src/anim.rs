//! LB2b-3: the animator. The pure part: which pose (scale about a point, opacity) the thumbnail of a
//! window has at a given time of one of DWM's animations, from the curves stored in `anim_curves`.
//!
//! DWM draws a thumbnail of a window without its open, hide and close animation, so the thumbnail
//! tracker (`mirror_thumbs.rs`) plays the animation itself: it asks [`Animator::pose_of`] for every
//! window with a running animation at the time of the next compositor frame and lays the thumbnail
//! out with the answer (`ThumbSet::update_poses`). Nothing here calls Windows.
//!
//! * [`Animation`]: one window, one kind ([`Kind`]), the time of the Win32 call that started it
//!   (`t0`, the clock of `win::qpc_100ns`), the window rectangle at that time, the DPI scale.
//! * The scale is about the point [`Animation::anchor`]: the centre of the window rectangle plus the
//!   measured offset of `anim_curves`, scaled by `dpi / 96`.
//! * [`Animator`]: the running animations. A window is animated while it has an entry; an entry that
//!   is over is handed back by [`Animator::expire`].

use crate::{
    anim_curves::{curves_for, Anchor, Event, EventCurves},
    shadow_margin::Margin,
    windows_set::Rect,
};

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
            // LB2b-4: found from the boxes of the mirror and the screen (README, "LB2b-4 results").
            Kind::Minimize => 0.5,
            Kind::Restore => 0.6,
            Kind::Maximize | Kind::RestoreDown => 0.0,
        }
    }
}

/// How a thumbnail is drawn during an animation: the grown window rectangle is scaled by `scale` about
/// `anchor` (virtual-desktop pixels) and drawn at `opacity` (0 to 1). A morph (maximise, restore-down)
/// has a `frame` instead: the window's rectangle now, the thumbnail's content stretched into it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pose {
    pub scale: f32,
    pub anchor: (f32, f32),
    pub opacity: f32,
    /// `[left, top, right, bottom]` of the window's rectangle (virtual-desktop pixels, fractional). When
    /// set, `scale` and `anchor` are unused, and the window is laid out without its shadow (DWM shows none
    /// during the morph: a maximised window has none, and a restored one gets it back at the end).
    pub frame: Option<[f32; 4]>,
    /// With `frame`: how far the visible frame of the window lies inside its rectangle, `[left, top, right,
    /// bottom]` pixels (the invisible resize border: 7 px left, right and bottom of a normal window, 8 px
    /// all round of a maximised one). `frame` is the visible frame, so the source is the visible frame too:
    /// stretching the border along with the window would make it 30 px thick.
    pub crop: [i32; 4],
}

#[cfg(test)]
impl Pose {
    /// A pose that scales about a point.
    pub fn scaled(scale: f32, anchor: (f32, f32), opacity: f32) -> Self {
        Self { scale, anchor, opacity, frame: None, crop: [0; 4] }
    }
}

/// How far the source span of a thumbnail may move from the nominal one (the window grown by the shadow
/// margin) at its start, and change in length, in pixels: the shadow margin has headroom over the
/// shadow's reach (48 / 40 / 48 / 88 against 38 / 30 / 38 / 72). The far end moves by both, up to twice
/// this: at the bottom (headroom 16) that cuts 4 px of shadow under 1 level. A clamp of the far end
/// to one slack costs the fit more than that (worst edge error 0.30 px against 0.2).
const SOURCE_SLACK: i32 = 10;

/// One axis of a thumbnail's layout: the integers `(s0, s1, lo, hi)` (source span in window coordinates,
/// destination span on the screen) that put the window's two edges, at source offsets `0` and `len`,
/// closest to where the exact scale puts them: `exact(p) = origin + scale x p`.
///
/// DWM draws a thumbnail by mapping the source span onto the destination span, both whole pixels, so
/// `p` lands at `lo + (p - s0) x (hi - lo) / (s1 - s0)`. Rounding the destination of the nominal span
/// leaves the window up to half a pixel off, and since the real window is drawn with sub-pixel
/// edges (soft, anti-aliased) a pixel-snapped copy of a high-contrast edge differs from it by that much.
/// Two steps get closer. (1) The scale `(hi - lo) / (s1 - s0)`: of the span lengths within
/// `SOURCE_SLACK` of the nominal one, the pair that gives the ratio nearest `scale`. (2) The position:
/// moving the source start by one pixel moves the window by `scale` of a pixel against the whole-pixel
/// destination, so over `2 x SOURCE_SLACK + 1` source starts the window's left edge takes fractional
/// positions `1 - scale` apart (all of them, from 96 % of the size down); the start (and its
/// destination) with the smallest error at both edges wins, ties to the one nearest the nominal.
fn fit_axis(origin: f32, scale: f32, len: i32, nominal: (i32, i32)) -> (i32, i32, i32, i32) {
    let exact = |p: f32| origin + scale * p;
    let want = [exact(0.0), exact(len as f32)];
    // 1. The lengths.
    let nominal_len = nominal.1 - nominal.0;
    let mut lengths = (nominal_len, (scale * nominal_len as f32).round() as i32, f32::INFINITY);
    // The source always holds the whole window (`0..len`): with no margin (a morph) a source that stops
    // short cuts the window off, scaled up by the whole scale.
    for n in (nominal_len - SOURCE_SLACK).max(len).max(2)..=nominal_len + SOURCE_SLACK {
        for m in ((scale * n as f32).round() as i32 - 1).max(1)..=(scale * n as f32).round() as i32 + 1 {
            let off = (m as f32 / n as f32 - scale).abs();
            // Less ratio error wins; the same only with a length nearer the nominal.
            if off < lengths.2 - 1e-7
                || (off < lengths.2 + 1e-7 && (n - nominal_len).abs() < (lengths.0 - nominal_len).abs())
            {
                lengths = (n, m, off);
            }
        }
    }
    let (n, m) = (lengths.0, lengths.1);
    // 2. The position.
    let mut best = (nominal.0, nominal.0 + n, 0, 0, f32::INFINITY);
    for s0 in nominal.0 - SOURCE_SLACK..=(nominal.0 + SOURCE_SLACK).min(0) {
        if s0 + n < len {
            continue;
        }
        let lo0 = exact(s0 as f32).round() as i32;
        for lo in lo0 - 1..=lo0 + 1 {
            let got = |p: f32| lo as f32 + (p - s0 as f32) * m as f32 / n as f32;
            let err = (got(0.0) - want[0]).powi(2) + (got(len as f32) - want[1]).powi(2);
            let nearer = (s0 - nominal.0).abs() < (best.0 - nominal.0).abs();
            if err < best.4 - 1e-6 || (err < best.4 + 1e-6 && nearer) {
                best = (s0, s0 + n, lo, lo + m, err);
            }
        }
    }
    (best.0, best.1, best.2, best.3)
}

impl Pose {
    /// The rectangle `r` scaled about the anchor, each edge rounded to a pixel (what the layout does
    /// without `fit`: the test's comparison).
    #[cfg(test)]
    pub fn rect(&self, r: Rect) -> Rect {
        let edge = |v: i32, a: f32| (a + self.scale * (v as f32 - a)).round() as i32;
        Rect {
            left: edge(r.left, self.anchor.0),
            top: edge(r.top, self.anchor.1),
            right: edge(r.right, self.anchor.0),
            bottom: edge(r.bottom, self.anchor.1),
        }
    }

    /// `(source, destination)` of the thumbnail of `window` drawn with this pose: the source in window
    /// coordinates (about the window grown by `margin`, each end moved by up to `SOURCE_SLACK` pixels),
    /// the destination on the screen, both whole pixels, chosen so that the window's own edges land as close
    /// as possible to where the exact scale puts them (`fit_axis`).
    pub fn fit(&self, window: Rect, margin: Margin) -> (Rect, Rect) {
        // A morph has its own rectangle (two scales) and no shadow; a scale is about the anchor.
        // A morph has its own rectangle (two scales), no shadow and the visible frame as its source; a scale
        // is about the anchor.
        let (margin, crop, ox, oy, sx, sy, w, h) = match self.frame {
            Some([l, t, r, b]) => {
                let [cl, ct, cr, cb] = self.crop;
                let (w, h) = ((window.width() - cl - cr).max(1), (window.height() - ct - cb).max(1));
                (Margin::ZERO, self.crop, l, t, (r - l) / w as f32, (b - t) / h as f32, w, h)
            }
            None => (
                margin,
                [0; 4],
                self.anchor.0 + self.scale * (window.left as f32 - self.anchor.0),
                self.anchor.1 + self.scale * (window.top as f32 - self.anchor.1),
                self.scale,
                self.scale,
                window.width(),
                window.height(),
            ),
        };
        let (s0x, s1x, left, right) = fit_axis(ox, sx, w, (-margin.left, w + margin.right));
        let (s0y, s1y, top, bottom) = fit_axis(oy, sy, h, (-margin.top, h + margin.bottom));
        (
            Rect { left: s0x + crop[0], top: s0y + crop[1], right: s1x + crop[0], bottom: s1y + crop[1] },
            Rect { left, top, right, bottom },
        )
    }
}

/// One running animation of one window.
#[derive(Clone, Debug, PartialEq)]
pub struct Animation {
    pub hwnd: isize,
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
    pub visible: Option<Rect>,
    /// Minimise and restore: the point the window shrinks to and grows from (the taskbar button),
    /// virtual-desktop pixels. `None`: the centre of `rect`.
    pub button: Option<(f32, f32)>,
}

impl Animation {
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
            Anchor::WindowCentre { dx, dy } => {
                (centre.0 + dx * self.dpi_scale, centre.1 + dy * self.dpi_scale)
            }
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
            [edge(from.left, to.left), edge(from.top, to.top), edge(from.right, to.right), edge(from.bottom, to.bottom)]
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
            opacity: if hidden { 0.0 } else { curves.opacity.map_or(1.0, |c| c.value_at(t)) },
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

    pub fn is_empty(&self) -> bool {
        self.running.is_empty()
    }

    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.running.len()
    }

    pub fn get(&self, hwnd: isize) -> Option<&Animation> {
        self.running.iter().find(|a| a.hwnd == hwnd)
    }

    pub fn is_exiting(&self, hwnd: isize) -> bool {
        self.get(hwnd).is_some_and(|a| a.kind.is_exit())
    }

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

    pub fn clear(&mut self) {
        self.running.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MS: i64 = 10_000;

    fn window() -> Rect {
        Rect { left: 632, top: 268, right: 1128, bottom: 628 }
    }

    fn animation(kind: Kind) -> Animation {
        Animation {
            hwnd: 7,
            kind,
            t0: 1_000 * MS,
            rect: window(),
            dpi_scale: 1.0,
            under: Vec::new(),
            from: None,
            visible: None,
            button: None,
        }
    }

    #[test]
    fn open_starts_small_and_transparent_and_ends_as_the_plain_window() {
        let a = animation(Kind::Open);
        let start = a.pose_at(a.t0);
        assert!((start.scale - 0.815).abs() < 1e-3 && start.opacity == 0.0);
        // The fade is over long before the scale (84 ms against 234 ms).
        let mid = a.pose_at(a.t0 + 100 * MS);
        assert!(mid.opacity > 0.99 && mid.scale < 0.99, "{mid:?}");
        let end = a.pose_at(a.t0 + 300 * MS);
        assert_eq!((end.scale, end.opacity), (1.0, 1.0));
        assert!(!a.is_over(a.t0 + 233 * MS) && a.is_over(a.t0 + 235 * MS));
    }

    #[test]
    fn hide_and_close_fade_out_and_shrink_to_95_percent() {
        for kind in [Kind::Hide, Kind::Close] {
            let a = animation(kind);
            let start = a.pose_at(a.t0);
            assert_eq!((start.scale, start.opacity), (1.0, 1.0));
            let end = a.pose_at(a.t0 + 200 * MS);
            assert_eq!(end.opacity, 0.0);
            assert!((end.scale - 0.95).abs() < 1e-3);
            // The animation is over when the fade is (opacity 0 is a window that is gone), at
            // 148.5 ms, not at the end of a scale that has finished by 92 ms.
            assert!(a.end_ms() > 140.0 && a.end_ms() < 150.0, "{}", a.end_ms());
            assert!(a.kind.is_exit());
        }
        assert!(!Kind::Open.is_exit());
    }

    #[test]
    fn a_late_start_joins_the_animation_part_way_through() {
        let a = animation(Kind::Open);
        let late = Animation { t0: a.t0 - 40 * MS, ..a.clone() };
        // 40 ms in: the same pose a window that started on time has 40 ms after its call.
        assert_eq!(late.pose_at(a.t0), a.pose_at(a.t0 + 40 * MS));
        // A call time in the future (clock ahead) holds the first pose.
        let early = Animation { t0: a.t0 + 5 * MS, ..a.clone() };
        assert_eq!(early.pose_at(a.t0), early.pose_at(early.t0));
    }

    #[test]
    fn the_scale_is_about_a_point_that_stays_where_it_is() {
        let a = animation(Kind::Open);
        let anchor = a.anchor();
        // The window centre (880, 448) plus the measured offset (-63.8, -32.0).
        assert!((anchor.0 - 816.2).abs() < 1e-3 && (anchor.1 - 416.0).abs() < 1e-3, "{anchor:?}");
        let pose = Pose::scaled(0.8, anchor, 1.0);
        let r = pose.rect(window());
        // The anchor is the fixed point: a rectangle whose corner is the anchor keeps that corner.
        let corner = Rect { left: 816, top: 416, right: 900, bottom: 500 };
        let scaled = pose.rect(corner);
        assert_eq!((scaled.left, scaled.top), (816, 416));
        assert_eq!(scaled.width(), 67); // 84 * 0.8 = 67.2
        // The window shrinks to 0.8 of its size, towards the up-left anchor.
        assert!((r.width() - 397).abs() <= 1 && (r.height() - 288).abs() <= 1, "{r:?}");
        assert!(r.left > window().left && r.top > window().top);
    }

    #[test]
    fn the_anchor_offset_scales_with_the_dpi() {
        let a = animation(Kind::Close);
        let at_150 = Animation { dpi_scale: 1.5, ..a.clone() };
        let (x1, y1) = a.anchor();
        let (x2, y2) = at_150.anchor();
        let centre = (880.0, 448.0);
        assert!(((x2 - centre.0) / (x1 - centre.0) - 1.5).abs() < 1e-4);
        assert!(((y2 - centre.1) / (y1 - centre.1) - 1.5).abs() < 1e-4);
    }

    /// Where the window's edges land (`[left, right, top, bottom]`, screen pixels) when a thumbnail with
    /// this `(source, destination)` is drawn: the mapping DWM applies, source span onto destination span.
    fn landed(window: Rect, source: Rect, dest: Rect) -> [f32; 4] {
        let at = |p: i32, s: (i32, i32), d: (i32, i32)| d.0 as f32 + (p - s.0) as f32 * (d.1 - d.0) as f32 / (s.1 - s.0) as f32;
        let (sx, dx) = ((source.left, source.right), (dest.left, dest.right));
        let (sy, dy) = ((source.top, source.bottom), (dest.top, dest.bottom));
        [
            at(0, sx, dx),
            at(window.width(), sx, dx),
            at(0, sy, dy),
            at(window.height(), sy, dy),
        ]
    }

    #[test]
    fn the_fitted_layout_puts_the_window_edges_within_a_fraction_of_a_pixel() {
        let margin = Margin { left: 48, top: 40, right: 48, bottom: 88 };
        let win = window();
        let grown = margin.grow(win);
        let (mut fit_total, mut naive_total, mut fit_worst) = (0.0f32, 0.0f32, 0.0f32);
        let (mut fit_worst_below, mut count) = (0.0f32, 0.0);
        for i in 0..400 {
            let scale = 0.8 + 0.0005 * i as f32;
            let pose = Pose::scaled(scale, (816.2 + 0.01 * i as f32, 416.0 - 0.013 * i as f32), 1.0);
            let exact = |v: i32, a: f32| a + scale * (v as f32 - a);
            let want = [
                exact(win.left, pose.anchor.0),
                exact(win.right, pose.anchor.0),
                exact(win.top, pose.anchor.1),
                exact(win.bottom, pose.anchor.1),
            ];
            let (source, dest) = pose.fit(win, margin);
            // The source stays about the window grown by the margin (the shadow is still all in it).
            assert!((source.left + margin.left).abs() <= SOURCE_SLACK && (source.top + margin.top).abs() <= SOURCE_SLACK);
            // The far end moves with the start and with the length: twice the slack at most. Inwards, that
            // leaves the margin 4 px short of the bottom shadow's reach (88 - 20 = 68 against 72 px, where
            // the shadow is under 1 level); the left, top and right margins keep theirs.
            assert!((source.right - (win.width() + margin.right)).abs() <= 2 * SOURCE_SLACK);
            assert!((source.bottom - (win.height() + margin.bottom)).abs() <= 2 * SOURCE_SLACK);
            let fit = landed(win, source, dest);
            // The same window with the nominal source and the destination rounded, for comparison.
            let naive = landed(
                win,
                Rect { left: -margin.left, top: -margin.top, right: win.width() + margin.right, bottom: win.height() + margin.bottom },
                pose.rect(grown),
            );
            for k in 0..4 {
                fit_total += (fit[k] - want[k]).abs();
                naive_total += (naive[k] - want[k]).abs();
                fit_worst = fit_worst.max((fit[k] - want[k]).abs());
                if scale <= 0.97 {
                    fit_worst_below = fit_worst_below.max((fit[k] - want[k]).abs());
                }
                count += 1.0;
            }
        }
        // Below 97 % (where the sources can be moved by a fraction of a pixel per pixel moved) the edges land
        // within 0.2 px; closer to 100 % the steps are too coarse to help, and half a pixel is the bound.
        assert!(fit_worst_below <= 0.2, "worst below 97 %: {fit_worst_below}");
        // Rounding the far edges alone is off by a quarter pixel on average, half a pixel at worst; the
        // fit is an order of magnitude closer.
        assert!(naive_total / count > 0.15, "{}", naive_total / count);
        assert!(fit_total / count < 0.1, "mean {}", fit_total / count);
        assert!(fit_worst <= 0.6, "worst {fit_worst}");
        // An identity pose needs no fitting: the plain layout is exact.
        let identity = Pose::scaled(1.0, (816.2, 416.0), 1.0);
        let (source, dest) = identity.fit(win, margin);
        assert_eq!(dest, grown);
        assert_eq!(source, Rect { left: -48, top: -40, right: win.width() + 48, bottom: win.height() + 88 });
    }

    #[test]
    fn minimise_shrinks_about_the_button_and_ends_when_the_window_vanishes() {
        let button = (1390.0, 1392.0);
        let a = Animation { button: Some(button), ..animation(Kind::Minimize) };
        assert_eq!(a.anchor(), button);
        let start = a.pose_at(a.t0);
        assert_eq!((start.scale, start.opacity, start.frame), (1.0, 1.0, None));
        // No fade at any time, scale 0.056 at the end of its curve, gone at 172.2 ms (the vanishing frame).
        // (The curve is steep at its end: 0.2 at 170 ms, 0.056 at 174.2.)
        let late = a.pose_at(a.t0 + 170 * MS);
        assert!(late.scale < 0.25 && late.opacity == 1.0, "{late:?}");
        assert!((a.pose_at(a.t0 + 175 * MS).scale - 0.056).abs() < 1e-3);
        assert!((a.end_ms() - 172.2).abs() < 1e-3, "{}", a.end_ms());
        assert!(Kind::Minimize.is_exit() && !Kind::Restore.is_exit());
        // Without a known button the window's own centre is the anchor.
        assert_eq!(animation(Kind::Minimize).anchor(), (880.0, 448.0));
        // The thumbnail's rectangle shrinks towards the button, edges rounded like any scaled pose.
        let near_end = a.pose_at(a.t0 + 160 * MS);
        let r = near_end.rect(window());
        assert!(r.width() < window().width() / 2 && r.bottom > window().bottom, "{r:?}");
    }

    #[test]
    fn restore_is_hidden_until_the_window_appears_and_then_grows_from_the_button() {
        let a = Animation { button: Some((1390.0, 1392.0)), ..animation(Kind::Restore) };
        // The window first shows 12.6 ms after the call: before 7 ms (a tick ahead of it) nothing is drawn.
        assert_eq!(a.pose_at(a.t0 + 3 * MS).opacity, 0.0);
        let first = a.pose_at(a.t0 + 8 * MS);
        assert_eq!(first.opacity, 1.0);
        assert!((first.scale - 0.156).abs() < 0.01, "{first:?}");
        let end = a.pose_at(a.t0 + 190 * MS);
        assert_eq!((end.scale, end.opacity), (1.0, 1.0));
        assert!(!Kind::Restore.is_exit());
        assert!(a.end_ms() > 180.0 && a.end_ms() < 190.0, "{}", a.end_ms());
    }

    #[test]
    fn a_morph_interpolates_the_visible_frame_on_its_table_and_crops_the_invisible_border() {
        let old = Rect { left: 640, top: 300, right: 1120, bottom: 620 };
        // The window rectangle after a maximise: the visible frame plus the 8 px border of a maximised window.
        let visible = Rect { left: 0, top: 0, right: 2560, bottom: 1392 };
        let rect = Rect { left: -8, top: -8, right: 2568, bottom: 1400 };
        let a = Animation {
            rect,
            from: Some(old),
            visible: Some(visible),
            ..animation(Kind::Maximize)
        };
        let frame = |ms: i64| a.pose_at(a.t0 + ms * MS).frame.expect("a morph pose has a frame");
        // Nothing moves before the curve starts, the end is the visible frame.
        assert_eq!(frame(0), [640.0, 300.0, 1120.0, 620.0]);
        assert_eq!(frame(400), [0.0, 0.0, 2560.0, 1392.0]);
        // Half way in time (130 ms) the right edge is about half way (the curve is at 0.5 there), and the
        // edges move together.
        let mid = frame(130);
        assert!((mid[2] - (1120.0 + 0.5 * 1440.0)).abs() < 120.0, "{mid:?}");
        let progress = (mid[2] - 1120.0) / 1440.0;
        assert!((mid[0] - 640.0 * (1.0 - progress)).abs() < 1.0);
        // The table is what ends the animation (294 ms), not a Bezier's end.
        assert!(a.end_ms() > 290.0 && a.end_ms() < 300.0, "{}", a.end_ms());
        assert_eq!(a.pose_at(a.t0).crop, [8, 8, 8, 8]);
        assert!(Kind::Maximize.event() == Event::Maximize && Kind::RestoreDown.event() == Event::RestoreDown);
    }

    #[test]
    fn a_morph_lays_the_whole_window_out_without_its_shadow() {
        let window = Rect { left: -8, top: -8, right: 2568, bottom: 1400 };
        let margin = Margin { left: 48, top: 40, right: 48, bottom: 88 };
        // Half way from a small window to the maximised one: the visible frame at (200, 100)-(1400, 900).
        let pose = Pose {
            scale: 1.0,
            anchor: (0.0, 0.0),
            opacity: 1.0,
            frame: Some([200.0, 100.0, 1400.0, 900.0]),
            crop: [8, 8, 8, 8],
        };
        let (source, dest) = pose.fit(window, margin);
        // The source is the visible frame (the 8 px border is cut), a little longer or moved by the fit's
        // slack, and holds all of it; no shadow margin is added.
        assert!(source.left >= 8 - SOURCE_SLACK && source.left <= 8 + SOURCE_SLACK, "{source:?}");
        assert!(source.right >= window.width() - 8 && source.right <= window.width() - 8 + 2 * SOURCE_SLACK, "{source:?}");
        // Both edges land within a pixel of the frame: the destination maps the source span to the frame.
        let landed = |p: i32, s: (i32, i32), d: (i32, i32)| d.0 as f32 + (p - s.0) as f32 * (d.1 - d.0) as f32 / (s.1 - s.0) as f32;
        let (lx, rx) = (
            landed(8, (source.left, source.right), (dest.left, dest.right)),
            landed(window.width() - 8, (source.left, source.right), (dest.left, dest.right)),
        );
        assert!((lx - 200.0).abs() < 1.0 && (rx - 1400.0).abs() < 1.0, "{lx} {rx}");
    }

    #[test]
    fn the_identity_pose_is_the_window() {
        let p = Pose::scaled(1.0, (816.2, 416.0), 1.0);
        assert_eq!(p.rect(window()), window());
    }

    #[test]
    fn each_kind_is_evaluated_a_little_ahead_of_or_behind_the_common_lead() {
        // 10 ms frames, so that the trims are easy to read: each kind is evaluated its trim of a frame
        // ahead of (or, negative, behind) the time the update shows at.
        let mut animator = Animator::new(10.0);
        for (kind, trim_frames) in [
            (Kind::Open, 0.0),
            (Kind::Hide, -0.1),
            (Kind::Close, -0.25),
            (Kind::Minimize, 0.5),
            (Kind::Restore, 0.6),
            (Kind::Maximize, 0.0),
            (Kind::RestoreDown, 0.0),
        ] {
            assert_eq!(kind.lead_trim_frames(), trim_frames, "{kind:?}");
            let a = Animation { hwnd: 7, ..animation(kind) };
            let at = a.t0 + 50 * MS;
            animator.start(a.clone());
            let shifted = at + (trim_frames * 10.0 * MS as f64).round() as i64;
            assert_eq!(animator.pose_of(7, at), Some(a.pose_at(shifted)), "{kind:?}");
        }
        // The end of the animation is judged on the same shifted time: a close that ends at 148.5 ms is
        // not over when the update shows 150 ms after the call (2.5 ms behind: 147.5), is at 152.
        let close = Animation { hwnd: 7, ..animation(Kind::Close) };
        animator.start(close.clone());
        assert!(animator.expire(close.t0 + 150 * MS).is_empty());
        assert_eq!(animator.expire(close.t0 + 152 * MS).len(), 1);
        // Without a frame length there is no trim.
        let mut plain = Animator::default();
        let open = animation(Kind::Open);
        plain.start(open.clone());
        assert_eq!(plain.pose_of(7, open.t0 + 50 * MS), Some(open.pose_at(open.t0 + 50 * MS)));
    }

    #[test]
    fn the_animator_keeps_one_animation_per_window_and_expires_the_finished_ones() {
        let mut animator = Animator::default();
        assert!(animator.is_empty());
        let open = animation(Kind::Open);
        let other = Animation { hwnd: 9, kind: Kind::Close, ..animation(Kind::Close) };
        animator.start(open.clone());
        animator.start(other);
        assert_eq!(animator.len(), 2);
        // A second animation of the same window replaces the first.
        animator.start(Animation { kind: Kind::Hide, ..open.clone() });
        assert_eq!(animator.len(), 2);
        assert!(animator.is_exiting(7) && animator.is_exiting(9));
        assert_eq!(animator.exiting().count(), 2);
        assert!(animator.pose_of(5, open.t0).is_none());
        assert!(animator.pose_of(7, open.t0).is_some());
        // Both are fades of 148.5 ms: nothing is over at 100 ms, both are at 200 ms.
        assert!(animator.expire(open.t0 + 100 * MS).is_empty());
        let over = animator.expire(open.t0 + 200 * MS);
        assert_eq!(over.len(), 2);
        assert!(animator.is_empty());
        animator.start(open.clone());
        assert!(animator.cancel(7).is_some() && animator.cancel(7).is_none());
        animator.start(open.clone());
        // A window that was hiding and is destroyed now closes: same start, the close curves.
        assert!(animator.retarget(7, Kind::Close) && !animator.retarget(8, Kind::Close));
        let closing = animator.get(7).unwrap();
        assert_eq!((closing.kind, closing.t0), (Kind::Close, open.t0));
        animator.clear();
        assert!(animator.is_empty());
    }
}
