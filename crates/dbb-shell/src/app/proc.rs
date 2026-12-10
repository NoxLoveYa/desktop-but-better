//! The window procedure of the app window: one helper per group of messages, tried in the order of the arms.

use std::sync::atomic::Ordering;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{
    DefWindowProcW, KillTimer, WM_CLOSE, WM_DISPLAYCHANGE, WM_ENDSESSION, WM_HOTKEY,
    WM_QUERYENDSESSION, WM_SETTINGCHANGE, WM_TIMECHANGE, WM_TIMER,
};

use crate::appbar::{self, ABN_FULLSCREENAPP, ABN_POSCHANGED};
use crate::dock::wm as dock_wm;
use crate::msgs::dock_extras::{
    TIMER_BIN_SETTLE, TIMER_JUMP_BUDGET, TIMER_STACK_SETTLE, WM_APP_BIN, WM_APP_BIN_KEY,
    WM_APP_BIN_NOTIFY, WM_APP_CORNER, WM_APP_DRAG_OUT, WM_APP_DROP, WM_APP_JUMP, WM_APP_STACK,
};
use crate::msgs::{self, *};
use crate::reentry::Tag;
use crate::refraction_triggers;
use crate::top_bar;

use super::launch::LAUNCHER_ENV_CHANGED;
use super::{
    arm_relayout, extras, post_clock, post_wallpaper_changed, setting_is, switch, wake_app,
    with_app, Quit, END_SESSION_WAIT_MS, REGISTERED, SPI_SETDESKWALLPAPER, SPI_SETHIGHCONTRAST,
    SPI_SETSTICKYKEYS, SPI_SETTHREADLOCALINPUTSETTINGS, SPI_SETWORKAREA, TASKBAR_CREATED,
};

pub(super) unsafe extern "system" fn app_proc(
    hwnd: HWND,
    msg: u32,
    wp: WPARAM,
    lp: LPARAM,
) -> LRESULT {
    if msg == WM_TIMER {
        crate::trace::count("timer", wp.0 as u32);
    } else {
        crate::trace::count("msg", msg);
    }
    let tag = Tag(msg, if msg == WM_TIMER { wp.0 } else { 0 });
    // The owner-drawn items and submenus of the shell's own menu of a stack item (only while one is showing).
    if let Some(result) = dbb_win::shell_item::menu_message(msg, wp.0, lp.0) {
        return result;
    }
    if let Some(result) = os_message(hwnd, msg, wp, lp) {
        return result;
    }
    if let Some(result) = app_message(msg, wp, lp, tag) {
        return result;
    }
    if let Some(result) = power_message(hwnd, msg, wp, lp, tag) {
        return result;
    }
    if let Some(result) = timer_message(hwnd, msg, wp, lp, tag) {
        return result;
    }
    if let Some(result) = extras_message(msg, wp, lp, tag) {
        return result;
    }
    if let Some(result) = routed_message(msg, wp, lp, tag) {
        return result;
    }
    if let Some(result) = session_message(msg, wp, tag) {
        return result;
    }
    // SAFETY: forwarding the message this procedure was called with.
    unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
}

