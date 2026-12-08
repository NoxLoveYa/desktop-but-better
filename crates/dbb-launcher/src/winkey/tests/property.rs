use super::*;

#[test]
fn a_win_event_is_never_swallowed() {
    let mut rng = 0x9E37_79B9_7F4A_7C15_u64;
    let mut next = move |n: u64| {
        rng ^= rng << 13;
        rng ^= rng >> 7;
        rng ^= rng << 17;
        rng % n
    };
    let vks = [
        VK_LWIN,
        VK_RWIN,
        VK_ESCAPE,
        VK_CONTROL,
        VK_LCONTROL,
        VK_MENU,
        VK_RMENU,
        SHIFT,
        A,
        B,
        TAB,
        LEFT,
        F23,
    ];
    let mut m = Machine::new();
    let mut buf = Buffer::new();
    let mut now = 0_u32;
    for step in 0..60_000 {
        now = now.wrapping_add(match next(20) {
            0 => 11_000,
            1..=3 => 301,
            _ => next(120) as u32,
        });
        let facts = Facts {
            active: next(8) != 0,
            panel_open: next(3) == 0,
            acked: [0, m.seq][next(2) as usize],
        };
        match next(10) {
            0 => {
                let was_opening = m.is_opening();
                let a = m.timer();
                assert_eq!(a == Ahead::Flush, was_opening, "step {step}");
                buf.clear();
            }
            1 => {
                let hook = m.mouse(
                    if next(2) == 0 {
                        Mouse::Button
                    } else {
                        Mouse::Wheel
                    },
                    now,
                    next(2) == 0,
                );
                assert!(matches!(hook, MouseHook::Keep | MouseHook::Disarm));
            }
            _ => {
                let up = next(2) == 0;
                let k = KeyIn {
                    up,
                    repeat: !up && next(4) == 0,
                    own: next(30) == 0,
                    alt: next(10) == 0,
                    ctrl: next(4) == 0,
                    shift: next(6) == 0,
                    ..dn(vks[next(vks.len() as u64) as usize], now)
                };
                let held_before = buf.held(k.vk);
                let v = m.key(k, facts);
                let win = k.vk == VK_LWIN || k.vk == VK_RWIN;
                assert!(
                    !(win && v.swallow),
                    "step {step}: a Win event was swallowed: {k:?} {v:?}"
                );
                assert!(
                    !(k.own && v != Verdict::PASS),
                    "step {step}: an own event was touched"
                );
                match v.ahead {
                    Ahead::Hold | Ahead::Flush if v.swallow => {
                        assert!(
                            !k.up || held_before,
                            "step {step}: an up was held without its down"
                        );
                        assert!(
                            buf.push(k),
                            "step {step}: the machine overfilled the buffer"
                        );
                        if v.ahead == Ahead::Flush {
                            assert!(buf.take().len() <= 32);
                            assert!(!m.is_opening());
                        }
                    }
                    Ahead::Drop => {
                        buf.clear();
                        assert!(!m.is_opening());
                    }
                    _ => assert!(!v.swallow || v.post.is_some() || k.vk == VK_ESCAPE),
                }
                if let Some(Cmd::Open { .. }) = v.post {
                    m.posted(next(5) != 0);
                }
                if !m.is_opening() {
                    buf.clear();
                }
            }
        }
    }
}
