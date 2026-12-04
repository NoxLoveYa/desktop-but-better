//! The error type of [`comp`](super): which call failed, and why.

use std::fmt;

/// A composition call failed.
#[derive(Debug)]
pub enum CompError {
    /// A Windows API or WinRT call failed; `what` names it.
    Windows {
        /// The call, as `"Compositor::new"` or `"CreateTargetForHwnd(topmost)"`.
        what: &'static str,
        /// The error the system returned.
        source: windows::core::Error,
    },
    /// The wgpu side of a visual surface could not be made: no adapter, a missing format or alpha
    /// mode, a refused surface.
    Surface(String),
}

impl CompError {
    /// `map_err` adapter: `call().map_err(CompError::at("call"))`.
    pub(crate) fn at(what: &'static str) -> impl FnOnce(windows::core::Error) -> Self {
        move |source| Self::Windows { what, source }
    }
}

impl fmt::Display for CompError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Windows { what, source } => write!(f, "{what}: {source}"),
            Self::Surface(why) => write!(f, "visual surface: {why}"),
        }
    }
}

impl std::error::Error for CompError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Windows { source, .. } => Some(source),
            Self::Surface(_) => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn display_names_the_call() {
        let e = CompError::Windows {
            what: "Compositor::new",
            source: windows::core::Error::from(windows::Win32::Foundation::E_FAIL),
        };
        assert!(e.to_string().starts_with("Compositor::new: "));
        assert!(std::error::Error::source(&e).is_some());
        let s = CompError::Surface("no adapter".into());
        assert_eq!(s.to_string(), "visual surface: no adapter");
    }
}
