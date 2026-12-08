//! A model of the physical keyboard drives the machine with random sequences from fixed seeds: lost ups, both Win keys,
//! own events mid-sequence, AltGr, Ctrl repeats, failed posts and a slow UI. Invariants are checked after every event.

use super::*;

const SCAN_FAKE_CTRL: u32 = 0x21D;
const STEPS: usize = 60_000;
const KEYS: [u32; 17] = [
    VK_LWIN,
    VK_RWIN,
    VK_ESCAPE,
    VK_CONTROL,
    VK_LCONTROL,
    VK_RCONTROL,
    VK_MENU,
    VK_LMENU,
    VK_RMENU,
    SHIFT,
    A,
    B,
    E,
    L,
    S,
    TAB,
    F23,
];

/// How much of each path the run exercised (a run that never gets there proves nothing).
#[derive(Default)]
struct Seen {
    held: u32,
    drops: u32,
    esc_swallows: u32,
    lost_ups: u32,
    failed_posts: u32,
    tap_ups: u32,
}

struct World {
    m: Machine,
    buf: Buffer,
    rng: u64,
    now: u32,
    /// Keys physically down (what `GetAsyncKeyState` says before an event).
    down: [bool; 256],
    /// A down of this key was swallowed and no up of it came since.
    swallowed: [bool; 256],
    /// Whether the scoped mouse hook exists, as the caller would track it from the verdicts.
    armed: bool,
    /// What the UI has acknowledged, and the open it will acknowledge next.
    acked: u32,
    ack_due: Option<u32>,
    /// A `Tap::Down` was given and its `Tap::Up` has not come (a lost up leaves it set until the next `Tap::Down`).
    owed: bool,
    stats: Seen,
}

impl World {
    fn new(seed: u64) -> Self {
        Self {
            m: Machine::new(),
            buf: Buffer::new(),
            rng: seed,
            now: 0,
            down: [false; 256],
            swallowed: [false; 256],
            armed: false,
            acked: 0,
            ack_due: None,
            owed: false,
            stats: Seen::default(),
        }
    }

    fn next(&mut self, n: u64) -> u64 {
        self.rng ^= self.rng << 13;
        self.rng ^= self.rng >> 7;
        self.rng ^= self.rng << 17;
        self.rng % n
    }

    fn any_down(&self, vks: &[u32]) -> bool {
        vks.iter().any(|&vk| self.down[vk as usize])
    }

    /// `KeyIn::wins_down`: the physical state of both Win keys before the event.
    fn wins_down(&self) -> u8 {
        u8::from(self.down[VK_LWIN as usize]) | u8::from(self.down[VK_RWIN as usize]) << 1
    }

    fn facts(&mut self) -> Facts {
        if self.next(6) == 0 {
            self.acked = self.ack_due.take().unwrap_or(self.acked);
        }
        Facts {
            active: self.next(8) != 0,
            panel_open: self.next(3) == 0,
            acked: self.acked,
        }
    }

    /// A key event as the hook would read it: flags from the physical state before the event.
    fn event(&mut self, vk: u32, scan: u32, up: bool) {
        let k = KeyIn {
            vk,
            scan,
            up,
            repeat: !up && self.down[vk as usize],
            alt: self.any_down(&[VK_MENU, VK_LMENU, VK_RMENU]),
            ctrl: !up && self.any_down(&[VK_CONTROL, VK_LCONTROL, VK_RCONTROL]),
            shift: !up && self.down[SHIFT as usize],
            wins_down: self.wins_down(),
            ..dn(vk, self.now)
        };
        let f = self.facts();
        self.run(k, f);
    }

    fn press(&mut self, vk: u32) {
        self.event(vk, 0, false);
        self.down[vk as usize] = true;
    }

    fn release(&mut self, vk: u32) {
        self.down[vk as usize] = false;
        if self.next(8) == 0 {
            self.stats.lost_ups += 1; // the hook never sees this up
        } else {
            self.event(vk, 0, true);
        }
    }

