//! The tracker: owns the hooks and the model, and turns what the hooks queued into model events.

use std::collections::HashSet;
use std::time::Instant;

use windows::{
    core::w,
    Win32::{
        Foundation::HWND,
        System::Threading::GetCurrentProcessId,
        UI::{
            Accessibility::{SetWinEventHook, UnhookWinEvent, HWINEVENTHOOK},
            WindowsAndMessaging::{
                DeregisterShellHookWindow, DestroyWindow, GetForegroundWindow,
                GetWindowThreadProcessId, RegisterShellHookWindow, RegisterWindowMessageW,
            },
        },
    },
};

use super::super::identity;
use super::super::model::{Event, Facts, Model};
use super::super::pending::Pending;
use super::super::{AppId, Delta, Hwnd, Ms};
use super::thread::HookThread;
use super::{
    classify, create_hook_window, is_top_level, is_topmost, on_win_event, root_owner, take_queue,
    top_level_windows, with_shared, Action, Shared, SharedState, EVENT_OBJECT_NAMECHANGE, SHARED,
    WINEVENT_OUTOFCONTEXT,
};

/// Owns the hooks and the model. Create it on the UI thread; drop it there.
pub struct Tracker {
    model: Model,
    window: HWND,
    /// The thread of the window-range hooks (see [`super::thread`]).
    hooks: Option<HookThread>,
    /// `EVENT_OBJECT_NAMECHANGE` hooks, one per thread of a front window (see [`Tracker::sync_name_hooks`]).
    name_hooks: Vec<ScopedHook>,
    started: Instant,
    our_pid: u32,
    /// Launches clicked in our dock or menus that wait for their first window (it is brought to the front).
    pending: Pending,
}

/// A WinEvent hook that only hears one thread: (process, thread) and its handle.
struct ScopedHook {
    scope: Scope,
    hook: HWINEVENTHOOK,
}

/// (process id, thread id) of a window.
type Scope = (u32, u32);

/// The scopes to hook and the scopes to unhook so that `have` becomes `wanted` (both without duplicates).
pub(super) fn scope_diff(wanted: &[Scope], have: &[Scope]) -> (Vec<Scope>, Vec<Scope>) {
    let add = wanted
        .iter()
        .copied()
        .filter(|s| !have.contains(s))
        .collect();
    let remove = have
        .iter()
        .copied()
        .filter(|s| !wanted.contains(s))
        .collect();
    (add, remove)
}

fn thread_of(h: Hwnd) -> Option<Scope> {
    let mut pid = 0u32;
    // SAFETY: `pid` is a live local the call writes through.
    let tid = unsafe { GetWindowThreadProcessId(HWND(h as *mut _), Some(&mut pid)) };
    (tid != 0 && pid != 0).then_some((pid, tid))
}

impl Tracker {
    /// Installs the shell hook window and the WinEvent hooks, scans the open windows, and from now on posts `msg`
    /// to `notify_hwnd` whenever [`Tracker::process`] has something to do (at most one message in flight).
    pub fn start(notify_hwnd: isize, msg: u32) -> Result<Tracker, String> {
        let window = create_hook_window()?;
        // SAFETY: a plain call with a literal.
        let shellhook_msg = unsafe { RegisterWindowMessageW(w!("SHELLHOOK")) };
        let state = SharedState::default();
        SHARED.with(|s| *s.borrow_mut() = state.clone());
        with_shared(|s| {
            *s = Shared {
                notify: Some((notify_hwnd, msg)),
                shellhook_msg,
                ..Shared::default()
            };
        });
        identity::set_notify(notify_hwnd, msg);
        // SAFETY: our own window.
        if !unsafe { RegisterShellHookWindow(window) }.as_bool() {
            log::warn!("RegisterShellHookWindow failed: the WinEvent hooks are the only source");
        }
        // `EVENT_OBJECT_NAMECHANGE` is not in the hook thread's ranges: it comes from every object of every process
        // (browsers and chat apps report tens per second, 99 % of them for child objects), so it is hooked per front
        // window's thread ([`Tracker::sync_name_hooks`]).
        let hooks = match HookThread::start(state) {
            Ok(h) => h,
            Err(e) => {
                let mut t = Tracker {
                    model: Model::new(),
                    window,
                    hooks: None,
                    name_hooks: Vec::new(),
                    started: Instant::now(),
                    our_pid: 0,
                    pending: Pending::default(),
                };
                t.stop();
                return Err(e);
            }
        };
        let mut t = Tracker {
            model: Model::new(),
            window,
            hooks: Some(hooks),
            name_hooks: Vec::new(),
            started: Instant::now(),
            // SAFETY: no preconditions.
            our_pid: unsafe { GetCurrentProcessId() },
            pending: Pending::default(),
        };
        t.rescan();
        Ok(t)
    }

