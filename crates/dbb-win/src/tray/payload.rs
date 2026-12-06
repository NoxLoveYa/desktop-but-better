//! The `WM_COPYDATA` payload that `Shell_NotifyIcon` sends to `Shell_TrayWnd`: a pure parser over a byte slice.
//!
//! Nothing here is documented by Microsoft; every assumption is listed and each can be confirmed live (README):
//!
//! - A1: `COPYDATASTRUCT.dwData == 1` marks a tray message (checked by the host, not here).
//! - A2: the payload starts with a header `{ u32 magic = 0x34753423, u32 message }`, `message` being `NIM_*` (0..=4).
//! - A3: the `NOTIFYICONDATAW` follows the header, in the sender's own layout: 32-bit handles for an x86 sender, 64-bit
//!   (8-byte aligned) for an x64 sender. The layout and the version tier come from `cbSize` (sizes below); 952 is both
//!   x86 V3 and x64 V2, so that one is settled on the content (`pick`) and flagged `ambiguous`.
//!   The nid starts at one of [`NID_OFFSETS`] (the first whose `cbSize` is a known size and fits); the offset found is
//!   reported, so a different header length shows up in the live log without a rebuild.
//! - A4: bytes after the nid (icon bitmaps, padding) are kept as `tail_len` and ignored.
//!
//! The data comes from any process: no read goes past the slice, the total size is capped, every length is checked.

use std::fmt;

/// A2: first dword of the payload.
pub const MAGIC: u32 = 0x3475_3423;
/// Largest payload looked at. The biggest known nid is 976 bytes; anything much larger is not a tray message.
pub const MAX_PAYLOAD: usize = 64 * 1024;
/// A3: where the nid may start (after the header, which is 8 bytes under A2).
pub const NID_OFFSETS: [usize; 4] = [8, 12, 16, 24];

pub const NIM_ADD: u32 = 0;
pub const NIM_MODIFY: u32 = 1;
pub const NIM_DELETE: u32 = 2;
pub const NIM_SETFOCUS: u32 = 3;
pub const NIM_SETVERSION: u32 = 4;

pub const NIF_MESSAGE: u32 = 0x01;
pub const NIF_ICON: u32 = 0x02;
pub const NIF_TIP: u32 = 0x04;
pub const NIF_STATE: u32 = 0x08;
pub const NIF_INFO: u32 = 0x10;
pub const NIF_GUID: u32 = 0x20;
pub const NIF_REALTIME: u32 = 0x40;
pub const NIF_SHOWTIP: u32 = 0x80;

pub fn nim_name(m: u32) -> &'static str {
    match m {
        NIM_ADD => "NIM_ADD",
        NIM_MODIFY => "NIM_MODIFY",
        NIM_DELETE => "NIM_DELETE",
        NIM_SETFOCUS => "NIM_SETFOCUS",
        NIM_SETVERSION => "NIM_SETVERSION",
        _ => "NIM_?",
    }
}

/// `ICON|MESSAGE|TIP`, unknown bits as one hex group.
pub fn flag_names(flags: u32) -> String {
    const NAMES: [(u32, &str); 8] = [
        (NIF_MESSAGE, "MESSAGE"),
        (NIF_ICON, "ICON"),
        (NIF_TIP, "TIP"),
        (NIF_STATE, "STATE"),
        (NIF_INFO, "INFO"),
        (NIF_GUID, "GUID"),
        (NIF_REALTIME, "REALTIME"),
        (NIF_SHOWTIP, "SHOWTIP"),
    ];
    let mut parts: Vec<String> = NAMES
        .iter()
        .filter(|(b, _)| flags & b != 0)
        .map(|(_, n)| (*n).to_owned())
        .collect();
    let rest = flags & !0xFF;
    if rest != 0 {
        parts.push(format!("{rest:#x}"));
    }
    if parts.is_empty() {
        "-".to_owned()
    } else {
        parts.join("|")
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Layout {
    /// 4-byte handles (a 32-bit process).
    X86,
    /// 8-byte handles, 8-byte alignment (a 64-bit process).
    X64,
}

impl fmt::Display for Layout {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Layout::X86 => "x86",
            Layout::X64 => "x64",
        })
    }
}

/// Which `NOTIFYICONDATAW` revision, from `cbSize` (the `NOTIFYICONDATA_V*_SIZE` macros of `shellapi.h`).
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum Tier {
    /// Up to `szTip[64]`.
    V1,
    /// Adds state, balloon text, `uTimeout`/`uVersion`, balloon title, `dwInfoFlags` (up to `guidItem`).
    V2,
    /// Adds `guidItem`.
    V3,
    /// Adds `hBalloonIcon` (the full structure).
    V4,
}

