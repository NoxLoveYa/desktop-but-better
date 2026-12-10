//! Windows plumbing for the desktop-but-better GUI: the Win32 and wgpu glue that the glass
//! preview and the future top bar and dock share. Windows only (the whole crate is empty on
//! other systems).
//!
//! `dbb-glass` draws the glass and knows no operating system. This crate is everything around
//! it that does:
//!
//! * [`apartment`]: keeps the multithreaded apartment alive for the whole run, so the activation factories the `windows`
//!   crate caches never die with it.
//! * [`audio`]: Core Audio for the top bar's volume item (volume, mute, output devices; event driven, no polling).
//! * [`media`]: the top bar's media item (the system's media sessions: what plays, cover, controls; event driven).
//! * [`network`]: the top bar's network item (connectivity, wired or Wi-Fi, signal, visible Wi-Fi networks; event driven).
//! * [`bluetooth`]: the top bar's Bluetooth item (radio, paired devices, battery, audio connect; event driven).
//! * [`power`]: the top bar's battery item (battery level, charging, time left, energy saver, effective power mode).
//! * [`display`]: the top bar's display item (display mode, HDR, brightness over DDC/CI and WMI; event driven, nothing
//!   runs while the popover is closed).
//! * [`tray`]: the notification area as a host sees it, pure: the `Shell_NotifyIcon` payload parser, the icon table, the
//!   callback encoding (the window itself is `dbb-shell`'s).
//! * [`dpi`]: per-monitor DPI awareness v2, so every rectangle is in physical pixels.
//! * [`window`]: window rectangles, cloak and hide, visibility, display affinity (read only),
//!   the window under a point. Functions take an `HWND`, not a winit window; [`window::hwnd_of`]
//!   gets one from anything with a raw window handle, winit included.
//! * [`monitor`], [`clock`], [`input`], [`hotkey`]: monitors, the QPC and DWM clocks, the cursor,
//!   a global hotkey.
//! * [`cursor_monitor`]: which monitor the cursor dwells on (pure dwell rule, idle-free raw-input wake source).
//! * [`hit_test`]: which pixels of a glass window take input. One [`hit_test::HitTest`] per
//!   input window, no global state, so a bar and a dock can live in one process.
//! * [`text`]: one line of CPU text, rasterised with GDI (styles, ellipsis, shadow).
//! * [`thumbnail`]: a live DWM thumbnail of another window (RAII, told only what changed) and the click-through layer
//!   window it draws into, for the window list and the Alt+Tab switcher.
//! * [`glyph`]: our own icon set, drawn from vector primitives and rasterised at any size.
//! * [`wallpaper`]: how light the wallpaper is under a strip of a monitor (placement maths, decode, `IDesktopWallpaper`).
//! * [`desktop_layer`]: the wallpaper as it is on screen (also when a program renders it), captured through a DWM
//!   thumbnail of the desktop layer; a wake source for "the wallpaper changed".
//! * [`gpu_pick`]: which graphics adapter the shell uses (the one that drives the monitors).
//! * [`surface`]: the wgpu device and the DirectComposition (premultiplied alpha) surface of a
//!   glass window (vsynced, or `Mailbox` when offered), and the surface of an ordinary opaque
//!   window.
//!
//! * [`comp`]: the shell's composition: DWM host-backdrop glass sprites (Windows.UI.Composition),
//!   the DirectComposition target for the wgpu surface, and the system settings they follow.
//! * [`backdrop`]: the live backdrop, the pixels behind a glass window without display affinity:
//!   the [`backdrop::BackdropSource`] trait, the DWM-thumbnail mirror
//!   ([`backdrop::ThumbnailMirror`]) with its window tracker, DWM's window animations played on the
//!   thumbnails ([`backdrop::anim`]), the GPU-only frame path (shared textures and fences into
//!   wgpu), the 60 fps cap and fullscreen detection. Every switch is a value in
//!   [`backdrop::MirrorOptions`]; the library reads no environment variable.
//!
//! `unsafe` is allowed in this crate, in small blocks with a `SAFETY` comment.

#![cfg(windows)]

pub mod apartment;
/// The apps folder for the Start launcher.
pub mod apps_folder;
pub mod audio;
pub mod backdrop;
/// The Bluetooth radio, paired devices, battery and audio connect for the top bar's Bluetooth item.
pub mod bluetooth;
/// Clipboard text for the Start launcher.
pub mod clipboard;
pub mod clock;
pub mod comp;
mod compositor_wait;
/// Control Panel items for the Start launcher.
pub mod control_panel;
pub mod cursor_monitor;
pub mod desktop_layer;
/// A change notification on one folder for the stack popover (`docs/dock-extras.md` 4.7).
pub mod dir_watch;
pub mod display;
pub mod dpi;
/// The newest items of a folder for the stack popover (`docs/dock-extras.md` 4.4).
pub mod folder_list;
pub mod frame_clock;
pub mod glyph;
pub mod gpu_pick;
pub mod gpu_watch;
pub mod hit_test;
pub mod hotkey;
pub mod input;
/// Jump lists: the destination lists and custom categories of an app (`docs/dock-extras.md` 3).
pub mod jumplist;
/// The keyboard layout for the top bar's keyboard item: current layout, the user's input methods, switching.
pub mod keyboard;
pub mod media;
pub mod monitor;
pub mod network;
/// Unicode normalisation for the Start launcher's search.
pub mod nls;
/// OLE drag and drop on the UI thread: the dock's drop target and the stack popover's drag source (`docs/dock-extras.md` 2.2).
pub mod ole;
/// The system places (Recycle Bin, This PC, the user's folders) for the Start launcher.
pub mod places;
pub mod power;
/// The running programs of this session, and ending one, for the launcher's `kill`.
pub mod process;
/// The Recent folder for the Start launcher.
pub mod recent;
/// The Recycle Bin: state, change notification, recycling, emptying and the icon (`docs/dock-extras.md` 5).
pub mod recycle_bin;
/// Reads for the launcher's Run command (environment, existence, program names).
pub mod run;
/// The Windows Search index worker for the Start launcher.
pub mod search_index;
/// Power, account and pending updates for the Start launcher.
pub mod session;
/// The Settings page files for the Start launcher.
pub mod settings_pages;
pub mod shell_item;
/// CPU, memory, GPU load, GPU temperature and network rate for the top bar's stats item.
pub mod stats;
pub mod surface;
pub mod text;
pub mod thumbnail;
pub mod tray;
pub mod wallpaper;
pub mod window;

/// The `windows` crate this one is built on, so callers name the same version.
pub use windows;
