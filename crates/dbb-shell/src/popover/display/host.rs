//! What the display popover does outside itself (`docs/display-item.md` 7.3): the system reads and the jobs it sends to
//! the workers. [`Host`] is the seam the tests use; [`Live`] is the product's, over `dbb_win::display` and the app's end
//! of the service (`crate::display`: the control worker, the pending mode change, the worker's outcomes).
//!
//! Nothing here blocks: a read of the snapshot is a few cheap calls (7.1), everything else puts a job in a channel or a
//! value in a mailbox.

use std::time::Instant;

use dbb_win::display::{
    colour, ddc, snapshot,
    topology::{self, Modes, Outcome},
    Brightness, Display as Monitor, Job, Snapshot, Topology,
};

use super::bridge::{self, News};
use super::model::{bar_first, merge};
use crate::display as app;

/// What "Display settings…" opens: the Display page of the Settings app.
pub const DISPLAY_SETTINGS: &str = "ms-settings:display";

/// The popover's view of the system and the workers.
pub trait Host {
    /// The bar shows the display item (`top_bar.display`); the popover closes when it does not.
    fn item_on(&self) -> bool;
    /// The active displays, `bar` (the `HMONITOR` of the bar that opened the popover) first.
    fn snapshot(&self, bar: Option<isize>) -> Snapshot;
    /// A display change, a colour event or an HDR outcome came since the last call: the snapshot is out of date. Takes the
    /// flag. A brightness notification does not set it.
    fn snapshot_stale(&self) -> bool;
    /// What the brightness row of `display` shows, with the session's cached level filled in.
    fn brightness(&self, display: &Monitor) -> Brightness;
    /// The brightness of `display` has a worker that [`Host::read`] started (or needs none: the laptop panel, a source
    /// without a monitor). `false` after a display change ended the DDC workers.
    fn tracked(&self, display: &Monitor) -> bool;
    /// Asks for a fresh read of the brightness of `display` (starts its worker).
    fn read(&self, display: &Monitor);
    /// Puts `percent` in the mailbox of `display`'s worker; `false` when nothing was queued.
    fn write(&self, display: &Monitor, percent: u8) -> bool;
    /// The last `SDC_VALIDATE` result.
    fn modes(&self) -> Option<Modes>;
    /// A mode change is in progress or waits for its answer: the mode rows are disabled.
    fn busy(&self) -> bool;
    /// The failures to show once, and the outcomes the app took from the worker folded in; empties them.
    fn news(&self) -> News;
    /// An HDR write of `display` is in flight.
    fn switching(&self, display: &Monitor) -> bool;
    /// A write of ours is in flight or just ended: the display changes that follow are ours (5.4).
    fn expects_change(&self) -> bool;
    /// Asks the control worker to validate the four modes.
    fn validate(&self);
    /// Asks for the display mode. The popover closes after it.
    fn set_mode(&self, mode: Topology);
    /// Asks the control worker to switch HDR of `display`.
    fn set_hdr(&self, display: &Monitor, on: bool);
    /// Opens the Settings page of the displays.
    fn settings(&self);
    /// The popover is open (`true`) or closed: the DDC workers stay or may leave, the panel's event query starts or ends.
    fn session(&self, open: bool, displays: &[Monitor]);
    /// The colour events of these monitors; `None` when none could be subscribed (the app's `WM_DISPLAYCHANGE` handling
    /// is then the only trigger).
    fn watch(&self, displays: &[Monitor]) -> Option<colour::Watch>;
}

/// The product's [`Host`].
pub struct Live;

impl Live {
    /// The display is the laptop panel: WMI, not DDC.
    fn panel(display: &Monitor) -> bool {
        display.internal
    }
}

impl Host for Live {
    fn item_on(&self) -> bool {
        app::item_on()
    }

    fn snapshot(&self, bar: Option<isize>) -> Snapshot {
        let mut snap = snapshot::snapshot();
        bar_first(&mut snap.displays, bar);
        snap
    }

    fn snapshot_stale(&self) -> bool {
        app::take_snapshot_stale()
    }

    fn tracked(&self, display: &Monitor) -> bool {
        Self::panel(display) || display.monitor == 0 || ddc::state(display.monitor).is_some()
    }

    fn brightness(&self, display: &Monitor) -> Brightness {
        let cached = bridge::cached(&display.path);
        let state = if Self::panel(display) {
            Some(topology::panel_shared().brightness())
        } else if display.monitor == 0 {
            Some(Brightness::Unsupported)
        } else {
            ddc::state(display.monitor)
        };
        let state = merge(state, cached);
        if let Brightness::Level { percent } = state {
            bridge::remember(&display.path, percent);
        }
        state
    }

    fn read(&self, display: &Monitor) {
        if Self::panel(display) {
            app::send(Job::Read);
        } else if display.monitor != 0 {
            if let Err(e) = ddc::read(display.monitor, &app::notify()) {
                log::warn!("display: {e}");
            }
        }
    }

    fn write(&self, display: &Monitor, percent: u8) -> bool {
        if Self::panel(display) {
            // `offer` is true when the mailbox was empty: one `Write` per burst.
            !topology::panel_shared().offer(percent) || app::send(Job::Write)
        } else {
            display.monitor != 0 && ddc::write(display.monitor, percent)
        }
    }

    fn modes(&self) -> Option<Modes> {
        bridge::modes()
    }

    fn busy(&self) -> bool {
        app::pending().busy()
    }

    fn news(&self) -> News {
        let now = Instant::now();
        for outcome in app::take_outcomes() {
            // The HDR state of a display is in the snapshot.
            if matches!(outcome, Outcome::Hdr { .. }) {
                app::mark_snapshot_stale();
            }
            bridge::absorb(&outcome, now);
        }
        News {
            mode_error: app::take_mode_error(),
            hdr_failed: bridge::take_hdr_failed(),
        }
    }

    fn switching(&self, display: &Monitor) -> bool {
        bridge::hdr_in_flight(display.target, Instant::now())
    }

    fn expects_change(&self) -> bool {
        bridge::hdr_expects_change(Instant::now())
    }

    fn validate(&self) {
        app::send(Job::Validate);
    }

    fn set_mode(&self, mode: Topology) {
        if let Err(e) = app::request_mode(mode) {
            log::warn!("display: {mode:?} not requested: {e:?}");
        }
    }

    fn set_hdr(&self, display: &Monitor, on: bool) {
        let now = Instant::now();
        bridge::hdr_start(display.target, now);
        if !app::send(Job::Hdr {
            target: display.target,
            on,
        }) {
            bridge::hdr_failed_now(display.target, now);
        }
    }

    fn settings(&self) {
        crate::actions::open_target(DISPLAY_SETTINGS);
    }

    fn session(&self, open: bool, displays: &[Monitor]) {
        ddc::set_open(open);
        // Only a laptop panel has a WMI event query to start or end (and the worker is started by a job). With the item
        // off (the popover closes because of it) the app stopped the worker: a job would start it again for nothing.
        if displays.iter().any(Self::panel) && app::service_running() {
            app::send(Job::Watch(open));
        }
    }

    fn watch(&self, displays: &[Monitor]) -> Option<colour::Watch> {
        let watch = colour::watch(&colour::monitors_of(displays), &app::colour_notify());
        (!watch.is_empty()).then_some(watch)
    }
}
