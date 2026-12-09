use super::*;
use crate::typeahead::Buffer;

const A: u32 = 0x41;
const B: u32 = 0x42;
const E: u32 = 0x45;
const L: u32 = 0x4C;
const S: u32 = 0x53;
const TAB: u32 = 0x09;
const SHIFT: u32 = 0x10;
const LEFT: u32 = 0x25;
const F23: u32 = 0x86;

const IDLE: Facts = Facts {
    active: true,
    panel_open: false,
    acked: 0,
};
const OPEN: Facts = Facts {
    panel_open: true,
    ..IDLE
};

fn dn(vk: u32, time: u32) -> KeyIn {
    KeyIn {
        vk,
        scan: 0,
        flags: 0,
        up: false,
        repeat: false,
        own: false,
        alt: false,
        ctrl: false,
        shift: false,
        wins_down: 0,
        time,
    }
}

fn up(vk: u32, time: u32) -> KeyIn {
    KeyIn {
        up: true,
        ..dn(vk, time)
    }
}

fn rep(vk: u32, time: u32) -> KeyIn {
    KeyIn {
        repeat: true,
        ..dn(vk, time)
    }
}

/// k with the physical Win state wins_down (1 = LWin, 2 = RWin) read before it.
fn with_wins(k: KeyIn, wins_down: u8) -> KeyIn {
    KeyIn { wins_down, ..k }
}

fn ctrl_esc(time: u32) -> KeyIn {
    KeyIn {
        ctrl: true,
        ..dn(VK_ESCAPE, time)
    }
}

fn open_cmd(seq: u32, trigger: Trigger) -> Option<Cmd> {
    Some(Cmd::Open { seq, trigger })
}

/// A clean Win tap that opens the panel; the machine is `Opening` afterwards. Returns the time of the Win up.
fn tap_win(m: &mut Machine, t: u32) -> u32 {
    assert!(m.key(dn(VK_LWIN, t), IDLE).mask);
    let v = m.key(up(VK_LWIN, t + 50), IDLE);
    assert!(matches!(v.post, Some(Cmd::Open { .. })));
    m.posted(true);
    assert!(m.is_opening());
    t + 50
}

mod basics;
mod contract;
mod esc;
mod opening;
mod property;
mod recovery;
mod space;
mod stale;
mod win;
