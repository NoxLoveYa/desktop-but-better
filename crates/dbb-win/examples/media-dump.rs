//! Prints one line per change of the system's media sessions (`dbb_win::media`), and nothing while nothing changes.
//! Creates no window and sends no input to any player.
//!
//! `cargo run -p dbb-win --example media-dump [seconds] [--timeline]`
//!
//! `seconds`: how long to run (default 20, `0` = until Ctrl+C). `--timeline`: also asks for the timeline of the first
//! playing (else first) session, the way an open popover would, and prints it when it changes.
#![cfg(windows)]

use std::sync::mpsc::{channel, RecvTimeoutError};
use std::time::{Duration, Instant};

use dbb_win::media::{self, Session, State};

fn describe(s: &Session) -> String {
    let cover =
        |i: &Option<media::Image>| i.as_ref().map_or("-".to_string(), |i| i.size.to_string());
    let (small, big) = s.cover.as_ref().map_or(("-".into(), "-".into()), |c| {
        (cover(&c.small), cover(&c.big))
    });
    format!(
        "[{}] {:?} title={}c artist={}c album={}c controls={:?} shuffle={:?} repeat={:?} rate={} cover={small}/{big} \
         since={:?} last={:?}{}",
        s.aumid,
        s.status,
        s.title.chars().count(),
        s.artist.chars().count(),
        s.album.chars().count(),
        s.controls,
        s.shuffle,
        s.repeat,
        s.rate,
        s.playing_since,
        s.last_played,
        s.timeline.map_or(String::new(), |t| format!(
            " timeline=pos {} / {} (seek {}..{}) base_age_ms={}",
            t.position / 10_000,
            t.end / 10_000,
            t.min_seek / 10_000,
            t.max_seek / 10_000,
            (media::filetime_now() - t.base_utc) / 10_000
        )),
    )
}

fn report(at: Instant, old: &State, new: &State) {
    let t = at.elapsed().as_secs_f32();
    if old.available != new.available {
        println!("+{t:6.2}s manager available={}", new.available);
    }
    if old.system_current != new.system_current {
        println!(
            "+{t:6.2}s system current session = {:?}",
            new.system_current
        );
    }
    for s in &new.sessions {
        match old.session(s.id) {
            None => println!("+{t:6.2}s session {} added {}", s.id, describe(s)),
            Some(o) if o != s => println!("+{t:6.2}s session {} changed {}", s.id, describe(s)),
            Some(_) => {}
        }
    }
    for o in &old.sessions {
        if new.session(o.id).is_none() {
            println!("+{t:6.2}s session {} removed [{}]", o.id, o.aumid);
        }
    }
}

fn main() {
    let mut seconds = 20_u64;
    let mut timeline = false;
    for arg in std::env::args().skip(1) {
        match arg.parse() {
            Ok(n) => seconds = n,
            Err(_) => timeline |= arg == "--timeline",
        }
    }
    let (wake, woken) = channel();
    media::start(move || {
        let _ = wake.send(());
    })
    .expect("the media worker starts");
    media::set_cover_px(Some(40), None);
    let begun = Instant::now();
    let end = (seconds > 0).then(|| begun + Duration::from_secs(seconds));
    let mut shown = None;
    let mut last = State::default();
    println!(
        "media-dump: running {}",
        if seconds > 0 {
            format!("{seconds} s")
        } else {
            "until Ctrl+C".into()
        }
    );
    loop {
        let wait = end.map_or(Duration::from_secs(3600), |e| {
            e.saturating_duration_since(Instant::now())
        });
        match woken.recv_timeout(wait) {
            Err(RecvTimeoutError::Disconnected) => break,
            Err(RecvTimeoutError::Timeout) if end.is_some() => break,
            Err(RecvTimeoutError::Timeout) => continue,
            Ok(()) => {}
        }
        let now = media::state();
        report(begun, &last, &now);
        if timeline {
            let pick = now
                .sessions
                .iter()
                .find(|s| s.status == media::Status::Playing)
                .or(now.sessions.first());
            if pick.map(|s| s.id) != shown {
                shown = pick.map(|s| s.id);
                media::set_shown(shown);
                media::set_timeline_wanted(shown.is_some());
            }
        }
        last = now;
    }
    media::stop();
    println!(
        "media-dump: done after {:.1} s",
        begun.elapsed().as_secs_f32()
    );
}
