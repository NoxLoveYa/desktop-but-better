//! The app behind a media session: its name and icon (`docs/media-player.md` 4.6).
//!
//! From the session's AUMID, first match wins:
//!
//! 1. a running app of the window model with that AUMID, or, for an AUMID ending in `.exe`, one whose image has that file
//!    name: its icon and what "Open" activates. Its name is the apps folder's display name when the worker has it, else
//!    the image's file name;
//! 2. `shell:AppsFolder\<aumid>` (packaged apps, and unpackaged apps whose Start shortcut carries the AUMID): its display
//!    name and icon;
//! 3. the AUMID itself, without `.exe` and without a package suffix, and no icon.
//!
//! The apps folder's display name is read by one short-lived worker (the shell and the disk are not for the UI thread),
//! which posts `WM_APP_MEDIA` for each answer; an answer is cached by AUMID. Until it comes the name is the plain one.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Mutex;

use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED};

use crate::apps::launch::Target;
use crate::apps::{AppId, Hwnd};
use crate::top_bar::names;

/// More names than this in the cache and it starts over (a session never has this many players).
const MAX_CACHED: usize = 128;
/// Requests that wait for the worker; more are dropped (asked again at the next state change).
const MAX_QUEUED: usize = 16;

/// A running app of the window model, as far as the match needs it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RunningApp {
    pub id: AppId,
}

/// What the bar and the popover show of the app behind a session.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Source {
    pub name: String,
    /// What the icon is drawn from (`apps::icons`); `None`: no icon, the bar shows `Glyph::MusicNote`.
    pub icon: Option<Target>,
    /// The running app "Open <app>" activates; `None`: launch `shell:AppsFolder\<aumid>`.
    pub running: Option<AppId>,
}

/// The running app that publishes `aumid`.
pub fn find_running<'a>(aumid: &str, apps: &'a [RunningApp]) -> Option<&'a RunningApp> {
    let aumid = aumid.trim();
    let by_aumid = AppId::from_aumid(aumid);
    let lower = aumid.to_lowercase();
    let image = lower.ends_with(".exe").then(|| format!("\\{lower}"));
    apps.iter().find(|a| {
        by_aumid.as_ref() == Some(&a.id)
            || matches!((&a.id, &image), (AppId::Path(p), Some(file)) if p.ends_with(file.as_str()))
    })
}

/// How "Open <app>" goes (docs/media-player.md 6.1).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Open {
    /// The app runs: bring this window of it to the front.
    Focus(Hwnd),
    /// The app does not run (or has no window the shell knows): start it.
    Launch,
}

/// What "Open" does for the source app `running` (`Source::running`), given the front window of each running app.
pub fn open_way(running: Option<&AppId>, fronts: &[(AppId, Hwnd)]) -> Open {
    running
        .and_then(|id| fronts.iter().find(|(app, _)| app == id))
        .map_or(Open::Launch, |(_, hwnd)| Open::Focus(*hwnd))
}

/// The name and icon of the app behind `aumid`: `running` is [`find_running`]'s answer, `folder` the apps folder's
/// display name when it is known.
pub fn resolve(aumid: &str, running: Option<&RunningApp>, folder: Option<&str>) -> Source {
    let folder = folder.map(str::trim).filter(|n| !n.is_empty());
    if let Some(app) = running {
        let icon = match &app.id {
            AppId::Path(p) => Some(Target::from_path(p.clone())),
            AppId::Aumid(_) => Some(Target::from_aumid(aumid.trim())),
            AppId::Process(_) => None,
        };
        let name = match (folder, &app.id) {
            (Some(n), _) => n.to_string(),
            (None, AppId::Path(_)) => names::fallback(&app.id, None),
            (None, _) => plain_name(aumid),
        };
        return Source {
            name,
            icon,
            running: Some(app.id.clone()),
        };
    }
    match folder {
        Some(n) => Source {
            name: n.to_string(),
            icon: Some(Target::from_aumid(aumid.trim())),
            running: None,
        },
        None => Source {
            name: plain_name(aumid),
            icon: None,
            running: None,
        },
    }
}

/// The AUMID as a name: the app part of `Family!App`, the package name of a family without one, no `.exe`, no publisher
/// id. An empty AUMID is "Media".
pub fn plain_name(aumid: &str) -> String {
    let s = aumid.trim();
    let part = match s.rsplit_once('!') {
        // `Family!App`: the app part, unless it is the generic "App" most packages use.
        Some((_, app)) if !app.is_empty() && !app.eq_ignore_ascii_case("app") => app,
        Some((family, _)) => family,
        None => s,
    };
    // `Name_8wekyb3d8bbwe`: a package family's publisher id is 13 lower-case letters and digits.
    let part = match part.rsplit_once('_') {
        Some((name, id))
            if !name.is_empty()
                && id.len() == 13
                && id
                    .chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit()) =>
        {
            name
        }
        _ => part,
    };
    let stem = match part.len().checked_sub(4).and_then(|at| part.get(at..)) {
        Some(ext) if ext.eq_ignore_ascii_case(".exe") => &part[..part.len() - 4],
        _ => part,
    };
    if stem.is_empty() {
        "Media".to_string()
    } else {
        stem.to_string()
    }
}

