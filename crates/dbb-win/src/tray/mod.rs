//! The notification area, host side, without a window (docs/shell-design.md 6.5, option T1): what a `Shell_NotifyIcon`
//! call looks like on the wire, what it means for the icons we keep, and what we send back to an app.
//!
//! * [`payload`]: the `WM_COPYDATA` payload of `Shell_NotifyIcon`, parsed from bytes (untrusted, any process may send it).
//! * [`table`]: the icons, keyed by `(hWnd, uID)` or GUID; the documented `uCallbackMessage` encoding; which events a
//!   click sends.
//! * [`order`]: the remembered order of the icons across restarts (identity, rank, bounded list, its file text).
//! * [`saved`]: the icons held at the last write, for the next start (the ones that never add their icon again), and the
//!   probe that asks explorer whether it still holds one.
//! * [`rect`]: `Shell_NotifyIconGetRect` (`dwData` 3): its request and the reply shell32 expects.
//! * [`policy`]: which messages sent to our `Shell_TrayWnd` are handed on to explorer's.
//! * [`trace`]: the text of a call for the log and the rate limit that keeps a chatty app out of it.
//!
//! Everything here is pure (no OS call); the window, the forwarding and the icon pictures are `dbb-shell`'s `tray`
//! module (and the S3 spike `spikes/tray-host`, which shares this code).

pub mod order;
pub mod payload;
pub mod policy;
pub mod rect;
pub mod saved;
pub mod table;
pub mod trace;
