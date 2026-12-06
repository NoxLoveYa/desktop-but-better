//! The icons the host held at its last write, for the next start (docs/shell-design.md 6.5).
//!
//! After a restart of the host, `TaskbarCreated` makes most apps add their icons again, but an app that does not answer it
//! never does, and its icon would be missing from our row although explorer still holds it. [`SavedSet`] is what the host
//! writes while it runs (`tray-icons.json`): for each icon the window, the process and its executable (to tell the same
//! program from another that got the handle), the callback and version, the tip and a small picture. At the next start the
//! host puts back the entries that still check out (`dbb-shell` `tray::host::restore`). Pure: no file, no handle here.
//!
//! The picture is kept at most [`MAX_PICTURE_SIDE`] pixels a side (larger ones are shrunk, nearest pixel) and written as
//! base64: the file stays small, and the app's next update replaces the picture anyway.

use super::order::parse_guid;
use super::payload::{
    synth::{build, Spec},
    NIF_GUID, NIM_MODIFY,
};
use super::policy::WM_USER;
use serde_json::{json, Map, Value};

/// Icons kept at most (the same bound as the order list).
pub const MAX_ICONS: usize = super::order::MAX_ENTRIES;
/// A picture is at most this many pixels a side.
pub const MAX_PICTURE_SIDE: u32 = 32;
/// A file larger than this is not read (a full list of 128 pictures is about 0.7 MB).
pub const MAX_FILE_BYTES: u64 = 8 << 20;
/// Format of the file, written as `"version"`. Reading ignores it for now.
const FILE_VERSION: u64 = 1;

/// A picture: straight-alpha RGBA, `w * h * 4` bytes, each side at most [`MAX_PICTURE_SIDE`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Picture {
    pub w: u32,
    pub h: u32,
    pub rgba: Vec<u8>,
}

impl Picture {
    /// `rgba` (`w * h * 4` bytes) as a picture that fits the bound: shrunk when it is larger. `None` for a size that does
    /// not match the bytes or is empty.
    pub fn fit(w: u32, h: u32, rgba: &[u8]) -> Option<Self> {
        let want = (w as usize).checked_mul(h as usize)?.checked_mul(4)?;
        if w == 0 || h == 0 || rgba.len() != want {
            return None;
        }
        let big = w.max(h);
        if big <= MAX_PICTURE_SIDE {
            return Some(Self {
                w,
                h,
                rgba: rgba.to_vec(),
            });
        }
        let scale = |n: u32| ((u64::from(n) * u64::from(MAX_PICTURE_SIDE)) / u64::from(big)).max(1);
        let (ow, oh) = (scale(w) as u32, scale(h) as u32);
        let mut out = Vec::with_capacity((ow * oh * 4) as usize);
        for y in 0..oh {
            for x in 0..ow {
                // The source pixel at the middle of the output pixel.
                let sx = ((u64::from(x) * 2 + 1) * u64::from(w) / (u64::from(ow) * 2)) as usize;
                let sy = ((u64::from(y) * 2 + 1) * u64::from(h) / (u64::from(oh) * 2)) as usize;
                let at = (sy * w as usize + sx) * 4;
                out.extend_from_slice(&rgba[at..at + 4]);
            }
        }
        Some(Self {
            w: ow,
            h: oh,
            rgba: out,
        })
    }

    /// A picture as the file has it: only one that is already within the bound and whose bytes match.
    fn from_entry(e: &Map<String, Value>) -> Option<Self> {
        let w = u32::try_from(e.get("w")?.as_u64()?).ok()?;
        let h = u32::try_from(e.get("h")?.as_u64()?).ok()?;
        if w.max(h) > MAX_PICTURE_SIDE {
            return None;
        }
        let rgba = b64_decode(e.get("rgba")?.as_str()?)?;
        // Within the bound, so `fit` keeps the size and only checks that the bytes match it.
        Self::fit(w, h, &rgba)
    }
}

