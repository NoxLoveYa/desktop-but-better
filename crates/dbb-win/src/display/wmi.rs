//! Brightness of a laptop panel through WMI `ROOT\WMI` (`docs/display-item.md` 4.1 and 4.3): the read, `WmiSetBrightness`,
//! the brightness event sink and the pairing of an instance with a display target. Work package WP3.
//!
//! # Who calls what
//!
//! The control worker (`topology`, WP1) owns one [`Panel`] and the UI owns the other end of one [`Shared`]:
//!
//! * UI: [`Shared::offer`] (the slider and the wheel; send `Job::Write` only when it says `true`) and
//!   [`Shared::brightness`] (the row, read in `external_changed`).
//! * Worker, on its own thread: [`Panel::open`] at each `Job::Read` (the old panel is dropped first), then
//!   [`Panel::write`] for `Job::Write`, [`Panel::watch`] for `Job::Watch`; dropping the `Panel` cancels the event query.
//!   Each of them calls `notify` after it changed what the UI reads.
//!
//! # Threading
//!
//! Everything here runs in the **multithreaded apartment**: the control worker calls `CoInitializeEx(COINIT_MULTITHREADED)`
//! once (the process also keeps an MTA alive, `apartment.rs`). Why MTA: the event sink is called by WMI (through
//! `unsecapp.exe`) on RPC threads. In a single-threaded apartment those calls would have to wait for the worker's message
//! pump, which the worker does not have (it blocks on its job channel); in the MTA they run at once on any thread, so the
//! sink is `Send + Sync` and only touches the `Arc<Shared>`.
//!
//! # Echo
//!
//! `WmiSetBrightness` raises `WmiMonitorBrightnessEvent` too. The values we sent wait in the state; an event with one of
//! them is our own and is dropped (`logic::State::event`), so the slider does not jump while it is dragged.

mod com;
mod logic;
mod sink;
#[cfg(test)]
mod tests;

use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc, Mutex, MutexGuard,
};

use windows::{
    core::{w, Result, BSTR},
    Win32::System::Wmi::{IWbemClassObject, IWbemServices},
};

use self::{
    com::Setter,
    logic::{pair, State},
    sink::Subscription,
};
use super::{Brightness, Display, Notify};

/// The namespace of the monitor brightness classes.
const NAMESPACE: &str = "ROOT\\WMI";

/// The brightness event of the panel: keys, adaptive brightness, other programs (and our own writes).
const EVENT_QUERY: &str = "SELECT * FROM WmiMonitorBrightnessEvent";

/// What the UI thread and the worker share about the panel: the write mailbox and the state the row reads.
#[derive(Debug)]
pub struct Shared {
    mailbox: Mutex<Option<u8>>,
    state: Mutex<State>,
}

impl Default for Shared {
    fn default() -> Self {
        Self {
            mailbox: Mutex::new(None),
            state: Mutex::new(State::new(None)),
        }
    }
}

impl Shared {
    pub fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    /// The UI wants the panel at `percent` (0 to 100; more is cut). `true` when the mailbox was empty: the caller then
    /// sends one `Job::Write`; otherwise a write is already queued and will take this newer value.
    pub fn offer(&self, percent: u8) -> bool {
        lock(&self.mailbox).replace(percent.min(100)).is_none()
    }

    /// What the row shows now.
    pub fn brightness(&self) -> Brightness {
        lock(&self.state).brightness
    }

    fn take(&self) -> Option<u8> {
        lock(&self.mailbox).take()
    }

    /// Drops a value nobody will send: the worker has no panel (or a new panel starts), and a value left in the mailbox
    /// would make [`Shared::offer`] answer `false` for the rest of the session, so no `Job::Write` would ever follow.
    pub(super) fn clear_mailbox(&self) {
        self.take();
    }

    /// A write of `value` went through. It is the level the row shows only when nothing newer waits: a drag that is
    /// ahead of the panel would otherwise see the thumb jump back to an older value when the write ends. The echo of
    /// every written value is still dropped (`State::sent`).
    fn wrote(&self, value: u8) {
        let newest = lock(&self.mailbox).is_none();
        let mut state = lock(&self.state);
        if newest {
            state.sent(value);
        } else {
            state.sent_superseded(value);
        }
    }

    /// The state of a panel that is about to open: `Checking` with the last known level, and no value waiting from a
    /// panel that is gone.
    fn begin(&self) {
        let mut state = lock(&self.state);
        let cached = match state.brightness {
            Brightness::Level { percent } => Some(percent),
            Brightness::Checking { cached } => cached,
            _ => None,
        };
        *state = State::new(cached);
        drop(state);
        self.clear_mailbox();
    }

    /// Puts a value back for a retry, unless a newer one arrived meanwhile.
    fn put_back(&self, percent: u8) {
        lock(&self.mailbox).get_or_insert(percent);
    }