/// Display, setting, time and app bar messages.
fn os_message(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
    let result = match msg {
        WM_DISPLAYCHANGE => {
            msgs::post_display_change();
            crate::glass_window::display_changed();
            // The layer under the strips may look different now (resolution, arrangement): read it again.
            post_wallpaper_changed();
            LRESULT(0)
        }
        WM_SETTINGCHANGE => {
            if wp.0 == SPI_SETWORKAREA {
                arm_relayout(hwnd, RELAYOUT_QUIET_MS);
            } else if wp.0 == SPI_SETHIGHCONTRAST {
                msgs::post_system();
            } else if wp.0 == SPI_SETDESKWALLPAPER {
                // Another picture (or slideshow step): the top bars read what is under their strips again.
                post_wallpaper_changed();
            } else if wp.0 == SPI_SETSTICKYKEYS {
                // The launcher's Win key gate: Sticky Keys on keeps Windows' Start (sent message: a post).
                msgs::post_sticky_keys();
            } else if wp.0 == SPI_SETTHREADLOCALINPUTSETTINGS {
                // Per-window or global input methods changed: the keyboard state reads the mode again (a request to
                // the worker's queue, nothing here).
                crate::keyboard::input_settings_changed();
            } else if setting_is(lp, "intl") {
                // The user's date and time formats changed: the clock text is made again. The system of measurement may
                // have too: the stats item asks it again.
                post_clock();
                crate::stats::locale_changed();
            } else if setting_is(lp, "Environment") {
                // PATH may have changed: the launcher drops the program names of `>` (a post: sent message).
                msgs::post(
                    crate::launcher::WM_APP_LAUNCHER_DATA,
                    LAUNCHER_ENV_CHANGED,
                    0,
                );
            }
            LRESULT(0)
        }
        // The system time or time zone changed (sent, so only a post is safe here).
        WM_TIMECHANGE => {
            post_clock();
            crate::popover::post_time_changed();
            LRESULT(0)
        }
        WM_APP_APPBAR => {
            match msgs::decode_appbar(wp.0) {
                (ABN_POSCHANGED, _) => arm_relayout(hwnd, RELAYOUT_QUIET_MS),
                (ABN_FULLSCREENAPP, _) => msgs::post_fullscreen(),
                _ => {}
            }
            LRESULT(0)
        }
        _ => return None,
    };
    Some(result)
}

/// The `WM_APP_*` posts from our own threads and windows.
fn app_message(msg: u32, wp: WPARAM, lp: LPARAM, tag: Tag) -> Option<LRESULT> {
    let result = match msg {
        WM_APP_WAKE => wake_app(),
        WM_APP_MONITORS => with_app(tag, |a| a.on_monitors()),
        WM_APP_FULLSCREEN => with_app(tag, |a| a.on_fullscreen()),
        msgs::WM_APP_FOREGROUND => with_app(tag, |a| a.on_foreground()),
        WM_APP_TASKBAR => with_app(tag, |a| a.on_taskbar_created()),
        msgs::WM_APP_EXPLORER_ANSWERED => {
            let generation = wp.0 as u64;
            with_app(tag, move |a| a.on_explorer_answered(generation))
        }
        WM_APP_SYSTEM => with_app(tag, |a| a.on_system()),
        // A refraction source has a frame, or its capture closed.
        WM_APP_BACKDROP => with_app(tag, |a| a.on_backdrop()),
        WM_APP_RETRY_REFRACTION => {
            msgs::take_retry_refraction();
            with_app(tag, |a| a.retry_refraction())
        }
        // The volume, mute or output devices changed (`dbb_win::audio`'s worker).
        msgs::WM_APP_AUDIO => with_app(tag, |a| a.on_audio()),
        // The connectivity, the connection or the Wi-Fi signal changed (`dbb_win::network`'s worker).
        msgs::WM_APP_NETWORK => with_app(tag, |a| a.on_network()),
        // The mute, the apps that capture or the capture devices changed (`dbb_win::audio::mic`'s worker).
        msgs::WM_APP_MIC => with_app(tag, |a| a.on_mic()),
        // A tray icon came, went or changed (the tray host's thread posts it).
        msgs::WM_APP_TRAY => with_app(tag, |a| a.on_tray()),
        // The tray host's thread made its window or ended (`wParam` = its generation, `lParam` = which).
        msgs::WM_APP_TRAY_HOST => {
            let (gen, event) = (wp.0 as u64, lp.0 as u32);
            with_app(tag, move |a| a.on_tray_host(gen, event))
        }
        // What is playing changed (`dbb_win::media`'s worker, a resolved source name, or the user's pick of a player).
        msgs::WM_APP_MEDIA => with_app(tag, |a| a.on_media()),
        // A display worker has news, or the confirmation of a display mode answered (`dbb_win::display`'s workers).
        msgs::WM_APP_DISPLAY => with_app(tag, |a| a.on_display()),
        // The keyboard layout or the list of input methods changed (`dbb_win::keyboard`'s worker, or `HSHELL_LANGUAGE`).
        msgs::WM_APP_KEYBOARD => with_app(tag, |a| a.on_keyboard()),
        // The Bluetooth radio or a paired device changed (`dbb_win::bluetooth`'s worker).
        msgs::WM_APP_BLUETOOTH => with_app(tag, |a| a.on_bluetooth()),
        // The stats item's text changed, the popover is open, or an input of the sampling gate changed.
        msgs::WM_APP_STATS => with_app(tag, |a| a.on_stats()),
        // The Alt+Tab hook's commands, and its thread's life (`wParam` = generation, `lParam` = which).
        crate::switcher::WM_APP_SWITCH => {
            let (w, l) = (wp.0, lp.0);
            with_app(tag, move |a| a.on_switch(w, l))
        }
        crate::switcher::WM_APP_SWITCH_HOOK => {
            let (gen, event) = (wp.0 as u64, lp.0 as u32);
            with_app(tag, move |a| a.on_switch_hook(gen, event))
        }
        // The launcher: the Win key machine's commands (same hook thread), a worker's or the panel's data, a Start click,
        // and Sticky Keys switched.
        crate::switcher::WM_APP_LAUNCHER => {
            let (w, l) = (wp.0, lp.0);
            with_app(tag, move |a| a.on_launcher(w, l))
        }
        crate::launcher::WM_APP_LAUNCHER_DATA => {
            let w = wp.0;
            with_app(tag, move |a| a.on_launcher_data(w))
        }
        WM_APP_LAUNCHER_START => {
            let (w, l) = (wp.0, lp.0);
            with_app(tag, move |a| a.on_launcher_start(w, l))
        }
        WM_APP_STICKY_KEYS => with_app(tag, |a| a.switch_refresh_sticky()),
        // The effective power mode changed (`dbb_win::power`'s callback).
        msgs::WM_APP_BATTERY => with_app(tag, |a| {
            msgs::take_battery();
            a.on_battery();
        }),
        _ => return None,
    };
    Some(result)
}

