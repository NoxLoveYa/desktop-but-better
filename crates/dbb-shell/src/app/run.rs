//! The end of the UI (quit, shutdown), the message loop with its wait set, and `run`.

use dbb_win::comp::{CompHost, SystemWatch};
use std::collections::HashMap;
use std::sync::atomic::Ordering;
use windows::core::{w, BOOL};
use windows::Win32::Foundation::{HANDLE, HWND, WAIT_FAILED, WAIT_OBJECT_0};
use windows::Win32::System::Console::SetConsoleCtrlHandler;
use windows::Win32::System::Threading::INFINITE;
use windows::Win32::UI::WindowsAndMessaging::{
    DestroyWindow, DispatchMessageW, MsgWaitForMultipleObjectsEx, PeekMessageW, PostQuitMessage,
    RegisterWindowMessageW, SetTimer, TranslateMessage, MSG, MWMO_INPUTAVAILABLE, PM_REMOVE,
    QS_ALLINPUT, WM_QUIT,
};

use crate::appbar::RelayoutBackoff;
use crate::backdrop_timer::OneShot;
use crate::bar::render;
use crate::dock::follow::Follow;
use crate::dock::DockUi;
use crate::fullscreen::Watchers;
use crate::guard::{GuardLink, EXIT_RESTART};
use crate::msgs::{self, *};
use crate::reentry::Tag;
use crate::refraction_triggers::Triggers;
use crate::settings_watch::{self, SettingsWatch};
use crate::top_bar;

use super::{
    create_app_window, with_app, App, DevOpts, Mode, Quit, ReadyGate, APP, EXIT_FATAL,
    TASKBAR_CREATED,
};

impl App {
    pub(super) fn quit(&mut self, how: Quit) {
        // First: the panel closes and the keyboard hook gives the keys back, before the guard is told to restore the
        // taskbar (`Quit::All`) or this process is gone. The flag stops a launcher message that is still queued from
        // opening the panel again.
        self.quitting = true;
        self.release_keyboard();
        // A display mode the user did not keep goes back before the guard restores the taskbar and the process ends.
        self.revert_before_quit();
        match how {
            Quit::All => {
                if let Some(g) = &self.guard {
                    g.quit_all();
                }
            }
            Quit::Restart => self.exit_code = EXIT_RESTART,
            Quit::GuardGone => log::warn!("the guard exited; the UI leaves"),
            Quit::Fatal => self.exit_code = EXIT_FATAL,
        }
        // SAFETY: a plain call; ends the message loop of this thread.
        unsafe { PostQuitMessage(0) };
    }

    /// Everything that must end before the process does: watchers, bars (each takes its reservation back), windows.
    fn shutdown(&mut self) {
        // First: the launcher's panel (what it left runs) and the keyboard hook (`quit` did it already; a second call changes
        // nothing), then the popups' windows (pinned ones too), which must go while the thread's state is alive, not in
        // its destructor.
        self.release_keyboard();
        crate::popup::dismiss_all();
        self.watchers.stop();
        self.corners = Default::default();
        self.follow = Follow::default();
        self.apps = None;
        for bar in std::mem::take(&mut self.top_bars) {
            self.retire(bar);
        }
        for dock in std::mem::take(&mut self.docks) {
            self.retire(dock);
        }
        crate::glass_window::release();
        crate::volume::stop();
        crate::microphone::stop();
        crate::microphone::sync_hotkey(self.hwnd.0 as isize, "");
        crate::network::stop();
        crate::battery::stop();
        crate::display::stop();
        self.stop_status_workers();
        crate::media::stop();
        // The host's window goes and the apps are told (bounded wait), then the guard: it has nothing left to undo. A host that
        // did not end in time leaves the guard at 1, so the guard tells the apps when this process is gone.
        if crate::tray::shutdown() {
            if let Some(g) = &self.guard {
                g.tray_hosting(false);
            }
        }
        self.watch = None;
        self._system = None;
        self.backdrop_timer = None;
        self.triggers = None;
    }
}

/// The tag of a job the message loop itself starts (the settings folder or the guard process was signalled), for the log.
const LOOP_WAKE: Tag = Tag(0, 0);

enum Wake {
    Settings,
    Guard,
    /// The refraction deadline timer fired.
    Backdrop,
    /// The folder of the open stack popover changed (`docs/dock-extras.md` 4.7).
    Stack,
    Messages,
}

/// The handles of this turn of the loop, in wait order.
fn wait_set() -> Vec<(Wake, HANDLE)> {
    APP.with(|serial| {
        serial
            .peek(|app| {
                let mut set = Vec::new();
                if let Some(w) = &app.watch {
                    set.push((Wake::Settings, w.handle()));
                }
                if let Some(h) = app.guard.as_ref().and_then(GuardLink::process) {
                    set.push((Wake::Guard, h));
                }
                if let Some(t) = &app.backdrop_timer {
                    set.push((Wake::Backdrop, t.handle()));
                }
                // Asked again every turn: the handle changes with each open of the popover, and is `None` while none is.
                if let Some(h) = app.dock_ui.stack_wait_handle() {
                    set.push((Wake::Stack, h));
                }
                set
            })
            .unwrap_or_default()
    })
}