    fn set_unsupported(&self) {
        lock(&self.state).brightness = Brightness::Unsupported;
        lock(&self.mailbox).take();
    }
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// The laptop panel on the control worker's thread: the WMI connection and the display it was paired with.
pub struct Panel {
    services: IWbemServices,
    shared: Arc<Shared>,
    notify: Notify,
    instance: String,
    setter: Option<Setter>,
    watch: Option<Subscription>,
}

impl Panel {
    /// Connects to `ROOT\WMI`, reads the panel instances and pairs one with a display (`logic::pair`). The calling
    /// thread must be in an apartment. `Ok(None)` when there is no panel (a desktop: the class has no instance; or no
    /// instance fits a display): the row is `Unsupported`. A connect or query failure is `Err`, logged once per run, and
    /// leaves the row `Unsupported` too. The state starts as `Checking` with the last known value and holds the first
    /// reading when this returns.
    pub fn open(
        shared: &Arc<Shared>,
        notify: &Notify,
        displays: &[Display],
    ) -> Result<Option<Self>> {
        shared.begin();
        let panel = Self::bind(shared, notify, displays);
        match &panel {
            Ok(Some(_)) => {}
            Ok(None) => shared.set_unsupported(),
            Err(e) => {
                shared.set_unsupported();
                static LOGGED: AtomicBool = AtomicBool::new(false);
                if !LOGGED.swap(true, Ordering::Relaxed) {
                    log::warn!("display: WMI brightness unavailable: {e}");
                }
            }
        }
        panel
    }

    fn bind(shared: &Arc<Shared>, notify: &Notify, displays: &[Display]) -> Result<Option<Self>> {
        let services = com::connect(NAMESPACE)?;
        let instances = com::instances(&services)?;
        let names: Vec<&str> = instances.iter().map(|i| i.name.as_str()).collect();
        let Some(&(instance, _)) = pair(&names, displays).first() else {
            if !instances.is_empty() {
                log::debug!(
                    "display: {} WMI brightness instance(s), none pairs with a display",
                    instances.len()
                );
            }
            return Ok(None);
        };
        let found = &instances[instance];
        lock(&shared.state).read_done(found.current, found.levels.clone());
        Ok(Some(Self {
            services,
            shared: Arc::clone(shared),
            notify: Arc::clone(notify),
            instance: found.name.clone(),
            setter: None,
            watch: None,
        }))
    }

    /// `Job::Write`: sends the percent in the mailbox, snapped to the nearest level; goes on while newer values arrive.
    /// A failed write is tried once more with the newest value; the third failure in a row ends the writing
    /// (`NotResponding`) until the next [`Panel::open`].
    pub fn write(&mut self) {
        while let Some(wanted) = self.shared.take() {
            if lock(&self.shared.state).brightness == Brightness::NotResponding {
                break;
            }
            let value = lock(&self.shared.state).snap(wanted);
            match self.send(value) {
                Ok(()) => self.shared.wrote(value),
                Err(e) => {
                    log::debug!("display: WmiSetBrightness({value}): {e}");
                    if !lock(&self.shared.state).write_failed() {
                        self.shared.put_back(wanted);
                    }
                }
            }
            (self.notify)();
        }
    }

    fn send(&mut self, value: u8) -> Result<()> {
        if self.setter.is_none() {
            self.setter = Some(Setter::new(&self.services, &self.instance)?);
        }
        match &self.setter {
            Some(setter) => setter.set(&self.services, value),
            None => Ok(()),
        }
    }

    /// `Job::Watch`: starts (`true`) or cancels (`false`) the event query. Starting twice does nothing. A failure to
    /// start is logged; the row then changes only at the next read.
    pub fn watch(&mut self, on: bool) {
        if !on {
            if let Some(subscription) = self.watch.take() {
                subscription.cancel();
            }
            return;
        }
        if self.watch.is_some() {
            return;
        }
        let shared = Arc::clone(&self.shared);
        let notify = Arc::clone(&self.notify);
        let instance = self.instance.clone();
        let on_event: sink::OnEvent = Arc::new(move |event| {
            if let Some(percent) = brightness_event(event, &instance) {
                if lock(&shared.state).event(percent) {
                    notify();
                }
            }
        });
        match Subscription::start(&self.services, EVENT_QUERY, on_event) {
            Ok(subscription) => self.watch = Some(subscription),
            Err(e) => log::warn!("display: WMI brightness events not started: {e}"),
        }
    }
}

impl Drop for Panel {
    fn drop(&mut self) {
        self.watch(false);
    }
}

/// The new brightness of a `WmiMonitorBrightnessEvent` of our instance; `None` for the event of another panel.
fn brightness_event(event: &IWbemClassObject, instance: &str) -> Option<u8> {
    let name = BSTR::try_from(&com::property(event, w!("InstanceName"))?).ok()?;
    if !name.to_string().eq_ignore_ascii_case(instance) {
        return None;
    }
    com::variant_u8(&com::property(event, w!("Brightness"))?)
}
