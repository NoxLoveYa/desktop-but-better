//! What the display popover does outside itself (`docs/display-item.md` 7.3): the system reads and the jobs it sends to
//! the workers. [`Host`] is the seam the tests use; [`Live`] is the product's, over `dbb_win::display` and
//! [`bridge`](super::bridge).
//!
//! Nothing here blocks: a read of the snapshot is a few cheap calls (7.1), everything else puts a job in a channel or a
//! value in a mailbox.

use std::time::Instant;

use dbb_win::display::{
    colour, ddc, snapshot,
    topology::{self, Modes},
    Brightness, Display, Job, Snapshot, Topology,
};

use super::bridge::{self, News};
use super::model::{bar_first, merge};

/// What "Display settings…" opens: the Display page of the Settings app.
pub const DISPLAY_SETTINGS: &str = "ms-settings:display";

/// The popover's view of the system and the workers.
pub trait Host {
    /// The active displays, `bar` (the `HMONITOR` of the bar that opened the popover) first.
    fn snapshot(&self, bar: Option<isize>) -> Snapshot;
    /// What the brightness row of `display` shows, with the session's cached level filled in.
    fn brightness(&self, display: &Display) -> Brightness;
    /// Asks for a fresh read of the brightness of `display` (starts its worker).
    fn read(&self, display: &Display);
    /// Puts `percent` in the mailbox of `display`'s worker; `false` when nothing was queued.
    fn write(&self, display: &Display, percent: u8) -> bool;
    /// The last `SDC_VALIDATE` result.
    fn modes(&self) -> Option<Modes>;
    /// The app's revert confirmation is pending: the mode rows are disabled.
    fn revert_pending(&self) -> bool;
    /// The failures to show once; empties them.
    fn news(&self) -> News;
    /// An HDR write of `display` is in flight.
    fn switching(&self, display: &Display) -> bool;
    /// A write of ours is in flight or just ended: the display changes that follow are ours (5.4).
    fn expects_change(&self) -> bool;
    /// Asks the control worker to validate the four modes.
    fn validate(&self);
    /// Asks the control worker to switch the display mode. The popover closes after it.
    fn set_mode(&self, mode: Topology);
    /// Asks the control worker to switch HDR of `display`.
    fn set_hdr(&self, display: &Display, on: bool);
    /// Opens the Settings page of the displays.
    fn settings(&self);
    /// The popover is open (`true`) or closed: the DDC workers stay or may leave, the panel's event query starts or ends.
    fn session(&self, open: bool, displays: &[Display]);
    /// The colour events of these monitors; `None` when none could be subscribed (the app's `WM_DISPLAYCHANGE` is then
    /// the only trigger).
    fn watch(&self, displays: &[Display]) -> Option<colour::Watch>;
}

/// The product's [`Host`].
pub struct Live;

impl Live {
    /// The display is the laptop panel: WMI, not DDC.
    fn panel(display: &Display) -> bool {
        display.internal
    }
}

impl Host for Live {
    fn snapshot(&self, bar: Option<isize>) -> Snapshot {
        let mut snap = snapshot::snapshot();
        bar_first(&mut snap.displays, bar);
        snap
    }

    fn brightness(&self, display: &Display) -> Brightness {
        let cached = bridge::cached(&display.path);
        let state = if Self::panel(display) {
            bridge::panel().map(|shared| shared.brightness())
        } else if display.monitor == 0 {
            Some(Brightness::Unsupported)
        } else {
            ddc::state(display.monitor)
        };
        let state = match state {
            // An internal display with no panel state yet: nothing will answer.
            None if Self::panel(display) => Brightness::Unsupported,
            state => merge(state, cached),
        };
        if let Brightness::Level { percent } = state {
            bridge::remember(&display.path, percent);
        }
        state
    }

    fn read(&self, display: &Display) {
        if Self::panel(display) {
            topology::send(Job::Read);
        } else if display.monitor != 0 {
            match bridge::notify() {
                Some(notify) => {
                    if let Err(e) = ddc::read(display.monitor, &notify) {
                        log::warn!("display: {e}");
                    }
                }
                None => log::debug!("display: no notify configured, brightness not read"),
            }
        }
    }

    fn write(&self, display: &Display, percent: u8) -> bool {
        if Self::panel(display) {
            let Some(shared) = bridge::panel() else {
                return false;
            };
            // `offer` is true when the mailbox was empty: one `Write` per burst.
            !shared.offer(percent) || topology::send(Job::Write)
        } else {
            display.monitor != 0 && ddc::write(display.monitor, percent)
        }
    }

    fn modes(&self) -> Option<Modes> {
        bridge::modes()
    }

    fn revert_pending(&self) -> bool {
        bridge::revert_pending()
    }

    fn news(&self) -> News {
        bridge::take_news()
    }

    fn switching(&self, display: &Display) -> bool {
        bridge::hdr_in_flight(display.target, Instant::now())
    }

    fn expects_change(&self) -> bool {
        bridge::hdr_expects_change(Instant::now())
    }

    fn validate(&self) {
        topology::send(Job::Validate);
    }

    fn set_mode(&self, mode: Topology) {
        if !topology::send(Job::Topology(mode)) {
            log::warn!("display: the control worker is not running, {mode:?} not requested");
        }
    }

    fn set_hdr(&self, display: &Display, on: bool) {
        let now = Instant::now();
        bridge::hdr_start(display.target, now);
        if !topology::send(Job::Hdr {
            target: display.target,
            on,
        }) {
            bridge::hdr_failed_now(display.target, now);
        }
    }

    fn settings(&self) {
        crate::actions::open_target(DISPLAY_SETTINGS);
    }

    fn session(&self, open: bool, displays: &[Display]) {
        ddc::set_open(open);
        // The control worker is started (again) by a job: only a laptop panel has a WMI event query to start or end.
        if displays.iter().any(Self::panel) {
            topology::send(Job::Watch(open));
        }
    }

    fn watch(&self, displays: &[Display]) -> Option<colour::Watch> {
        let notify = bridge::notify()?;
        let watch = colour::watch(&colour::monitors_of(displays), &notify);
        (!watch.is_empty()).then_some(watch)
    }
}
