use super::layout::header_text;
use super::*;
use dbb_win::network::{Attempt, Connectivity, Kind};
use std::cell::RefCell;
use windows::core::GUID;

thread_local! {
    static SYSTEM: RefCell<State> = RefCell::new(State::default());
    static LOG: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}

fn net(ssid: &str, quality: u32, secured: bool, connected: bool, known: bool) -> WifiNetwork {
    WifiNetwork {
        ssid: ssid.into(),
        quality,
        secured,
        connected,
        profile: known.then(|| format!("{ssid}-profile")),
        interface: GUID::zeroed(),
    }
}

fn system(state: State) {
    SYSTEM.with(|s| *s.borrow_mut() = state);
    LOG.with(|l| l.borrow_mut().clear());
}

fn wifi_state(networks: Vec<WifiNetwork>) -> State {
    State {
        available: true,
        connectivity: Connectivity::Internet,
        kind: Some(Kind::WiFi),
        name: "Home".into(),
        wifi_adapter: true,
        bars: 3,
        listed: true,
        networks,
        attempt: Attempt::None,
    }
}

fn three() -> Vec<WifiNetwork> {
    vec![
        net("Home", 90, true, true, true),
        net("Cafe", 60, true, false, true),
        net("Open", 30, false, false, false),
    ]
}

fn calls() -> Vec<String> {
    LOG.with(|l| std::mem::take(&mut *l.borrow_mut()))
}

fn read() -> State {
    SYSTEM.with(|s| s.borrow().clone())
}

fn connect(n: &WifiNetwork) -> bool {
    LOG.with(|l| {
        l.borrow_mut()
            .push(format!("connect {}", n.profile.clone().unwrap_or_default()))
    });
    true
}

fn connect_refused(_: &WifiNetwork) -> bool {
    false
}

fn open_settings(page: &'static str) {
    LOG.with(|l| l.borrow_mut().push(format!("open {page}")));
}

fn scan() {
    LOG.with(|l| l.borrow_mut().push("scan".into()));
}

fn scan_done() {
    LOG.with(|l| l.borrow_mut().push("scan_done".into()));
}

/// Half an em per character: no GDI (measuring on parallel test threads is not stable).
fn fixed_measure(s: &str, style: &TextStyle) -> (i32, i32) {
    (
        s.chars().count() as i32 * style.px as i32 / 2 + 4,
        style.px as i32 + 5,
    )
}

fn work() -> Rect {
    Rect {
        left: 0,
        top: 37,
        right: 1920,
        bottom: 1080 - 85,
    }
}

fn popover(state: State) -> Network {
    system(state);
    let anchor = Anchor::Below(Rect {
        left: 1660,
        top: 5,
        right: 1692,
        bottom: 32,
    });
    Network::with(
        anchor,
        work(),
        96,
        Hooks {
            read,
            connect,
            open_settings,
            scan,
            scan_done,
        },
        fixed_measure,
    )
}

fn screen(v: &Network, r: IRect) -> (i32, i32) {
    let [x, y] = r.centre();
    (v.glass.left + x as i32, v.glass.top + y as i32)
}

fn click(v: &mut Network, r: IRect) -> Reply {
    let (x, y) = screen(v, r);
    v.event(Event::MouseDown {
        x,
        y,
        primary: true,
    });
    v.event(Event::MouseUp {
        x,
        y,
        primary: true,
    })
}

mod connect;
mod layout;
mod pointer;
