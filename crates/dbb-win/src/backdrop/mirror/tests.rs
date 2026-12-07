use std::thread;

use windows::Win32::UI::WindowsAndMessaging::DestroyWindow;

use super::*;
use crate::backdrop::source::{BackdropSource, SourceContext};

#[test]
fn a_refused_command_is_posted_again_with_the_next_and_a_newer_one_replaces_the_older() {
    let mut u = Unposted::default();
    assert!(u.pending(None).is_empty());
    // Resume and Region were refused.
    u.note(Command::Resume, false);
    u.note(Command::Region, false);
    assert_eq!(u.pending(None), vec![Command::Resume, Command::Region]);
    // The next command replaces what it supersedes.
    assert_eq!(u.pending(Some(Command::Region)), vec![Command::Resume]);
    assert_eq!(u.pending(Some(Command::Pause)), vec![Command::Region]);
    assert_eq!(
        u.pending(Some(Command::Rebuild)),
        vec![Command::Resume, Command::Region]
    );
    // A newer gate command that was posted ends the old one; a Region that was posted ends the owed one.
    u.note(Command::Pause, true);
    assert_eq!(u.pending(None), vec![Command::Region]);
    u.note(Command::Region, true);
    assert_eq!(u, Unposted::default());
    // A refused Pause is owed, and a refused Rebuild or Tick is not (the tracker makes it up itself).
    u.note(Command::Pause, false);
    u.note(Command::Tick, false);
    u.note(Command::Rebuild, false);
    assert_eq!(u.pending(None), vec![Command::Pause]);
}

#[test]
fn only_a_change_of_size_needs_a_new_session() {
    let a = Region {
        x: 0,
        y: 0,
        w: 300,
        h: 60,
    };
    assert!(!is_resize(a, Region { x: 50, y: -8, ..a }));
    assert!(is_resize(a, Region { w: 301, ..a }));
    assert!(is_resize(a, Region { h: 59, ..a }));
}

#[test]
fn a_session_is_made_only_when_there_is_none_for_the_size_and_a_parked_one_waits_for_the_thumbnails(
) {
    let a = Region {
        x: 0,
        y: 0,
        w: 300,
        h: 60,
    };
    let size = (300, 60);
    // Nothing wanted (suspended): nothing to do, whatever the feed is.
    assert_eq!(need_of(false, None, a), Need::Nothing);
    assert_eq!(need_of(false, Some((false, size)), a), Need::Nothing);
    // Live for the size, also after a move: nothing.
    assert_eq!(need_of(true, Some((true, size)), a), Need::Nothing);
    assert_eq!(
        need_of(true, Some((true, size)), Region { x: 40, y: -8, ..a }),
        Need::Nothing
    );
    // Parked for the size (a resume): wait for the thumbnails, no new session.
    assert_eq!(need_of(true, Some((false, size)), a), Need::Settle);
    // No session, or one of another size (live or parked): a new one.
    assert_eq!(need_of(true, None, a), Need::Session);
    assert_eq!(
        need_of(true, Some((true, size)), Region { w: 301, ..a }),
        Need::Session
    );
    assert_eq!(
        need_of(true, Some((false, size)), Region { h: 59, ..a }),
        Need::Session
    );
}
#[test]
fn a_feed_goes_live_only_when_the_tracker_applied_every_pause_and_resume_the_job_did_not_wait_for()
{
    // The job waited for 3 acknowledged commands; the last Pause / Resume was number 3 (a Region posted after the
    // wait does not move the gate).
    assert!(feed_may_go_live(true, 3, 3));
    // Pause (4) and Resume (5) posted while the job waited for 3: the feed stays parked for a new settle job.
    assert!(!feed_may_go_live(true, 5, 3));
    assert!(!feed_may_go_live(true, 4, 3));
    // The new job waits for everything posted so far.
    assert!(feed_may_go_live(true, 5, 5));
    // Suspended meanwhile: never live.
    assert!(!feed_may_go_live(false, 3, 3));
    // The first job (nothing acknowledged yet, no gate command before the tracker existed).
    assert!(feed_may_go_live(true, 0, 0));
}

fn process_handles() -> u32 {
    use windows::Win32::System::Threading::{GetCurrentProcess, GetProcessHandleCount};
    let mut n = 0;
    // SAFETY: plain call with the pseudo handle and a live out pointer.
    let _ = unsafe { GetProcessHandleCount(GetCurrentProcess(), &mut n) };
    n
}

