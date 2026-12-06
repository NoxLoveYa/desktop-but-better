use std::cell::{Cell, RefCell};

use super::model::Other;
use super::rules::Clock;
use super::*;
use crate::apps::launch::Target as AppTarget;
use crate::apps::AppId;
use crate::media::volume::{Level, Scope};
use crate::media::{Source, View};
use dbb_win::media::{Command, Controls, Repeat, Session, Status, Timeline};

mod buttons;
mod keys;
mod layout;
mod open;
mod others;
mod paint;
mod pointer;
mod tick;
mod volume;

pub(super) const SEC: i64 = 10_000_000;
/// The base time of the timelines below (FILETIME ticks).
pub(super) const BASE: i64 = 132_000_000_000_000_000;

thread_local! {
    static SNAP: RefCell<Option<Snap>> = const { RefCell::new(None) };
    static LOG: RefCell<Vec<Act>> = const { RefCell::new(Vec::new()) };
    static CLOCK: Cell<Clock> = const { Cell::new(Clock { ms: 1000, utc: BASE }) };
    static SHIFT: Cell<bool> = const { Cell::new(false) };
    static OPENED: Cell<bool> = const { Cell::new(true) };
}

fn read() -> Option<Snap> {
    SNAP.with(|s| s.borrow().clone())
}

fn act(a: Act) -> bool {
    let open = matches!(a, Act::Open { .. });
    LOG.with(|l| l.borrow_mut().push(a));
    open && OPENED.with(Cell::get)
}

/// Whether the system raised or started the app for an `Act::Open` (the hook's answer).
pub(super) fn set_opened(raised: bool) {
    OPENED.with(|o| o.set(raised));
}

fn now() -> Clock {
    CLOCK.with(Cell::get)
}

fn shift() -> bool {
    SHIFT.with(Cell::get)
}

fn hooks() -> Hooks {
    Hooks {
        read,
        act,
        now,
        shift,
    }
}

/// Everything the app enables, a 200 s track at 60 s, playing from `BASE`.
pub(super) fn session(id: u64, status: Status) -> Session {
    let all = Controls::PLAY
        | Controls::PAUSE
        | Controls::TOGGLE
        | Controls::PREVIOUS
        | Controls::NEXT
        | Controls::SEEK
        | Controls::SHUFFLE
        | Controls::REPEAT;
    Session {
        id,
        aumid: format!("App{id}.exe"),
        title: format!("Song {id}"),
        artist: "Artist".into(),
        album: "Album".into(),
        status,
        controls: all,
        shuffle: Some(false),
        repeat: Some(Repeat::None),
        rate: 1.0,
        playing_since: None,
        last_played: None,
        cover: None,
        timeline: Some(Timeline {
            start: 0,
            end: 200 * SEC,
            position: 60 * SEC,
            min_seek: 0,
            max_seek: 200 * SEC,
            base_utc: BASE,
        }),
    }
}

fn source(name: &str) -> Source {
    Source {
        name: name.into(),
        icon: None,
        running: None,
    }
}

pub(super) fn snap(shown: Session, others: Vec<Session>) -> Snap {
    Snap {
        source: source("Spotify"),
        view: View {
            session: shown,
            live: true,
        },
        others: others
            .into_iter()
            .map(|session| Other {
                source: source("Firefox"),
                session,
            })
            .collect(),
        volume: None,
    }
}

/// The app's own volume as the watcher reads it.
pub(super) fn level(volume: f32, muted: bool) -> Level {
    Level {
        volume,
        muted,
        scope: Scope::App,
    }
}

/// `snap` with the volume row's level.
pub(super) fn with_level(mut snap: Snap, level: Level) -> Snap {
    snap.volume = Some(level);
    snap
}

/// Shows `snap` and forgets what was asked of the system so far.
pub(super) fn show(snap: Snap) {
    SNAP.with(|s| *s.borrow_mut() = Some(snap));
    acts();
}

pub(super) fn show_none() {
    SNAP.with(|s| *s.borrow_mut() = None);
}

/// What was asked of the system since the last call.
pub(super) fn acts() -> Vec<Act> {
    LOG.with(|l| std::mem::take(&mut *l.borrow_mut()))
}

pub(super) fn set_clock(ms: u64, utc: i64) {
    CLOCK.with(|c| c.set(Clock { ms, utc }));
}

pub(super) fn set_shift(on: bool) {
    SHIFT.with(|s| s.set(on));
}

pub(super) fn work() -> Rect {
    Rect {
        left: 0,
        top: 37,
        right: 1920,
        bottom: 1080 - 85,
    }
}

/// A popover for what `show` set, at `dpi`, not yet opened.
pub(super) fn popover(dpi: u32) -> Media {
    let anchor = Anchor::Below(Rect {
        left: 1500,
        top: 5,
        right: 1600,
        bottom: 32,
    });
    Media::with(anchor, work(), dpi, hooks())
}

