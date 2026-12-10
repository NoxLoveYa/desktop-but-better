//! The real [`Os`]: the workers of `dbb_win`, and the small system reads the launcher needs.

use std::ffi::c_void;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use dbb_win::search_index::Index;
use dbb_win::session::{self, updates};
use dbb_win::{apps_folder, control_panel, places, recent};
use windows::{
    core::PCWSTR,
    Win32::{
        Foundation::{HWND, LPARAM, WPARAM},
        Globalization::{GetLocaleInfoEx, LOCALE_SDECIMAL},
        UI::WindowsAndMessaging::PostMessageW,
    },
};

use super::{settings, FileIndex, Guard, Mailbox, Msg, Os};
use crate::launcher::WM_APP_LAUNCHER_DATA;

/// The system, for the real launcher.
pub(in crate::launcher) struct System;

/// The post of the mailbox: `WM_APP_LAUNCHER_DATA` to the app window `hwnd`. A post to a window that is gone fails,
/// which the mailbox takes as "try again at the next push".
pub(in crate::launcher) fn post_to(hwnd: isize) -> impl Fn() -> bool + Send + Sync + 'static {
    move || {
        // SAFETY: `PostMessageW` accepts any window handle and fails for a dead one.
        unsafe {
            PostMessageW(
                Some(HWND(hwnd as *mut c_void)),
                WM_APP_LAUNCHER_DATA,
                WPARAM(0),
                LPARAM(0),
            )
        }
        .is_ok()
    }
}

impl FileIndex for Index {
    fn query(&self, generation: u64, sql: String) {
        Index::query(self, generation, sql);
    }

    fn release(&self) {
        Index::release(self);
    }
}

/// Runs `body` on a thread named `name`; a thread that cannot start is one `warn` line and the work is skipped.
/// Whether the thread started.
pub(super) fn spawn(name: &str, body: impl FnOnce() + Send + 'static) -> bool {
    match std::thread::Builder::new().name(name.into()).spawn(body) {
        Ok(_) => true,
        Err(e) => {
            log::warn!("{name}: cannot start the worker thread: {e}");
            false
        }
    }
}

/// A `reboot_required` call slower than this is logged (the call has no timeout of its own).
const SLOW_UPDATE_CHECK: Duration = Duration::from_secs(1);

/// The one answer the Windows Update worker owes the launcher. Dropped without [`UpdatesReply::send`] (the worker
/// panicked or left early), it posts a failure, so the cache never keeps a call "in flight" that is gone.
pub(super) struct UpdatesReply {
    mail: Arc<Mailbox>,
    epoch: u64,
    sent: bool,
}

impl UpdatesReply {
    pub(super) fn new(mail: Arc<Mailbox>, epoch: u64) -> Self {
        Self {
            mail,
            epoch,
            sent: false,
        }
    }

    pub(super) fn send(mut self, answer: Result<bool, String>) {
        self.sent = true;
        self.mail.push(Msg::Updates {
            epoch: self.epoch,
            answer,
        });
    }
}

impl Drop for UpdatesReply {
    fn drop(&mut self) {
        if !self.sent {
            self.mail.push(Msg::Updates {
                epoch: self.epoch,
                answer: Err("the update check ended without an answer".into()),
            });
        }
    }
}

impl Os for System {
    fn start_apps(&self, mail: Arc<Mailbox>, epoch: u64) -> Guard {
        Box::new(apps_folder::start(move |event| {
            mail.push(Msg::Apps { epoch, event });
        }))
    }

    fn start_cpl(&self, mail: Arc<Mailbox>, epoch: u64) -> Guard {
        Box::new(control_panel::start(move |event| {
            mail.push(Msg::Cpl { epoch, event });
        }))
    }

    fn start_index(&self, mail: Arc<Mailbox>) -> Box<dyn FileIndex> {
        Box::new(Index::start(move |generation, answer| {
            mail.push(Msg::Files { generation, answer });
        }))
    }

    fn read_settings(&self, mail: Arc<Mailbox>, epoch: u64) {
        settings::spawn(mail, epoch);
    }

    fn read_recent(&self, mail: Arc<Mailbox>, token: u64) {
        super::recent::spawn(mail, token);
    }

    fn read_places(&self, mail: Arc<Mailbox>, epoch: u64) {
        // A thread that cannot start, or a read that panics, still answers (with nothing): the launcher waits for one
        // answer before it reads again, and an empty one never replaces a list it holds.
        let failed = Arc::clone(&mail);
        let spawned = spawn("dbb-launcher-places", move || {
            let started = Instant::now();
            let places = std::panic::catch_unwind(places::read).unwrap_or_default();
            let took = started.elapsed();
            log::debug!("places: {} read in {} ms", places.len(), took.as_millis());
            if crate::trace::enabled() {
                log::info!(
                    "trace: launcher places {} took {:.1} ms",
                    places.len(),
                    took.as_secs_f64() * 1000.0
                );
            }
            mail.push(Msg::Places {
                epoch,
                places: Arc::new(places),
            });
        });
        if !spawned {
            failed.push(Msg::Places {
                epoch,
                places: Arc::default(),
            });
        }
    }

    fn ask_updates(&self, mail: Arc<Mailbox>, epoch: u64) -> bool {
        spawn("dbb-launcher-wu", move || {
            let reply = UpdatesReply::new(mail, epoch);
            let started = Instant::now();
            let answer = updates::reboot_required();
            let took = started.elapsed();
            log::debug!("reboot_required: {:?} in {} ms", answer, took.as_millis());
            if crate::trace::enabled() {
                log::info!(
                    "trace: launcher reboot_required {answer:?} took {:.1} ms",
                    took.as_secs_f64() * 1000.0
                );
            }
            if took > SLOW_UPDATE_CHECK {
                log::info!("reboot_required took {} ms", took.as_millis());
            }
            reply.send(answer);
        })
    }

    fn read_user(&self, mail: Arc<Mailbox>) {
        spawn("dbb-launcher-user", move || {
            if let Some(name) = session::user_display_name() {
                mail.push(Msg::User(name));
            }
        });
    }

    fn read_procs(&self, mail: Arc<Mailbox>, token: u64) {
        super::cmd_reads::spawn_procs(mail, token);
    }

    fn read_run_words(&self, mail: Arc<Mailbox>, token: u64) -> bool {
        super::cmd_reads::spawn_words(mail, token)
    }

    fn tick(&self) -> u32 {
        crate::apps::focus::tick_now()
    }

    fn recent_tracking(&self) -> bool {
        recent::tracking_on()
    }

    fn decimal(&self) -> char {
        let mut buf = [0u16; 8];
        // SAFETY: a null locale name is the user's default locale; the buffer is writable for its length.
        let n = unsafe { GetLocaleInfoEx(PCWSTR::null(), LOCALE_SDECIMAL, Some(&mut buf)) };
        let n = usize::try_from(n).unwrap_or(0).min(buf.len());
        String::from_utf16_lossy(&buf[..n.saturating_sub(1)])
            .chars()
            .next()
            .unwrap_or('.')
    }

    fn today(&self) -> u32 {
        // UTC days, not local ones: the usage file only needs a day number that never goes back, and a day that ends
        // at midnight UTC instead of local midnight moves a pick's age by hours at most.
        let secs = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        u32::try_from(secs / 86_400).unwrap_or(u32::MAX)
    }

    fn user_fallback(&self) -> String {
        std::env::var("USERNAME").unwrap_or_default()
    }
}