impl fmt::Display for Tier {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Tier::V1 => "V1",
            Tier::V2 => "V2",
            Tier::V3 => "V3",
            Tier::V4 => "V4",
        })
    }
}

/// Field offsets of `NOTIFYICONDATAW` for one layout. Handle fields are `hw` bytes wide.
struct Offsets {
    hw: usize,
    hwnd: usize,
    uid: usize,
    flags: usize,
    callback: usize,
    hicon: usize,
    tip: usize,
    state: usize,
    state_mask: usize,
    info: usize,
    version: usize,
    info_title: usize,
    info_flags: usize,
    guid: usize,
    balloon: usize,
    /// `sizeof`.
    total: usize,
}

const X86: Offsets = Offsets {
    hw: 4,
    hwnd: 4,
    uid: 8,
    flags: 12,
    callback: 16,
    hicon: 20,
    tip: 24,
    state: 280,
    state_mask: 284,
    info: 288,
    version: 800,
    info_title: 804,
    info_flags: 932,
    guid: 936,
    balloon: 952,
    total: 956,
};

const X64: Offsets = Offsets {
    hw: 8,
    hwnd: 8,
    uid: 16,
    flags: 20,
    callback: 24,
    hicon: 32,
    tip: 40,
    state: 296,
    state_mask: 300,
    info: 304,
    version: 816,
    info_title: 820,
    info_flags: 948,
    guid: 952,
    balloon: 968,
    total: 976,
};

const TIP_CHARS_V1: usize = 64;
const TIP_CHARS: usize = 128;
const INFO_CHARS: usize = 256;
const INFO_TITLE_CHARS: usize = 64;

impl Offsets {
    fn size(&self, t: Tier) -> usize {
        match t {
            Tier::V1 => self.tip + TIP_CHARS_V1 * 2,
            Tier::V2 => self.guid,
            Tier::V3 => self.balloon,
            Tier::V4 => self.total,
        }
    }
}

fn offsets(l: Layout) -> &'static Offsets {
    match l {
        Layout::X86 => &X86,
        Layout::X64 => &X64,
    }
}

const TIERS: [Tier; 4] = [Tier::V1, Tier::V2, Tier::V3, Tier::V4];

/// `cbSize` of `tier` in `layout` (152/936/952/956 for x86, 168/952/968/976 for x64).
pub fn cb_size_of(layout: Layout, tier: Tier) -> u32 {
    offsets(layout).size(tier) as u32
}

/// The `(layout, tier)` pairs a `cbSize` value can mean: none for an unknown size, two for 952 (x86 V3 and x64 V2 share
/// it), one for every other known size.
pub fn classify_cb_size(cb: u32) -> Vec<(Layout, Tier)> {
    let mut v = Vec::new();
    for layout in [Layout::X86, Layout::X64] {
        for tier in TIERS {
            if cb_size_of(layout, tier) == cb {
                v.push((layout, tier));
            }
        }
    }
    v
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Nid {
    pub layout: Layout,
    pub tier: Tier,
    pub cb_size: u32,
    /// Handle values, sign-extended from 32 bits for an x86 layout (user handles are session-wide 32-bit values).
    pub hwnd: isize,
    pub uid: u32,
    pub flags: u32,
    pub callback_msg: u32,
    pub hicon: isize,
    pub tip: String,
    /// Zero below V2.
    pub state: u32,
    pub state_mask: u32,
    pub info: String,
    /// `uTimeout` / `uVersion` (a union); meaningful for `NIM_SETVERSION` (version) or a balloon (timeout).
    pub version_or_timeout: u32,
    pub info_title: String,
    pub info_flags: u32,
    /// V3 and above.
    pub guid: Option<[u8; 16]>,
    /// V4 only, else zero.
    pub balloon_icon: isize,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Packet {
    pub message: u32,
    pub nid_offset: usize,
    pub nid: Nid,
    /// Bytes after the nid (A4).
    pub tail_len: usize,
    /// `cbSize` fit two layouts (952) and the choice was made on the content.
    pub ambiguous: bool,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum ParseError {
    /// Fewer bytes than a header and a `cbSize`.
    TooShort {
        len: usize,
    },
    TooLarge {
        len: usize,
    },
    BadMagic(u32),
    /// `message` is not `NIM_ADD`..`NIM_SETVERSION`.
    UnknownMessage(u32),
    /// No candidate offset holds a known `cbSize`; `first` is the value at the first candidate.
    BadCbSize {
        first: u32,
    },
    /// A known `cbSize` that does not fit in the payload.
    Truncated {
        need: usize,
        have: usize,
    },
}

impl fmt::Display for ParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ParseError::TooShort { len } => write!(f, "too short ({len} bytes)"),
            ParseError::TooLarge { len } => write!(f, "too large ({len} bytes)"),
            ParseError::BadMagic(m) => write!(f, "bad magic {m:#010x}"),
            ParseError::UnknownMessage(m) => write!(f, "unknown message code {m}"),
            ParseError::BadCbSize { first } => {
                write!(f, "unknown cbSize {first} at the first candidate offset")
            }
            ParseError::Truncated { need, have } => {
                write!(f, "truncated: need {need} bytes, have {have}")
            }
        }
    }
}