/// The popover for what `show` set (a playing player when nothing was), opened: the worker is asked for the timeline.
pub(super) fn opened(dpi: u32) -> Media {
    if read().is_none() {
        show(snap(session(1, Status::Playing), vec![]));
    }
    let mut m = popover(dpi);
    m.opened();
    acts();
    m
}

/// Screen pixels of a point inside the glass.
pub(super) fn at(m: &Media, x: i32, y: i32) -> (i32, i32) {
    (m.glass.left + x, m.glass.top + y)
}

pub(super) fn centre(m: &Media, r: IRect) -> (i32, i32) {
    let [x, y] = r.centre();
    at(m, x as i32, y as i32)
}

pub(super) fn press(m: &mut Media, x: i32, y: i32) -> Reply {
    m.event(Event::MouseDown {
        x,
        y,
        primary: true,
    })
}

pub(super) fn release(m: &mut Media, x: i32, y: i32) -> Reply {
    m.event(Event::MouseUp {
        x,
        y,
        primary: true,
    })
}

pub(super) fn click(m: &mut Media, r: IRect) -> Reply {
    let (x, y) = centre(m, r);
    press(m, x, y);
    release(m, x, y)
}

pub(super) fn key(m: &mut Media, vk: u32) -> Reply {
    m.event(Event::Key(vk))
}

/// A playing session with the common controls, nothing else shown.
pub(super) fn playing_alone() -> Media {
    show(snap(session(1, Status::Playing), vec![]));
    popover(96)
}

pub(super) fn command(c: Command) -> Act {
    Act::Command(c)
}

#[test]
fn it_shows_what_plays_and_has_one_window_with_the_pin_inside() {
    let mut m = playing_alone();
    let plans = m.plan();
    assert_eq!(plans.len(), 1);
    assert_eq!(plans[0].glass, m.glass);
    assert_eq!(
        (m.glass.width(), m.glass.height()),
        (m.layout.w, m.layout.h)
    );
    let p = m.layout.pin;
    assert!(p.x + p.w <= m.layout.w && p.y + p.h <= m.layout.h);
    assert_eq!(Pinnable::id(&m), "media");
    assert_eq!(m.max_levels(), 1);
}

#[test]
fn nothing_shown_closes_and_the_same_state_changes_nothing() {
    let mut m = playing_alone();
    assert_eq!(m.external_changed(), Reply::IDLE);
    show_none();
    assert!(m.external_changed().close);
}

#[test]
fn a_new_track_redraws_in_place() {
    let mut m = playing_alone();
    let before = m.layout.h;
    let mut next = session(1, Status::Playing);
    next.title = "Another".into();
    show(snap(next, vec![]));
    let r = m.external_changed();
    assert!(r.redraw && !r.close);
    assert_eq!(
        m.snap.as_ref().map(|s| s.title().to_string()).as_deref(),
        Some("Another")
    );
    assert_eq!(m.layout.h, before, "the size does not change");
}

#[test]
fn an_empty_title_shows_the_apps_name() {
    let mut s = session(1, Status::Playing);
    s.title.clear();
    show(snap(s, vec![]));
    let m = popover(96);
    assert_eq!(m.snap.as_ref().map(Snap::title), Some("Spotify"));
}

#[test]
fn open_asks_for_the_timeline_the_cover_and_the_volume_and_close_lets_go() {
    let mut m = playing_alone();
    m.opened();
    let watch = Act::Volume(Some(snap_target(&m)));
    assert_eq!(
        acts(),
        [Act::Timeline(true), Act::CoverPx(Some(272)), watch.clone()],
        "the cover box at 100 %, the volume of the shown app"
    );
    m.closed(CloseReason::Content);
    assert_eq!(
        acts(),
        [Act::Timeline(false), Act::CoverPx(None), Act::Volume(None)],
        "nothing stays registered"
    );
    m.closed(CloseReason::Dismissed);
    assert!(acts().is_empty(), "once");
    let anchor = Anchor::Below(Rect {
        left: 1500,
        top: 5,
        right: 1600,
        bottom: 32,
    });
    let tall = Rect {
        left: 0,
        top: 37,
        right: 3840,
        bottom: 2160,
    };
    let mut big = Media::with(anchor, tall, 192, hooks());
    big.opened();
    assert_eq!(
        acts(),
        [
            Act::Timeline(true),
            Act::CoverPx(Some(544)),
            Act::Volume(Some(snap_target(&big)))
        ]
    );
}

/// What the volume watcher is pointed at for the shown session.
pub(super) fn snap_target(m: &Media) -> crate::media::volume::Target {
    m.snap.as_ref().unwrap().volume_target()
}

#[test]
fn the_open_target_is_the_icons_target_else_the_aumid() {
    let mut s = snap(session(1, Status::Playing), vec![]);
    assert_eq!(s.open_target(), AppTarget::from_aumid("App1.exe"));
    s.source.icon = Some(AppTarget::from_path(r"c:\spotify\spotify.exe"));
    assert_eq!(
        s.open_target(),
        AppTarget::from_path(r"c:\spotify\spotify.exe")
    );
}
