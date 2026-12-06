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

pub mod synth;

#[cfg(test)]
mod tests;