fn u32_at(d: &[u8], off: usize) -> Option<u32> {
    let b = d.get(off..off.checked_add(4)?)?;
    Some(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}

/// A handle field as a signed value (4 bytes: sign-extended; 8 bytes: as is).
fn handle_at(d: &[u8], off: usize, width: usize) -> Option<isize> {
    if width == 4 {
        Some(u32_at(d, off)? as i32 as isize)
    } else {
        let b = d.get(off..off.checked_add(8)?)?;
        let v = i64::from_le_bytes([b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7]]);
        Some(v as isize)
    }
}

/// UTF-16LE array of `chars` units up to the first NUL (or all of it: no terminator is required), lossy.
fn utf16_at(d: &[u8], off: usize, chars: usize) -> Option<String> {
    let b = d.get(off..off.checked_add(chars.checked_mul(2)?)?)?;
    let units: Vec<u16> = b
        .as_chunks::<2>()
        .0
        .iter()
        .map(|c| u16::from_le_bytes(*c))
        .take_while(|u| *u != 0)
        .collect();
    Some(String::from_utf16_lossy(&units))
}

/// Parse a nid that starts at `base`, whose `cbSize` was classified as `(layout, tier)`. The caller checked that
/// `base + cb_size <= d.len()`; the reads still check every bound.
fn parse_nid(d: &[u8], base: usize, layout: Layout, tier: Tier, cb_size: u32) -> Option<Nid> {
    let o = offsets(layout);
    let at = |field: usize| base.checked_add(field);
    let tip_chars = if tier == Tier::V1 {
        TIP_CHARS_V1
    } else {
        TIP_CHARS
    };
    let mut nid = Nid {
        layout,
        tier,
        cb_size,
        hwnd: handle_at(d, at(o.hwnd)?, o.hw)?,
        uid: u32_at(d, at(o.uid)?)?,
        flags: u32_at(d, at(o.flags)?)?,
        callback_msg: u32_at(d, at(o.callback)?)?,
        hicon: handle_at(d, at(o.hicon)?, o.hw)?,
        tip: utf16_at(d, at(o.tip)?, tip_chars)?,
        state: 0,
        state_mask: 0,
        info: String::new(),
        version_or_timeout: 0,
        info_title: String::new(),
        info_flags: 0,
        guid: None,
        balloon_icon: 0,
    };
    if tier >= Tier::V2 {
        nid.state = u32_at(d, at(o.state)?)?;
        nid.state_mask = u32_at(d, at(o.state_mask)?)?;
        nid.info = utf16_at(d, at(o.info)?, INFO_CHARS)?;
        nid.version_or_timeout = u32_at(d, at(o.version)?)?;
        nid.info_title = utf16_at(d, at(o.info_title)?, INFO_TITLE_CHARS)?;
        nid.info_flags = u32_at(d, at(o.info_flags)?)?;
    }
    if tier >= Tier::V3 {
        let g = at(o.guid)?;
        let b = d.get(g..g.checked_add(16)?)?;
        let mut guid = [0u8; 16];
        guid.copy_from_slice(b);
        nid.guid = Some(guid);
    }
    if tier >= Tier::V4 {
        nid.balloon_icon = handle_at(d, at(o.balloon)?, o.hw)?;
    }
    Some(nid)
}