/// `cargo test -p dbb-win --lib -- --ignored --nocapture starting_and_stopping`: a mirror made and stopped again and
/// again (what a switch of the glass mode does) leaves no handles behind once its first rounds have made what the
/// process keeps (the capture device, the thread pools, the window class). The display driver leaks two handles for
/// every capture device that made a shared texture, so a device per mirror grew this by two per round.
///
/// Not measured here: every capture session (`StartCapture`) leaves about 0.56 MB of non-local GPU memory behind
/// that no `Close` or release gives back (a bare frame pool and session of ten lines show it too).
#[test]
#[ignore = "measurement; needs a DX12 adapter and the desktop compositor"]
fn starting_and_stopping_a_mirror_again_and_again_leaks_no_handles() {
    let Ok(gpu) = dbb_glass::Gpu::new(wgpu::Backends::DX12) else {
        eprintln!("no DX12 adapter: skipped");
        return;
    };
    let handles = GpuHandles {
        device: gpu.device.clone(),
        token: None,
    };
    let monitor = crate::monitor::monitor_at(0, 0).expect("a monitor");
    let region = Region {
        x: monitor.x + 100,
        y: monitor.y + 100,
        w: 550,
        h: 225,
    };
    let glass = crate::backdrop::mirror_window::create_hidden_window(region)
        .expect("a window to stack under");
    let round = || {
        let mut mirror = ThumbnailMirror::new();
        let ctx = SourceContext {
            monitor,
            glass_hwnd: glass.0 as isize,
            own_windows: vec![glass.0 as isize],
            hide: HideMode::Cloak,
            wake: Wake::new(|| {}),
            gpu: Some(handles.clone()),
            options: MirrorOptions::default(),
            tap: None,
        };
        mirror.start(&ctx, region).expect("start");
        thread::sleep(Duration::from_millis(100));
        // The glass finds its region a little different right after the start (the dock's content is laid out).
        mirror
            .set_region(Region {
                w: region.w - 80,
                h: region.h - 80,
                ..region
            })
            .expect("resize");
        let until = std::time::Instant::now() + Duration::from_millis(300);
        while std::time::Instant::now() < until {
            let _ = mirror.poll_start();
            thread::sleep(Duration::from_millis(5));
        }
        mirror.stop();
    };
    let settle = || {
        let _ = gpu.device.poll(wgpu::PollType::wait_indefinitely());
        thread::sleep(Duration::from_millis(300));
    };
    for _ in 0..5 {
        round();
    }
    settle();
    let base = process_handles();
    let rounds = 30;
    for _ in 0..rounds {
        round();
    }
    settle();
    let grown = i64::from(process_handles()) - i64::from(base);
    // SAFETY: made above on this thread.
    let _ = unsafe { DestroyWindow(glass) };
    eprintln!("handles after {rounds} more rounds: {grown:+}");
    assert!(
        grown <= 4,
        "{grown} handles left behind by {rounds} mirrors"
    );
}

/// The first frame whose region is `want`, taken; `None` after two seconds.
fn frame_for(mirror: &mut ThumbnailMirror, want: Region) -> Option<Region> {
    let until = std::time::Instant::now() + Duration::from_secs(2);
    while std::time::Instant::now() < until {
        let _ = mirror.poll_start();
        if let Some(frame) = mirror.take() {
            if frame.region == want {
                return Some(frame.region);
            }
        }
        thread::sleep(Duration::from_millis(5));
    }
    None
}