    /// The model: apps, foreground, front app per monitor.
    pub fn model(&self) -> &Model {
        &self.model
    }

    /// Every tracked window, most recently active first (the switcher's list).
    pub fn switch_list(&self) -> Vec<super::super::SwitchEntry> {
        self.model.switch_list()
    }

    fn now(&self) -> Ms {
        self.started.elapsed().as_millis() as Ms
    }

    /// Takes the window in front now as the most recent one, when the model does not have it yet: the foreground event
    /// of a switch (the switcher's own) may still be on its way, and the list of a quick second Alt+Tab must not be the
    /// old order. The event, when it comes, finds the window first already and changes nothing.
    pub fn sync_foreground(&mut self) -> Delta {
        let front = super::super::focus::front_root();
        if !self.model.lags_behind(front) {
            return Delta::default();
        }
        let now = self.now();
        self.activated(front, now)
    }

    /// Takes what the hooks queued and updates the model. Call it on the notification message.
    pub fn process(&mut self) -> Delta {
        let (raws, overflow) = take_queue();
        let mut delta = Delta::default();
        // The clicks come first, so that the waits they start exist before this turn's events are judged. The queue may
        // hold events older than a click (the foreground a menu gave back before it reported its pick): a click carries
        // the foreground window it was made over, and moving to that window does not end its launch.
        self.take_clicks();
        crate::trace::step("tracker clicks");
        if overflow {
            log::warn!("window events overflowed: scanning every window");
            delta.merge(self.rescan());
            crate::trace::step("tracker rescan");
        }
        let now = self.now();
        // Windows that were slow to say who they are have answered: they are seen again.
        for (h, recheck) in identity::take_ready() {
            delta.merge(self.refresh_with(h, now, recheck));
        }
        crate::trace::step("tracker slow identities");
        let mut titles: HashSet<Hwnd> = HashSet::new();
        for raw in raws {
            let action = classify(raw);
            if let Action::Title(h) = action {
                // A burst of name changes: the title is read once, as it is now.
                if !titles.insert(h) {
                    continue;
                }
            }
            delta.merge(self.run(action, now));
            crate::trace::step(action.step_name());
        }
        self.sync_name_hooks();
        crate::trace::step("tracker name hooks");
        delta
    }

    /// Title changes are heard only from the threads of the front windows (one per monitor), the ones the top bars
    /// show; a hook for every thread of the system would wake us for every name change of every object of every app.
    /// Other windows' titles come from `HSHELL_REDRAW` and are read again when the window comes to the front or when
    /// a menu lists them ([`Tracker::refresh_titles`]).
    fn sync_name_hooks(&mut self) {
        let mut wanted: Vec<Scope> = self
            .model
            .front_windows()
            .into_iter()
            .filter_map(thread_of)
            .filter(|(pid, _)| *pid != self.our_pid)
            .collect();
        wanted.sort_unstable();
        wanted.dedup();
        let have: Vec<Scope> = self.name_hooks.iter().map(|h| h.scope).collect();
        let (add, remove) = scope_diff(&wanted, &have);
        for scope in remove {
            if let Some(i) = self.name_hooks.iter().position(|h| h.scope == scope) {
                let old = self.name_hooks.swap_remove(i);
                // SAFETY: the handle came from `SetWinEventHook` on this thread.
                let _ = unsafe { UnhookWinEvent(old.hook) };
            }
        }
        for scope in add {
            // SAFETY: as the hooks in `start`; the process and thread ids scope the hook to that one thread.
            let hook = unsafe {
                SetWinEventHook(
                    EVENT_OBJECT_NAMECHANGE,
                    EVENT_OBJECT_NAMECHANGE,
                    None,
                    Some(on_win_event),
                    scope.0,
                    scope.1,
                    WINEVENT_OUTOFCONTEXT,
                )
            };
            if !hook.0.is_null() {
                self.name_hooks.push(ScopedHook { scope, hook });
            }
        }
    }

