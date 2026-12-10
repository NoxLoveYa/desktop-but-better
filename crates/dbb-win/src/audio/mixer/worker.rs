//! The worker thread of the mixer: the active render endpoints with our callbacks on their session managers, the sessions
//! of each with our events, and the loop that applies jobs.

use std::collections::HashMap;
use std::sync::atomic::Ordering;
use std::sync::mpsc::{Receiver, Sender};

use windows::{
    core::{Error, Interface, Result},
    Win32::{
        Foundation::S_OK,
        Media::Audio::{
            eRender, IAudioSessionControl, IAudioSessionControl2, IAudioSessionEnumerator,
            IAudioSessionEvents, IAudioSessionManager2, IAudioSessionNotification, IMMDevice,
            IMMDeviceEnumerator, IMMNotificationClient, ISimpleAudioVolume, MMDeviceEnumerator,
            DEVICE_STATE_ACTIVE,
        },
        System::Com::{
            CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_ALL,
            COINIT_MULTITHREADED,
        },
    },
};

use super::events::{Created, DeviceEvents, SessionEvents};
use super::group::{
    diff_ids, group_key, keep, recovery, rows_of, Candidate, Recovery, SessionFacts, SessionState,
};
use super::{lock, Job, Row, RowKey, EVENT_CONTEXT, GENERATION, SHARED};
use crate::audio::app::{Process, Reading};
use crate::audio::device::device_id;
use crate::audio::process::process_of;
use crate::audio::service;

/// A session of an app (or the system sounds) with our events on it.
struct Session {
    control: IAudioSessionControl,
    volume: ISimpleAudioVolume,
    events: IAudioSessionEvents,
    pid: u32,
    system: bool,
    /// The process facts read when the session was scanned (a pid can be reused: every rescan reads them again).
    process: Process,
    group: String,
}

impl Session {
    /// The session as it is now; `None` when it no longer shows (expired, ours, its process gone) or cannot be read.
    fn facts(&self, device_id: &str, own_pid: u32) -> Option<SessionFacts> {
        // SAFETY: plain COM calls on interfaces this thread owns; a session that went away fails and is left out.
        let (state, reading) = unsafe {
            (
                SessionState::from_raw(self.control.GetState().ok()?.0),
                Reading {
                    volume: self.volume.GetMasterVolume().ok()?,
                    muted: self.volume.GetMute().ok()?.as_bool(),
                },
            )
        };
        let candidate = Candidate {
            pid: self.pid,
            state,
            system: self.system,
            process: &self.process,
        };
        keep(&candidate, own_pid).then(|| SessionFacts {
            device_id: device_id.to_string(),
            group: self.group.clone(),
            system: self.system,
            active: state == SessionState::Active,
            process: self.process.clone(),
            display_name: if self.system {
                None
            } else {
                display_name(&self.control)
            },
            reading,
        })
    }
}

/// The display name a session set, when it is not empty.
fn display_name(control: &IAudioSessionControl) -> Option<String> {
    // SAFETY: `GetDisplayName` hands out a string allocated by COM, freed here.
    unsafe {
        let name = control.GetDisplayName().ok()?;
        let s = name.to_string().ok();
        CoTaskMemFree(Some(name.0 as *const _));
        s.map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
    }
}

/// An active render endpoint with our callback on its session manager.
struct Endpoint {
    id: String,
    manager: IAudioSessionManager2,
    created: IAudioSessionNotification,
    sessions: Vec<Session>,
}

impl Endpoint {
    fn unwatch(&mut self) {
        for s in self.sessions.drain(..) {
            // SAFETY: unregisters the events registered by `scan`.
            let _ = unsafe { s.control.UnregisterAudioSessionNotification(&s.events) };
        }
    }

    fn release(mut self) {
        self.unwatch();
        // SAFETY: unregisters what `Core::bind` registered; a failure leaves nothing to undo.
        let _ = unsafe { self.manager.UnregisterSessionNotification(&self.created) };
    }

