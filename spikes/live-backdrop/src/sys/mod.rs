//! Windows plumbing shared by the harness and the sources: Win32 helpers, the display
//! affinity registry, process / thread CPU time, and Windows.Graphics.Capture sessions.

pub mod affinity;
pub mod capture;
pub mod cpu;
pub mod win;
