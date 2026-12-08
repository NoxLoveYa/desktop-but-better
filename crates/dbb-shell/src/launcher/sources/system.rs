//! The real [`Os`]: the workers of `dbb_win`, and the small system reads the launcher needs.

use std::ffi::c_void;
use std::sync::Arc;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use dbb_win::search_index::Index;
use dbb_win::session::{self, updates};
use dbb_win::{apps_folder, control_panel, recent};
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
fn spawn(name: &str, body: impl FnOnce() + Send + 'static) {
    if let Err(e) = std::thread::Builder::new().name(name.into()).spawn(body) {
        log::warn!("{name}: cannot start the worker thread: {e}");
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

    fn ask_updates(&self, mail: Arc<Mailbox>, epoch: u64) {
        spawn("dbb-launcher-wu", move || {
            let started = Instant::now();
            let answer = updates::reboot_required();
            log::debug!(
                "reboot_required: {:?} in {} ms",
                answer,
                started.elapsed().as_millis()
            );
            mail.push(Msg::Updates { epoch, answer });
        });
    }

    fn read_user(&self, mail: Arc<Mailbox>) {
        spawn("dbb-launcher-user", move || {
            if let Some(name) = session::user_display_name() {
                mail.push(Msg::User(name));
            }
        });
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
        let secs = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        u32::try_from(secs / 86_400).unwrap_or(u32::MAX)
    }

    fn user_fallback(&self) -> String {
        std::env::var("USERNAME").unwrap_or_default()
    }
}