    /// Reads the sessions again: the old events come off, the sessions that show get new ones.
    fn scan(&mut self, jobs: &Sender<Job>, own_pid: u32, processes: &mut HashMap<u32, Process>) {
        self.unwatch();
        // SAFETY: plain COM calls on the manager's interfaces.
        let Ok(list) = (unsafe { self.manager.GetSessionEnumerator() }) else {
            return;
        };
        let count = unsafe { list.GetCount() }.unwrap_or(0);
        for i in 0..count {
            let session = open_session(&list, i, &self.id, jobs, own_pid, processes);
            self.sessions.extend(session);
        }
    }
}

/// Session `i` of `list`, with our events on it, when it shows.
fn open_session(
    list: &IAudioSessionEnumerator,
    i: i32,
    device_id: &str,
    jobs: &Sender<Job>,
    own_pid: u32,
    processes: &mut HashMap<u32, Process>,
) -> Option<Session> {
    // SAFETY: plain COM calls on the session's interfaces; `S_OK` of `IsSystemSoundsSession` is "this is the system sounds".
    let (control, system, pid, state) = unsafe {
        let control = list.GetSession(i).ok()?;
        let control2 = control.cast::<IAudioSessionControl2>().ok()?;
        let system = control2.IsSystemSoundsSession() == S_OK;
        let state = SessionState::from_raw(control.GetState().ok()?.0);
        (control, system, control2.GetProcessId().ok()?, state)
    };
    if pid == 0 && !system {
        return None;
    }
    let process = if system {
        Process::default()
    } else {
        processes
            .entry(pid)
            .or_insert_with(|| process_of(pid))
            .clone()
    };
    let candidate = Candidate {
        pid,
        state,
        system,
        process: &process,
    };
    if !keep(&candidate, own_pid) {
        return None;
    }
    let volume = control.cast::<ISimpleAudioVolume>().ok()?;
    let events: IAudioSessionEvents = SessionEvents {
        jobs: jobs.clone(),
        device_id: device_id.to_string(),
    }
    .into();
    // SAFETY: the events stay registered until `Endpoint::unwatch`.
    unsafe { control.RegisterAudioSessionNotification(&events) }.ok()?;
    Some(Session {
        control,
        volume,
        events,
        pid,
        system,
        group: group_key(system, &process),
        process,
    })
}

pub(super) struct Core {
    enumerator: IMMDeviceEnumerator,
    client: IMMNotificationClient,
    jobs: Sender<Job>,
    own_pid: u32,
    endpoints: Vec<Endpoint>,
}

