//! The capture sessions of the microphone worker: a session manager on every active capture endpoint with our
//! notification, and our events on each session that is not the system sounds one (`docs/audio-items.md` 5.2).

use std::sync::mpsc::Sender;

use windows::{
    core::{Interface, PCWSTR},
    Win32::{
        Foundation::S_OK,
        Media::Audio::{
            AudioSessionStateActive, AudioSessionStateExpired, IAudioSessionControl,
            IAudioSessionControl2, IAudioSessionEvents, IAudioSessionManager2,
            IAudioSessionNotification, IMMDevice, IMMDeviceEnumerator,
        },
        System::Com::{CoTaskMemFree, CLSCTX_ALL},
    },
};

use super::plan::{forget, keyed, plan, Plan, ProcessCache};
use crate::audio::app::Process;
use crate::audio::mic::events::{Created, SessionEvents};
use crate::audio::mic::{Activity, Job, Session};
use crate::audio::process::{created_of, process_of};

/// The session manager of a capture endpoint, with our notification registered on it.
struct Capture {
    id: String,
    manager: IAudioSessionManager2,
    created: IAudioSessionNotification,
}

impl Capture {
    fn release(self) {
        // SAFETY: unregisters what `Sessions::add` registered; a failure leaves nothing to undo.
        let _ = unsafe { self.manager.UnregisterSessionNotification(&self.created) };
    }
}

/// A session of an app with our events on it.
struct Watched {
    /// The session's instance identifier: the same session has the same one in every listing.
    key: String,
    control: IAudioSessionControl,
    events: IAudioSessionEvents,
    device_id: String,
    process: Process,
}

pub(super) struct Sessions {
    jobs: Sender<Job>,
    captures: Vec<Capture>,
    watched: Vec<Watched>,
    processes: ProcessCache,
}

impl Sessions {
    pub(super) fn new(jobs: Sender<Job>) -> Self {
        Self {
            jobs,
            captures: Vec::new(),
            watched: Vec::new(),
            processes: ProcessCache::default(),
        }
    }

    /// Follows the active capture endpoints (`ids` and their devices): a manager for each new one, none for a gone one
    /// (the sessions watched on it are let go with it).
    pub(super) fn follow(&mut self, endpoints: &[(IMMDevice, String)]) {
        let (keep, gone): (Vec<Capture>, Vec<Capture>) = std::mem::take(&mut self.captures)
            .into_iter()
            .partition(|c| endpoints.iter().any(|(_, id)| *id == c.id));
        for c in gone {
            self.unwatch_where(|w| w.device_id == c.id);
            c.release();
        }
        self.captures = keep;
        for (device, id) in endpoints {
            if !self.captures.iter().any(|c| c.id == *id) {
                match self.add(device, id) {
                    Ok(c) => self.captures.push(c),
                    Err(e) => log::debug!("audio mic: no sessions on {id}: {e}"),
                }
            }
        }
    }

    fn add(&self, device: &IMMDevice, id: &str) -> windows::core::Result<Capture> {
        // SAFETY: plain COM calls on interfaces this thread owns.
        unsafe {
            let manager = device.Activate::<IAudioSessionManager2>(CLSCTX_ALL, None)?;
            // The manager sends no `OnSessionCreated` before a client has enumerated its sessions (documented).
            manager.GetSessionEnumerator()?;
            let created: IAudioSessionNotification = Created {
                jobs: self.jobs.clone(),
            }
            .into();
            manager.RegisterSessionNotification(&created)?;
            Ok(Capture {
                id: id.to_string(),
                manager,
                created,
            })
        }
    }

    /// Takes our events off every session whose watch `gone` names.
    fn unwatch_where(&mut self, mut gone: impl FnMut(&Watched) -> bool) {
        self.watched.retain(|w| {
            if !gone(w) {
                return true;
            }
            // SAFETY: unregisters the events registered by `sync`.
            let _ = unsafe { w.control.UnregisterAudioSessionNotification(&w.events) };
            false
        });
    }

    /// Takes our events off every session.
    pub(super) fn unwatch(&mut self) {
        self.unwatch_where(|_| true);
    }

    /// Brings the watched sessions in line with the sessions of every capture endpoint (the system sounds session and
    /// expired ones excepted). A session that came is watched, one that went is let go, and the others are not touched:
    /// no events are put on again and no process is looked up again ([`plan`]).
    pub(super) fn sync(&mut self) {
        let mut candidates = Vec::new();
        for capture in &self.captures {
            // SAFETY: plain COM calls on the manager's interfaces.
            let Ok(list) = (unsafe { capture.manager.GetSessionEnumerator() }) else {
                continue;
            };
            let count = unsafe { list.GetCount() }.unwrap_or(0);
            for i in 0..count {
                let Ok(control) = (unsafe { list.GetSession(i) }) else {
                    continue;
                };
                if let Some((key, pid)) = app_session(&control) {
                    candidates.push((key, (control, capture.id.clone(), pid)));
                }
            }
        }
        let listed: Vec<_> = keyed(candidates, |(_, device_id, pid)| {
            log::debug!(
                "audio mic: session of pid {pid} on {device_id} has no instance id, not watched"
            );
        })
        .into_iter()
        .map(|(key, (control, device_id, pid))| (key, control, device_id, pid))
        .collect();
        let have: Vec<&str> = self.watched.iter().map(|w| w.key.as_str()).collect();
        let now: Vec<&str> = listed.iter().map(|l| l.0.as_str()).collect();
        let Plan { drop, add } = plan(&have, &now);
        self.unwatch_indexes(&drop);
        for (i, (key, control, device_id, pid)) in listed.into_iter().enumerate() {
            if add.binary_search(&i).is_ok() {
                self.watch(key, control, device_id, pid);
            }
        }
    }

