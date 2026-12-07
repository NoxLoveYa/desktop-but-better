//! The steps of a host with Win32 calls: the window class and window, the z-order hook, the thread's message loop and
//! what undoes them.

use std::collections::HashMap;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Instant;

use dbb_win::tray::saved::SavedSet;
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{HMODULE, HWND};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::Accessibility::UnhookWinEvent;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DestroyWindow, DispatchMessageW, GetMessageW, IsWindow, RegisterClassExW,
    TranslateMessage, UnregisterClassW, HWND_MESSAGE, MSG, WNDCLASSEXW, WS_EX_NOACTIVATE,
    WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};

use super::explorer::{
    broadcast_taskbar_created, find_explorer_tray, foreground_hook, raise_to_top, reorder_hook,
    taskbar_created,
};
use super::messages::{end_watch, wndproc};
use super::observe;
use super::settle;
use super::steps::{OncePerPid, RaiseLimiter, RebroadcastGate, Steps};
use super::{
    raw, wide, with_state, Options, Shared, State, CLASS, EV_READY, HOST_HWND, HOST_TID,
    ORDER_ARMED, RAISE_ARMED, SHARED, SNAPSHOT_ARMED, STATE, TASKBAR_CREATED_MSG,
};
use crate::tray::icons::Cache;
pub(super) struct Win32Steps {
    class: Vec<u16>,
    hwnd: Option<HWND>,
    /// Processes the broadcast leaves out: this one and the guard. Kept here, not in the state: the last broadcast comes
    /// after `destroy` has cleared the state.
    skip: Vec<u32>,
    isolated: bool,
    forward_to: Option<isize>,
    /// Tests: the icons an isolated host puts back (see `Options::restore`).
    test_restore: Option<SavedSet>,
    shared: Arc<Shared>,
    gen: u64,
    /// What the `hook` step is told (the explorer observer).
    observe: observe::Config,
}

impl Win32Steps {
    pub(super) fn new(opts: Options, shared: Arc<Shared>, gen: u64) -> Self {
        let mut skip = opts.skip_pids;
        skip.push(std::process::id());
        let isolated = opts.isolated_class.is_some();
        let class = wide(opts.isolated_class.as_deref().unwrap_or(CLASS));
        Self {
            class,
            hwnd: None,
            skip,
            isolated,
            forward_to: opts.forward_to,
            test_restore: opts.restore,
            shared,
            gen,
            observe: observe::Config {
                isolated,
                test_thread: opts.observe_thread,
                dll: opts.observe_dll,
                cache: opts.observe_cache,
            },
        }
    }

    /// The icons the last run saved, to be put back when the start's re-add window is over: read now (the file is written again
    /// from what is held, a moment after the first icon comes). None in an isolated host (a test one gets what it was given,
    /// and only with a window to ask), and none while explorer has no tray window to ask (`restore::run_pending`).
    fn pending_restore(&mut self, explorer: isize) -> Option<SavedSet> {
        if self.isolated {
            return self
                .test_restore
                .take()
                .filter(|_| self.forward_to.is_some());
        }
        if explorer == 0 {
            log::info!(
                "tray host: no tray window of explorer's to ask; the saved icons are not put back"
            );
            return None;
        }
        Some(crate::tray::saved::load()).filter(|s| !s.icons.is_empty())
    }

