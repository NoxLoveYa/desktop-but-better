//! What the mirror shows: the source frame against a clean screen grab (`frames`), a picture and
//! not a fill (`content`), no feedback of our own glass (`purity`), no trail while dragging
//! (`visibility`), what the desktop and Mica windows look like in a thumbnail.

pub mod content;
pub mod desktop;
pub mod frames;
pub mod mica;
pub mod purity;
pub mod visibility;