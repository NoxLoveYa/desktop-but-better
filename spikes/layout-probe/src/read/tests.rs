use super::*;
use windows::core::GUID;

fn entry(langid: u16, hkl: usize) -> Entry {
    Entry {
        kind: 2,
        langid,
        clsid: GUID::zeroed(),
        profile: GUID::zeroed(),
        catid: GUID::zeroed(),
        caps: 0,
        hkl,
        subst: 0,
        flags: 2,
    }
}

#[test]
fn input_thread_prefers_the_focus_thread() {
    assert_eq!(input_thread(10, 20), 20);
    assert_eq!(input_thread(10, 0), 10);
}

#[test]
fn match_prefers_equal_hkl_then_language() {
    let list = [
        entry(0x040C, 0x040C_040C),
        entry(0x0409, 0x0409_0409),
        entry(0x0409, 0xF002_0409),
    ];
    assert_eq!(match_entry(&list, 0xF002_0409), Some(2));
    assert_eq!(match_entry(&list, 0x0409_0409), Some(1));
    // An IME's HKL that no entry carries: the first entry of its language.
    assert_eq!(match_entry(&list, 0xE001_0409), Some(1));
    assert_eq!(match_entry(&list, 0x0411_0411), None);
}