/// Whether the loop calls `TranslateMessage` for a message of `window`: only the input window of the open text popup.
pub(super) fn translates(window: isize) -> bool {
    crate::popup::wants_text(window)
}

/// Drains the queue. `true` once `WM_QUIT` was taken.
fn pump() -> bool {
    let mut msg = MSG::default();
    // SAFETY: `msg` outlives the calls; the window procedures are ours.
    unsafe {
        while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
            if msg.message == WM_QUIT {
                return true;
            }
            // `WM_CHAR` and the IME only for the input window of an open popup that asks for text (the launcher's field);
            // every other window, the bars and the menus, hears the keys as before.
            if translates(msg.hwnd.0 as isize) {
                let _ = TranslateMessage(&msg);
            }
            DispatchMessageW(&msg);
        }
    }
    false
}

fn message_loop() {
    loop {
        let set = wait_set();
        let handles: Vec<HANDLE> = set.iter().map(|(_, h)| *h).collect();
        let list = (!handles.is_empty()).then_some(&handles[..]);
        // SAFETY: `handles` outlives the call; `MWMO_INPUTAVAILABLE` returns for input that was already queued.
        let r = unsafe {
            MsgWaitForMultipleObjectsEx(list, INFINITE, QS_ALLINPUT, MWMO_INPUTAVAILABLE)
        };
        if r == WAIT_FAILED {
            log::error!(
                "MsgWaitForMultipleObjectsEx failed: {}",
                windows::core::Error::from_thread()
            );
            return;
        }
        let wake = match r.0.checked_sub(WAIT_OBJECT_0.0).map(|i| i as usize) {
            Some(i) if i < set.len() => &set[i].0,
            _ => &Wake::Messages,
        };
        crate::trace::count(
            "loop",
            match wake {
                Wake::Messages => 0,
                Wake::Settings => 1,
                Wake::Guard => 2,
                Wake::Backdrop => 3,
                Wake::Stack => 4,
            },
        );
        match wake {
            Wake::Messages => {
                if pump() {
                    return;
                }
            }
            Wake::Settings => {
                with_app(LOOP_WAKE, |a| a.on_settings_signal());
            }
            Wake::Backdrop => {
                with_app(LOOP_WAKE, |a| a.on_backdrop_timer());
                if pump() {
                    return;
                }
            }
            Wake::Stack => {
                with_app(LOOP_WAKE, |a| a.dock_ui.on_stack_change());
            }
            Wake::Guard => {
                // A `DBB_QUIT_ALL` we posted ourselves is already on its way; the guard handle only matters when it
                // died on its own.
                with_app(LOOP_WAKE, |a| a.quit(Quit::GuardGone));
                if pump() {
                    return;
                }
            }
        }
    }
}

unsafe extern "system" fn ctrl_handler(ctrl_type: u32) -> BOOL {
    // CTRL_C_EVENT 0, CTRL_BREAK_EVENT 1, CTRL_CLOSE_EVENT 2.
    if ctrl_type > 2 || msgs::app_hwnd() == 0 {
        return false.into();
    }
    log::info!("console control event {ctrl_type}: quitting");
    msgs::post_quit();
    true.into()
}

/// Runs the UI until it quits. Returns the process exit code: 0, or 3 for "restart".
pub fn run(mode: Mode, dev: DevOpts) -> Result<u32, String> {
    crate::trace::mark("run begins");
    let hwnd = create_app_window()?;
    register_taskbar_created();
    msgs::set_app_hwnd(hwnd.0 as isize);
    // The input windows of the bars forward their mouse messages as this one (W7b top bars, W7a dock).
    crate::glass_window::set_input_message(crate::dock::wm::INPUT);

    let host = make_host(hwnd)?;
    // After the host's `RoInitialize`; before the first layout, which registers the docks' drop targets (`set_ole`).
    let ole = super::extras::init_ole();
    let guard = connect_guard(mode);
    let system = watch_system();
    // The first start writes the default settings file; it comes first so the pin sync adds to it instead of making it.
    if let Some(path) = dbb_config::settings_path() {
        dbb_config::seed_first_run(&path);
    }
    // Every start: `dock.pinned` is synced with the Windows taskbar pins (`actions::pin_sync`), before the settings load.
    let _ = crate::trace::timed("sync_pins", crate::actions::sync_pins);
    let run_secs = dev.run_secs;
    let remove_after = dev.simulate_removal;
    let mut app = new_app(hwnd, host, guard, system, dev);
    app.dock_ui.set_ole(ole);
    APP.with(|serial| serial.set(app));
    with_app(LOOP_WAKE, move |a| {
        a.start_bars();
        a.sync_jump_options();
        a.sync_corners();
        a.arm_sim_cursor();
        a.sync_audio();
        a.sync_microphone();
        a.sync_network();
        a.sync_battery();
        a.sync_display();
        a.sync_keyboard();
        a.sync_bluetooth();
        a.sync_stats();
        a.sync_tray();
        a.sync_media();
        a.sync_switcher();
        a.sync_launcher();
        a.sync_admin();
        a.start_admin_update();
    });
    if let Some(secs) = remove_after {
        // SAFETY: our own window; a one-shot timer, killed when it fires.
        unsafe {
            SetTimer(
                Some(hwnd),
                TIMER_SIM_REMOVAL,
                secs.saturating_mul(1000),
                None,
            )
        };
    }
    if let Some(secs) = run_secs {
        // SAFETY: our own window; a one-shot timer, killed when it fires.
        unsafe { SetTimer(Some(hwnd), TIMER_RUN_END, secs.saturating_mul(1000), None) };
    }

    message_loop();

    let code = end_app();
    msgs::set_app_hwnd(0);
    // SAFETY: our window, destroyed once, after the bars are gone.
    let _ = unsafe { DestroyWindow(hwnd) };
    // Last: every window that held a drop target is gone, and the clipboard keeps what "Copy" of a stack item put there.
    super::extras::end_ole(ole);
    Ok(code)
}

