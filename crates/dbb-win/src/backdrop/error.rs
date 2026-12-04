//! The one error type of the backdrop module.

use std::fmt;

/// Why a backdrop source, a capture session or the GPU path could not be made or started.
#[derive(Debug)]
pub enum BackdropError {
    /// A Win32, COM or WinRT call failed. `what` names the call.
    Win32 {
        /// The call that failed.
        what: &'static str,
        /// The error it returned.
        source: windows::core::Error,
    },
    /// The system or the GPU does not offer something the source needs.
    Unsupported(&'static str),
    /// A call succeeded but gave no object.
    Missing(&'static str),
    /// The call needs a source that has been started.
    NotStarted,
    /// A helper thread could not be started.
    Thread(std::io::Error),
}

/// `Result` with [`BackdropError`].
pub type Result<T> = std::result::Result<T, BackdropError>;

impl fmt::Display for BackdropError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Win32 { what, source } => write!(f, "{what}: {source}"),
            Self::Unsupported(what) => write!(f, "not supported: {what}"),
            Self::Missing(what) => write!(f, "{what}"),
            Self::NotStarted => f.write_str("the backdrop source is not started"),
            Self::Thread(e) => write!(f, "could not start a thread: {e}"),
        }
    }
}

impl std::error::Error for BackdropError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Win32 { source, .. } => Some(source),
            Self::Thread(e) => Some(e),
            _ => None,
        }
    }
}

/// An error mapper for `.map_err(win32("CreateFence"))`.
pub(crate) fn win32(what: &'static str) -> impl FnOnce(windows::core::Error) -> BackdropError {
    move |source| BackdropError::Win32 { what, source }
}
