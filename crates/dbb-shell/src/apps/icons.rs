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
//! The cache keeps at most [`PER_SIZE_CAP`] entries per pixel size; the one asked for longest ago goes first.

use std::{
    cell::RefCell,
    collections::{HashMap, VecDeque},
    panic::AssertUnwindSafe,
    rc::Rc,
    sync::{
        mpsc::{self, RecvTimeoutError, Sender},
        Arc, Mutex,
    },
    time::{Duration, Instant},
};

use windows::{
    core::{Interface, PCWSTR},
    Win32::{
        Foundation::{E_FAIL, HWND, LPARAM, SIZE, WPARAM},
        Graphics::Gdi::{
            DeleteObject, GetDC, GetDIBits, GetObjectW, ReleaseDC, BITMAP, BITMAPINFO,
            BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, HGDIOBJ,
        },
        System::Com::{CoInitializeEx, CoUninitialize, IBindCtx, COINIT_APARTMENTTHREADED},
        UI::{
            Shell::{
                IShellItem, IShellItemImageFactory, SHCreateItemFromParsingName, SIIGBF_ICONONLY,
            },
            WindowsAndMessaging::{PostMessageW, WM_APP},
        },
    },
};

use super::launch::Target;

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
}

impl IconKey {
    /// `None` for a target with neither an AUMID nor a path.
    pub fn new(target: &Target, px: u32) -> Option<Self> {
        let first = target.attempts().into_iter().next()?;
        Some(Self {
            id: first.file.to_lowercase(),
            px,
        })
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

struct Job {
    key: IconKey,
    /// Parsing names to try in order.
    names: Vec<String>,
    /// A failed render was already put off once ([`RETRY_AFTER`]): a second failure is final.
    retried: bool,
}

struct Done {
    key: IconKey,
    image: Option<IconImage>,
}

/// Results the worker has produced and the UI thread has not taken yet.
type Outbox = Arc<Mutex<Vec<Done>>>;

/// The worker thread, started with the first request.
struct Worker {
    tx: Option<Sender<Job>>,
    outbox: Outbox,
    notify: Notify,
}

impl Worker {
    fn new(notify: Notify) -> Self {
        Self {
            tx: None,
            outbox: Outbox::default(),
            notify,
        }
    }

    fn submit(&mut self, job: Job) {
        // A worker that died (a panic outside the guarded render) is started again once.
        for _ in 0..2 {
            if self.tx.is_none() {
                let (tx, rx) = mpsc::channel::<Job>();
                let outbox = self.outbox.clone();
                let notify = self.notify;
                if let Err(e) = std::thread::Builder::new()
                    .name("dbb-icons".into())
                    .spawn(move || run(rx, outbox, notify))
                {
                    log::error!("icon worker: {e}");
                    return;
                }
                self.tx = Some(tx);
            }
            match self.tx.as_ref().map(|tx| {
                tx.send(Job {
                    key: job.key.clone(),
                    names: job.names.clone(),
                    retried: false,
                })
            }) {
                Some(Ok(())) => return,
                _ => self.tx = None,
            }
        }
        log::error!("icon worker: cannot start");
    }
}

fn run(rx: mpsc::Receiver<Job>, outbox: Outbox, notify: Notify) {
    // SAFETY: balanced with `CoUninitialize` at the end; the shell's image factory wants an STA.
    let com = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.is_ok();
    // The thread parks on the channel until a job arrives (or, with a retry waiting, until it is due); it ends when the
    // cache (the sender) is dropped.
    // The last post failed: the UI was not told that results wait, so the next job posts again whatever the outbox holds.
    let mut unposted = false;
    let mut deferred: Deferred<Job> = Deferred::default();
    loop {
        let now = Instant::now();
        let job = match deferred.pop_due(now) {
            Some(job) => job,
            None => {
                let got = match deferred.wait(now) {
                    Some(d) => rx.recv_timeout(d),
                    None => rx.recv().map_err(|_| RecvTimeoutError::Disconnected),
                };
                match got {
                    Ok(job) => job,
                    Err(RecvTimeoutError::Timeout) => continue,
                    Err(RecvTimeoutError::Disconnected) => break,
                }
            }
        };
        let px = job.key.px;
        let image =
            std::panic::catch_unwind(AssertUnwindSafe(|| render(&job.names, px))).unwrap_or(None);
        let done = match settle(job, image) {
            Settled::Retry(job) => {
                // The other icons go on meanwhile; this one is asked again when its time is due.
                deferred.push(Instant::now() + RETRY_AFTER, job);
                continue;
            }
            Settled::Done(done) => done,
        };
        let first = {
            let mut o = outbox.lock().unwrap_or_else(|e| e.into_inner());
            let first = o.is_empty();
            o.push(done);
            first
        };
        crate::trace::count("icon-job", 0);
        if (first || unposted) && notify.hwnd != 0 {
            // SAFETY: a plain call; a window that is gone makes it fail, which is fine.
            unposted = unsafe {
                PostMessageW(
                    Some(HWND(notify.hwnd as *mut _)),
                    notify.msg,
                    WPARAM(0),
                    LPARAM(0),
                )
            }
            .is_err();
        }
    }
    if com {
        // SAFETY: pairs with the successful `CoInitializeEx` above.
        unsafe { CoUninitialize() };
    }
}

/// How long the worker leaves a failed icon before it asks the shell for it once more.
const RETRY_AFTER: Duration = Duration::from_millis(500);

/// What a render's outcome means for its job.
enum Settled {
    Done(Done),
    /// Failed for the first time: ask again after [`RETRY_AFTER`].
    Retry(Job),
}

/// A failure is kept for good ([`State::Failed`]), and the shell fails transiently while it is busy (start-up, a hung
/// app), which left a pin with an empty square for the whole run: a first failure is asked again once, later, without
/// holding up the icons behind it (a dead pin or a URL pin always fails).
fn settle(mut job: Job, image: Option<IconImage>) -> Settled {
    if image.is_none() && !job.retried {
        job.retried = true;
        Settled::Retry(job)
    } else {
        Settled::Done(Done {
            key: job.key,
            image,
        })
    }
}

/// Items with a due time, earliest first among equal pushes in order.
struct Deferred<T> {
    items: VecDeque<(Instant, T)>,
}

impl<T> Default for Deferred<T> {
    fn default() -> Self {
        Self {
            items: VecDeque::new(),
        }
    }
}

impl<T> Deferred<T> {
    fn push(&mut self, due: Instant, item: T) {
        let at = self.items.partition_point(|(d, _)| *d <= due);
        self.items.insert(at, (due, item));
    }

    /// The earliest item whose time is up at `now`.
    fn pop_due(&mut self, now: Instant) -> Option<T> {
        if self.items.front().is_some_and(|(d, _)| *d <= now) {
            self.items.pop_front().map(|(_, item)| item)
        } else {
            None
        }
    }

    /// How long until the earliest item is due; `None` when nothing waits.
    fn wait(&self, now: Instant) -> Option<Duration> {
        self.items
            .front()
            .map(|(d, _)| d.saturating_duration_since(now))
    }
}

fn render(names: &[String], px: u32) -> Option<IconImage> {
    for name in names {
        match render_one(name, px) {
            Ok(i) => return Some(i),
            Err(e) => log::debug!("icon {name} at {px} px: {e}"),
        }
    }
    None
}

fn render_one(name: &str, px: u32) -> windows::core::Result<IconImage> {
    let wide: Vec<u16> = name.encode_utf16().chain(Some(0)).collect();
    // SAFETY: `wide` is NUL-terminated and outlives the call.
    let item: IShellItem =
        unsafe { SHCreateItemFromParsingName(PCWSTR(wide.as_ptr()), None::<&IBindCtx>) }?;
    let factory: IShellItemImageFactory = item.cast()?;
    let side = px as i32;
    // SAFETY: a plain COM call. ICONONLY: the icon, never a thumbnail of the file's content.
    let hbm = unsafe { factory.GetImage(SIZE { cx: side, cy: side }, SIIGBF_ICONONLY) }?;
    let image = read_bitmap(hbm);
    // SAFETY: the bitmap is ours (`GetImage` hands over ownership) and no longer used.
    let _ = unsafe { DeleteObject(HGDIOBJ(hbm.0)) };
    image
}

fn read_bitmap(hbm: windows::Win32::Graphics::Gdi::HBITMAP) -> windows::core::Result<IconImage> {
    let mut bm = BITMAP::default();
    // SAFETY: `bm` is a BITMAP of the size passed.
    let got = unsafe {
        GetObjectW(
            HGDIOBJ(hbm.0),
            std::mem::size_of::<BITMAP>() as i32,
            Some((&mut bm as *mut BITMAP).cast()),
        )
    };
    if got == 0 || bm.bmWidth <= 0 || bm.bmHeight <= 0 {
        return Err(E_FAIL.into());
    }
    let (w, h) = (bm.bmWidth as u32, bm.bmHeight as u32);
    let mut rgba = vec![0u8; w as usize * h as usize * 4];
    let mut info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: w as i32,
            biHeight: -(h as i32), // top-down
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    // SAFETY: the buffer holds `w * h` 32-bit pixels, as the header says; the screen DC is released right after.
    let lines = unsafe {
        let dc = GetDC(None);
        let lines = GetDIBits(
            dc,
            hbm,
            0,
            h,
            Some(rgba.as_mut_ptr().cast()),
            &mut info,
            DIB_RGB_COLORS,
        );
        ReleaseDC(None, dc);
        lines
    };
    if lines == 0 {
        return Err(E_FAIL.into());
    }
    bgra_to_premultiplied_rgba(&mut rgba);
    Ok(IconImage { w, h, rgba })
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
        match self.cache.lookup(&key, asker) {
            Lookup::Ready(i) => Some(i),
            Lookup::Pending | Lookup::Failed => None,
            Lookup::Request => {
                let names = target.attempts().into_iter().map(|a| a.file).collect();
                self.worker.submit(Job {
                    key,
                    names,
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