// --- the name worker ---------------------------------------------------------------------------------------------------

/// What the worker shares with the UI thread.
#[derive(Default)]
struct Shared {
    queue: VecDeque<String>,
    /// Resolved names the UI thread has not taken yet (`None`: the apps folder does not know the AUMID).
    ready: Vec<(String, Option<String>)>,
    running: bool,
}

static SHARED: Mutex<Shared> = Mutex::new(Shared {
    queue: VecDeque::new(),
    ready: Vec::new(),
    running: false,
});

fn shared() -> std::sync::MutexGuard<'static, Shared> {
    SHARED.lock().unwrap_or_else(|e| e.into_inner())
}

/// The apps folder names by AUMID, and the running apps the last update saw.
pub struct Sources {
    folder: HashMap<String, Option<String>>,
    asked: HashSet<String>,
    apps: Vec<RunningApp>,
    /// Hands an AUMID to the worker; `false`: turned away. The tests give one that does not touch the shell.
    ask: fn(&str) -> bool,
}

impl Default for Sources {
    fn default() -> Self {
        Self::new(ask)
    }
}

impl Sources {
    pub fn new(ask: fn(&str) -> bool) -> Self {
        Self {
            folder: HashMap::new(),
            asked: HashSet::new(),
            apps: Vec::new(),
            ask,
        }
    }

    /// The window model changed (or a state came): `apps` are the running ones. `true` when that moves a source.
    pub fn set_apps(&mut self, apps: Vec<RunningApp>) -> bool {
        if apps == self.apps {
            return false;
        }
        self.apps = apps;
        true
    }

    /// The name and icon of `aumid`; a name that is not known yet is asked of the worker.
    pub fn source(&mut self, aumid: &str) -> Source {
        if !self.folder.contains_key(aumid)
            && self.asked.insert(aumid.to_string())
            && !(self.ask)(aumid)
        {
            // Turned away: asked again at the next call.
            self.asked.remove(aumid);
        }
        let folder = self.folder.get(aumid).and_then(|n| n.as_deref());
        resolve(aumid, find_running(aumid, &self.apps), folder)
    }

    /// Takes what the worker resolved; `true` when there is something new (the bar and the popover draw again).
    pub fn take_ready(&mut self) -> bool {
        let ready = std::mem::take(&mut shared().ready);
        if ready.is_empty() {
            return false;
        }
        for (aumid, name) in ready {
            log::debug!("media source {aumid}: {name:?}");
            self.store(aumid, name);
        }
        true
    }

    /// Keeps the apps folder's answer for `aumid` (`None`: it does not know it).
    pub fn store(&mut self, aumid: String, name: Option<String>) {
        self.asked.remove(&aumid);
        if self.folder.len() >= MAX_CACHED {
            self.folder.clear();
        }
        self.folder.insert(aumid, name);
    }
}

/// Queues `aumid` for the worker and starts it when it is not running. `false` when the queue is full.
fn ask(aumid: &str) -> bool {
    let start = {
        let mut s = shared();
        if s.queue.len() >= MAX_QUEUED {
            return false;
        }
        s.queue.push_back(aumid.to_string());
        !std::mem::replace(&mut s.running, true)
    };
    if start {
        if let Err(e) = std::thread::Builder::new()
            .name("dbb-media-names".into())
            .spawn(worker)
        {
            log::warn!("media names worker: {e}");
            let mut s = shared();
            s.running = false;
            s.queue.clear();
            return false;
        }
    }
    true
}

/// Resolves what is queued, then ends (the next ask starts it again).
fn worker() {
    // SAFETY: balanced below; the shell's item handlers expect an STA.
    let com = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.is_ok();
    loop {
        let job = {
            let mut s = shared();
            let job = s.queue.pop_front();
            if job.is_none() {
                s.running = false;
            }
            job
        };
        let Some(aumid) = job else { break };
        let name =
            std::panic::catch_unwind(|| names::apps_folder_name(&aumid)).unwrap_or_else(|_| {
                log::error!("resolving the name of {aumid} panicked");
                None
            });
        let name = name.map(|n| n.trim().to_string()).filter(|n| !n.is_empty());
        shared().ready.push((aumid, name));
        crate::msgs::post_media();
    }
    if com {
        // SAFETY: pairs with the successful `CoInitializeEx` above.
        unsafe { CoUninitialize() };
    }
}