    /// Registers the window class of the host.
    fn register_class(&self) -> Result<HMODULE, String> {
        // SAFETY: no arguments.
        let inst =
            unsafe { GetModuleHandleW(None) }.map_err(|e| format!("GetModuleHandle: {e}"))?;
        let wc = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(wndproc),
            hInstance: inst.into(),
            lpszClassName: PCWSTR(self.class.as_ptr()),
            ..Default::default()
        };
        // SAFETY: `wc` and the class name outlive the call.
        if unsafe { RegisterClassExW(&wc) } == 0 {
            return Err(format!(
                "RegisterClassEx({CLASS}): {}",
                windows::core::Error::from_thread()
            ));
        }
        Ok(inst)
    }

    /// Makes the host's window (a message-only one in an isolated host); the class goes again when it cannot be made.
    fn make_window(&self, inst: HMODULE) -> Result<HWND, String> {
        // An empty title and a hidden, unowned popup that is not in the shell process: the guard (`discover()`) and the
        // window model ignore it. 1 x 1 at 0,0: it is never shown.
        // SAFETY: the class is registered; every pointer outlives the call.
        let made = unsafe {
            CreateWindowExW(
                if self.isolated {
                    WS_EX_NOACTIVATE
                } else {
                    WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE
                },
                PCWSTR(self.class.as_ptr()),
                w!(""),
                WS_POPUP,
                0,
                0,
                1,
                1,
                self.isolated.then_some(HWND_MESSAGE),
                None,
                Some(inst.into()),
                None,
            )
        };
        let hwnd = match made {
            Ok(h) => h,
            Err(e) => {
                // SAFETY: the class was registered above by this module.
                let _ = unsafe { UnregisterClassW(PCWSTR(self.class.as_ptr()), Some(inst.into())) };
                return Err(format!("CreateWindowEx({CLASS}): {e}"));
            }
        };
        Ok(hwnd)
    }

    /// The window exists: the statics and the state of its thread, explorer's window and the z-order hook.
    /// Returns explorer's tray window (0: none).
    fn install(&mut self, hwnd: HWND) -> isize {
        self.hwnd = Some(hwnd);
        HOST_HWND.store(raw(hwnd), Ordering::Release);
        SHARED.with(|s| *s.borrow_mut() = Some(self.shared.clone()));
        let (explorer, explorer_pid) = if self.isolated {
            (0, 0)
        } else {
            find_explorer_tray(raw(hwnd)).unwrap_or((0, 0))
        };
        // The z-order hooks, on this thread (it pumps messages): reorders of explorer's process only and every foreground
        // change (see `explorer.rs`). Without explorer there is no reorder hook yet; `TaskbarCreated` makes it.
        let reorder_hook = (!self.isolated)
            .then(|| reorder_hook(explorer_pid))
            .flatten();
        let foreground_hook = (!self.isolated).then(foreground_hook).flatten();
        if foreground_hook.is_none() && !self.isolated {
            log::warn!("tray host: no foreground hook; the window is raised after the broadcast and on explorer's reorders only");
        }
        if reorder_hook.is_none() && !self.isolated {
            log::warn!("tray host: no z-order hook for explorer yet (pid {explorer_pid})");
        }
        let restore = self.pending_restore(explorer);
        // Until the pass decides an entry it stays in what is written: a host that ends first keeps them for the next start.
        if let Some(set) = &restore {
            crate::tray::saved::carry_pending(&set.icons);
        }
        let state = State {
            ours: raw(hwnd),
            explorer,
            seen_explorer: (explorer, explorer_pid),
            cache: Cache::default(),
            watches: HashMap::new(),
            limiter: RaiseLimiter::default(),
            gate: RebroadcastGate::default(),
            reannounced: OncePerPid::default(),
            settle: None,
            parse_errors: 0,
            forward: !self.isolated || self.forward_to.is_some(),
            fixed_target: self.forward_to,
            real: !self.isolated,
            announce: !self.isolated || restore.is_some(),
            restore,
            restore_pass: None,
            skip: self.skip.clone(),
            ending: false,
            start: Instant::now(),
            reorder_hook,
            reorder_pid: if reorder_hook.is_some() {
                explorer_pid
            } else {
                0
            },
            foreground_hook,
            observer: None,
            observed_rx: None,
            stamps: observe::Stamps::default(),
        };
        STATE.with(|s| *s.borrow_mut() = Some(state));
        explorer
    }

    /// The message queue exists: a stop can be posted to the thread.
    fn announce(&self, hwnd: HWND, explorer: isize) {
        log::info!(
            "tray host: window {:#x} (class {CLASS}), explorer's tray window {explorer:#x}",
            raw(hwnd)
        );
        // The message queue exists now (the window made it): a stop can be posted to the thread. A stop asked for before is
        // seen by `cancelled`.
        self.shared.hwnd.store(raw(hwnd), Ordering::SeqCst);
        // SAFETY: no arguments.
        let tid = unsafe { GetCurrentThreadId() };
        HOST_TID.store(tid, Ordering::SeqCst);
        self.shared.tid.store(tid, Ordering::SeqCst);
    }
}

