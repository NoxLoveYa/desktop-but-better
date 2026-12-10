//! App icons (docs/shell-design.md 6.3, W6a): one STA worker thread asks `IShellItemImageFactory::GetImage` for the
//! exact pixel size, converts the bitmap to premultiplied RGBA and posts a message to the UI thread. The cache keeps
//! one result per `(identity, px)`; the dock turns a result into an `ImageId` of its own `Scene`.
//!
//! The worker starts with the first request and parks on its channel (no timers, no polling); dropping the
//! [`IconCache`] ends it. Shell calls can be slow (disk, network shortcuts), so nothing on the UI thread waits for them.
//!
//! **One cache for the whole app** ([`shared`]): the dock, the popovers, the Alt+Tab cards and the top bars ask the same
//! cache on the UI thread, so one worker serves them all and an icon read for one is there for the others (a popover
//! that opens again finds its icons). The worker posts [`WM_APP_ICONS`] once per batch; the app pumps the cache and tells
//! every user (`App::on_icons`), so no user pumps it.
//!
//! UI-thread use:
//! 1. `let icons = shared();` (`Rc<RefCell<IconCache>>`); or `IconCache::new(Notify { hwnd, msg })` for a cache of one's own.
//! 2. `icons.borrow_mut().get(&target, px)` while laying out: `Some(image)` when ready, `None` while the first request
//!    runs (the dock draws a placeholder); the request is made once per key.
//! 3. On the message the app calls `pump()` and the users draw again, asking `get` once more.
//! 4. On a DPI change ask for the new size and `icons.forget_px(asker, &[old_px])`: only what `asker` alone asked for goes.
//!
//! Key kinds: an app or file icon ([`IconKey::new`]), a file type ([`IconKey::for_type`]), a file's content thumbnail
//! ([`IconKey::thumb`]: the write time is part of the key) and one icon of a resource file ([`IconKey::resource`]).
//!
//! The cache keeps at most [`PER_SIZE_CAP`] entries per pixel size; the one asked for longest ago goes first.

mod render;
mod type_icon;
mod worker;

use std::{cell::RefCell, collections::HashMap, path::Path, rc::Rc, sync::Arc, time::SystemTime};

use windows::Win32::UI::WindowsAndMessaging::WM_APP;

use super::launch::Target;
use worker::{Job, Worker};

/// The worker of the [`shared`] cache has results (the message carries no data): `App::on_icons` pumps the cache.
pub const WM_APP_ICONS: u32 = WM_APP + 0x42;

/// Where the worker posts "results are waiting": the app window and the `WM_APP_*` message that drains them
/// ([`IconCache::pump`]). The message carries no data and is posted once per batch.
#[derive(Clone, Copy, Debug)]
pub struct Notify {
    pub hwnd: isize,
    pub msg: u32,
}

/// Cache key: the identity of the thing drawn (the first parsing name of the target, lower-cased: file paths and
/// AUMIDs compare case-insensitively) and the pixel size. Arguments are not part of it.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct IconKey {
    id: String,
    px: u32,
    kind: Kind,
}

/// What a key names, so keys of different kinds never compare equal even with the same `id`. A file type key
/// (`type:.docx`) is not a file: its worker job asks the shell for the extension's icon and never opens a file.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Kind {
    /// An app or a file, as its icon.
    Icon,
    Type,
    /// The shell's generic folder icon (`type:folder`): no folder is opened or read, so it never asks a cloud provider.
    Folder,
    /// The content thumbnail of a file, as it was last written: a changed file is another key.
    Thumb {
        modified: SystemTime,
    },
    /// Icon `index` of the file `id`.
    Resource {
        index: i32,
    },
}

impl IconKey {
    /// `None` for a target with neither an AUMID nor a path.
    pub fn new(target: &Target, px: u32) -> Option<Self> {
        let first = target.attempts().into_iter().next()?;
        Some(Self {
            id: first.file.to_lowercase(),
            px,
            kind: Kind::Icon,
        })
    }

    /// The key of the thumbnail of the file `path` at `px`, last written at `modified` (a changed file gets a new
    /// thumbnail). The path compares case-insensitively.
    pub fn thumb(path: &Path, px: u32, modified: SystemTime) -> Self {
        Self {
            id: path.to_string_lossy().to_lowercase(),
            px,
            kind: Kind::Thumb { modified },
        }
    }