    /// Reads the title of every tracked window now. For a menu that lists windows: titles of windows that are not in
    /// front are not followed event by event.
    pub fn refresh_titles(&mut self) -> Delta {
        let now = self.now();
        let mut delta = Delta::default();
        for h in self.model.hwnds() {
            delta.merge(self.model.apply(
                Event::Title {
                    hwnd: h,
                    title: identity::title(h),
                },
                now,
            ));
        }
        delta
    }

    fn run(&mut self, action: Action, now: Ms) -> Delta {
        match action {
            Action::Ignore => Delta::default(),
            Action::Refresh(h) => {
                let was = self.model.contains(h);
                let delta = self.refresh(h, now);
                // A window of any monitor appeared, or went (hidden, cloaked): the auto-hiding docks read the front
                // window of each monitor again (`dock::dodge`).
                if was != self.model.contains(h) {
                    crate::msgs::post_foreground();
                }
                delta
            }
            Action::Destroyed(h) => {
                identity::forget(h);
                let was = self.model.contains(h);
                let delta = self.model.apply(Event::Destroyed(h), now);
                if was {
                    crate::msgs::post_foreground();
                }
                delta
            }
            Action::Activated(h) => self.activated(h, now),
            Action::Flash(h) => {
                let mut delta = Delta::default();
                if !self.model.contains(h) {
                    delta.merge(self.refresh(h, now));
                }
                delta.merge(self.model.apply(Event::Flash(h), now));
                delta
            }
            Action::Title(h) if self.model.contains(h) => self.model.apply(
                Event::Title {
                    hwnd: h,
                    title: identity::title(h),
                },
                now,
            ),
            Action::Monitor(h) if self.model.contains(h) => match identity::monitor_device(h) {
                Some(monitor) => {
                    // The front window of a monitor that does not have the focus moved or was resized.
                    crate::msgs::post_foreground();
                    self.model.apply(Event::Monitor { hwnd: h, monitor }, now)
                }
                None => Delta::default(),
            },
            Action::Minimized(h, minimized) if self.model.contains(h) => {
                crate::msgs::post_foreground();
                self.model
                    .apply(Event::Minimized { hwnd: h, minimized }, now)
            }
            Action::Title(_) | Action::Monitor(_) | Action::Minimized(..) => Delta::default(),
            // Not a window event: the keyboard item reads the layout of the app in front again (no model change).
            Action::Language(_) => {
                crate::keyboard::language_changed();
                Delta::default()
            }
        }
    }

    /// `h` came to the front (`h` is 0 when no window has the foreground).
    fn activated(&mut self, h: Hwnd, now: Ms) -> Delta {
        let mut delta = Delta::default();
        let mut target = h;
        if h != 0 && !self.model.contains(h) {
            // It may be a window whose show we have not handled yet, or a dialog of a tracked window.
            delta.merge(self.refresh(h, now));
            if !self.model.contains(h) {
                let owner = root_owner(h);
                if owner != 0 && self.model.contains(owner) {
                    target = owner;
                }
            }
        }
        if h != 0 && !self.pending.is_empty() {
            // Another window than the click's in front, and not a window of a waiting launch: the user moved on.
            let ours = thread_of(h).is_some_and(|(pid, _)| pid == self.our_pid);
            let who = if ours {
                Vec::new()
            } else {
                self.identities_of(&[h, target])
            };
            crate::trace::step("process image");
            self.pending.foreground(h, ours, &who);
        }
        delta.merge(self.model.apply(Event::Activated(target), now));
        // Some windows (WinUI/Chromium shells such as Arc and Dia) may change their text without a name-change
        // event reaching us: the title is read again whenever the window comes to the front [U].
        if target != 0 && self.model.contains(target) {
            let title = identity::title(target);
            crate::trace::step("title read");
            delta.merge(self.model.apply(
                Event::Title {
                    hwnd: target,
                    title,
                },
                now,
            ));
            // The window is now the front of its monitor: the docks read the fronts again, after the model
            // has it (the foreground hook of the fullscreen watcher may have been heard before this).
            crate::msgs::post_foreground();
        }
        delta
    }

    fn refresh(&mut self, h: Hwnd, now: Ms) -> Delta {
        self.refresh_with(h, now, false)
    }