/// Power broadcasts (the energy saver, the battery, sleep and wake, the displays going dark) and session changes.
fn power_message(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM, tag: Tag) -> Option<LRESULT> {
    let result = match msg {
        // Energy saver changed: the glass reads the system again (`Env::read`), and so does the battery item. The battery
        // level and the power source (registered while the item is on) and the power status only move the battery item.
        refraction_triggers::WM_POWERBROADCAST => {
            if wp.0 == refraction_triggers::PBT_POWERSETTINGCHANGE {
                // SAFETY: `lp` is the `lParam` of this very message.
                if let Some(on) = unsafe { refraction_triggers::energy_saver_of(lp.0) } {
                    with_app(tag, move |a| {
                        a.on_energy_saver(on);
                        a.on_battery();
                    });
                // SAFETY: as above.
                } else if unsafe { refraction_triggers::battery_setting_of(lp.0) } {
                    with_app(tag, |a| a.on_battery());
                // SAFETY: as above.
                } else if let Some(on) = unsafe { refraction_triggers::displays_on_of(lp.0) } {
                    with_app(tag, move |a| a.on_displays(on));
                }
            } else if wp.0 == refraction_triggers::PBT_APMPOWERSTATUSCHANGE {
                with_app(tag, |a| a.on_battery());
            } else if let Some(resumed) = refraction_triggers::sleep_change(wp.0) {
                // The GPU warm-up's deadlines do not count the time asleep; the battery may have drained or been plugged.
                with_app(tag, move |a| {
                    a.on_power_change(resumed);
                    // The stats stop while the PC sleeps; the Bluetooth watchers may have stopped meanwhile.
                    a.on_status_power(resumed);
                    if resumed {
                        a.on_battery();
                        // A long stall: Windows may have removed the Alt+Tab hook.
                        a.reinstall_switcher();
                        // The pending-updates answer is stale after a sleep.
                        a.on_launcher_resume();
                    }
                });
            }
            // SAFETY: forwarding the message this procedure was called with (the default result is TRUE).
            unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
        }
        // Unlock, console or remote connect: a refraction source that failed tries again.
        refraction_triggers::WM_WTSSESSION_CHANGE => {
            // Lock and unlock move the Alt+Tab hook's wish; unlock and reconnects install it again.
            let change = wp.0;
            with_app(tag, move |a| {
                a.on_switch_session(change);
                a.admin_environment_changed();
                // The bin may have changed while the session was locked: one more query.
                if switch::session_effect(change).locked == Some(false) {
                    a.dock_ui.on_unlock();
                }
                // A locked or disconnected session reads no stats.
                a.on_status_session(change);
            });
            if refraction_triggers::is_retry_event(wp.0) {
                msgs::post_retry_refraction();
                // The media service asks for its manager again when it had none (a channel send, no wait).
                crate::media::refresh();
                // An animated wallpaper has moved on while locked, and a capture that failed there is tried again.
                post_wallpaper_changed();
            }
            LRESULT(0)
        }
        _ => return None,
    };
    Some(result)
}