    /// A quick press and release (a Win tap, or the Esc of Ctrl+Esc), if the key is up.
    fn tap(&mut self, vk: u32) {
        if self.down[vk as usize] {
            return;
        }
        self.press(vk);
        self.now = self.now.wrapping_add(self.next(60) as u32);
        self.release(vk);
    }

    fn altgr_press(&mut self) {
        let repeat = self.down[VK_LCONTROL as usize];
        let k = KeyIn {
            scan: SCAN_FAKE_CTRL,
            repeat,
            wins_down: self.wins_down(),
            ..dn(VK_LCONTROL, self.now)
        };
        let f = self.facts();
        self.run(k, f);
        self.down[VK_LCONTROL as usize] = true;
        self.press(VK_RMENU);
    }

    fn own_event(&mut self) {
        let vk = [0xE8, A, VK_LWIN, VK_LCONTROL, VK_ESCAPE][self.next(5) as usize];
        let k = KeyIn {
            own: true,
            up: self.next(2) == 0,
            ..dn(vk, self.now)
        };
        let f = self.facts();
        self.run(k, f);
    }

    /// Whether a fresh Win down must be taken and masked: the other Win key is physically up and nothing sends this
    /// press to Windows (Alt, stale, the turn after a failed post).
    fn must_mask(&self, k: &KeyIn, f: Facts) -> bool {
        let other = if k.vk == VK_LWIN { VK_RWIN } else { VK_LWIN };
        let win = k.vk == VK_LWIN || k.vk == VK_RWIN;
        if k.own || k.up || k.repeat || !win || !f.active || k.alt || self.down[other as usize] {
            return false;
        }
        let mut p = self.m;
        p.refresh(k.time, f.acked);
        if p.stale.is_some() || p.skip_win {
            return false;
        }
        !matches!(p.state, State::WinHeld { vk, .. } if vk != k.vk)
    }

    fn run(&mut self, k: KeyIn, f: Facts) {
        let must_mask = self.must_mask(&k, f);
        let held_before = self.buf.held(k.vk);
        let before = self.m.state;
        let v = self.m.key(k, f);
        let ctx = format!("{k:?} {f:?} {v:?} state {:?}", self.m.state);
        if k.own {
            assert_eq!(v, Verdict::PASS, "an own event was touched: {ctx}");
            return;
        }
        self.check_tap(before, &k, v, &ctx);
        let win = k.vk == VK_LWIN || k.vk == VK_RWIN;
        assert!(!(win && v.swallow), "a Win event was swallowed: {ctx}");
        assert!(
            !(k.repeat && v.ahead == Ahead::Drop),
            "a repeat dropped the buffer: {ctx}"
        );
        assert!(
            !must_mask || v.mask,
            "a fresh Win press was not masked: {ctx}"
        );
        self.check_swallow(&k, v, &ctx);
        self.check_buffer(&k, v, held_before, &ctx);
        match v.mouse {
            MouseHook::Arm => self.armed = true,
            MouseHook::Disarm => self.armed = false,
            MouseHook::Keep => {}
        }
        if let Some(Cmd::Open { seq, .. }) = v.post {
            let ok = self.next(5) != 0;
            self.m.posted(ok);
            self.stats.failed_posts += u32::from(!ok);
            self.ack_due = if ok { Some(seq) } else { self.ack_due };
        }
        self.settle(&ctx);
    }

    /// The mask hand-off (`Tap`): `Down` only on a Win down that starts a masked hold, `Up` exactly on the up of the held
    /// Win key and only after a `Down`. Neither is ever swallowed, so a caller that replaces the up by its own injected
    /// one (or lets the real one pass when that fails) never loses a Win event.
    fn check_tap(&mut self, before: State, k: &KeyIn, v: Verdict, ctx: &str) {
        // The up of a hold in which no other key went down.
        let ends_hold =
            k.up && matches!(before, State::WinHeld { vk, chord: false, .. } if vk == k.vk);
        assert_eq!(v.tap == Tap::Up, ends_hold, "tap up mismatch: {ctx}");
        match v.tap {
            Tap::Down => {
                let held = matches!(self.m.state, State::WinHeld { vk, .. } if vk == k.vk);
                assert!(!k.up && v.mask && !v.swallow && held, "bad tap down: {ctx}");
                self.owed = true;
            }
            Tap::Up => {
                assert!(self.owed, "a tap up without a tap down: {ctx}");
                assert!(!v.swallow && k.up, "a tap up was swallowed: {ctx}");
                assert_eq!(self.m.state, State::Idle, "{ctx}");
                self.owed = false;
                self.stats.tap_ups += 1;
            }
            Tap::No => {}
        }
    }

