//! The display name of an app, for the top bar's app name (docs/shell-design.md 6.4): the name Windows shows for the
//! window's AppUserModelID (`shell:AppsFolder\<aumid>`), else the `FileDescription` of the process image, else the
//! image's file name or the id's last part.
//!
//! Resolving touches the shell and the disk (a few milliseconds, hundreds for the first packaged app or an image that
//! is not in the file cache), so it never runs on the UI thread: the first ask for an app answers with the plain name
//! of its image at once and hands the real resolving to one worker thread, which posts [`WM_APP_NAMES`] when it has
//! an answer ([`Names::take_ready`]). An answer is cached by app id, so the work happens once per app.

use std::collections::{HashMap, HashSet, VecDeque};
use std::ffi::c_void;
use std::sync::Mutex;

use windows::{
    core::PCWSTR,
    Win32::{
        Foundation::{HWND, LPARAM, WPARAM},
        Storage::FileSystem::{GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW},
        System::Com::{
            CoInitializeEx, CoTaskMemFree, CoUninitialize, IBindCtx, COINIT_APARTMENTTHREADED,
        },
        UI::{
            Shell::{IShellItem, SHCreateItemFromParsingName, SIGDN_NORMALDISPLAY},
            WindowsAndMessaging::{PostMessageW, WM_APP},
        },
    },
};

use crate::apps::{identity, AppId, Hwnd};

/// More apps than this in the cache and it starts over (a session never has this many front apps).
const MAX_CACHED: usize = 256;
/// Requests that wait for the worker; more are dropped (the app keeps its plain name until it is asked for again).
const MAX_QUEUED: usize = 32;

/// The worker resolved a name: the app takes it with [`Names::take_ready`] (between the dock's `0x41..` and the menus'
/// `0x70..`, next to the other top bar messages).
pub const WM_APP_NAMES: u32 = WM_APP + 0x62;

/// What the worker shares with the UI thread.
#[derive(Default)]
struct Shared {
    /// Apps waiting for the worker, with the window to read.
    queue: VecDeque<(AppId, Hwnd)>,
    /// Resolved names the UI thread has not taken yet.
    ready: Vec<(AppId, String)>,
    /// The worker thread is alive.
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

/// Display names by app id.
#[derive(Default)]
pub struct Names {
    cache: HashMap<AppId, String>,
    /// Apps handed to the worker whose answer is not taken yet (each is asked once).
    asked: HashSet<AppId>,
}

impl Names {
    /// The name of app `id`, whose window `hwnd` is used to read the AUMID and the process. An app that is not known
    /// yet gets the plain name of its image now (no waiting) and the real one when the worker is done.
    pub fn name(&mut self, id: &AppId, hwnd: Hwnd) -> String {
        if let Some(n) = self.cache.get(id) {
            return n.clone();
        }
        let plain = fallback(
            id,
            identity::image_path(identity::process_id(HWND(hwnd as *mut c_void))).as_deref(),
        );
        if self.asked.insert(id.clone()) && !ask(id, hwnd) {
            // Turned away: asked again at the next front change.
            self.asked.remove(id);
        }
        plain
    }

    /// Takes the names the worker resolved; `true` when there are new ones (the bars draw their front apps again).
    pub fn take_ready(&mut self) -> bool {
        let ready = std::mem::take(&mut shared().ready);
        if ready.is_empty() {
            return false;
        }
        for (id, name) in ready {
            log::debug!("app name of {id:?}: {name:?}");
            self.asked.remove(&id);
            if self.cache.len() >= MAX_CACHED {
                self.cache.clear();
            }
            self.cache.insert(id, name);
        }
        true
    }
}

/// Queues `id` for the worker and starts it when it is not running. `false` when the queue is full.
fn ask(id: &AppId, hwnd: Hwnd) -> bool {
    let start = {
        let mut s = shared();
        if s.queue.len() >= MAX_QUEUED {
            return false;
        }
        s.queue.push_back((id.clone(), hwnd));
        !std::mem::replace(&mut s.running, true)
    };
    if start {
        if let Err(e) = std::thread::Builder::new()
            .name("dbb-names".into())
            .spawn(worker)
        {
            log::warn!("app names worker: {e}");
            let mut s = shared();
            s.running = false;
            s.queue.clear();
            return false;
        }
    }
    true
}

/// The worker: resolves what is queued, then ends (it is started again by the next ask).
fn worker() {
    // SAFETY: balanced below; the shell's item and property handlers expect an STA.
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
        let Some((id, hwnd)) = job else { break };
        let name = std::panic::catch_unwind(|| resolve(&id, hwnd)).unwrap_or_else(|_| {
            log::error!("resolving the name of {id:?} panicked");
            fallback(&id, None)
        });
        shared().ready.push((id, name));
        let app = crate::msgs::app_hwnd();
        if app != 0 {
            // SAFETY: a plain call; a window that is gone makes it fail, which is fine.
            let _ = unsafe {
                PostMessageW(
                    Some(HWND(app as *mut c_void)),
                    WM_APP_NAMES,
                    WPARAM(0),
                    LPARAM(0),
                )
            };
        }
    }
    if com {
        // SAFETY: pairs with the successful `CoInitializeEx` above.
        unsafe { CoUninitialize() };
    }
}

