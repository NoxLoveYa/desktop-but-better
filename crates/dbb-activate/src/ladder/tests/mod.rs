use super::*;

const TARGET: Hwnd = 0x30;
const POPUP: Hwnd = 0x31;
const FRONT: Hwnd = 0x10;
const OURS: u32 = 3;
const FRONT_THREAD: u32 = 7;
const TARGET_THREAD: u32 = 9;

/// A fake Windows: which step gives the foreground is set per test, every call is recorded.
#[derive(Default)]
struct Fake {
    fg: Hwnd,
    front_thread: u32,
    front_hung: bool,
    /// The front window is a window of this process.
    own_front: bool,
    /// The front window does not answer the probe message.
    front_silent: bool,
    target_hung: bool,
    minimized: bool,
    /// What `GetAsyncKeyState` says.
    held: Held,
    /// `ShowWindowAsync` refuses.
    restore_refused: bool,
    /// The next this many detaches fail.
    detach_fails: u32,
    /// Which steps work.
    plain_works: bool,
    attach_works: bool,
    attached_takes: bool,
    inject_takes: bool,
    /// After the keys only the second plain call takes the foreground (the system handled the keys a moment later).
    inject_takes_second: bool,
    /// The restore brings the window forward by itself.
    restore_takes: bool,
    /// The foreground changes only after this many pauses (once the step that gives it ran).
    late_by: u32,
    entitled: Vec<bool>,
    // State.
    attached: Vec<u32>,
    injected: bool,
    /// Plain calls made since the keys.
    calls_after_keys: u32,
    pending: Option<(Hwnd, u32)>,
    // Record.
    calls: Vec<String>,
    attach_calls: u32,
    detach_calls: u32,
    pauses: u32,
}

impl Fake {
    fn new() -> Self {
        Fake {
            fg: FRONT,
            front_thread: FRONT_THREAD,
            ..Fake::default()
        }
    }

    fn give(&mut self, w: Hwnd) {
        if self.late_by == 0 {
            self.fg = w;
        } else {
            self.pending = Some((w, self.late_by));
        }
    }
}

impl Os for Fake {
    fn foreground(&mut self) -> Hwnd {
        self.fg
    }
    fn current_thread(&mut self) -> u32 {
        OURS
    }
    fn thread_of(&mut self, w: Hwnd) -> u32 {
        match w {
            0 => 0,
            FRONT => self.front_thread,
            _ => TARGET_THREAD,
        }
    }
    fn hung(&mut self, w: Hwnd) -> bool {
        (w == FRONT && self.front_hung) || (w != FRONT && self.target_hung)
    }
    fn own(&mut self, w: Hwnd) -> bool {
        w == FRONT && self.own_front
    }
    fn responds(&mut self, _: Hwnd) -> bool {
        self.calls.push("probe".into());
        !self.front_silent
    }
    fn minimized(&mut self, _: Hwnd) -> bool {
        self.minimized
    }
    fn restore(&mut self, w: Hwnd, activate: bool) -> bool {
        self.calls.push(
            if activate {
                "restore"
            } else {
                "show_noactivate"
            }
            .into(),
        );
        if self.restore_takes && activate {
            self.fg = w;
        }
        !self.restore_refused
    }
    fn set_foreground(&mut self, w: Hwnd) -> Result<(), u32> {
        self.calls.push("set_foreground".into());
        let works = if !self.attached.is_empty() {
            self.attached_takes
        } else if self.injected {
            self.calls_after_keys += 1;
            self.inject_takes || (self.inject_takes_second && self.calls_after_keys >= 2)
        } else {
            self.plain_works
        };
        if works {
            self.give(w);
        }
        if self.fg == w {
            Ok(())
        } else {
            Err(5)
        }
    }
    fn attach(&mut self, other: u32) -> bool {
        self.calls.push(format!("attach {other}"));
        if self.attach_works {
            // Counted when Windows took it: only those need a detach.
            self.attach_calls += 1;
            self.attached.push(other);
        }
        self.attach_works
    }
    fn detach(&mut self, other: u32) -> bool {
        self.detach_calls += 1;
        self.calls.push(format!("detach {other}"));
        if self.detach_fails > 0 {
            self.detach_fails -= 1;
            return false;
        }
        self.attached.retain(|t| *t != other);
        true
    }
    fn to_top(&mut self, _: Hwnd) {
        self.calls.push("to_top".into());
    }
    fn modifiers(&mut self) -> Held {
        self.held
    }
    fn inject(&mut self, alt_held: bool) -> bool {
        self.calls.push(
            if alt_held {
                "inject alt_held"
            } else {
                "inject"
            }
            .into(),
        );
        self.injected = true;
        true
    }
    fn raise_top(&mut self, w: Hwnd) -> bool {
        self.calls.push(format!("raise {w:#x}"));
        true
    }
    fn entitled(&mut self) -> bool {
        if self.entitled.is_empty() {
            true
        } else {
            self.entitled.remove(0)
        }
    }
    fn pause(&mut self) {
        self.pauses += 1;
        if let Some((w, left)) = self.pending {
            if left <= 1 {
                self.fg = w;
                self.pending = None;
            } else {
                self.pending = Some((w, left - 1));
            }
        }
    }
}

fn req() -> Req {
    Req {
        hwnd: TARGET,
        restore: true,
        foreground_to: TARGET,
        plain: true,
        entitled: true,
        z_order: true,
        waits: WAIT_TICKS,
    }
}

fn joined(join: Join, thread: u32, outcome: Joined) -> Step {
    Step::Join {
        join,
        thread,
        outcome,
        detach_failed: false,
    }
}

mod guards;
mod rungs;
