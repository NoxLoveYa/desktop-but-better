//! The backdrop sources the harness can run (`--source`).
//!
//! The trait they implement, [`BackdropSource`], and the live one, [`ThumbnailMirror`], are in
//! `dbb_win::backdrop`: this module adds the two LB0 controls (`snapshot`: not live, must fail the
//! latency test; `monitor`: live but sees our own glass, must fail the purity test) and the frame
//! tap the tests listen to ([`tap`]). The LB1 host-backdrop mirror (a negative result) is not
//! built here any more; its measurements are in the README and its code in the git history.

pub mod leaky;
pub mod mirror;
pub mod snapshot;
pub mod tap;

use std::{str::FromStr, sync::Arc};

use dbb_win::backdrop::{BackdropSource, Region};

use mirror::{MirrorHandles, MirrorSource};

/// A CPU copy of a delivered frame (what the tests keep).
#[derive(Clone, Debug)]
pub struct CpuFrame {
    pub region: Region,
    pub bgra: Vec<u8>,
}

/// The `--source` values.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SourceKind {
    /// One clean grab at start (LB0). Not live: must fail the latency test.
    Snapshot,
    /// A live monitor capture that contains our own glass (LB0 control). Must fail purity.
    Monitor,
    /// LB2: the DWM-thumbnail mirror of the library.
    MirrorThumbs,
    /// LB3.
    PerWindow,
}

impl FromStr for SourceKind {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, String> {
        match s {
            "snapshot" => Ok(Self::Snapshot),
            "monitor" => Ok(Self::Monitor),
            "mirror-thumbs" => Ok(Self::MirrorThumbs),
            "per-window" => Ok(Self::PerWindow),
            "mirror-backdrop" => Err("the LB1 host-backdrop mirror was removed (a negative result, see the README)".into()),
            _ => Err(format!(
                "--source wants snapshot, monitor, mirror-thumbs or per-window, not {s}"
            )),
        }
    }
}

/// A source and what the tests read from the mirror (empty unless the source is one).
pub struct Created {
    pub source: Box<dyn BackdropSource>,
    pub mirror: Arc<MirrorHandles>,
}

/// The one place a new source is added.
pub fn create(kind: SourceKind) -> Result<Created, String> {
    let mirror = Arc::new(MirrorHandles::default());
    let source: Box<dyn BackdropSource> = match kind {
        SourceKind::Snapshot => Box::new(snapshot::SnapshotSource::new()),
        SourceKind::Monitor => Box::new(leaky::LeakyMonitorSource::new()),
        SourceKind::MirrorThumbs => Box::new(MirrorSource::new(mirror.clone())),
        SourceKind::PerWindow => return Err("per-window is package LB3, not built yet".into()),
    };
    Ok(Created { source, mirror })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn options_parse_and_reject() {
        assert_eq!("snapshot".parse::<SourceKind>(), Ok(SourceKind::Snapshot));
        assert_eq!("monitor".parse::<SourceKind>(), Ok(SourceKind::Monitor));
        assert_eq!("mirror-thumbs".parse::<SourceKind>(), Ok(SourceKind::MirrorThumbs));
        assert!("nope".parse::<SourceKind>().is_err());
        let removed = "mirror-backdrop".parse::<SourceKind>().unwrap_err();
        assert!(removed.contains("LB1"), "{removed}");
    }

    #[test]
    fn unbuilt_sources_say_which_package_builds_them() {
        let err = create(SourceKind::PerWindow).err().expect("not built yet");
        assert!(err.contains("LB3"), "{err}");
        assert!(create(SourceKind::MirrorThumbs).is_ok());
    }
}