fn resolve(id: &AppId, hwnd: Hwnd) -> String {
    let h = HWND(hwnd as *mut c_void);
    if let Some(name) = identity::window_aumid(h)
        .and_then(|a| apps_folder_name(&a))
        .and_then(|n| clean(&n))
    {
        return name;
    }
    let path = identity::image_path(identity::process_id(h));
    if let Some(name) = path
        .as_deref()
        .and_then(file_description)
        .and_then(|n| clean(&n))
    {
        return name;
    }
    fallback(id, path.as_deref())
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// A name without surrounding blanks; `None` when nothing is left.
fn clean(raw: &str) -> Option<String> {
    let s = raw.trim();
    (!s.is_empty()).then(|| s.to_string())
}

/// The name Windows shows for an AUMID in its apps folder (Start, "All apps"), when the app is in it. An empty AUMID
/// (some windows have the property set to "") is `shell:AppsFolder\` itself, the folder named "Applications".
pub(crate) fn apps_folder_name(aumid: &str) -> Option<String> {
    let aumid = aumid.trim();
    if aumid.is_empty() {
        return None;
    }
    let path = wide(&format!("shell:AppsFolder\\{aumid}"));
    // SAFETY: `path` lives through the call; the string the call returns is freed once, after it is copied.
    unsafe {
        let item: IShellItem =
            SHCreateItemFromParsingName(PCWSTR(path.as_ptr()), None::<&IBindCtx>).ok()?;
        let name = item.GetDisplayName(SIGDN_NORMALDISPLAY).ok()?;
        let s = name.to_string().ok();
        CoTaskMemFree(Some(name.0 as *const c_void));
        s
    }
}

/// `n` UTF-16 units at `p` (which may be unaligned) up to the first NUL.
///
/// # Safety
/// `p` must point to `n` readable units.
unsafe fn read_units(p: *const u16, n: usize) -> String {
    let units: Vec<u16> = (0..n)
        .map(|i| unsafe { p.add(i).read_unaligned() })
        .take_while(|&c| c != 0)
        .collect();
    String::from_utf16_lossy(&units)
}

/// `FileDescription` from the version resource of the image at `path`.
fn file_description(path: &str) -> Option<String> {
    let wpath = wide(path);
    let file = PCWSTR(wpath.as_ptr());
    // SAFETY: `wpath` lives through the calls; `data` is as long as the size the call asked for, and every pointer
    // `VerQueryValueW` returns points into it, so it stays alive while they are read.
    unsafe {
        let size = GetFileVersionInfoSizeW(file, None);
        if size == 0 {
            return None;
        }
        let mut data = vec![0u8; size as usize];
        GetFileVersionInfoW(file, None, size, data.as_mut_ptr().cast()).ok()?;

        let mut tables: Vec<(u16, u16)> = Vec::new();
        let (mut p, mut len) = (std::ptr::null_mut::<c_void>(), 0u32);
        let translation = wide("\\VarFileInfo\\Translation");
        if VerQueryValueW(
            data.as_ptr().cast(),
            PCWSTR(translation.as_ptr()),
            &mut p,
            &mut len,
        )
        .as_bool()
            && !p.is_null()
        {
            for pair in 0..(len as usize / 4) {
                let at = p.cast::<u16>().add(pair * 2);
                tables.push((at.read_unaligned(), at.add(1).read_unaligned()));
            }
        }
        // The usual English tables when the resource names none (or none has the string).
        tables.extend([(0x0409, 0x04b0), (0x0409, 0x04e4)]);
        for (lang, codepage) in tables {
            let sub = wide(&format!(
                "\\StringFileInfo\\{lang:04x}{codepage:04x}\\FileDescription"
            ));
            let (mut p, mut len) = (std::ptr::null_mut::<c_void>(), 0u32);
            if VerQueryValueW(data.as_ptr().cast(), PCWSTR(sub.as_ptr()), &mut p, &mut len)
                .as_bool()
                && !p.is_null()
                && len > 1
            {
                if let Some(s) = clean(&read_units(p.cast::<u16>(), len as usize)) {
                    return Some(s);
                }
            }
        }
        None
    }
}

/// What to show when the system has no name: the image's file name without `.exe`, or the last part of the id, with
/// a capital first letter.
pub fn fallback(id: &AppId, image: Option<&str>) -> String {
    let from_path = |p: &str| {
        let file = p.rsplit(['\\', '/']).next().unwrap_or(p);
        let stem = file.rsplit_once('.').map_or(file, |(stem, ext)| {
            if ext.eq_ignore_ascii_case("exe") {
                stem
            } else {
                file
            }
        });
        stem.to_string()
    };
    let raw = match (image, id) {
        (Some(p), _) => from_path(p),
        (None, AppId::Path(p)) => from_path(p),
        (None, AppId::Aumid(a)) => a
            .rsplit(['.', '!', '_'])
            .find(|s| !s.is_empty())
            .unwrap_or(a)
            .to_string(),
        (None, AppId::Process(_)) => String::new(),
    };
    let mut chars = raw.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => "App".to_string(),
    }
}

#[cfg(test)]
mod tests;