    /// `recheck`: the window joined under the identity of the slow-answer fallback and its real answer is here; the
    /// identity the model has is not kept, so the answer is read and the window moves to its app if that differs.
    fn refresh_with(&mut self, h: Hwnd, now: Ms, recheck: bool) -> Delta {
        if h == 0 {
            return Delta::default();
        }
        let tracked = self.model.contains(h);
        if !tracked && !is_top_level(h) {
            return Delta::default();
        }
        let known: Option<AppId> = if recheck {
            None
        } else {
            self.model.app_of(h).cloned()
        };
        let facts: Option<Facts> = identity::read(h, self.our_pid, known.as_ref());
        crate::trace::step("identity read");
        let fresh = if tracked {
            None
        } else {
            facts.as_ref().map(|f| (f.id.clone(), f.minimized))
        };
        let mut delta = self.model.apply(Event::Seen { hwnd: h, facts }, now);
        crate::trace::step("model apply");
        if let Some((id, minimized)) = fresh {
            delta.merge(self.on_new_window(h, &id, minimized, now));
        }
        delta
    }

    /// Looks at every window again (start-up, overflow, explorer restart) and takes the foreground window.
    pub fn rescan(&mut self) -> Delta {
        let now = self.now();
        let windows = top_level_windows();
        // The hook thread lets the `Destroy` of these windows through. Before the identity reads, which are slow: a window
        // that closes meanwhile still has its `Destroy` heard, and the scan result is not left with a window that is gone.
        with_shared(|s| s.known.extend(windows.iter().copied()));
        let mut list: Vec<(Hwnd, Facts)> = windows
            .into_iter()
            .filter_map(|h| identity::read(h, self.our_pid, self.model.app_of(h)).map(|f| (h, f)))
            .collect();
        // The scan order is the model's "most recently active first" until the first activations: an always-on-top
        // window is not taken for the front of its monitor because it is on top (the sort is stable).
        list.sort_by_key(|(h, _)| is_topmost(*h));
        let mut delta = self.model.apply(Event::Scan(list), now);
        // SAFETY: no preconditions.
        let fg = unsafe { GetForegroundWindow() }.0 as isize;
        delta.merge(self.run(Action::Activated(fg), now));
        self.sync_name_hooks();
        delta
    }

    /// `TaskbarCreated`: explorer restarted and forgot the shell hook window.
    pub fn on_taskbar_created(&mut self) -> Delta {
        // SAFETY: our own window.
        if !unsafe { RegisterShellHookWindow(self.window) }.as_bool() {
            log::warn!("RegisterShellHookWindow failed after TaskbarCreated");
        }
        self.rescan()
    }

    /// A launch was started: the dock icon of `id` bounces until its first window (or 10 s).
    pub fn launched(&mut self, id: AppId) -> Delta {
        let now = self.now();
        // The click that started this launch is known before the launch returns: its wait starts now, with the timer.
        self.take_clicks();
        self.model.apply(Event::Launch(id), now)
    }

    /// Milliseconds until the next `starting` state or pending launch ends, for a one-shot timer (at least 1); `None`
    /// when nothing is waiting.
    pub fn next_timeout_ms(&self) -> Option<u32> {
        let now = self.now();
        let deadline = [self.model.next_deadline(), self.pending.next_deadline()]
            .into_iter()
            .flatten()
            .min();
        deadline.map(|d| d.saturating_sub(now).clamp(1, u32::MAX as u64) as u32)
    }

    /// The one-shot timer of [`Tracker::next_timeout_ms`] fired.
    pub fn on_deadline(&mut self) -> Delta {
        let now = self.now();
        self.pending.expire(now);
        self.model.expire(now)
    }

    fn stop(&mut self) {
        for old in self.name_hooks.drain(..).filter(|h| !h.hook.0.is_null()) {
            // SAFETY: the handle came from `SetWinEventHook` on this thread.
            let _ = unsafe { UnhookWinEvent(old.hook) };
        }
        // The hook thread ends before the state is reset: it cannot queue into the next tracker's state.
        self.hooks = None;
        if !self.window.0.is_null() {
            // SAFETY: our own window, destroyed once.
            unsafe {
                let _ = DeregisterShellHookWindow(self.window);
                let _ = DestroyWindow(self.window);
            }
            self.window = HWND::default();
        }
        with_shared(|s| *s = Shared::default());
        identity::set_notify(0, 0);
    }
}

mod launch;

impl Drop for Tracker {
    fn drop(&mut self) {
        self.stop();
    }
}