impl Core {
    pub(super) fn new(jobs: Sender<Job>) -> Result<Self> {
        // SAFETY: plain COM calls on this MTA thread; the client is unregistered by `Drop`.
        let enumerator: IMMDeviceEnumerator =
            unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)? };
        let client: IMMNotificationClient = DeviceEvents { jobs: jobs.clone() }.into();
        // SAFETY: as above.
        unsafe { enumerator.RegisterEndpointNotificationCallback(&client)? };
        Ok(Self {
            enumerator,
            client,
            jobs,
            own_pid: std::process::id(),
            endpoints: Vec::new(),
        })
    }

    /// The active render endpoints, in the system's order.
    fn active_devices(&self) -> Vec<(String, IMMDevice)> {
        // SAFETY: plain COM calls on the enumerator's interfaces.
        unsafe {
            let Ok(list) = self
                .enumerator
                .EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE)
            else {
                return Vec::new();
            };
            let count = list.GetCount().unwrap_or(0);
            (0..count)
                .filter_map(|i| {
                    let device = list.Item(i).ok()?;
                    Some((device_id(&device)?, device))
                })
                .collect()
        }
    }

    /// Our callback on the session manager of a device, with no session scanned yet.
    fn bind(&self, id: String, device: &IMMDevice) -> Result<Endpoint> {
        // SAFETY: plain COM calls; the callback stays registered until `Endpoint::release`.
        unsafe {
            let manager = device.Activate::<IAudioSessionManager2>(CLSCTX_ALL, None)?;
            let created: IAudioSessionNotification = Created {
                jobs: self.jobs.clone(),
                device_id: id.clone(),
            }
            .into();
            manager.RegisterSessionNotification(&created)?;
            Ok(Endpoint {
                id,
                manager,
                created,
                sessions: Vec::new(),
            })
        }
    }

    /// Follows the set of active render endpoints: the gone ones are released, the new ones bound and scanned.
    pub(super) fn sync(&mut self) {
        let devices = self.active_devices();
        let old: Vec<String> = self.endpoints.iter().map(|e| e.id.clone()).collect();
        let new: Vec<String> = devices.iter().map(|(id, _)| id.clone()).collect();
        let (added, removed) = diff_ids(&old, &new);
        let (gone, kept): (Vec<_>, Vec<_>) = std::mem::take(&mut self.endpoints)
            .into_iter()
            .partition(|e| removed.contains(&e.id));
        self.endpoints = kept;
        for endpoint in gone {
            endpoint.release();
        }
        let mut processes = HashMap::new();
        for (id, device) in devices.iter().filter(|(id, _)| added.contains(id)) {
            match self.bind(id.clone(), device) {
                Ok(mut endpoint) => {
                    endpoint.scan(&self.jobs, self.own_pid, &mut processes);
                    self.endpoints.push(endpoint);
                }
                Err(e) => log::warn!("audio mixer: no sessions on an output device: {e}"),
            }
        }
    }

    /// Scans one endpoint again (a session was created or ended there).
    pub(super) fn rescan(&mut self, device_id: &str) {
        let (jobs, own_pid) = (self.jobs.clone(), self.own_pid);
        if let Some(e) = self.endpoints.iter_mut().find(|e| e.id == device_id) {
            e.scan(&jobs, own_pid, &mut HashMap::new());
        }
    }

    /// The rows now.
    pub(super) fn read(&self) -> Vec<Row> {
        let facts: Vec<SessionFacts> = self
            .endpoints
            .iter()
            .flat_map(|e| e.sessions.iter().map(|s| s.facts(&e.id, self.own_pid)))
            .flatten()
            .collect();
        rows_of(&facts)
    }

    fn sessions_of<'a>(&'a self, key: &'a RowKey) -> impl Iterator<Item = &'a Session> {
        self.endpoints
            .iter()
            .filter(|e| e.id == key.device_id)
            .flat_map(|e| e.sessions.iter())
            .filter(|s| s.group == key.group)
    }

    /// A failed set: asks for the rebuild or the rescan that makes the next one work. The set itself is dropped.
    fn recover(&self, device_id: &str, e: &Error) {
        let job = match recovery(e.code().0) {
            Recovery::Rebuild => Job::Rebuild,
            Recovery::Rescan => Job::Rescan(device_id.to_string()),
            Recovery::Nothing => return,
        };
        let _ = self.jobs.send(job);
    }

    fn set_volume(&self, key: &RowKey, volume: f32) {
        for s in self.sessions_of(key) {
            // SAFETY: plain COM calls; the event context marks them as ours.
            let result = unsafe {
                s.volume
                    .SetMasterVolume(volume, &EVENT_CONTEXT)
                    .and_then(|()| {
                        if volume > 0.0 {
                            s.volume.SetMute(false, &EVENT_CONTEXT)
                        } else {
                            Ok(())
                        }
                    })
            };
            if let Err(e) = result {
                self.recover(&key.device_id, &e);
            }
        }
    }

    fn set_muted(&self, key: &RowKey, muted: bool) {
        for s in self.sessions_of(key) {
            // SAFETY: as in `set_volume`.
            if let Err(e) = unsafe { s.volume.SetMute(muted, &EVENT_CONTEXT) } {
                self.recover(&key.device_id, &e);
            }
        }
    }

    /// Applies a set job and returns the row and how many queued jobs it stands for (for [`super::Shared::applied`]).
    fn apply_set(
        &self,
        job: Job,
        queue: &Receiver<Job>,
        next: &mut Option<Job>,
    ) -> Option<(RowKey, u32)> {
        match job {
            Job::SetVolume(key, v) => {
                let (v, n) = coalesce(queue, &key, v, next);
                self.set_volume(&key, v);
                Some((key, n))
            }
            Job::SetMuted(key, m) => {
                self.set_muted(&key, m);
                Some((key, 1))
            }
            _ => None,
        }
    }
}

impl Drop for Core {
    fn drop(&mut self) {
        for endpoint in self.endpoints.drain(..) {
            endpoint.release();
        }
        // SAFETY: unregisters the client registered by `Core::new`.
        let _ = unsafe {
            self.enumerator
                .UnregisterEndpointNotificationCallback(&self.client)
        };
    }
}