/// The first layout, the cursor, quit, reveal, the one-shot timers and the names worker.
fn timer_message(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM, tag: Tag) -> Option<LRESULT> {
    let result = match msg {
        // One step of the first layout: when it is slow the log names where the time went (`trace::end_steps`).
        WM_APP_BOOT => with_app(tag, |a| {
            crate::trace::begin_steps();
            a.on_boot();
            crate::trace::step("boot rest");
            crate::trace::end_steps(|| "boot step".to_string());
        }),
        WM_APP_CURSOR => with_app(tag, |a| a.on_cursor_check()),
        WM_TIMER if wp.0 == TIMER_FOLLOW => with_app(tag, |a| a.on_follow_timer()),
        WM_TIMER if wp.0 == TIMER_SIM_CURSOR => with_app(tag, |a| a.on_sim_cursor_timer()),
        WM_TIMER if wp.0 == TIMER_WARM_DEADLINE => with_app(tag, |a| a.on_warm_deadline()),
        WM_TIMER if wp.0 == TIMER_SIM_REMOVAL => with_app(tag, |a| a.on_sim_removal_timer()),
        WM_TIMER if wp.0 == msgs::TIMER_REPLACE_RETRY => {
            with_app(tag, |a| a.on_replace_retry_timer())
        }
        WM_TIMER if wp.0 == msgs::TIMER_MEDIA_GRACE => with_app(tag, |a| a.on_media_grace()),
        // The 15 s of "Keep these display settings?" ran out: the old display mode comes back.
        WM_TIMER if wp.0 == msgs::TIMER_DISPLAY_REVERT => {
            with_app(tag, |a| a.on_display_revert_timer())
        }
        // The launcher's deadline (the usage history's delayed write).
        WM_TIMER if wp.0 == msgs::TIMER_LAUNCHER => with_app(tag, |a| a.on_launcher_timer()),
        WM_APP_QUIT | WM_CLOSE => with_app(tag, |a| a.quit(Quit::All)),
        WM_APP_RESTART => with_app(tag, |a| a.quit(Quit::Restart)),
        WM_APP_REVEAL => {
            let point = msgs::decode_reveal(wp.0, lp.0);
            with_app(tag, move |a| a.reveal_taskbar(point))
        }
        WM_TIMER if wp.0 == TIMER_RELAYOUT => with_app(tag, |a| {
            crate::trace::begin_steps();
            a.on_relayout_timer();
            crate::trace::step("relayout rest");
            crate::trace::end_steps(|| "relayout".to_string());
        }),
        // The work area after the first direct app bar call: reads the OS only, no app state.
        WM_TIMER if wp.0 == msgs::TIMER_WORK_AREA => {
            // SAFETY: our own window and timer id.
            let _ = unsafe { KillTimer(Some(hwnd), msgs::TIMER_WORK_AREA) };
            appbar::check_work_area_reserved();
            LRESULT(0)
        }
        WM_TIMER if wp.0 == TIMER_FULLSCREEN_RESTORE => with_app(tag, |a| a.on_restore_timer()),
        WM_TIMER if wp.0 == TIMER_FOREGROUND_SETTLE => {
            with_app(tag, |a| a.on_foreground_settle_timer())
        }
        // A dock menu waited for Start to leave the foreground and the wait ran out: it opens anyway.
        WM_TIMER if wp.0 == TIMER_MENU_START => with_app(tag, |_| crate::dock::menus::on_timer()),
        WM_TIMER if wp.0 == TIMER_RUN_END => with_app(tag, |a| {
            log::info!("--run-secs elapsed: quitting");
            // SAFETY: our own window and timer id.
            let _ = unsafe { KillTimer(Some(a.hwnd), TIMER_RUN_END) };
            a.quit(Quit::All);
        }),
        // The names worker resolved the name of an app that became the front: the bars draw it.
        crate::apps::names::WM_APP_NAMES => with_app(tag, |a| {
            if a.top.take_names() {
                a.sync_fronts();
                // The launcher names its windows from the same cache.
                a.refresh_launcher_data();
            }
        }),
        // The tab title worker read the active tab of a front Arc or Dia window: the bars draw it.
        crate::apps::tab_title::WM_APP_TAB_TITLE => with_app(tag, |a| {
            if a.top.take_tab_titles() {
                a.sync_fronts();
            }
        }),
        _ => return None,
    };
    Some(result)
}

