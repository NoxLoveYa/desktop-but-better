//! The pure core of the Start launcher (`docs/start-launcher.md`): the shared types, the Win key machine, search and
//! ranking, the calculator, the panel's model and its geometry. The crate has no `windows` dependency, no I/O and no
//! `unsafe`; everything in it compiles and tests on any OS. `dbb-win` reads the system, `dbb-shell` paints and wires.

#![forbid(unsafe_code)]

pub mod actions;
pub mod calc;
pub mod catalog;
pub mod field;
pub mod fold;
pub mod index_sql;
pub mod intent;
pub mod layout;
pub mod matcher;
pub mod nav;
pub mod prefix;
pub mod procs;
pub mod rank;
pub mod results;
pub mod run;
pub mod session;
pub mod settings_fallback;
pub mod settings_index;
pub mod typeahead;
pub mod usage;
pub mod view;
pub mod web;
pub mod windows;
pub mod winkey;