    /// The key of icon `index` of the file `path` at `px` (a negative index is a resource id, as in `"imageres.dll,-55"`).
    /// The path compares case-insensitively.
    pub fn resource(path: &str, index: i32, px: u32) -> Self {
        Self {
            id: path.to_lowercase(),
            px,
            kind: Kind::Resource { index },
        }
    }

    /// The key of the file type `ext` at `px`: `type:.docx`, with the extension lower case and one leading dot (`docx`,
    /// `.DOCX` and ` .Docx ` are all `.docx`). Pure: nothing is looked up, no file is touched. `None` for what is not an
    /// extension: empty, longer than 32 bytes, a second dot, a path separator, a drive colon, a wildcard or any other
    /// character but ASCII letters, digits and `_-+#` (the name only goes to the shell as a name, but it must never be
    /// able to point at anything).
    pub fn for_type(ext: &str, px: u32) -> Option<Self> {
        let ext = ext.trim();
        let bare = ext.strip_prefix('.').unwrap_or(ext);
        let fine = |c: char| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '+' | '#');
        if bare.is_empty() || bare.len() > 32 || !bare.chars().all(fine) {
            return None;
        }
        Some(Self {
            id: format!("type:.{}", bare.to_lowercase()),
            px,
            kind: Kind::Type,
        })
    }

    /// The key of the generic folder icon at `px`: the same for every folder.
    pub fn folder(px: u32) -> Self {
        Self {
            id: "type:folder".to_string(),
            px,
            kind: Kind::Folder,
        }
    }

    /// The extension of a type key (`.docx`); `None` for any other key.
    pub(super) fn type_ext(&self) -> Option<&str> {
        (self.kind == Kind::Type)
            .then(|| self.id.strip_prefix("type:"))
            .flatten()
    }
}

/// A rendered icon: `w * h * 4` bytes of RGBA, **premultiplied** (what `Alpha::Premultiplied` uploads as it is).
/// `w` and `h` can be a little under the requested size: the shell keeps the aspect ratio.
#[derive(Debug, PartialEq, Eq)]
pub struct IconImage {
    pub w: u32,
    pub h: u32,
    pub rgba: Vec<u8>,
}

/// Converts the BGRA bytes of a 32 bpp bitmap into premultiplied RGBA, in place. The shell's alpha format is not
/// documented, so it is checked per image: no alpha anywhere (all alpha 0 with colour present) means an opaque
/// bitmap; a colour channel above its alpha is impossible when premultiplied, so the data is straight and is
/// premultiplied here; anything else is taken as premultiplied already.
pub fn bgra_to_premultiplied_rgba(px: &mut [u8]) {
    let (mut any_alpha, mut any_colour, mut straight) = (false, false, false);
    for p in px.as_chunks::<4>().0 {
        let a = p[3];
        let m = p[0].max(p[1]).max(p[2]);
        any_alpha |= a != 0;
        any_colour |= m != 0;
        straight |= m > a;
    }
    let opaque = !any_alpha && any_colour;
    for p in px.as_chunks_mut::<4>().0 {
        p.swap(0, 2);
        if opaque {
            p[3] = 255;
        } else if straight {
            let a = u32::from(p[3]);
            for c in &mut p[..3] {
                *c = ((u32::from(*c) * a + 127) / 255) as u8;
            }
        }
    }
}

/// State of one key in the cache.
#[derive(Debug)]
enum State {
    Pending,
    Ready(Arc<IconImage>),
    Failed,
}

/// What [`Cache::lookup`] found.
#[derive(Debug)]
enum Lookup {
    Ready(Arc<IconImage>),
    Pending,
    Failed,
    /// Unknown key, now marked pending: the caller must send the request.
    Request,
}

/// Who asks the shared cache. The dock drops the sizes it no longer draws ([`IconCache::forget_px`]); an entry that
/// another user asked for stays, whatever its size.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Asker {
    Dock,
    /// The popovers, the Alt+Tab cards and the top bars.
    Other,
}

impl Asker {
    fn bit(self) -> u8 {
        match self {
            Self::Dock => 1,
            Self::Other => 2,
        }
    }
}