/// Parse a `WM_COPYDATA` payload (the bytes `lpData` points to). Never panics, never reads past `data`.
pub fn parse(data: &[u8]) -> Result<Packet, ParseError> {
    if data.len() > MAX_PAYLOAD {
        return Err(ParseError::TooLarge { len: data.len() });
    }
    // Header (8) and the first cbSize (4).
    if data.len() < NID_OFFSETS[0] + 4 {
        return Err(ParseError::TooShort { len: data.len() });
    }
    let magic = u32_at(data, 0).ok_or(ParseError::TooShort { len: data.len() })?;
    if magic != MAGIC {
        return Err(ParseError::BadMagic(magic));
    }
    let message = u32_at(data, 4).ok_or(ParseError::TooShort { len: data.len() })?;
    if message > NIM_SETVERSION {
        return Err(ParseError::UnknownMessage(message));
    }
    let first = u32_at(data, NID_OFFSETS[0]).unwrap_or(0);
    for off in NID_OFFSETS {
        let Some(cb) = u32_at(data, off) else {
            continue;
        };
        let candidates = classify_cb_size(cb);
        if candidates.is_empty() {
            continue;
        }
        let need = off + cb as usize;
        if need > data.len() {
            return Err(ParseError::Truncated {
                need,
                have: data.len(),
            });
        }
        let nids: Vec<Nid> = candidates
            .iter()
            .filter_map(|(layout, tier)| parse_nid(data, off, *layout, *tier, cb))
            .collect();
        let ambiguous = nids.len() > 1;
        let Some(nid) = pick(data, off, nids) else {
            return Err(ParseError::Truncated {
                need,
                have: data.len(),
            });
        };
        return Ok(Packet {
            message,
            nid_offset: off,
            nid,
            tail_len: data.len() - need,
            ambiguous,
        });
    }
    Err(ParseError::BadCbSize { first })
}

/// A reading is plausible when `uFlags` has only known bits and a 64-bit handle fits the 32 bits user handles have.
fn plausible(n: &Nid) -> bool {
    n.flags & !0xFF == 0 && (n.layout == Layout::X86 || matches!(n.hwnd as i64 >> 32, 0 | -1))
}

/// One reading, or the likelier of the two when `cbSize` is 952 (x86 V3 or x64 V2). Both layouts read the same bytes:
/// when both readings are plausible, an x64 sender left zero padding where an x86 sender has its `hWnd` (dword at +4),
/// and a zero `hWnd` is no window.
fn pick(data: &[u8], base: usize, mut nids: Vec<Nid>) -> Option<Nid> {
    if nids.len() <= 1 {
        return nids.pop();
    }
    let x64_first = nids.iter().position(|n| n.layout == Layout::X64)?;
    let x86_first = nids.iter().position(|n| n.layout == Layout::X86)?;
    let (p86, p64) = (plausible(&nids[x86_first]), plausible(&nids[x64_first]));
    let padding_zero = u32_at(data, base + 4) == Some(0);
    let x64 = match (p86, p64) {
        (true, false) => false,
        (false, true) => true,
        _ => padding_zero,
    };
    Some(nids.swap_remove(if x64 { x64_first } else { x86_first }))
}

/// Builders for payloads, used by the tests and by `--dry`. Not part of the parser.
pub mod synth {
    use super::*;

    #[derive(Clone, Debug)]
    pub struct Spec {
        pub layout: Layout,
        pub tier: Tier,
        pub message: u32,
        pub hwnd: isize,
        pub uid: u32,
        pub flags: u32,
        pub callback_msg: u32,
        pub hicon: isize,
        pub tip: String,
        pub state: u32,
        pub state_mask: u32,
        pub info: String,
        pub version_or_timeout: u32,
        pub info_title: String,
        pub info_flags: u32,
        pub guid: [u8; 16],
        pub balloon_icon: isize,
        /// Bytes appended after the nid.
        pub tail: usize,
        /// Bytes between the header and the nid (A3 offsets 8, 12, 16, 24 are `0, 4, 8, 16`).
        pub gap: usize,
    }

    impl Default for Spec {
        fn default() -> Self {
            Spec {
                layout: Layout::X64,
                tier: Tier::V4,
                message: NIM_ADD,
                hwnd: 0x0001_0432,
                uid: 7,
                flags: NIF_MESSAGE | NIF_ICON | NIF_TIP,
                callback_msg: 0x0400 + 1,
                hicon: 0x0003_0ABC,
                tip: "Example tray icon".to_owned(),
                state: 0,
                state_mask: 0,
                info: String::new(),
                version_or_timeout: 0,
                info_title: String::new(),
                info_flags: 0,
                guid: [0; 16],
                balloon_icon: 0,
                tail: 0,
                gap: 0,
            }
        }
    }