    /// A swallowed up always follows a swallowed down of the same key (Esc included).
    fn check_swallow(&mut self, k: &KeyIn, v: Verdict, ctx: &str) {
        let slot = k.vk as usize;
        if v.swallow && k.vk == VK_ESCAPE {
            self.stats.esc_swallows += 1;
        }
        if v.swallow && k.up {
            assert!(
                self.swallowed[slot],
                "an up was swallowed without its down: {ctx}"
            );
        }
        self.swallowed[slot] = v.swallow && !k.up;
    }

    fn check_buffer(&mut self, k: &KeyIn, v: Verdict, held_before: bool, ctx: &str) {
        match v.ahead {
            Ahead::Hold | Ahead::Flush if v.swallow => {
                assert!(
                    !k.up || held_before,
                    "an up was held without its down: {ctx}"
                );
                assert!(
                    self.buf.push(*k),
                    "the machine overfilled the buffer: {ctx}"
                );
                self.stats.held += 1;
                if v.ahead == Ahead::Flush {
                    assert!(self.buf.take().len() <= 32);
                    assert!(!self.m.is_opening(), "{ctx}");
                }
            }
            Ahead::Drop => {
                self.buf.clear();
                self.stats.drops += 1;
                assert!(!self.m.is_opening(), "{ctx}");
            }
            _ => assert!(
                !v.swallow || v.post.is_some() || k.vk == VK_ESCAPE,
                "swallowed without a reason: {ctx}"
            ),
        }
    }

    /// Invariants that hold after every step.
    fn settle(&mut self, ctx: &str) {
        if !self.m.is_opening() {
            self.buf.clear();
            // Held keys were replayed or dropped: only Esc's own swallow lives on outside `Opening`.
            let esc = self.swallowed[VK_ESCAPE as usize];
            self.swallowed = [false; 256];
            self.swallowed[VK_ESCAPE as usize] = esc;
        }
        assert_eq!(
            self.armed,
            matches!(self.m.state, State::WinHeld { armed: true, .. }),
            "the mouse hook and the machine disagree: {ctx}"
        );
    }

    fn mouse_step(&mut self) {
        let win_down = self.any_down(&[VK_LWIN, VK_RWIN]);
        let hook = self.m.mouse(Mouse::Button, self.now, win_down);
        if self.armed {
            assert!(matches!(hook, MouseHook::Keep | MouseHook::Disarm));
        } else {
            assert_eq!(hook, MouseHook::Disarm, "a leaked hook would never be told");
        }
        self.armed = self.armed && hook != MouseHook::Disarm;
        self.settle("mouse");
    }

    fn timer_step(&mut self) {
        let opening = self.m.is_opening();
        let a = self.m.timer();
        assert_eq!(a == Ahead::Flush, opening);
        if a == Ahead::Flush {
            self.buf.take();
        }
        self.settle("timer");
    }

    fn flush_step(&mut self) {
        let cur = self.m.seq;
        let seq = [cur, cur.wrapping_sub(1), cur.wrapping_add(3)][self.next(3) as usize];
        let want = matches!(self.m.state, State::Opening { seq: s, .. } if s == seq);
        let a = self.m.flush(seq);
        assert_eq!(a == Ahead::Flush, want, "flush({seq}) at open {cur}");
        if a == Ahead::Flush {
            self.buf.take();
        }
        self.settle("flush");
    }

