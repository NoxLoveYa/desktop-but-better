//! The live backdrop: the pixels behind a glass window, without display affinity.
//!
//! The glass refracts what is behind it. A frozen snapshot is not enough once windows move, so a
//! [`BackdropSource`] delivers the desktop behind the glass as it changes. The source built here is
//! [`ThumbnailMirror`] (the owner's choice after measuring the alternatives, see
//! `docs/live-backdrop.md`): a window of ours sits directly under the glass and holds one DWM
//! thumbnail per window behind the region, in z-order, kept in step by WinEvents; a Windows.Graphics
//! .Capture session on that one window delivers the result. The glass is above the mirror, so it is
//! never in its own backdrop, and no window gets a display affinity.
//!
//! Pieces, by responsibility:
//!
//! * [`source`], [`frame`], [`options`], [`tap`]: the [`BackdropSource`] trait, its
//!   [`SourceContext`] (with the [`MirrorOptions`] and an optional [`FrameTap`] for tests), and the
//!   frames it delivers ([`BackdropFrame`]: CPU pixels or a slot of the shared GPU ring).
//! * [`mirror`], [`mirror_window`], [`tracker`], [`thumbs`], [`windows_set`], [`win_events`] (one hook thread for
//!   every tracker of the process: `win_event_hub`),
//!   [`fidelity`], [`geometry`]: the thumbnail mirror. The fidelity rule decides which windows are
//!   shown and how (skip layered alpha 0, partial alpha as opacity, hide DWM's 200x109
//!   placeholder); each thumbnail's source is grown by the DPI-scaled shadow margin (48 / 40 / 48 /
//!   88 px at 96 DPI) so DWM draws the window's own shadow.
//! * [`anim`]: DWM's window animations (open, hide, close on by default; minimise, restore,
//!   maximise and restore-down behind switches that default to off), played on the thumbnails
//!   because DWM draws a thumbnail without them.
//! * [`feed`], [`capture`]: the window capture session and its mailbox.
//! * [`share`]: the GPU path: shared NT-handle textures and two shared fences, wrapped for wgpu
//!   through its hal, so a frame never visits the CPU.
//! * [`pacing`]: the 60 fps cap ([`FrameCap`]). [`fullscreen`]: is an app covering the monitor
//!   (the glass then falls back to option B, DWM glass without the lens).
//!
//! Threading: the glass owner creates, starts, polls and stops a source on its UI thread. The
//! source's threads (the WinEvent thread, the capture pool, the animation clock while an animation
//! runs) wake that thread through [`Wake`]. Nothing here polls or keeps a timer; with nothing
//! changing behind the glass nothing runs.

pub mod anim;
pub mod capture;
mod device_pool;
mod error;
pub mod feed;
pub mod fidelity;
mod frame;
pub mod fullscreen;
pub mod gate;
pub mod geometry;
pub mod holders;
pub mod mirror;
pub mod mirror_window;
pub mod options;
pub mod pacing;
pub mod share;
mod source;
pub mod tap;
pub mod thumbs;
mod timer;
pub mod tracker;
mod win_event_hub;
pub mod win_events;
pub mod windows_set;

pub use anim::settings::{AnimOptions, KindSwitches, Lead};
pub use error::{BackdropError, Result};
pub use frame::{BackdropFrame, FrameData};
pub use fullscreen::{FullscreenChange, FullscreenWatcher};
pub use geometry::{Margin, Rect, Region};
pub use mirror::ThumbnailMirror;
pub use options::{MirrorOptions, WindowFilter};
pub use pacing::{Decision, FrameCap};
pub use share::{GpuFrame, GpuHandles};
pub use source::{BackdropSource, HideMode, SourceContext, SourceCounters, Wake};
pub use tap::{FrameTap, TapFrame};
pub use timer::{OneShot, TimerHandle};
