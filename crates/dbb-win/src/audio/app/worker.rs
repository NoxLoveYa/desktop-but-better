//! The worker thread of the per-app volume: the default device's session manager and master volume with our callbacks,
//! the watched sessions of the target app, and the loop that applies jobs.

use std::collections::HashMap;
use std::sync::atomic::Ordering;
use std::sync::mpsc::{Receiver, Sender};

use windows::{
    core::{Interface, Result, PWSTR},
    Win32::{
        Foundation::{CloseHandle, ERROR_SUCCESS, S_OK},
        Media::Audio::{
            eConsole, eRender,
            Endpoints::{IAudioEndpointVolume, IAudioEndpointVolumeCallback},
            IAudioSessionControl, IAudioSessionControl2, IAudioSessionEvents,
            IAudioSessionManager2, IAudioSessionNotification, IMMDeviceEnumerator,
            IMMNotificationClient, ISimpleAudioVolume, MMDeviceEnumerator,
        },
        Storage::Packaging::Appx::GetApplicationUserModelId,
        System::{
            Com::{
                CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_ALL, COINIT_MULTITHREADED,
            },
            Threading::{
                OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32,
                PROCESS_QUERY_LIMITED_INFORMATION,
            },
        },
    },
};

use super::events::{Created, DeviceEvents, MasterEvents, SessionEvents};
use super::pick::{level_of, matches, Level, Process, Reading, Scope, Target};
use super::{lock, Job, EVENT_CONTEXT, GENERATION, SHARED};
use crate::audio::worker::device_id;

/// A session of the target app with our events on it.
struct Watched {
    control: IAudioSessionControl,
    volume: ISimpleAudioVolume,
    events: IAudioSessionEvents,
}

/// The default device with our callbacks on its session manager and its master volume.
struct Bound {
    id: String,
    manager: IAudioSessionManager2,
    created: IAudioSessionNotification,
    master: IAudioEndpointVolume,
    master_events: IAudioEndpointVolumeCallback,
}

impl Bound {
    fn release(self) {
        // SAFETY: unregisters what `Core::bind` registered; a failure leaves nothing to undo.
        unsafe {
            let _ = self.manager.UnregisterSessionNotification(&self.created);
            let _ = self
                .master
                .UnregisterControlChangeNotify(&self.master_events);
        }
    }
}

struct Core {
    enumerator: IMMDeviceEnumerator,
    client: IMMNotificationClient,
    jobs: Sender<Job>,
    target: Target,
    bound: Option<Bound>,
    watched: Vec<Watched>,
}

