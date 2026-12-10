//! An object made on first use instead of at the start: the `IPolicyConfig` of a worker. Creating it loads a class and
//! its DLLs, and a bar nobody switches a device on would pay that for nothing. Until the first switch the popover is
//! offered switching (`State::can_switch`); a switch that finds Windows has no such interface fails as any switch can,
//! and switching goes off.

/// The object and what is known of it.
#[derive(Debug)]
pub(super) enum Lazy<T> {
    /// The kill switch is off.
    Off,
    /// On, and not made yet.
    Unmade,
    Ready(T),
    /// On, and Windows has none.
    Missing,
}

impl<T> Lazy<T> {
    /// `on`: the kill switch (`top_bar.volume_switch`).
    pub(super) fn new(on: bool) -> Self {
        if on {
            Self::Unmade
        } else {
            Self::Off
        }
    }

    /// Switching is on offer: the object is there, or it has not been looked for yet.
    pub(super) fn offered(&self) -> bool {
        matches!(self, Self::Unmade | Self::Ready(_))
    }

    /// The kill switch changed. `true` when it came on again after being off or after the object was found missing: the
    /// caller forgets earlier failures, as a fresh start does.
    pub(super) fn set(&mut self, on: bool) -> bool {
        if !on {
            *self = Self::Off;
            return false;
        }
        if matches!(self, Self::Off | Self::Missing) {
            *self = Self::Unmade;
            return true;
        }
        false
    }

    /// The object, made by `make` now when it was not made yet. `None`: the kill switch is off, or Windows has none.
    pub(super) fn get(&mut self, make: impl FnOnce() -> Option<T>) -> Option<&T> {
        if matches!(self, Self::Unmade) {
            *self = make().map_or(Self::Missing, Self::Ready);
        }
        match self {
            Self::Ready(t) => Some(t),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests;