/// `cargo test -p dbb-win --lib -- --ignored --nocapture one_session`: a mirror keeps its one capture session
/// across suspensions and a new size of the region. Every resume and every resize delivers a first frame of the right
/// region (also over an empty desktop: the window's change of size is what makes it), nothing is delivered while
/// suspended, and no handle is left behind.
#[test]
#[ignore = "measurement; needs a DX12 adapter and the desktop compositor"]
fn one_session_serves_suspensions_and_resizes() {
    let Ok(gpu) = dbb_glass::Gpu::new(wgpu::Backends::DX12) else {
        eprintln!("no DX12 adapter: skipped");
        return;
    };
    let handles = GpuHandles {
        device: gpu.device.clone(),
        token: None,
    };
    let monitor = crate::monitor::monitor_at(0, 0).expect("a monitor");
    let region = Region {
        x: monitor.x + 100,
        y: monitor.y + 100,
        w: 550,
        h: 225,
    };
    let glass = crate::backdrop::mirror_window::create_hidden_window(region)
        .expect("a window to stack under");
    let ctx = SourceContext {
        monitor,
        glass_hwnd: glass.0 as isize,
        own_windows: vec![glass.0 as isize],
        hide: HideMode::Cloak,
        wake: Wake::new(|| {}),
        gpu: Some(handles),
        options: MirrorOptions::default(),
        tap: None,
    };
    let mut mirror = ThumbnailMirror::new();
    mirror.start(&ctx, region).expect("start");
    assert!(frame_for(&mut mirror, region).is_some(), "the first frame");
    let rounds = 10;
    let mut handles_before = 0;
    for round in 0..rounds {
        if round == 2 {
            handles_before = process_handles();
        }
        mirror.suspend();
        // The change to the one pixel window may deliver one frame to the parked handler; after that nothing may come.
        thread::sleep(Duration::from_millis(400));
        let (os_frames, parked) = (
            mirror.counters().os_frames(),
            mirror.counters().parked_frames(),
        );
        thread::sleep(Duration::from_millis(600));
        assert_eq!(
            mirror.counters().os_frames(),
            os_frames,
            "round {round}: a frame was handled while suspended"
        );
        let parked_now = mirror.counters().parked_frames();
        assert_eq!(
            parked_now,
            parked,
            "round {round}: {} frames reached the parked session while suspended",
            parked_now - parked
        );
        assert!(
            mirror.take().is_none(),
            "round {round}: nothing to take while suspended"
        );
        mirror.resume().expect("resume");
        assert!(
            frame_for(&mut mirror, region).is_some(),
            "round {round}: no frame after the resume"
        );
    }
    let grown = i64::from(process_handles()) - i64::from(handles_before);
    eprintln!(
        "handles after {} suspend/resume rounds: {grown:+}",
        rounds - 2
    );
    assert!(grown <= 2, "{grown} handles left behind");
    // A new size, then a suspension that ends with another new size.
    let wider = Region {
        w: region.w + 40,
        ..region
    };
    mirror.set_region(wider).expect("resize");
    assert!(
        frame_for(&mut mirror, wider).is_some(),
        "no frame after the resize"
    );
    mirror.suspend();
    mirror.set_region(region).expect("resize while suspended");
    mirror.resume().expect("resume");
    assert!(
        frame_for(&mut mirror, region).is_some(),
        "no frame after resuming into another size"
    );
    // Two resizes in a row while the first job runs: the last one wins.
    mirror.set_region(wider).expect("resize");
    mirror
        .set_region(Region {
            h: region.h + 30,
            ..region
        })
        .expect("resize again");
    assert!(
        frame_for(
            &mut mirror,
            Region {
                h: region.h + 30,
                ..region
            }
        )
        .is_some(),
        "no frame after two resizes"
    );
    mirror.stop();
    // SAFETY: made above on this thread.
    let _ = unsafe { DestroyWindow(glass) };
}

#[test]
fn a_mirror_stopped_in_the_background_gives_up_its_tracker_at_once_and_the_thread_ends_by_itself() {
    /// The handler of a hook thread; its drop says the thread ended it.
    struct Probe(mpsc::Sender<()>);
    impl Drop for Probe {
        fn drop(&mut self) {
            let _ = self.0.send(());
        }
    }
    let (tx, rx) = mpsc::channel();
    let probe = Probe(tx);
    let watcher = WinEventWatcher::start(move || {
        Ok(move |_event: super::super::win_events::Event| {
            let _ = &probe;
        })
    })
    .expect("hook thread");
    let mut mirror = ThumbnailMirror::new();
    mirror.tracking = Some(Tracking { watcher });
    mirror.want_feed = true;
    mirror.stop_in_background();
    assert!(
        mirror.tracking.is_none() && !mirror.want_feed && mirror.window().is_none(),
        "nothing is left in the mirror"
    );
    rx.recv_timeout(Duration::from_secs(5))
        .expect("the tracker thread ended");
    // Stopping again, either way, finds nothing to do.
    mirror.stop_in_background();
    mirror.stop();
}

#[test]
fn a_source_that_is_not_started_has_nothing_to_deliver_or_stop() {
    let mut mirror = ThumbnailMirror::new();
    assert_eq!(mirror.name(), "mirror-thumbs");
    assert!(mirror.take().is_none());
    assert!(mirror.ring_stats().is_none() && mirror.tracker_stats().is_none());
    assert!(mirror.poll_start().is_none() && !mirror.is_starting());
    // Suspending and resuming what never started does no harm and starts nothing (no window, no tracker).
    mirror.suspend();
    assert!(mirror.resume().is_ok());
    assert!(!mirror.is_starting(), "no window, no tracker, no job");
    // Without a window a region change only remembers the region; stopping twice is fine.
    let region = Region {
        x: 1,
        y: 2,
        w: 3,
        h: 4,
    };
    assert!(mirror.set_region(region).is_ok());
    assert_eq!(mirror.region(), region);
    mirror.stop();
    mirror.stop();
}