/// The id of the `TaskbarCreated` broadcast, for `app_proc`.
fn register_taskbar_created() {
    // SAFETY: a plain call with a literal.
    TASKBAR_CREATED.store(
        unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) },
        Ordering::Relaxed,
    );
}

/// The composition host; when it fails the window and the app hwnd go again.
fn make_host(hwnd: HWND) -> Result<CompHost, String> {
    match crate::trace::timed("CompHost::new", CompHost::new) {
        Ok(h) => Ok(h),
        Err(e) => {
            msgs::set_app_hwnd(0);
            // SAFETY: our window, destroyed once.
            let _ = unsafe { DestroyWindow(hwnd) };
            Err(format!("composition host: {e}"))
        }
    }
}

/// The link to the guard, or (standalone) the console control handler.
fn connect_guard(mode: Mode) -> Option<GuardLink> {
    match mode {
        Mode::Guard(h) => Some(GuardLink::connect(h)),
        Mode::Standalone => {
            // SAFETY: the handler is an `extern "system"` function that never unwinds.
            if let Err(e) = unsafe { SetConsoleCtrlHandler(Some(ctrl_handler), true) } {
                log::warn!("SetConsoleCtrlHandler: {e}");
            }
            None
        }
    }
}

/// The `UISettings` watch; without it the system look is read once.
fn watch_system() -> Option<SystemWatch> {
    match crate::trace::timed("SystemWatch::new", || {
        SystemWatch::new(|_| msgs::post_system())
    }) {
        Ok(s) => Some(s),
        Err(e) => {
            log::warn!("UISettings watch: {e}");
            None
        }
    }
}

/// The app state, before its first message.
fn new_app(
    hwnd: HWND,
    host: CompHost,
    guard: Option<GuardLink>,
    system: Option<SystemWatch>,
    dev: DevOpts,
) -> App {
    let mut dock_ui = DockUi::new(hwnd.0 as isize);
    dock_ui.set_dev_label(dev.show_label);
    let settings = crate::trace::timed("settings load", settings_watch::load_initial);
    App {
        launcher: crate::launcher::Launcher::new(&settings, hwnd.0 as isize),
        launcher_monitor: None,
        follow_sent: None,
        summon_note: String::new(),
        watching: false,
        quitting: false,
        hwnd,
        host,
        guard,
        settings,
        watch: SettingsWatch::new(),
        glass_env: render::Env::read(system.as_ref().map(SystemWatch::snapshot), None),
        energy_saver: None,
        _system: system,
        monitors: Vec::new(),
        top_bars: Vec::new(),
        top: top_bar::TopBars::new(),
        docks: Vec::new(),
        apps: None,
        dock_ui,
        corners: Default::default(),
        fullscreen: HashMap::new(),
        bars_anim: Default::default(),
        watchers: Watchers::default(),
        follow: Follow::new(dev.sim_cursor),
        exit_code: 0,
        only_monitor: dev.only_monitor,
        backdrop_timer: OneShot::new()
            .map_err(|e| log::warn!("refraction deadline timer: {e}"))
            .ok(),
        triggers: Some(Triggers::register(hwnd)),
        boot: None,
        boot_popover: dev.open_popover,
        boot_pins: dev.pin_popovers.clone(),
        warm_slow_seen: false,
        ready: ReadyGate::default(),
        popup_dock: None,
        relayout: RelayoutBackoff::default(),
        switch: super::switch::SwitchState::new(),
        status: Default::default(),
    }
}

/// Takes the app out of its cell and shuts it down; the exit code it asked for.
fn end_app() -> u32 {
    APP.with(|serial| {
        let mut app = serial.take();
        let code = app.as_ref().map_or(0, |a| a.exit_code);
        if let Some(a) = app.as_mut() {
            a.shutdown();
        }
        // The app (and with it every window, so every source) is gone before the join.
        drop(app);
        // The sources of the bars and popups end on threads of their own: the process must not exit under them (a DLL
        // unload with a capture session still closing). A thread that does not end in time is logged and left.
        crate::glass_window::join_source_stops(crate::glass_window::SOURCE_STOP_WAIT);
        code
    })
}