impl Core {
    fn new(jobs: Sender<Job>, target: Target) -> Result<Self> {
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
            target,
            bound: None,
            watched: Vec::new(),
        })
    }

    /// Follows the default output device: the callbacks move to the new one when it changed.
    fn bind(&mut self) {
        // SAFETY: plain COM calls; every interface is owned by this thread's objects.
        let device = unsafe { self.enumerator.GetDefaultAudioEndpoint(eRender, eConsole) }
            .ok()
            .and_then(|d| device_id(&d).map(|id| (d, id)));
        if let (Some(b), Some((_, id))) = (&self.bound, &device) {
            if b.id == *id {
                return;
            }
        }
        self.unwatch();
        if let Some(old) = self.bound.take() {
            old.release();
        }
        let Some((device, id)) = device else { return };
        // SAFETY: as above; the callbacks stay registered until `Bound::release`.
        let bound = unsafe {
            (|| {
                let manager = device.Activate::<IAudioSessionManager2>(CLSCTX_ALL, None)?;
                let master = device.Activate::<IAudioEndpointVolume>(CLSCTX_ALL, None)?;
                let created: IAudioSessionNotification = Created {
                    jobs: self.jobs.clone(),
                }
                .into();
                let master_events: IAudioEndpointVolumeCallback = MasterEvents {
                    jobs: self.jobs.clone(),
                }
                .into();
                manager.RegisterSessionNotification(&created)?;
                if let Err(e) = master.RegisterControlChangeNotify(&master_events) {
                    let _ = manager.UnregisterSessionNotification(&created);
                    return Err(e);
                }
                Ok(Bound {
                    id,
                    manager,
                    created,
                    master,
                    master_events,
                })
            })()
        };
        match bound {
            Ok(b) => self.bound = Some(b),
            Err(e) => log::warn!("audio app: the default output device has no sessions: {e}"),
        }
    }

    fn unwatch(&mut self) {
        for w in self.watched.drain(..) {
            // SAFETY: unregisters the events registered by `rescan`.
            let _ = unsafe { w.control.UnregisterAudioSessionNotification(&w.events) };
        }
    }

    /// Watches the sessions of the target app again (a session came or went, or the target changed).
    fn rescan(&mut self) {
        self.unwatch();
        let Some(b) = &self.bound else { return };
        // SAFETY: plain COM calls on the manager's interfaces.
        let list = unsafe { b.manager.GetSessionEnumerator() };
        let Ok(list) = list else { return };
        let count = unsafe { list.GetCount() }.unwrap_or(0);
        let mut processes: HashMap<u32, Process> = HashMap::new();
        for i in 0..count {
            let Some((control, control2)) = (unsafe { list.GetSession(i) })
                .ok()
                .and_then(|c| c.cast::<IAudioSessionControl2>().ok().map(|c2| (c, c2)))
            else {
                continue;
            };
            // SAFETY: as above. `S_OK` is "this is the system sounds session".
            let (system, pid) =
                unsafe { (control2.IsSystemSoundsSession(), control2.GetProcessId()) };
            let Ok(pid) = pid else { continue };
            if system == S_OK || pid == 0 {
                continue;
            }
            let process = processes.entry(pid).or_insert_with(|| process_of(pid));
            if !matches(&self.target, process) {
                continue;
            }
            let Ok(volume) = control.cast::<ISimpleAudioVolume>() else {
                continue;
            };
            let events: IAudioSessionEvents = SessionEvents {
                jobs: self.jobs.clone(),
            }
            .into();
            // SAFETY: the events stay registered until `unwatch`.
            if unsafe { control.RegisterAudioSessionNotification(&events) }.is_ok() {
                self.watched.push(Watched {
                    control,
                    volume,
                    events,
                });
            }
        }
    }

    /// The level now: the watched sessions', else the master volume's.
    fn read(&self) -> Option<Level> {
        // SAFETY: plain COM calls on interfaces this thread owns; a session that went away fails and is left out.
        let app: Vec<Reading> = self
            .watched
            .iter()
            .filter_map(|w| unsafe {
                Some(Reading {
                    volume: w.volume.GetMasterVolume().ok()?,
                    muted: w.volume.GetMute().ok()?.as_bool(),
                })
            })
            .collect();
        let master = self.bound.as_ref().and_then(|b| unsafe {
            Some(Reading {
                volume: b.master.GetMasterVolumeLevelScalar().ok()?,
                muted: b.master.GetMute().ok()?.as_bool(),
            })
        });
        level_of(&app, master)
    }

    /// Who a set job would reach now: the watched sessions, else the output device.
    fn scope(&self) -> Scope {
        scope_of(self.watched.is_empty())
    }

    /// Applies a set job and returns how many queued jobs it stands for (for [`super::Shared::applied`]). A job aimed at
    /// the other scope (a rescan moved the sessions in between) is dropped, not redirected: the read that follows shows
    /// the real level.
    fn apply_set(&mut self, job: Job, queue: &Receiver<Job>, next: &mut Option<Job>) -> u32 {
        match job {
            Job::SetVolume(v, scope) => {
                let (v, n) = coalesce(queue, v, scope, next);
                if scope == self.scope() {
                    self.set_volume(v);
                }
                n
            }
            Job::SetMuted(m, scope) => {
                if scope == self.scope() {
                    self.set_muted(m);
                }
                1
            }
            _ => 0,
        }
    }

    fn set_volume(&mut self, volume: f32) {
        // SAFETY: plain COM calls; the event context marks them as ours.
        unsafe {
            if self.watched.is_empty() {
                let Some(b) = &self.bound else { return };
                let _ = b.master.SetMasterVolumeLevelScalar(volume, &EVENT_CONTEXT);
                if volume > 0.0 {
                    let _ = b.master.SetMute(false, &EVENT_CONTEXT);
                }
                return;
            }
            for w in &self.watched {
                let _ = w.volume.SetMasterVolume(volume, &EVENT_CONTEXT);
                if volume > 0.0 {
                    let _ = w.volume.SetMute(false, &EVENT_CONTEXT);
                }
            }
        }
    }

    fn set_muted(&mut self, muted: bool) {
        // SAFETY: as in `set_volume`.
        unsafe {
            if self.watched.is_empty() {
                if let Some(b) = &self.bound {
                    let _ = b.master.SetMute(muted, &EVENT_CONTEXT);
                }
                return;
            }
            for w in &self.watched {
                let _ = w.volume.SetMute(muted, &EVENT_CONTEXT);
            }
        }
    }
}

