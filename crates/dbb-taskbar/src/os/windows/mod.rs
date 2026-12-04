//! Windows implementation of [`super::Shell`]: taskbar discovery, app-bar, show/hide, focus, hook, hidden window,
//! message loop, process handles, build number (docs/taskbar-hide-restore.md 9.1). The only module that may use
//! `unsafe` and the `windows` crate. Build steps 4 to 7.