    /// The session `key` disconnected: lets its watch go without waiting for the next listing (the object is dead, and a
    /// session that comes under the same key must be watched afresh).
    pub(super) fn forget(&mut self, key: &str) {
        let have: Vec<&str> = self.watched.iter().map(|w| w.key.as_str()).collect();
        let drop = forget(&have, &key);
        self.unwatch_indexes(&drop);
    }

    /// Takes our events off the watched sessions at `drop` (ascending indexes into the watched list).
    fn unwatch_indexes(&mut self, drop: &[usize]) {
        let mut index = 0;
        self.unwatch_where(|_| {
            index += 1;
            drop.binary_search(&(index - 1)).is_ok()
        });
    }

    fn watch(&mut self, key: String, control: IAudioSessionControl, device_id: String, pid: u32) {
        let events: IAudioSessionEvents = SessionEvents {
            jobs: self.jobs.clone(),
            key: key.clone(),
        }
        .into();
        // SAFETY: the events stay registered until `unwatch_where`.
        if unsafe { control.RegisterAudioSessionNotification(&events) }.is_err() {
            return;
        }
        let process = self.processes.get(pid, created_of(pid), process_of);
        self.watched.push(Watched {
            key,
            control,
            events,
            device_id,
            process,
        });
    }

    /// The watched sessions with their state now; a session that cannot answer is left out. `failed`: the error of a
    /// call that failed.
    pub(super) fn read(&self, failed: &mut Option<windows::core::Error>) -> Vec<Session> {
        let mut out = Vec::new();
        for w in &self.watched {
            // SAFETY: plain COM call on an interface this thread owns.
            let state = match unsafe { w.control.GetState() } {
                Ok(s) => s,
                Err(e) => {
                    failed.get_or_insert(e);
                    continue;
                }
            };
            let activity = if state == AudioSessionStateActive {
                Activity::Active
            } else if state == AudioSessionStateExpired {
                Activity::Expired
            } else {
                Activity::Inactive
            };
            out.push(Session {
                device_id: w.device_id.clone(),
                pid: w.process.pid,
                system: false,
                activity,
                image: w.process.image.clone(),
                aumid: w.process.aumid.clone(),
            });
        }
        out
    }

    /// Drops everything this holds: the events and the managers' notifications.
    pub(super) fn release(&mut self) {
        self.unwatch();
        for c in self.captures.drain(..) {
            c.release();
        }
    }
}

/// The instance identifier (`None` when it cannot be read: such a session is not watched, [`keyed`]) and the process id
/// of a session that belongs to an app: not the system sounds session, not expired.
fn app_session(control: &IAudioSessionControl) -> Option<(Option<String>, u32)> {
    let control2 = control.cast::<IAudioSessionControl2>().ok()?;
    // SAFETY: plain COM calls. `S_OK` is "this is the system sounds session".
    let pid = unsafe {
        if control2.IsSystemSoundsSession() == S_OK
            || control.GetState().ok()? == AudioSessionStateExpired
        {
            return None;
        }
        control2.GetProcessId().ok().filter(|pid| *pid != 0)?
    };
    Some((instance_id(&control2), pid))
}

/// `GetSessionInstanceIdentifier`: a string only this session has, the same in every listing.
fn instance_id(control: &IAudioSessionControl2) -> Option<String> {
    // SAFETY: the string is allocated by Core Audio for the caller, read once and freed once.
    unsafe {
        let id = control.GetSessionInstanceIdentifier().ok()?;
        let text = id.to_string().ok().filter(|s| !s.is_empty());
        CoTaskMemFree(Some(id.0.cast()));
        text
    }
}

/// A device id as the wide string the enumerator's calls take.
pub(super) fn wide(id: &str) -> Vec<u16> {
    id.encode_utf16().chain(Some(0)).collect()
}

/// The device with this id.
pub(super) fn device_by_id(enumerator: &IMMDeviceEnumerator, id: &str) -> Option<IMMDevice> {
    let wide = wide(id);
    // SAFETY: `wide` is a NUL-terminated string that outlives the call.
    unsafe { enumerator.GetDevice(PCWSTR(wide.as_ptr())) }.ok()
}