impl Steps for Win32Steps {
    fn create(&mut self) -> Result<(), String> {
        RAISE_ARMED.store(false, Ordering::Release);
        TASKBAR_CREATED_MSG.store(taskbar_created(), Ordering::Release);
        let inst = self.register_class()?;
        let hwnd = self.make_window(inst)?;
        let explorer = self.install(hwnd);
        self.announce(hwnd, explorer);
        Ok(())
    }

    fn cancelled(&self) -> bool {
        self.shared.close.load(Ordering::SeqCst)
    }

    fn ready(&mut self) {
        // The guard hears of the window from this thread, before the broadcast sends any app to it: if the UI dies right after,
        // the guard already knows it must tell the apps to go back. (The UI posts the same value when it hears `EV_READY`.)
        if !self.isolated {
            crate::guard::tray_hosting_from_host(true);
        }
        crate::msgs::post_tray_host(self.gen, EV_READY);
    }

    fn raise(&mut self) {
        let Some(h) = self.hwnd.filter(|_| !self.isolated) else {
            return;
        };
        raise_to_top(raw(h));
    }

    fn hook(&mut self) {
        observe::start(&self.observe, &self.shared);
    }

    fn unhook(&mut self) {
        observe::stop();
    }

    /// The first broadcast (the state exists: our window is first, then the re-add window is watched) or the last one, after
    /// `destroy` (no state: a plain broadcast, the apps go back to explorer).
    fn broadcast(&mut self) {
        if self.isolated {
            return;
        }
        match with_state(|s| s.gate.allow(s.start.elapsed().as_millis() as u64)) {
            Some(true) => settle::broadcast("host start", false),
            Some(false) => log::warn!("tray host: the start's broadcast was refused by the gate"),
            None => {
                let posted = broadcast_taskbar_created(&self.skip, 0, false);
                log::info!(
                    "tray host: TaskbarCreated broadcast {}",
                    posted.map_or("failed".to_owned(), |p| format!(
                        "sent to {} windows{}",
                        p.windows,
                        p.refusal_text()
                    ))
                );
            }
        }
    }

    fn pump(&mut self) {
        let mut msg = MSG::default();
        // SAFETY: the standard message loop of the window's thread; `msg` outlives the calls. It ends on `WM_QUIT`, which
        // only this process's `HostHandle::close` (a thread message) or the window's own `WM_DESTROY` post.
        unsafe {
            while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
    }

    fn destroy(&mut self) {
        HOST_HWND.store(0, Ordering::Release);
        HOST_TID.store(0, Ordering::SeqCst);
        let state = STATE.with(|s| s.borrow_mut().take());
        if let Some(mut s) = state {
            for h in [s.reorder_hook.take(), s.foreground_hook.take()]
                .into_iter()
                .flatten()
            {
                // SAFETY: the hook came from `SetWinEventHook` on this thread.
                let _ = unsafe { UnhookWinEvent(h) };
            }
            for (_, w) in s.watches.drain() {
                end_watch(w, true);
            }
        }
        // SAFETY: the window belongs to this thread; destroying a window that is gone fails harmlessly.
        unsafe {
            if let Some(h) = self.hwnd.take() {
                if IsWindow(Some(h)).as_bool() {
                    let _ = DestroyWindow(h);
                }
            }
            if let Ok(inst) = GetModuleHandleW(None) {
                let _ = UnregisterClassW(PCWSTR(self.class.as_ptr()), Some(inst.into()));
            }
        }
        // A new icon identity whose write is still waiting for its timer goes to the file now (the window and its timer are gone).
        ORDER_ARMED.store(false, Ordering::Release);
        crate::tray::save_order();
        SNAPSHOT_ARMED.store(false, Ordering::Release);
        crate::tray::saved::save_snapshot(true);
        // The icons are gone with the window: apps put them back in explorer's tray.
        crate::tray::clear_model();
        SHARED.with(|s| *s.borrow_mut() = None);
        log::info!("tray host: window destroyed, class unregistered");
        log::debug!("tray host: counters {:?}", self.shared.counters);
    }
}
