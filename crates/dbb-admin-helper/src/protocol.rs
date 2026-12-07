//! The wire format between dbb-shell and the helper (docs/window-switching.md 2.8). Pure: no Windows API, so every rule
//! is tested on any OS.
//!
//! One request or reply is one pipe message with a fixed layout. A request is 28 bytes: the magic `DBBA`, the protocol
//! version (u32), the operation (u8), the flags (u8), two reserved bytes (zero), the window handle (i64), and the foreground
//! window dbb-shell judged the join flags against (i64, only on an activation, else zero). The helper knows three
//! commands, [`Command::Activate`], [`Command::Minimize`] and [`Command::Restore`], each on one window handle, plus the
//! handshake [`Request::Hello`] that only asks for its version. Anything else, wrong length, a wrong magic, an unknown
//! operation or flag, a reserved byte that is not zero, a handle that is not one, is [`DecodeError`]: the helper never
//! guesses.
//!
//! Version 2 added the foreground window (`front`): the fullscreen rules are dbb-shell's, decided on the window that was in
//! front then, so the helper joins a thread only while that window still is in front.

/// The protocol version. A client and a helper that disagree do not talk (dbb-shell falls back to its own path and the
/// settings window says "out of date").
pub const VERSION: u32 = 2;

/// Length of a request message.
pub const REQUEST_LEN: usize = 28;

/// Longest detail text of a reply, in bytes.
pub const MAX_DETAIL: usize = 200;

const REQUEST_MAGIC: [u8; 4] = *b"DBBA";
const REPLY_MAGIC: [u8; 4] = *b"DBBR";

const OP_HELLO: u8 = 0;
const OP_ACTIVATE: u8 = 1;
const OP_MINIMIZE: u8 = 2;
const OP_RESTORE: u8 = 3;

/// What an activation may borrow, decided by dbb-shell (it knows the fullscreen rules of docs/window-switching.md 2.5
/// step 4): the thread of the foreground window, the thread of the target. A fullscreen app's thread is never joined. The
/// decision holds only while the foreground window is still the one it was made on (`front` of [`Command::Activate`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Flags {
    pub join_front: bool,
    pub join_target: bool,
}

const FLAG_JOIN_FRONT: u8 = 1;
const FLAG_JOIN_TARGET: u8 = 2;

impl Flags {
    fn to_byte(self) -> u8 {
        u8::from(self.join_front) * FLAG_JOIN_FRONT + u8::from(self.join_target) * FLAG_JOIN_TARGET
    }

    fn from_byte(b: u8) -> Option<Self> {
        (b & !(FLAG_JOIN_FRONT | FLAG_JOIN_TARGET) == 0).then_some(Self {
            join_front: b & FLAG_JOIN_FRONT != 0,
            join_target: b & FLAG_JOIN_TARGET != 0,
        })
    }
}

/// The three things the helper does. `hwnd` is a window handle as a number.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Command {
    /// Bring the window to the foreground (the plain call, then the attaches `flags` allow, each only while the foreground
    /// window still is `front`; `front` is zero when there was none, and always zero when `flags` allow nothing).
    Activate { hwnd: i64, flags: Flags, front: i64 },
    /// Minimise the window (asynchronously).
    Minimize { hwnd: i64 },
    /// Restore the window when it is minimised (asynchronously; never un-maximises a window that is not minimised).
    Restore { hwnd: i64 },
}

impl Command {
    pub fn hwnd(&self) -> i64 {
        match *self {
            Command::Activate { hwnd, .. }
            | Command::Minimize { hwnd }
            | Command::Restore { hwnd } => hwnd,
        }
    }

    /// The name of the command for a log line.
    pub fn name(&self) -> &'static str {
        match self {
            Command::Activate { .. } => "activate",
            Command::Minimize { .. } => "minimize",
            Command::Restore { .. } => "restore",
        }
    }
}

/// What a client may send.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Request {
    /// The handshake: answered with the helper's version, does nothing else.
    Hello,
    Command(Command),
}