impl Drop for Core {
    fn drop(&mut self) {
        self.unwatch();
        if let Some(b) = self.bound.take() {
            b.release();
        }
        // SAFETY: unregisters the client registered by `Core::new`.
        let _ = unsafe {
            self.enumerator
                .UnregisterEndpointNotificationCallback(&self.client)
        };
    }
}

/// The scope a set job reaches when the worker watches no session (`watched_empty`) or some.
pub(super) fn scope_of(watched_empty: bool) -> Scope {
    if watched_empty {
        Scope::System
    } else {
        Scope::App
    }
}

/// The last of the set-volume jobs of `scope` queued right behind `volume`, and how many jobs that stands for. The first
/// job of another kind or scope stays in `next`.
pub(super) fn coalesce(
    queue: &Receiver<Job>,
    mut volume: f32,
    scope: Scope,
    next: &mut Option<Job>,
) -> (f32, u32) {
    let mut jobs = 1;
    loop {
        match queue.try_recv() {
            Ok(Job::SetVolume(v, s)) if s == scope => {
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

pub(super) fn worker(
    queue: Receiver<Job>,
    jobs: Sender<Job>,
    generation: u64,
    target: Target,
    notify: Box<dyn Fn() + Send>,
) {
    let current = || GENERATION.load(Ordering::SeqCst) == generation;
    let applied = |n: u32| {
        let mut shared = lock(&SHARED);
        if current() {
            shared.applied(n);
        }
    };
    // SAFETY: balanced by the `CoUninitialize` below.
    let com = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_ok();
    match Core::new(jobs, target) {
        Ok(mut core) => {
            let mut published = None;
            let mut next = Some(Job::Rescan { device: true });
            while current() {
                let job = match next.take() {
                    Some(j) => j,
                    // Blocks until a callback or the UI sends a job: no timer, no polling.
                    None => match queue.recv() {
                        Ok(j) => j,
                        Err(_) => break,
                    },
                };
                match job {
                    Job::Stop => break,
                    Job::Target(t) => {
                        core.target = t;
                        core.rescan();
                        // `start` cleared the level for the new app: whatever it reads now is published, also when it
                        // equals the old app's.
                        published = None;
                    }
                    Job::Rescan { device } => {
                        if device {
                            core.bind();
                        }
                        core.rescan();
                    }
                    Job::Changed => {}
                    set @ (Job::SetVolume(..) | Job::SetMuted(..)) => {
                        applied(core.apply_set(set, &queue, &mut next));
                    }
                }
                let read = core.read();
                let changed = {
                    let mut shared = lock(&SHARED);
                    // Checked under the lock: `stop` moves the generation on before it clears the level.
                    if !current() {
                        break;
                    }
                    shared.publish(read);
                    shared.level != published && {
                        published = shared.level;
                        true
                    }
                };
                if changed {
                    notify();
                }
            }
        }
        Err(e) => log::warn!("audio app: no Core Audio: {e}; the volume row stays hidden"),
    }
    if com {
        // SAFETY: balances the successful `CoInitializeEx`; every COM object of the worker is gone.
        unsafe { CoUninitialize() };
    }
}

// --- the processes ---------------------------------------------------------------------------------------------------

/// What matching needs of process `pid`: its image path and, for a packaged one, its AUMID.
fn process_of(pid: u32) -> Process {
    let mut process = Process {
        pid,
        image: None,
        aumid: None,
    };
    // SAFETY: the handle is closed before returning; the buffers outlive the calls and the lengths are their capacities.
    unsafe {
        let Ok(handle) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
            return process;
        };
        let mut path = [0u16; 1024];
        let mut len = path.len() as u32;
        if QueryFullProcessImageNameW(
            handle,
            PROCESS_NAME_WIN32,
            PWSTR(path.as_mut_ptr()),
            &mut len,
        )
        .is_ok()
        {
            process.image = Some(String::from_utf16_lossy(&path[..len as usize]));
        }
        let mut id = [0u16; 130]; // APPLICATION_USER_MODEL_ID_MAX_LENGTH
        let mut len = id.len() as u32;
        if GetApplicationUserModelId(handle, &mut len, Some(PWSTR(id.as_mut_ptr())))
            == ERROR_SUCCESS
            && len >= 2
        {
            let s = String::from_utf16_lossy(&id[..len as usize - 1]);
            process.aumid = Some(s.trim().to_string()).filter(|s| !s.is_empty());
        }
        let _ = CloseHandle(handle);
    }
    process
}
