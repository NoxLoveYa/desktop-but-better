use super::*;
use ::windows::Win32::Foundation::RECT;
use ::windows::Win32::UI::Shell::{
    ABE_BOTTOM, ABE_TOP, ABM_ACTIVATE, ABM_GETSTATE, ABM_NEW, ABM_REMOVE, ABM_SETSTATE,
    ABM_WINDOWPOSCHANGED,
};

fn bar(hwnd: usize, edge: u32, rc: (i32, i32, i32, i32)) -> APPBARDATA {
    APPBARDATA {
        cbSize: size_of::<APPBARDATA>() as u32,
        hWnd: HWND(hwnd as *mut c_void),
        uCallbackMessage: 0x8001,
        uEdge: edge,
        rc: RECT {
            left: rc.0,
            top: rc.1,
            right: rc.2,
            bottom: rc.3,
        },
        ..Default::default()
    }
}

#[test]
fn the_wire_message_has_the_words_shell32_sent_for_the_top_bar_of_the_second_monitor() {
    // The layout of a live capture (2026-12-06, Windows 11 26300): `ABM_NEW` (no shared data) and `ABM_SETPOS` (a handle,
    // here 0xc18a) of the top bar at (-2560, 0, 0, 28), the handle valid in process 0x8ef8.
    let d = bar(0x1f50360, ABE_TOP, (-2560, 0, 0, 28));
    assert_eq!(
        wire_message(ABM_NEW, &d, 0, 0x8ef8),
        [0x28, 0x1f50360, 0x8001, 1, 0xfffff600, 0, 0, 28, 0, 0, 0, 0, 0, 0, 0x8ef8, 0]
    );
    assert_eq!(
        wire_message(ABM_SETPOS, &d, 0xc18a, 0x8ef8),
        [0x28, 0x1f50360, 0x8001, 1, 0xfffff600, 0, 0, 28, 0, 0, 3, 0, 0xc18a, 0, 0x8ef8, 0]
    );
}

#[test]
fn a_wide_handle_and_a_negative_lparam_keep_both_halves() {
    let mut d = bar(0x10, ABE_BOTTOM, (0, 0, 0, 0));
    d.lParam = LPARAM(-1);
    let w = wire_message(ABM_QUERYPOS, &d, 0x25c_e939_ab50, 1);
    assert_eq!((w[8], w[9]), (u32::MAX, u32::MAX));
    assert_eq!((w[12], w[13]), (0xe939_ab50, 0x25c));
    assert_eq!(w[10], ABM_QUERYPOS);
}

#[test]
fn only_the_messages_that_answer_in_rc_carry_shared_data() {
    assert!(
        has_shared_data(ABM_QUERYPOS)
            && has_shared_data(ABM_SETPOS)
            && has_shared_data(ABM_GETTASKBARPOS)
    );
    for m in [
        ABM_NEW,
        ABM_REMOVE,
        ABM_ACTIVATE,
        ABM_WINDOWPOSCHANGED,
        ABM_SETSTATE,
        ABM_GETSTATE,
    ] {
        assert!(!has_shared_data(m), "{m}");
    }
}

fn bytes_of(words: [u32; 16]) -> Vec<u8> {
    words.iter().flat_map(|w| w.to_le_bytes()).collect()
}

#[test]
fn a_call_read_back_gives_the_message_the_handle_and_the_process_it_is_valid_in() {
    // `ABM_GETTASKBARPOS` of an app: the handle is 64-bit on the wire (two words), the process is the one the handle is valid in.
    let d = bar(0x1f50360, ABE_BOTTOM, (0, 0, 0, 0));
    let words = wire_message(ABM_GETTASKBARPOS, &d, 0x25c_e939_ab50, 0x8ef8);
    assert_eq!(
        parse_wire(&bytes_of(words)),
        Some(WireCall {
            hwnd: 0x1f50360,
            message: ABM_GETTASKBARPOS,
            shared: 0x25c_e939_ab50,
            process: 0x8ef8,
        })
    );
}

#[test]
fn a_call_of_another_shape_is_not_read() {
    let d = bar(0x10, ABE_TOP, (0, 0, 0, 0));
    let good = bytes_of(wire_message(ABM_GETTASKBARPOS, &d, 0xc18a, 1));
    assert!(parse_wire(&good).is_some());
    assert!(parse_wire(&good[..60]).is_none(), "too short");
    let mut long = good.clone();
    long.extend([0; 4]);
    assert!(parse_wire(&long).is_none(), "too long");
    let mut other = good;
    other[0] = 0x30;
    assert!(
        parse_wire(&other).is_none(),
        "another cbSize: not the layout we know"
    );
    assert!(parse_wire(&[]).is_none());
}

#[test]
fn the_taskbar_position_answer_replaces_the_edge_and_the_rectangle_only() {
    // The caller's copy of its `APPBARDATA`: cbSize, hWnd, callback, edge (bottom: explorer's hidden taskbar), rc, lParam.
    let mut block = [0x28, 0x1f50360, 0x8001, ABE_BOTTOM, 1, 2, 3, 4, 0x55, 0x66];
    answer_taskbar_pos(&mut block, ABE_TOP, (-2560, 0, 0, 37));
    assert_eq!(
        block,
        [0x28, 0x1f50360, 0x8001, ABE_TOP, 0xfffff600, 0, 0, 37, 0x55, 0x66]
    );
}

#[test]
fn the_guards_setstate_carries_the_flags_in_lparam_and_no_shared_handle() {
    // `set_autohide(true)`: ABS_ALWAYSONTOP | ABS_AUTOHIDE = 3 in lParam, the taskbar's window in hWnd, explorer's pid.
    let mut d = bar(0x30a2c, 0, (0, 0, 0, 0));
    d.uCallbackMessage = 0;
    d.lParam = LPARAM(3);
    assert_eq!(
        wire_message(ABM_SETSTATE, &d, 0, 0x8ef8),
        [
            0x28,
            0x30a2c,
            0,
            0,
            0,
            0,
            0,
            0,
            3,
            0,
            ABM_SETSTATE,
            0,
            0,
            0,
            0x8ef8,
            0
        ]
    );
    // `ABM_GETSTATE` carries only the size and the message.
    let g = APPBARDATA {
        cbSize: size_of::<APPBARDATA>() as u32,
        ..Default::default()
    };
    let w = wire_message(ABM_GETSTATE, &g, 0, 0x8ef8);
    assert_eq!(
        (w[0], w[1], w[10], w[12], w[13], w[14]),
        (0x28, 0, ABM_GETSTATE, 0, 0, 0x8ef8)
    );
}
