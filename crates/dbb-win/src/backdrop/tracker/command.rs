//! The commands the source posts to the tracker's thread.
/// Commands posted to the tracker's thread.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Command {
    /// The z-order may have changed (the glass was raised): rebuild the list.
    Rebuild = 1,
    /// The region in [`TrackerShared::region`] changed. Acknowledged.
    Region = 2,
    /// Option B: drop every thumbnail and ignore window events until [`Resume`](Self::Resume).
    /// Acknowledged.
    Pause = 3,
    /// Leave option B: register the thumbnails again. Acknowledged.
    Resume = 4,
    /// The animation clock ticked.
    Tick = 5,
}

impl Command {
    /// The value posted with `WinEventWatcher::post`.
    pub fn code(self) -> usize {
        self as usize
    }

    pub(super) fn from_code(code: usize) -> Option<Self> {
        Some(match code {
            1 => Self::Rebuild,
            2 => Self::Region,
            3 => Self::Pause,
            4 => Self::Resume,
            5 => Self::Tick,
            _ => return None,
        })
    }
}

#[cfg(test)]
mod tests;
