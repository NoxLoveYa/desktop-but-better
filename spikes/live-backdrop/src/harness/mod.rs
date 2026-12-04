//! The harness: the glass window, the winit application that drives it, the geometry of the bar
//! and its probes, and the small Win32 and CPU-time helpers the tests need.

pub mod app;
pub mod cpu;
pub mod glass;
pub mod input_window;
pub mod layout;
pub mod os;
pub mod registry;
pub mod shared;