/// The dock extras (`docs/dock-extras.md` 2.4): jump lists, folder stacks, the Recycle Bin, the drop target, the hot
/// corners. `WM_SYSCOMMAND` is not here on purpose: it falls through to `DefWindowProcW`, so the screensaver corner's
/// `SC_SCREENSAVE` runs.
fn extras_message(msg: u32, wp: WPARAM, lp: LPARAM, tag: Tag) -> Option<LRESULT> {
    let result = match msg {
        WM_APP_JUMP => {
            let ticket = wp.0 as u64;
            with_app(tag, move |_| crate::dock::menus::on_jump(ticket))
        }
        WM_TIMER if wp.0 == TIMER_JUMP_BUDGET => {
            with_app(tag, |_| crate::dock::menus::on_jump_timer())
        }
        WM_APP_STACK => with_app(tag, |a| a.on_stack()),
        WM_TIMER if wp.0 == TIMER_STACK_SETTLE => with_app(tag, |a| a.dock_ui.on_stack_timer()),
        // The stack popover closed with a pick: the drag and the shell's menu run outside the app's cell.
        WM_APP_DRAG_OUT => {
            extras::on_stack_picks(tag);
            LRESULT(0)
        }
        WM_APP_DROP => with_app(tag, |a| a.dock_ui.on_drop(&mut a.docks)),
        WM_APP_BIN_NOTIFY => {
            let (w, l) = (wp.0, lp.0);
            with_app(tag, move |a| a.dock_ui.on_bin_notify(w, l))
        }
        WM_APP_BIN_KEY => with_app(tag, |a| a.dock_ui.on_bin_key()),
        WM_TIMER if wp.0 == TIMER_BIN_SETTLE => with_app(tag, |a| a.dock_ui.on_bin_timer()),
        WM_APP_BIN => with_app(tag, |a| a.dock_ui.on_bin(&mut a.docks)),
        WM_APP_CORNER => {
            let (hwnd, l) = (wp.0 as isize, lp.0);
            with_app(tag, move |a| a.on_corner(hwnd, l))
        }
        _ => return None,
    };
    Some(result)
}

