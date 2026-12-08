//! The settings window of desktop-but-better (docs/visual-design.md 5): the pure parts plus, on Windows, the window.
//!
//! The pure parts are the pages, the row table that ties every control to a key of `settings.json`, the working copy
//! with its queue of edits, the pinned-apps list operations and the model of the Presets page. No window, no GPU, no
//! `windows` crate: they are tested on any OS. The window (winit, egui, wgpu) is Windows only; the binary is thin
//! and calls [`app::run`].

pub mod fps;
pub mod model;
pub mod page;
pub mod pins;
pub mod presets;
pub mod rows;

#[cfg(windows)]
mod admin;
#[cfg(windows)]
pub mod app;
#[cfg(windows)]
mod clipboard;
#[cfg(windows)]
mod displays;
#[cfg(windows)]
mod gfx;
#[cfg(windows)]
mod logger;
#[cfg(windows)]
mod os;
#[cfg(windows)]
mod preview;
#[cfg(windows)]
mod shadow_win;
#[cfg(windows)]
mod single;
#[cfg(windows)]
mod ui;
#[cfg(windows)]
mod wallpaper;
#[cfg(windows)]
mod watch;