/// One icon as it was held.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SavedIcon {
    pub hwnd: isize,
    pub uid: u32,
    /// The process of the window, and the path of its executable (as the system gave it).
    pub pid: u32,
    pub exe: String,
    pub guid: Option<[u8; 16]>,
    pub callback_msg: u32,
    /// The callback encoding: 0, 3 or 4.
    pub version: u32,
    pub state: u32,
    /// The app asked for the standard tooltip (`NIF_SHOWTIP`).
    pub show_tip: bool,
    pub tip: String,
    pub picture: Option<Picture>,
}

impl SavedIcon {
    fn to_value(&self) -> Value {
        let mut m = Map::new();
        m.insert("hwnd".into(), json!(self.hwnd as i64));
        m.insert("uid".into(), json!(self.uid));
        m.insert("pid".into(), json!(self.pid));
        m.insert("exe".into(), json!(self.exe));
        if let Some(g) = self.guid {
            let hex: String = g.iter().map(|b| format!("{b:02x}")).collect();
            m.insert("guid".into(), json!(hex));
        }
        m.insert("callback".into(), json!(self.callback_msg));
        m.insert("ver".into(), json!(self.version));
        m.insert("state".into(), json!(self.state));
        m.insert("show_tip".into(), json!(self.show_tip));
        m.insert("tip".into(), json!(self.tip));
        if let Some(p) = &self.picture {
            m.insert("w".into(), json!(p.w));
            m.insert("h".into(), json!(p.h));
            m.insert("rgba".into(), json!(b64_encode(&p.rgba)));
        }
        Value::Object(m)
    }

    /// An entry of the file; `None` for one that cannot be put back (no window, no process, no executable, or no callback
    /// message: a callback below `WM_USER` is a system message, never an app's own). A version other than 0, 3 or 4 is 0.
    fn from_entry(e: &Map<String, Value>) -> Option<Self> {
        let u32_of = |k: &str| e.get(k)?.as_u64().and_then(|v| u32::try_from(v).ok());
        let hwnd = isize::try_from(e.get("hwnd")?.as_i64()?).ok()?;
        let (pid, callback_msg) = (u32_of("pid")?, u32_of("callback")?);
        let exe = e.get("exe")?.as_str()?.to_owned();
        if hwnd == 0 || pid == 0 || callback_msg < WM_USER || exe.is_empty() {
            return None;
        }
        let version = u32_of("ver").filter(|v| matches!(v, 3 | 4)).unwrap_or(0);
        let guid = match e.get("guid") {
            None => None,
            Some(g) => Some(parse_guid(g.as_str()?)?),
        };
        Some(Self {
            hwnd,
            uid: u32_of("uid")?,
            pid,
            exe,
            guid,
            callback_msg,
            version,
            state: u32_of("state").unwrap_or(0),
            show_tip: e.get("show_tip").and_then(Value::as_bool).unwrap_or(false),
            tip: e
                .get("tip")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned(),
            picture: Picture::from_entry(e),
        })
    }
}

/// The icons of the last write, in the order the table listed them.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SavedSet {
    pub icons: Vec<SavedIcon>,
}

impl SavedSet {
    /// The file's text: `{"version": 1, "icons": [{"hwnd": .., "uid": .., "pid": .., "exe": .., ..}, ..]}`, at most
    /// [`MAX_ICONS`] icons.
    pub fn to_json(&self) -> String {
        let icons: Vec<Value> = self
            .icons
            .iter()
            .take(MAX_ICONS)
            .map(SavedIcon::to_value)
            .collect();
        let mut text =
            serde_json::to_string_pretty(&json!({ "version": FILE_VERSION, "icons": icons }))
                .unwrap_or_default();
        text.push('\n');
        text
    }