/// The last of the set-volume jobs of `key` queued right behind `volume`, and how many jobs that stands for. The first job
/// of another kind or row stays in `next`.
pub(super) fn coalesce(
    queue: &Receiver<Job>,
    key: &RowKey,
    mut volume: f32,
    next: &mut Option<Job>,
) -> (f32, u32) {
    let mut jobs = 1;
    loop {
        match queue.try_recv() {
            Ok(Job::SetVolume(k, v)) if k == *key => {
                volume = v;
                jobs += 1;
            }
            Ok(other) => {
                *next = Some(other);
                break;
            }
            Err(_) => break,
        }
    }
    (volume, jobs)
}

/// The loop's state.
struct Run<'a> {
    queue: &'a Receiver<Job>,
    jobs: &'a Sender<Job>,
    generation: u64,
    notify: &'a dyn Fn(),
    /// `None` after a rebuild that found no Core Audio: the next rebuild tries again.
    core: Option<Core>,
    published: Vec<Row>,
    next: Option<Job>,
}

impl Run<'_> {
    fn current(&self) -> bool {
        GENERATION.load(Ordering::SeqCst) == self.generation
    }

    fn applied(&self, key: &RowKey, n: u32) {
        let mut shared = lock(&SHARED);
        if self.current() {
            shared.applied(key, n);
        }
    }

    /// Applies one job. `false`: the loop ends.
    fn handle(&mut self, job: Job) -> bool {
        match job {
            Job::Stop => return false,
            Job::Devices => self.core.iter_mut().for_each(Core::sync),
            Job::Rescan(id) => self.core.iter_mut().for_each(|c| c.rescan(&id)),
            Job::Changed => {}
            Job::Rebuild => {
                // The old objects go first: the new ones register on the same system objects.
                self.core = None;
                self.core = Core::new(self.jobs.clone()).ok();
                self.next = Some(Job::Devices);
            }
            set @ (Job::SetVolume(..) | Job::SetMuted(..)) => {
                let done = match &self.core {
                    Some(core) => core.apply_set(set, self.queue, &mut self.next),
                    None => None,
                };
                if let Some((key, n)) = done {
                    self.applied(&key, n);
                }
            }
        }
        true
    }

    /// Publishes the rows read now. `false`: this worker is not the current one any more.
    fn publish(&mut self) -> bool {
        let read = self.core.as_ref().map(Core::read).unwrap_or_default();
        let changed = {
            let mut shared = lock(&SHARED);
            // Checked under the lock: `stop` moves the generation on before it clears the rows.
            if !self.current() {
                return false;
            }
            shared.publish(read);
            shared.rows != self.published && {
                self.published = shared.rows.clone();
                true
            }
        };
        if changed {
            (self.notify)();
        }
        true
    }

    fn run(&mut self) {
        self.next = Some(Job::Devices);
        while self.current() {
            let job = match self.next.take() {
                Some(j) => j,
                // Blocks until a callback or the UI sends a job: no timer, no polling.
                None => match self.queue.recv() {
                    Ok(j) => j,
                    Err(_) => break,
                },
            };
            if !self.handle(job) || !self.publish() {
                break;
            }
        }
    }
}

pub(super) fn worker(
    queue: Receiver<Job>,
    jobs: Sender<Job>,
    generation: u64,
    notify: Box<dyn Fn() + Send>,
) {
    // SAFETY: balanced by the `CoUninitialize` below.
    let com = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_ok();
    let rebuild = jobs.clone();
    let watch = service::watch(move || {
        let _ = rebuild.send(Job::Rebuild);
    });
    match Core::new(jobs.clone()) {
        Ok(core) => Run {
            queue: &queue,
            jobs: &jobs,
            generation,
            notify: &*notify,
            core: Some(core),
            published: Vec::new(),
            next: None,
        }
        .run(),
        Err(e) => log::warn!("audio mixer: no Core Audio: {e}; the app rows stay hidden"),
    }
    drop(watch);
    if com {
        // SAFETY: balances the successful `CoInitializeEx`; every COM object of the worker is gone.
        unsafe { CoUninitialize() };
    }
}