    fn step(&mut self) {
        self.now = self.now.wrapping_add(match self.next(20) {
            0 => 11_000,
            1..=3 => 301,
            _ => self.next(120) as u32,
        });
        let vk = KEYS[self.next(KEYS.len() as u64) as usize];
        match self.next(20) {
            6 | 7 => {
                let win = if self.next(2) == 0 { VK_LWIN } else { VK_RWIN };
                self.tap(win);
            }
            8 | 9 => {
                self.press(VK_LCONTROL);
                self.tap(VK_ESCAPE);
                self.release(VK_LCONTROL);
            }
            0 => self.own_event(),
            1 => self.mouse_step(),
            2 => self.timer_step(),
            3 => self.flush_step(),
            4 => self.altgr_press(),
            5 => {
                for vk in [VK_RMENU, VK_LCONTROL] {
                    if self.down[vk as usize] {
                        self.release(vk);
                    }
                }
            }
            10 | 11 if self.down[vk as usize] => self.press(vk), // an auto-repeat
            12 | 13 => {
                let letter = [A, B, E, L, S][self.next(5) as usize];
                self.tap(letter);
            }
            _ if self.down[vk as usize] => self.release(vk),
            _ if KEYS.iter().filter(|&&k| self.down[k as usize]).count() > 2 => {
                // Few keys are down at once, as with a person: the others go up first.
                let held: Vec<u32> = KEYS
                    .into_iter()
                    .filter(|&k| self.down[k as usize])
                    .collect();
                let pick = held[self.next(held.len() as u64) as usize];
                self.release(pick);
            }
            _ => self.press(vk),
        }
    }

    /// Liveness: whatever happened, a few clean Win taps (with a UI that answers) bring the machine back: later presses
    /// are masked and nothing is stuck.
    fn probe_all(&self) {
        self.probe(&[VK_LWIN, VK_RWIN]);
        self.probe(&[VK_LWIN]);
        self.probe(&[VK_RWIN]);
    }

    /// `keys` are tapped in turn (`probe_all` runs both keys, then each alone: a lost up of the other key must not
    /// matter).
    fn probe(&self, keys: &[u32]) {
        let mut m = self.m;
        let mut acked = self.ack_due.unwrap_or(self.acked);
        let mut t = self.now.wrapping_add(20_000);
        for i in 0..8 {
            let vk = keys[i % keys.len()];
            let f = Facts {
                active: true,
                panel_open: false,
                acked,
            };
            let v = m.key(dn(vk, t), f);
            assert!(
                i < 4 || (v.mask && v.mouse == MouseHook::Arm),
                "probe tap {i} not masked: {v:?} state {:?}",
                m.state
            );
            if let Some(Cmd::Open { seq, .. }) = m.key(up(vk, t + 50), f).post {
                m.posted(true);
                acked = seq;
            }
            t = t.wrapping_add(1000);
            if m.is_opening() {
                m.timer();
            }
        }
        assert_eq!(m.state, State::Idle, "stuck: {:?}", m.state);
    }
}

fn run_seed(seed: u64) -> Seen {
    let mut w = World::new(seed);
    for step in 0..STEPS {
        w.step();
        if step % 997 == 0 {
            w.probe_all();
        }
    }
    w.probe_all();
    w.stats
}

#[test]
fn the_machine_keeps_its_invariants_and_finds_its_way_back() {
    let mut total = Seen::default();
    for seed in [
        0x9E37_79B9_7F4A_7C15,
        0xD1B5_4A32_D192_ED03,
        0x2545_F491_4F6C_DD1D,
    ] {
        let s = run_seed(seed);
        total.held += s.held;
        total.drops += s.drops;
        total.esc_swallows += s.esc_swallows;
        total.lost_ups += s.lost_ups;
        total.failed_posts += s.failed_posts;
        total.tap_ups += s.tap_ups;
    }
    assert!(total.tap_ups > 300, "tap ups {}", total.tap_ups);
    assert!(total.held > 300, "held {}", total.held);
    assert!(total.drops > 30, "drops {}", total.drops);
    assert!(total.esc_swallows > 30, "esc {}", total.esc_swallows);
    assert!(total.lost_ups > 300, "lost ups {}", total.lost_ups);
    assert!(total.failed_posts > 30, "failed {}", total.failed_posts);
}