/// Why a message is not a request.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DecodeError {
    /// Not [`REQUEST_LEN`] bytes.
    Length(usize),
    Magic,
    /// A well-formed header of another protocol version (the version found).
    Version(u32),
    Operation(u8),
    /// A flag bit that is not defined, or a flag on a request that takes none.
    Flags(u8),
    /// A reserved byte that is not zero.
    Reserved,
    /// Not a window handle: zero where one is needed, nonzero where none is, or out of the 32 significant bits a handle
    /// has on 64-bit Windows.
    Handle(i64),
}

impl std::fmt::Display for DecodeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            DecodeError::Length(n) => write!(f, "a request of {n} bytes (expected {REQUEST_LEN})"),
            DecodeError::Magic => f.write_str("not a request (wrong magic)"),
            DecodeError::Version(v) => {
                write!(f, "protocol version {v} (this one speaks {VERSION})")
            }
            DecodeError::Operation(op) => write!(f, "unknown operation {op}"),
            DecodeError::Flags(b) => write!(f, "undefined flags {b:#04x}"),
            DecodeError::Reserved => f.write_str("reserved bytes are not zero"),
            DecodeError::Handle(h) => write!(f, "{h:#x} is not a window handle here"),
        }
    }
}

/// A window handle is 32 bits significant, even on 64-bit Windows: anything that does not survive the round trip through
/// `i32` is not one.
fn valid_handle(h: i64) -> bool {
    h != 0 && i64::from(h as i32) == h
}

fn encode_op(op: u8, flags: u8, hwnd: i64, front: i64) -> [u8; REQUEST_LEN] {
    let mut m = [0u8; REQUEST_LEN];
    m[0..4].copy_from_slice(&REQUEST_MAGIC);
    m[4..8].copy_from_slice(&VERSION.to_le_bytes());
    m[8] = op;
    m[9] = flags;
    m[12..20].copy_from_slice(&hwnd.to_le_bytes());
    m[20..28].copy_from_slice(&front.to_le_bytes());
    m
}

/// The message for `r`.
pub fn encode_request(r: &Request) -> [u8; REQUEST_LEN] {
    match *r {
        Request::Hello => encode_op(OP_HELLO, 0, 0, 0),
        Request::Command(Command::Activate { hwnd, flags, front }) => {
            encode_op(OP_ACTIVATE, flags.to_byte(), hwnd, front)
        }
        Request::Command(Command::Minimize { hwnd }) => encode_op(OP_MINIMIZE, 0, hwnd, 0),
        Request::Command(Command::Restore { hwnd }) => encode_op(OP_RESTORE, 0, hwnd, 0),
    }
}

fn le_i64(bytes: &[u8]) -> i64 {
    let mut h = [0u8; 8];
    h.copy_from_slice(bytes);
    i64::from_le_bytes(h)
}

/// The activation in `m` (`hwnd`, `flags` and `front` already read): a foreground window is a handle or zero, and a join of
/// the front thread names it.
fn decode_activate(hwnd: i64, flags: u8, front: i64) -> Result<Command, DecodeError> {
    let flags = Flags::from_byte(flags).ok_or(DecodeError::Flags(flags))?;
    if !valid_handle(hwnd) {
        return Err(DecodeError::Handle(hwnd));
    }
    if front != 0 && !valid_handle(front) {
        return Err(DecodeError::Handle(front));
    }
    if flags.join_front && front == 0 {
        return Err(DecodeError::Flags(flags.to_byte()));
    }
    Ok(Command::Activate { hwnd, flags, front })
}