    /// Reads the file's text. Not a JSON object with an `icons` array (or a text past [`MAX_FILE_BYTES`]) is an `Err`; an entry
    /// that cannot be put back is skipped, a picture that does not fit is left out, and the list stops at [`MAX_ICONS`].
    pub fn from_json(text: &str) -> Result<Self, String> {
        if text.len() as u64 > MAX_FILE_BYTES {
            return Err(format!("{} bytes: too large", text.len()));
        }
        let root: Value = serde_json::from_str(text).map_err(|e| e.to_string())?;
        let icons = root
            .get("icons")
            .and_then(Value::as_array)
            .ok_or("expected an object with an \"icons\" array")?;
        Ok(Self {
            icons: icons
                .iter()
                .filter_map(Value::as_object)
                .filter_map(SavedIcon::from_entry)
                .take(MAX_ICONS)
                .collect(),
        })
    }
}

/// The `Shell_NotifyIcon` call (`NIM_MODIFY`, the wire layout of this process) that asks explorer whether it holds the icon
/// `(hwnd, uid)`, or `guid` when it has one, without changing anything: `uFlags` names the members that carry data
/// ([`NOTIFYICONDATA`]), and the call carries none, so explorer has nothing to apply. A GUID icon is named by its GUID,
/// which needs `NIF_GUID` (it only says the member is valid). Explorer's reply is `TRUE` for an icon it holds and `FALSE`
/// for one it does not (observed, as for an adopted update: not documented).
///
/// [`NOTIFYICONDATA`]: https://learn.microsoft.com/en-us/windows/win32/api/shellapi/ns-shellapi-notifyicondataw
pub fn probe_payload(hwnd: isize, uid: u32, guid: Option<[u8; 16]>) -> Vec<u8> {
    let guid = guid.filter(|g| *g != [0; 16]);
    build(&Spec {
        message: NIM_MODIFY,
        hwnd,
        uid,
        flags: if guid.is_some() { NIF_GUID } else { 0 },
        callback_msg: 0,
        hicon: 0,
        tip: String::new(),
        guid: guid.unwrap_or([0; 16]),
        ..Spec::default()
    })
}

const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

fn b64_encode(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for c in bytes.chunks(3) {
        let n = (u32::from(c[0]) << 16)
            | (u32::from(c.get(1).copied().unwrap_or(0)) << 8)
            | u32::from(c.get(2).copied().unwrap_or(0));
        out.push(B64[(n >> 18) as usize & 63] as char);
        out.push(B64[(n >> 12) as usize & 63] as char);
        out.push(if c.len() > 1 {
            B64[(n >> 6) as usize & 63] as char
        } else {
            '='
        });
        out.push(if c.len() > 2 {
            B64[n as usize & 63] as char
        } else {
            '='
        });
    }
    out
}

fn b64_value(c: u8) -> Option<u32> {
    match c {
        b'A'..=b'Z' => Some(c - b'A'),
        b'a'..=b'z' => Some(c - b'a' + 26),
        b'0'..=b'9' => Some(c - b'0' + 52),
        b'+' => Some(62),
        b'/' => Some(63),
        _ => None,
    }
    .map(u32::from)
}

fn b64_decode(text: &str) -> Option<Vec<u8>> {
    let s = text.as_bytes();
    if !s.len().is_multiple_of(4) {
        return None;
    }
    let quads = s.len() / 4;
    let mut out = Vec::with_capacity(quads * 3);
    for (i, q) in s.chunks(4).enumerate() {
        let pad = q.iter().rev().take_while(|c| **c == b'=').count();
        if pad > 2 || (pad > 0 && i + 1 != quads) {
            return None;
        }
        let mut n = 0u32;
        for c in &q[..4 - pad] {
            n = (n << 6) | b64_value(*c)?;
        }
        n <<= 6 * pad as u32;
        out.push((n >> 16) as u8);
        if pad < 2 {
            out.push((n >> 8) as u8);
        }
        if pad < 1 {
            out.push(n as u8);
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests;