    fn put_u32(b: &mut [u8], off: usize, v: u32) {
        b[off..off + 4].copy_from_slice(&v.to_le_bytes());
    }

    fn put_handle(b: &mut [u8], off: usize, width: usize, v: isize) {
        if width == 4 {
            put_u32(b, off, v as i32 as u32);
        } else {
            b[off..off + 8].copy_from_slice(&(v as i64).to_le_bytes());
        }
    }

    fn put_str(b: &mut [u8], off: usize, chars: usize, s: &str) {
        // A string of exactly `chars` units has no terminator.
        for (i, u) in s.encode_utf16().take(chars).enumerate() {
            b[off + i * 2..off + i * 2 + 2].copy_from_slice(&u.to_le_bytes());
        }
    }

    /// The payload for `s`.
    pub fn build(s: &Spec) -> Vec<u8> {
        let o = offsets(s.layout);
        let cb = o.size(s.tier);
        let base = 8 + s.gap;
        let mut b = vec![0u8; base + cb + s.tail];
        put_u32(&mut b, 0, MAGIC);
        put_u32(&mut b, 4, s.message);
        put_u32(&mut b, base, cb as u32);
        put_handle(&mut b, base + o.hwnd, o.hw, s.hwnd);
        put_u32(&mut b, base + o.uid, s.uid);
        put_u32(&mut b, base + o.flags, s.flags);
        put_u32(&mut b, base + o.callback, s.callback_msg);
        put_handle(&mut b, base + o.hicon, o.hw, s.hicon);
        let tip_chars = if s.tier == Tier::V1 {
            TIP_CHARS_V1
        } else {
            TIP_CHARS
        };
        put_str(&mut b, base + o.tip, tip_chars, &s.tip);
        if s.tier >= Tier::V2 {
            put_u32(&mut b, base + o.state, s.state);
            put_u32(&mut b, base + o.state_mask, s.state_mask);
            put_str(&mut b, base + o.info, INFO_CHARS, &s.info);
            put_u32(&mut b, base + o.version, s.version_or_timeout);
            put_str(&mut b, base + o.info_title, INFO_TITLE_CHARS, &s.info_title);
            put_u32(&mut b, base + o.info_flags, s.info_flags);
        }
        if s.tier >= Tier::V3 {
            b[base + o.guid..base + o.guid + 16].copy_from_slice(&s.guid);
        }
        if s.tier >= Tier::V4 {
            put_handle(&mut b, base + o.balloon, o.hw, s.balloon_icon);
        }
        for (i, x) in b[base + cb..].iter_mut().enumerate() {
            *x = 0xA0u8.wrapping_add(i as u8);
        }
        b
    }

    /// Deterministic xorshift64*, for the mutation loops.
    pub struct Rng(pub u64);

    impl Rng {
        pub fn next_u64(&mut self) -> u64 {
            self.0 ^= self.0 >> 12;
            self.0 ^= self.0 << 25;
            self.0 ^= self.0 >> 27;
            self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
        }

        pub fn below(&mut self, n: usize) -> usize {
            (self.next_u64() % n.max(1) as u64) as usize
        }
    }