/// Most entries of one pixel size: past it the one asked for longest ago goes (a list of windows or tray icons that
/// came and went would otherwise stay for the whole run).
const PER_SIZE_CAP: usize = 256;

/// One key: its state, the askers (bits of [`Asker`]) and when it was last asked for (`Cache::tick`).
#[derive(Debug)]
struct Entry {
    state: State,
    askers: u8,
    used: u64,
}

/// The pure part of the cache: entries per key, no threads.
#[derive(Debug, Default)]
struct Cache {
    map: HashMap<IconKey, Entry>,
    tick: u64,
}

impl Cache {
    fn lookup(&mut self, key: &IconKey, asker: Asker) -> Lookup {
        self.tick += 1;
        if let Some(e) = self.map.get_mut(key) {
            e.askers |= asker.bit();
            e.used = self.tick;
            return match &e.state {
                State::Ready(i) => Lookup::Ready(i.clone()),
                State::Pending => Lookup::Pending,
                State::Failed => Lookup::Failed,
            };
        }
        self.make_room(key.px);
        let entry = Entry {
            state: State::Pending,
            askers: asker.bit(),
            used: self.tick,
        };
        self.map.insert(key.clone(), entry);
        Lookup::Request
    }

    /// Before a new key of size `px` goes in: at the cap, the finished entry of that size asked for longest ago goes. A
    /// pending one stays (its request is on its way).
    fn make_room(&mut self, px: u32) {
        let of_size = || self.map.iter().filter(|(k, _)| k.px == px);
        if of_size().count() < PER_SIZE_CAP {
            return;
        }
        let oldest = of_size()
            .filter(|(_, e)| !matches!(e.state, State::Pending))
            .min_by_key(|(_, e)| e.used)
            .map(|(k, _)| k.clone());
        if let Some(k) = oldest {
            self.map.remove(&k);
        }
    }

    /// Stores a worker result. `false` when the key is not pending (dropped meanwhile): the result is ignored.
    fn finish(&mut self, key: &IconKey, image: Option<IconImage>) -> bool {
        match self.map.get_mut(key) {
            Some(
                e @ Entry {
                    state: State::Pending,
                    ..
                },
            ) => {
                e.state = image.map_or(State::Failed, |i| State::Ready(Arc::new(i)));
                true
            }
            _ => false,
        }
    }

    #[cfg(test)]
    fn ready(&self, key: &IconKey) -> Option<Arc<IconImage>> {
        match self.map.get(key).map(|e| &e.state) {
            Some(State::Ready(i)) => Some(i.clone()),
            _ => None,
        }
    }

    /// `asker` no longer asks for the listed pixel sizes (DPI change: the old sizes are dead weight to it). An entry
    /// goes when nobody else asked for it.
    fn forget_px(&mut self, asker: Asker, gone: &[u32]) {
        self.map.retain(|k, e| {
            if !gone.contains(&k.px) {
                return true;
            }
            e.askers &= !asker.bit();
            e.askers != 0
        });
    }
}

/// The UI thread's side: cache plus worker.
pub struct IconCache {
    cache: Cache,
    worker: Worker,
}

impl IconCache {
    pub fn new(notify: Notify) -> Self {
        Self {
            cache: Cache::default(),
            worker: Worker::new(notify),
        }
    }

    /// The icon of `target` at `px`, or `None` while it is not ready (the first call starts the request; failed
    /// keys stay `None`).
    pub fn get(&mut self, target: &Target, px: u32) -> Option<Arc<IconImage>> {
        self.get_for(Asker::Other, target, px)
    }

    /// [`IconCache::get`] for a named asker.
    pub fn get_for(&mut self, asker: Asker, target: &Target, px: u32) -> Option<Arc<IconImage>> {
        let key = IconKey::new(target, px)?;
        self.fetch(
            asker,
            key,
            || target.attempts().into_iter().map(|a| a.file).collect(),
            false,
        )
    }

    /// The icon of the file type `ext` (`docx`, `.docx`) at `px`, as the shell shows it for such files; the key is
    /// `type:.docx`, so every file of the type shares one entry and no file is ever opened. `None` while it is not
    /// ready (the first call starts the request), for a failure and for a string that is not an extension.
    pub fn get_type(&mut self, ext: &str, px: u32) -> Option<Arc<IconImage>> {
        let key = IconKey::for_type(ext, px)?;
        let name = key.type_ext()?.to_string();
        self.fetch(Asker::Other, key, || vec![name], false)
    }

