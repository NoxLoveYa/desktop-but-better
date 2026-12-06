//! The pure parts of `dbb-settings.exe` (docs/visual-design.md 5): the pages, the row table that ties every control to
//! a key of `settings.json`, the working copy with its queue of edits, the pinned-apps list operations and the model of the Presets page. No window,
//! no GPU, no `windows` crate: everything here is tested on any OS. The window itself is the binary (`main.rs`).

pub mod model;
pub mod page;
pub mod pins;
pub mod presets;
pub mod rows;
