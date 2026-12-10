//! The capture sessions of the microphone worker: a session manager on every active capture endpoint with our
//! notification, and our events on each session that is not the system sounds one (`docs/audio-items.md` 5.2).

use std::collections::HashMap;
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
        System::Com::CLSCTX_ALL,
    },
};

use crate::audio::app::Process;
use crate::audio::mic::events::{Created, SessionEvents};
use crate::audio::mic::{Activity, Job, Session};
use crate::audio::process::process_of;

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
    control: IAudioSessionControl,
    events: IAudioSessionEvents,
    device_id: String,
    process: Process,
}

pub(super) struct Sessions {
    jobs: Sender<Job>,
    captures: Vec<Capture>,
    watched: Vec<Watched>,
}

impl Sessions {
    pub(super) fn new(jobs: Sender<Job>) -> Self {
        Self {
            jobs,
            captures: Vec::new(),
            watched: Vec::new(),
        }
    }

    /// Follows the active capture endpoints (`ids` and their devices): a manager for each new one, none for a gone one.
    /// Call [`Sessions::unwatch`] before it.
    pub(super) fn follow(&mut self, endpoints: &[(IMMDevice, String)]) {
        let (keep, gone): (Vec<Capture>, Vec<Capture>) = std::mem::take(&mut self.captures)
            .into_iter()
            .partition(|c| endpoints.iter().any(|(_, id)| *id == c.id));
        for c in gone {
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

    pub(super) fn unwatch(&mut self) {
        for w in self.watched.drain(..) {
            // SAFETY: unregisters the events registered by `watch`.
            let _ = unsafe { w.control.UnregisterAudioSessionNotification(&w.events) };
        }
    }

    /// Watches the sessions of every capture endpoint (the system sounds session and expired ones excepted). Call
    /// [`Sessions::unwatch`] before it.
    pub(super) fn watch(&mut self) {
        let mut processes: HashMap<u32, Process> = HashMap::new();
        let mut found = Vec::new();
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
                let Some(pid) = app_pid(&control) else {
                    continue;
                };
                let process = processes
                    .entry(pid)
                    .or_insert_with(|| process_of(pid))
                    .clone();
                found.push((control, capture.id.clone(), process));
            }
        }
        for (control, device_id, process) in found {
            let events: IAudioSessionEvents = SessionEvents {
                jobs: self.jobs.clone(),
            }
            .into();
            // SAFETY: the events stay registered until `unwatch`.
            if unsafe { control.RegisterAudioSessionNotification(&events) }.is_ok() {
                self.watched.push(Watched {
                    control,
                    events,
                    device_id,
                    process,
                });
            }
        }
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

/// The process id of a session that belongs to an app: not the system sounds session, not expired.
fn app_pid(control: &IAudioSessionControl) -> Option<u32> {
    let control2 = control.cast::<IAudioSessionControl2>().ok()?;
    // SAFETY: plain COM calls. `S_OK` is "this is the system sounds session".
    unsafe {
        if control2.IsSystemSoundsSession() == S_OK
            || control.GetState().ok()? == AudioSessionStateExpired
        {
            return None;
        }
        control2.GetProcessId().ok().filter(|pid| *pid != 0)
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
