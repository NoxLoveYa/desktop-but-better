//! The opt-in elevated helper (docs/window-switching.md 2.8): a tiny process that brings windows of administrator programs
//! to the front (restoring a minimised one) and minimises them, because Windows' User Interface Privilege Isolation stops
//! dbb-shell (medium integrity) from doing it.
//!
//! This library is what dbb-shell, dbb-settings and the helper's own program share:
//!
//! - [`protocol`], [`policy`], [`registration`], [`names`], [`cli`], [`state`], [`trust`]: pure rules (the wire format and
//!   its strict decoding, who may connect, what setup registered, the names, the command line, who may write the install
//!   folder, the status the settings window shows), tested on any OS;
//! - `fsid` (file identity), `server` (the helper's side of the pipe), `client` (dbb-shell's side), `setup` (install,
//!   remove, status, the UAC request), on the Windows API.
//!
//! The helper takes two commands, each on one window handle: activate (the ladder of `dbb-activate`, which restores a
//! minimised window first) and minimise. It starts nothing and reads no path from a client.

pub mod cli;
pub mod names;
pub mod policy;
pub mod protocol;
pub mod registration;
pub mod state;
pub mod trust;

#[cfg(windows)]
pub mod client;
#[cfg(windows)]
pub mod fsid;
#[cfg(windows)]
mod pipe;
#[cfg(windows)]
pub mod server;
#[cfg(windows)]
pub mod setup;
#[cfg(windows)]
pub mod winproc;
