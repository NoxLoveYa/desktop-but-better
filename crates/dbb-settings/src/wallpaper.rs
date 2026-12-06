//! The wallpaper crop of the Appearance preview: what the desktop layer really shows (a wallpaper program's picture
//! included), taken as a snapshot on a worker thread.
//!
//! When it is taken (no timer, no polling; a snapshot costs about 200 ms and runs only while the page is shown):
//! * when the Appearance page opens (at start, or when it is selected again: this also catches an animated wallpaper
//!   that moved on, which is the "refresh"),
//! * when the wallpaper changed (`SPI_SETDESKWALLPAPER`) or the display configuration did (`dbb_win::desktop_layer::watch`),
//! * when the window's scale or monitor changed.
//!
//! Where it fails the decoded wallpaper file is used, and where that fails the preview keeps its sample backdrop
//! (`dbb_win::desktop_layer::pick`).

use std::time::{Duration, Instant};

use dbb_win::{backdrop::Rect, desktop_layer, wallpaper};
use winit::event_loop::EventLoopProxy;

use crate::app::UserEvent;
use crate::preview::Picture;

/// The size the crop is taken at (the strip's aspect at the default window size: about 606 by 70 points).
const SIZE: [u32; 2] = [1280, 148];
/// The share of the monitor's width the crop covers.
const WIDTH_FRAC: f32 = 0.6;
/// A burst of change messages (a slideshow step, a display change) is answered with one snapshot after this.
pub const SETTLE: Duration = Duration::from_millis(300);

/// Whether a snapshot is due: a request marks it stale, one runs at a time, and it runs only on the page.
#[derive(Debug, Default)]
pub struct Wanted {
    stale: bool,
    busy: bool,
    /// A change message came in; the snapshot waits for the burst to end.
    settle_at: Option<Instant>,
}

impl Wanted {
    /// A snapshot is wanted as soon as the page shows (a page open, a new scale or monitor).
    pub fn request(&mut self) {
        self.stale = true;
    }

    /// A change message came in at `now`: the snapshot follows after [`SETTLE`] without another one.
    pub fn changed(&mut self, now: Instant) {
        self.stale = true;
        self.settle_at = Some(now + SETTLE);
    }

    /// When the settle wait ends (a deadline for the event loop), if one runs.
    pub fn settle_at(&self) -> Option<Instant> {
        self.settle_at
    }

    /// Whether to start a snapshot now. `visible`: the Appearance page is shown (nothing runs otherwise: the request
    /// stays and is served when the page opens).
    pub fn start(&mut self, visible: bool, now: Instant) -> bool {
        if self.settle_at.is_some_and(|t| t <= now) {
            self.settle_at = None;
        }
        if !visible || !self.stale || self.busy || self.settle_at.is_some() {
            return false;
        }
        self.stale = false;
        self.busy = true;
        true
    }

    /// The worker answered.
    pub fn finished(&mut self) {
        self.busy = false;
    }
}

/// The monitor rectangle of `window`, in physical pixels of the virtual desktop.
pub fn monitor_rect(window: &winit::window::Window) -> Option<Rect> {
    let m = window.current_monitor()?;
    let (p, s) = (m.position(), m.size());
    Some(Rect {
        left: p.x,
        top: p.y,
        right: p.x + s.width as i32,
        bottom: p.y + s.height as i32,
    })
}

/// Takes the crop of `rect` on a worker thread and sends it (`None`: neither the layer nor the file gave one).
pub fn spawn(rect: Rect, proxy: &EventLoopProxy<UserEvent>) {
    let reply = proxy.clone();
    let spawned = std::thread::Builder::new()
        .name("wallpaper".into())
        .spawn(move || {
            let t = Instant::now();
            let (rgba, source) = desktop_layer::pick(
                || {
                    let c = desktop_layer::capture_crop(rect, SIZE, WIDTH_FRAC)?;
                    for why in &c.tried {
                        log::info!("preview wallpaper: {why}");
                    }
                    Ok(c.rgba)
                },
                || wallpaper::crop(rect, SIZE, WIDTH_FRAC),
                |step, why| log::info!("preview wallpaper: {step:?} failed: {why}"),
            );
            log::info!("preview wallpaper: {source:?} in {:?}", t.elapsed());
            let _ = reply.send_event(UserEvent::Wallpaper(
                rgba.map(|rgba| Picture { rgba, size: SIZE }),
            ));
        });
    if let Err(e) = spawned {
        log::warn!("wallpaper thread: {e}");
        // The answer never comes: free the slot so the next request can try again.
        let _ = proxy.send_event(UserEvent::Wallpaper(None));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_runs_off_the_page_and_the_request_waits_for_it() {
        let now = Instant::now();
        let mut w = Wanted::default();
        assert!(!w.start(true, now), "nothing was asked");
        w.request();
        assert!(!w.start(false, now), "the page is not shown");
        assert!(
            w.start(true, now),
            "the page opened: the waiting request runs"
        );
        assert!(!w.start(true, now), "and only once");
    }

    #[test]
    fn one_snapshot_at_a_time_and_a_request_during_one_is_served_after() {
        let now = Instant::now();
        let mut w = Wanted::default();
        w.request();
        assert!(w.start(true, now));
        w.request();
        assert!(!w.start(true, now), "busy");
        w.finished();
        assert!(
            w.start(true, now),
            "the second request runs after the first answered"
        );
    }

    #[test]
    fn a_burst_of_changes_gives_one_snapshot_after_it_settles() {
        let t0 = Instant::now();
        let mut w = Wanted::default();
        w.changed(t0);
        w.changed(t0 + Duration::from_millis(100));
        assert!(
            !w.start(true, t0 + Duration::from_millis(350)),
            "the last message was 250 ms ago"
        );
        assert_eq!(
            w.settle_at(),
            Some(t0 + Duration::from_millis(100) + SETTLE)
        );
        assert!(w.start(true, t0 + Duration::from_millis(100) + SETTLE));
        assert_eq!(w.settle_at(), None);
    }

    #[test]
    fn a_change_off_the_page_is_kept_for_the_next_visit() {
        let t0 = Instant::now();
        let mut w = Wanted::default();
        w.changed(t0);
        assert!(!w.start(false, t0 + SETTLE));
        assert!(w.start(true, t0 + SETTLE));
    }
}