/// The messages routed to a component: top bars, input, dock, hot key, menus and popovers.
fn routed_message(msg: u32, wp: WPARAM, lp: LPARAM, tag: Tag) -> Option<LRESULT> {
    let result = match msg {
        // The top bar's clock timer, time and locale changes, Start check (W7b).
        m if top_bar::owns_message(m, wp.0) => {
            let (wp, lp) = (wp.0, lp.0);
            with_app(tag, move |a| {
                // The same clock runs the bars' slide and fade over a fullscreen app: the top bars acknowledged the
                // frame, and it is not acknowledged again.
                if let Some(frame) = a.top.on_message(m, wp, lp, &mut a.top_bars, &a.settings) {
                    a.on_bars_frame(frame);
                }
            })
        }
        // Mouse input of the input windows, forwarded by `glass_window::input_proc` (W7b routes the top bars').
        m if m == crate::dock::wm::INPUT => with_app(tag, move |a| a.on_input(wp.0, lp.0)),
        // The dock (W7a): frames, window tracker, icons, launches, the end of a `starting` state, `TaskbarCreated`.
        WM_TIMER if wp.0 == dock_wm::TIMER_STARTING => with_app(tag, move |a| {
            a.dock_message(dock_wm::TIMER, wp, lp);
        }),
        // The leave timer of an auto-hiding dock.
        WM_TIMER if wp.0 == dock_wm::TIMER_AUTOHIDE => with_app(tag, move |a| {
            a.dock_message(dock_wm::AUTOHIDE, wp, lp);
        }),
        // The delay or the grace of the dock's hover preview ran out.
        WM_TIMER if wp.0 == dock_wm::TIMER_PREVIEW => with_app(tag, move |a| {
            a.dock_message(dock_wm::PREVIEW_TIMER, wp, lp);
        }),
        // The shared icon cache has results: the dock, the popovers, the Alt+Tab cards and the top bars draw them.
        crate::apps::icons::WM_APP_ICONS => with_app(tag, |a| a.on_icons()),
        m if dock_wm::owns(m) => with_app(tag, move |a| {
            a.dock_message(m, wp, lp);
        }),
        // Esc during a drag of a pinned icon (the hot key exists only then).
        WM_HOTKEY if wp.0 as i32 == dock_wm::HOTKEY_ESC => with_app(tag, |a| {
            a.dock_ui.cancel_drag(&mut a.docks);
            a.sync_follow_after_slide();
        }),
        // The microphone's mute shortcut (`top_bar.microphone_hotkey`, registered while the item is on).
        WM_HOTKEY if wp.0 as i32 == msgs::MIC_HOTKEY_ID => with_app(tag, |a| a.on_mic_hotkey()),
        // The menus (W14): a request from the dock or a bar, and the row the user picked (`menu::WM_APP_MENU`).
        crate::menus::WM_APP_MENU_OPEN => with_app(tag, |a| a.on_menu_open()),
        // A dock click that waited for Start to close: its activation runs on this turn, not in the foreground handler.
        crate::dock::menus::WM_APP_DOCK_ACTIVATE => {
            with_app(tag, |_| crate::dock::menus::run_queued())
        }
        crate::menu::WM_APP_MENU => with_app(tag, move |a| a.on_menu_pick(wp.0 as u32)),
        // The calendar and About popovers (W12): a request from the clock click or the dbb menu's About row.
        crate::popover::WM_APP_POPOVER_OPEN => with_app(tag, |a| a.on_popover_open()),
        // The system time changed: an open calendar reads today again (the popup host is not part of `App`).
        crate::popover::WM_APP_POPOVER_TIME => with_app(tag, |_| crate::popup::time_changed()),
        _ => return None,
    };
    Some(result)
}

/// Logoff and `TaskbarCreated`.
fn session_message(msg: u32, wp: WPARAM, tag: Tag) -> Option<LRESULT> {
    let result = match msg {
        WM_QUERYENDSESSION => LRESULT(1),
        WM_ENDSESSION => {
            if wp.0 != 0 {
                let bars = REGISTERED.lock().map(|r| r.clone()).unwrap_or_default();
                appbar::remove_all_bounded(bars, END_SESSION_WAIT_MS);
                // After the taskbar's restore: the launcher's pick that still waits for its delayed write (one atomic
                // file write; the process may be gone right after this message).
                with_app(tag, |a| a.flush_launcher_history());
            }
            LRESULT(0)
        }
        m if m != 0 && m == TASKBAR_CREATED.load(Ordering::Relaxed) => {
            msgs::post_taskbar_created();
            LRESULT(0)
        }
        _ => return None,
    };
    Some(result)
}

#[cfg(test)]
mod tests;
