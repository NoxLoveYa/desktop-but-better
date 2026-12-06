//! Builders for payloads, used by the tests and by `--dry`. Not part of the parser.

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