/// The request in `m`, or why it is none. The version is checked after the magic and before the length, so a client of
/// another version (its request has another length) always gets [`DecodeError::Version`] and can say "out of date".
pub fn decode_request(m: &[u8]) -> Result<Request, DecodeError> {
    if m.len() < 8 {
        return Err(DecodeError::Length(m.len()));
    }
    if m[0..4] != REQUEST_MAGIC {
        return Err(DecodeError::Magic);
    }
    let version = u32::from_le_bytes([m[4], m[5], m[6], m[7]]);
    if version != VERSION {
        return Err(DecodeError::Version(version));
    }
    if m.len() != REQUEST_LEN {
        return Err(DecodeError::Length(m.len()));
    }
    if m[10] != 0 || m[11] != 0 {
        return Err(DecodeError::Reserved);
    }
    let (hwnd, front) = (le_i64(&m[12..20]), le_i64(&m[20..28]));
    let (op, flags) = (m[8], m[9]);
    if op == OP_HELLO {
        return match (flags, hwnd, front) {
            (0, 0, 0) => Ok(Request::Hello),
            (0, 0, f) => Err(DecodeError::Handle(f)),
            (0, h, _) => Err(DecodeError::Handle(h)),
            (f, ..) => Err(DecodeError::Flags(f)),
        };
    }
    if op == OP_ACTIVATE {
        return decode_activate(hwnd, flags, front).map(Request::Command);
    }
    let command = match op {
        OP_MINIMIZE | OP_RESTORE if flags != 0 => return Err(DecodeError::Flags(flags)),
        OP_MINIMIZE | OP_RESTORE if front != 0 => return Err(DecodeError::Handle(front)),
        OP_MINIMIZE => Command::Minimize { hwnd },
        OP_RESTORE => Command::Restore { hwnd },
        other => return Err(DecodeError::Operation(other)),
    };
    if !valid_handle(hwnd) {
        return Err(DecodeError::Handle(hwnd));
    }
    Ok(Request::Command(command))
}

/// How a request ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    /// Done (the window is in front, or the minimise or restore was queued).
    Ok,
    /// Windows refused: the window did not come to the front.
    Refused,
    /// The handle is not a visible top-level window (gone, hidden, a child window).
    NotUsable,
    /// The message was not a request (see the detail).
    Malformed,
    /// The helper speaks another protocol version (`Reply::version` is its own).
    Version,
    /// The connecting program is not the one registered at setup (see the detail); sent once, then the pipe closes.
    Rejected,
}

impl Status {
    fn to_byte(self) -> u8 {
        match self {
            Status::Ok => 0,
            Status::Refused => 1,
            Status::NotUsable => 2,
            Status::Malformed => 3,
            Status::Version => 4,
            Status::Rejected => 5,
        }
    }

    fn from_byte(b: u8) -> Option<Self> {
        Some(match b {
            0 => Status::Ok,
            1 => Status::Refused,
            2 => Status::NotUsable,
            3 => Status::Malformed,
            4 => Status::Version,
            5 => Status::Rejected,
            _ => return None,
        })
    }
}

/// The answer to one request.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Reply {
    pub status: Status,
    /// The helper's protocol version.
    pub version: u32,
    /// A short text for the client's log (the steps taken, the reason); at most [`MAX_DETAIL`] bytes.
    pub detail: String,
}

impl Reply {
    pub fn new(status: Status, detail: impl Into<String>) -> Self {
        Reply {
            status,
            version: VERSION,
            detail: detail.into(),
        }
    }
}

/// `s` cut to at most `max` bytes on a character boundary.
fn clip(s: &str, max: usize) -> &str {
    let mut end = s.len().min(max);
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    &s[..end]
}

/// The message for `r`; a longer detail is cut to [`MAX_DETAIL`] bytes.
pub fn encode_reply(r: &Reply) -> Vec<u8> {
    let detail = clip(&r.detail, MAX_DETAIL);
    let mut m = Vec::with_capacity(10 + detail.len());
    m.extend_from_slice(&REPLY_MAGIC);
    m.extend_from_slice(&r.version.to_le_bytes());
    m.push(r.status.to_byte());
    m.push(detail.len() as u8);
    m.extend_from_slice(detail.as_bytes());
    m
}

/// The reply in `m`, `None` for anything that is not exactly one.
pub fn decode_reply(m: &[u8]) -> Option<Reply> {
    if m.len() < 10 || m[0..4] != REPLY_MAGIC {
        return None;
    }
    let version = u32::from_le_bytes([m[4], m[5], m[6], m[7]]);
    let status = Status::from_byte(m[8])?;
    let len = usize::from(m[9]);
    if len > MAX_DETAIL || m.len() != 10 + len {
        return None;
    }
    let detail = std::str::from_utf8(&m[10..]).ok()?.to_string();
    Some(Reply {
        status,
        version,
        detail,
    })
}

#[cfg(test)]
mod tests;