    /// One random damage: flip bytes, truncate, extend, zero a run, or overwrite a dword with an edge value.
    pub fn mutate(data: &mut Vec<u8>, rng: &mut Rng) {
        match rng.below(5) {
            0 => {
                for _ in 0..1 + rng.below(8) {
                    if !data.is_empty() {
                        let i = rng.below(data.len());
                        data[i] ^= 1 << rng.below(8);
                    }
                }
            }
            1 => data.truncate(rng.below(data.len() + 1)),
            2 => data.extend((0..rng.below(4096)).map(|_| rng.next_u64() as u8)),
            3 => {
                if !data.is_empty() {
                    let start = rng.below(data.len());
                    let end = (start + rng.below(64)).min(data.len());
                    data[start..end].fill(0);
                }
            }
            _ => {
                if data.len() >= 4 {
                    let i = rng.below(data.len() - 3);
                    let v = [
                        0u32,
                        1,
                        0x7FFF_FFFF,
                        0x8000_0000,
                        0xFFFF_FFFF,
                        152,
                        936,
                        976,
                    ][rng.below(8)];
                    data[i..i + 4].copy_from_slice(&v.to_le_bytes());
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::synth::{build, mutate, Rng, Spec};
    use super::*;

    const LAYOUTS: [Layout; 2] = [Layout::X86, Layout::X64];

    fn rich(layout: Layout, tier: Tier) -> Spec {
        Spec {
            layout,
            tier,
            message: NIM_MODIFY,
            hwnd: 0x0002_0F10,
            uid: 42,
            flags: NIF_MESSAGE | NIF_ICON | NIF_TIP | NIF_STATE | NIF_INFO | NIF_GUID,
            callback_msg: 0x0401,
            hicon: 0x0007_00A2,
            tip: "Tip \u{00e9}\u{4e2d}".to_owned(),
            state: 1,
            state_mask: 3,
            info: "balloon text".to_owned(),
            version_or_timeout: 4,
            info_title: "title".to_owned(),
            info_flags: 2,
            guid: [9; 16],
            balloon_icon: 0x0009_0001,
            ..Spec::default()
        }
    }

    #[test]
    fn known_sizes_match_shellapi() {
        // sizeof(NOTIFYICONDATAW): 956 (x86), 976 (x64); V1..V3 from the NOTIFYICONDATA_V*_SIZE macros.
        assert_eq!(
            [Tier::V1, Tier::V2, Tier::V3, Tier::V4].map(|t| cb_size_of(Layout::X86, t)),
            [152, 936, 952, 956]
        );
        assert_eq!(
            [Tier::V1, Tier::V2, Tier::V3, Tier::V4].map(|t| cb_size_of(Layout::X64, t)),
            [168, 952, 968, 976]
        );
        // One collision: x86 V3 and x64 V2 are both 952 bytes.
        let mut all: Vec<u32> = LAYOUTS
            .iter()
            .flat_map(|l| TIERS.iter().map(move |t| cb_size_of(*l, *t)))
            .collect();
        all.sort_unstable();
        all.dedup();
        assert_eq!(all.len(), 7);
        assert_eq!(
            classify_cb_size(952),
            vec![(Layout::X86, Tier::V3), (Layout::X64, Tier::V2)]
        );
        assert_eq!(classify_cb_size(976), vec![(Layout::X64, Tier::V4)]);
        assert!(classify_cb_size(953).is_empty());
    }

    #[test]
    fn size_952_is_settled_on_the_content() {
        // Both readings of the same bytes, whatever the handle values.
        for (hwnd, hicon, flags) in [
            (0x0002_0F10, 0x0007_00A2, 0x3F),
            (0x10, 0x20, NIF_MESSAGE),
            (0x1_0432, 0, NIF_TIP),
        ] {
            let x86 = Spec {
                layout: Layout::X86,
                tier: Tier::V3,
                hwnd,
                hicon,
                flags,
                ..Spec::default()
            };
            let p = parse(&build(&x86)).unwrap();
            assert!(p.ambiguous);
            assert_eq!(
                (p.nid.layout, p.nid.tier, p.nid.hwnd, p.nid.hicon),
                (Layout::X86, Tier::V3, hwnd, hicon)
            );
            let x64 = Spec {
                layout: Layout::X64,
                tier: Tier::V2,
                hwnd,
                hicon,
                flags,
                ..Spec::default()
            };
            let p = parse(&build(&x64)).unwrap();
            assert!(p.ambiguous);
            assert_eq!(
                (p.nid.layout, p.nid.tier, p.nid.hwnd, p.nid.hicon),
                (Layout::X64, Tier::V2, hwnd, hicon)
            );
        }
        // Other sizes are never ambiguous.
        assert!(!parse(&build(&Spec::default())).unwrap().ambiguous);
    }

    #[test]
    fn roundtrip_every_layout_and_tier() {
        for layout in LAYOUTS {
            for tier in TIERS {
                let s = rich(layout, tier);
                let p = parse(&build(&s)).unwrap_or_else(|e| panic!("{layout} {tier}: {e}"));
                assert_eq!(p.message, NIM_MODIFY);
                assert_eq!(p.nid_offset, 8);
                assert_eq!(p.tail_len, 0);
                let n = &p.nid;
                assert_eq!(
                    (n.layout, n.tier, n.cb_size),
                    (layout, tier, cb_size_of(layout, tier))
                );
                assert_eq!(
                    (n.hwnd, n.uid, n.flags, n.callback_msg, n.hicon),
                    (s.hwnd, 42, s.flags, 0x0401, s.hicon)
                );
                assert_eq!(n.tip, s.tip);
                if tier >= Tier::V2 {
                    assert_eq!(
                        (n.state, n.state_mask, n.version_or_timeout, n.info_flags),
                        (1, 3, 4, 2)
                    );
                    assert_eq!(
                        (n.info.as_str(), n.info_title.as_str()),
                        ("balloon text", "title")
                    );
                } else {
                    assert_eq!((n.state, n.version_or_timeout), (0, 0));
                    assert!(n.info.is_empty());
                }
                assert_eq!(n.guid, (tier >= Tier::V3).then_some([9u8; 16]));
                assert_eq!(
                    n.balloon_icon,
                    if tier >= Tier::V4 { 0x0009_0001 } else { 0 }
                );
            }
        }
    }

    #[test]
    fn every_message_code_parses_and_the_next_does_not() {
        for m in NIM_ADD..=NIM_SETVERSION {
            let s = Spec {
                message: m,
                ..Spec::default()
            };
            assert_eq!(parse(&build(&s)).unwrap().message, m);
        }
        let s = Spec {
            message: 5,
            ..Spec::default()
        };
        assert_eq!(parse(&build(&s)), Err(ParseError::UnknownMessage(5)));
    }

    #[test]
    fn x86_handles_are_sign_extended() {
        let s = Spec {
            layout: Layout::X86,
            hwnd: -16,
            hicon: -2,
            ..Spec::default()
        };
        let n = parse(&build(&s)).unwrap().nid;
        assert_eq!((n.hwnd, n.hicon), (-16, -2));
        // A 32-bit value with the top bit set, as raw bytes.
        let mut raw = build(&Spec {
            layout: Layout::X86,
            ..Spec::default()
        });
        raw[8 + 4..8 + 8].copy_from_slice(&0xFFFF_FFF0u32.to_le_bytes());
        assert_eq!(parse(&raw).unwrap().nid.hwnd, -16);
    }

    #[test]
    fn x64_handles_keep_all_64_bits() {
        let s = Spec {
            layout: Layout::X64,
            hwnd: 0x1234_5678_9ABC,
            ..Spec::default()
        };
        assert_eq!(parse(&build(&s)).unwrap().nid.hwnd, 0x1234_5678_9ABC);
    }

    #[test]
    fn every_prefix_of_a_valid_payload_is_rejected() {
        for layout in LAYOUTS {
            for tier in TIERS {
                let full = build(&rich(layout, tier));
                for len in 0..full.len() {
                    let r = parse(&full[..len]);
                    assert!(
                        r.is_err(),
                        "{layout} {tier}: prefix {len} of {} parsed",
                        full.len()
                    );
                    if len >= 12 {
                        assert_eq!(
                            r,
                            Err(ParseError::Truncated {
                                need: full.len(),
                                have: len
                            })
                        );
                    } else {
                        assert_eq!(r, Err(ParseError::TooShort { len }));
                    }
                }
                assert!(parse(&full).is_ok());
            }
        }
    }

    #[test]
    fn oversized_payload_keeps_the_tail_and_a_huge_one_is_refused() {
        for layout in LAYOUTS {
            let s = Spec {
                layout,
                tail: 100,
                ..Spec::default()
            };
            let p = parse(&build(&s)).unwrap();
            assert_eq!(p.tail_len, 100);
            assert_eq!(p.nid.cb_size, cb_size_of(layout, Tier::V4));
        }
        let big = vec![0u8; MAX_PAYLOAD + 1];
        assert_eq!(
            parse(&big),
            Err(ParseError::TooLarge {
                len: MAX_PAYLOAD + 1
            })
        );
        // The limit itself is looked at (and rejected for its content, not its size).
        assert_eq!(parse(&vec![0u8; MAX_PAYLOAD]), Err(ParseError::BadMagic(0)));
    }

    #[test]
    fn wrong_cb_size_is_refused_for_each_tier_and_layout() {
        for layout in LAYOUTS {
            for tier in TIERS {
                let good = cb_size_of(layout, tier);
                let full = build(&rich(layout, tier));
                for bad in [
                    0,
                    1,
                    4,
                    good - 1,
                    good + 1,
                    good + 4,
                    1000,
                    4096,
                    0x7FFF_FFFF,
                    0x8000_0000,
                    u32::MAX,
                ] {
                    if !classify_cb_size(bad).is_empty() {
                        continue; // another real size: tested below
                    }
                    let mut d = full.clone();
                    d[8..12].copy_from_slice(&bad.to_le_bytes());
                    assert_eq!(
                        parse(&d),
                        Err(ParseError::BadCbSize { first: bad }),
                        "{layout} {tier} cb {bad}"
                    );
                }
            }
        }
    }

    #[test]
    fn cb_size_of_another_real_size_never_reads_past_the_buffer() {
        // An x86 payload that claims an x64 size, an x64 payload that claims x86, a V1 payload that claims V4, and so on:
        // either `Truncated` or a parse of the bytes that are there; never a panic, never a field from beyond the slice.
        for from in LAYOUTS {
            for from_tier in TIERS {
                let full = build(&rich(from, from_tier));
                for to in LAYOUTS {
                    for to_tier in TIERS {
                        let mut d = full.clone();
                        d[8..12].copy_from_slice(&cb_size_of(to, to_tier).to_le_bytes());
                        match parse(&d) {
                            Ok(p) => assert!(p.nid_offset + p.nid.cb_size as usize <= d.len()),
                            Err(e) => assert!(matches!(e, ParseError::Truncated { .. }), "{e}"),
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn bad_magic_and_short_headers() {
        let mut d = build(&Spec::default());
        d[0] ^= 1;
        assert!(matches!(parse(&d), Err(ParseError::BadMagic(_))));
        assert_eq!(parse(&[]), Err(ParseError::TooShort { len: 0 }));
        assert_eq!(
            parse(&[0x23, 0x34, 0x75, 0x34]),
            Err(ParseError::TooShort { len: 4 })
        );
    }

    #[test]
    fn nid_offset_is_found_when_the_header_is_longer() {
        for (gap, off) in [(0usize, 8usize), (4, 12), (8, 16), (16, 24)] {
            let s = Spec {
                gap,
                ..Spec::default()
            };
            let p = parse(&build(&s)).unwrap();
            assert_eq!(p.nid_offset, off);
            assert_eq!(p.nid.uid, 7);
        }
        // A gap that is not a candidate is not found.
        let s = Spec {
            gap: 5,
            ..Spec::default()
        };
        assert!(parse(&build(&s)).is_err());
    }

    #[test]
    fn tip_without_terminator_and_invalid_utf16() {
        let long = "x".repeat(300);
        let p = parse(&build(&Spec {
            tip: long,
            ..Spec::default()
        }))
        .unwrap();
        assert_eq!(p.nid.tip.len(), 128);
        let p = parse(&build(&Spec {
            tier: Tier::V1,
            tip: "y".repeat(100),
            ..Spec::default()
        }))
        .unwrap();
        assert_eq!(p.nid.tip.len(), 64);
        // A lone surrogate becomes U+FFFD.
        let mut d = build(&Spec::default());
        let tip = 8 + X64.tip;
        d[tip..tip + 2].copy_from_slice(&0xD800u16.to_le_bytes());
        d[tip + 2..tip + 4].copy_from_slice(&0u16.to_le_bytes());
        assert_eq!(parse(&d).unwrap().nid.tip, "\u{FFFD}");
    }

    #[test]
    fn flag_names_text() {
        assert_eq!(flag_names(0), "-");
        assert_eq!(flag_names(NIF_ICON | NIF_TIP), "ICON|TIP");
        assert_eq!(flag_names(NIF_MESSAGE | 0x100), "MESSAGE|0x100");
    }

    #[test]
    fn mutation_fuzz_never_panics_and_ok_results_fit() {
        let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
        let seeds: Vec<Vec<u8>> = LAYOUTS
            .iter()
            .flat_map(|l| TIERS.iter().map(move |t| build(&rich(*l, *t))))
            .collect();
        let (mut ok, mut err) = (0u32, 0u32);
        for i in 0..40_000 {
            let mut d = seeds[i % seeds.len()].clone();
            for _ in 0..1 + rng.below(3) {
                mutate(&mut d, &mut rng);
            }
            match parse(&d) {
                Ok(p) => {
                    ok += 1;
                    assert!(p.nid_offset + p.nid.cb_size as usize + p.tail_len == d.len());
                    assert!(p.message <= NIM_SETVERSION && d.len() <= MAX_PAYLOAD);
                }
                Err(_) => err += 1,
            }
        }
        assert!(
            ok > 1000 && err > 1000,
            "ok {ok} err {err}: the mutations should reach both outcomes"
        );
    }

    #[test]
    fn random_bytes_never_panic() {
        let mut rng = Rng(12345);
        for _ in 0..20_000 {
            let n = rng.below(1200);
            let mut d: Vec<u8> = (0..n).map(|_| rng.next_u64() as u8).collect();
            if d.len() >= 8 && rng.below(2) == 0 {
                d[0..4].copy_from_slice(&MAGIC.to_le_bytes());
                d[4..8].copy_from_slice(&(rng.below(5) as u32).to_le_bytes());
            }
            let _ = parse(&d);
        }
    }
}
