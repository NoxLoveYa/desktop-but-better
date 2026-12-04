//! The self-tests: `--snapshot` (backdrop purity, hit points, the click check, the Escape probe) and
//! `--drop-test` (30 simulated drops with a frame watcher).

pub(super) mod click;
mod drop_analysis;
pub(super) mod drop_test;
pub(super) mod snapshot;
mod snapshot_checks;
mod snapshot_files;