    /// The generic folder icon at `px`, as the shell shows it for any folder (nothing is read from a folder, so a cloud
    /// folder never makes its provider work). `None` while it is not ready or on failure.
    pub fn get_folder(&mut self, px: u32) -> Option<Arc<IconImage>> {
        self.fetch(Asker::Other, IconKey::folder(px), Vec::new, false)
    }

    /// The content thumbnail of the file `path` at `px` (its icon when the shell has no thumbnail), for the version
    /// of the file written at `modified`; `placeholder` is the file's cloud-placeholder state
    /// (`folder_list::Entry::is_cloud_placeholder`): its thumbnail is only taken when the shell has it cached, so
    /// asking never downloads the file. `None` while it is not ready or on failure.
    pub fn get_thumb(
        &mut self,
        path: &Path,
        px: u32,
        modified: SystemTime,
        placeholder: bool,
    ) -> Option<Arc<IconImage>> {
        let key = IconKey::thumb(path, px, modified);
        self.fetch(
            Asker::Other,
            key,
            || vec![path.to_string_lossy().into_owned()],
            placeholder,
        )
    }

    /// Icon `index` of the file `path` at `px` (see [`IconKey::resource`]). `None` while it is not ready or on failure.
    pub fn get_resource(&mut self, path: &str, index: i32, px: u32) -> Option<Arc<IconImage>> {
        let key = IconKey::resource(path, index, px);
        self.fetch(Asker::Other, key, || vec![path.to_string()], false)
    }

    /// The icon of an existing `key` (whatever its kind), for a user that holds keys and not targets (the glass menus'
    /// image rows). `None` while it is not ready (the first call starts the request) and on failure. A thumbnail key
    /// asks as a cloud placeholder does (cached thumbnails only), so asking never downloads a file.
    pub fn get_key(&mut self, key: &IconKey) -> Option<Arc<IconImage>> {
        let names = || {
            vec![key
                .type_ext()
                .map_or_else(|| key.id.clone(), str::to_string)]
        };
        let placeholder = matches!(key.kind, Kind::Thumb { .. });
        self.fetch(Asker::Other, key.clone(), names, placeholder)
    }

    /// The cache's answer for `key`; a key never seen is requested from the worker with the parsing names `names()`.
    fn fetch(
        &mut self,
        asker: Asker,
        key: IconKey,
        names: impl FnOnce() -> Vec<String>,
        placeholder: bool,
    ) -> Option<Arc<IconImage>> {
        match self.cache.lookup(&key, asker) {
            Lookup::Ready(i) => Some(i),
            Lookup::Pending | Lookup::Failed => None,
            Lookup::Request => {
                self.worker.submit(Job {
                    key,
                    names: names(),
                    placeholder,
                    retried: false,
                });
                None
            }
        }
    }

    /// Moves the worker's results into the cache; call on the notify message. Returns the keys that became ready.
    pub fn pump(&mut self) -> Vec<IconKey> {
        let done =
            std::mem::take(&mut *self.worker.outbox.lock().unwrap_or_else(|e| e.into_inner()));
        let mut ready = Vec::new();
        for d in done {
            let ok = d.image.is_some();
            if self.cache.finish(&d.key, d.image) && ok {
                ready.push(d.key);
            }
        }
        ready
    }

    /// `asker` no longer draws these pixel sizes (a DPI change): what only it asked for goes, results and failures. What
    /// another user asked for too stays.
    pub fn forget_px(&mut self, asker: Asker, gone: &[u32]) {
        self.cache.forget_px(asker, gone);
    }
}

thread_local! {
    /// The app's one cache (UI thread). Made on first use, when the app window exists: the worker posts to it.
    static SHARED: Rc<RefCell<IconCache>> = Rc::new(RefCell::new(IconCache::new(Notify {
        hwnd: crate::msgs::app_hwnd(),
        msg: WM_APP_ICONS,
    })));
}

/// The icon cache of the whole app (UI thread). The worker starts with its first request and ends with the thread.
pub fn shared() -> Rc<RefCell<IconCache>> {
    SHARED.with(Rc::clone)
}

#[cfg(test)]
mod tests;
