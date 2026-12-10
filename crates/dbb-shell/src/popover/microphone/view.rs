//! What the microphone popover shows, as data: the current input, the rows under it, the apps that capture and the links.
//! Pure: the popover's state goes in, a [`View`] and its [`Shape`] come out, and the sizes are made from the shape.

use dbb_win::audio::Device;

use super::layout::{Shape, Widths};
use super::slots::MAX_USERS;
use super::users::{UserRow, IN_USE, NO_USERS};
use super::{PERCENT_WIDEST, PRIVACY_LABEL, SOUND_LABEL};
use crate::menu::style::{self, px};
use crate::popover::volume::devices::{
    expanded_rows, list_of, standing_rows, Entry, ListRow, Opts, RowKind,
};
use crate::popover::volume::view::{dim_text, DIM_GAP};
use crate::popover::Measurer;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct View {
    pub current: Option<Entry>,
    /// The list is open (only when there is something to open).
    pub expanded: bool,
    /// The current row opens a list.
    pub expandable: bool,
    /// The rows under the current input: the failure row, and the list when it is open.
    pub list: Vec<ListRow>,
    /// The "In use" rows that are shown.
    pub users: Vec<UserRow>,
}

/// What a [`View`] is made from.
#[derive(Clone, Copy)]
pub struct Inputs<'a> {
    /// The inputs as shown (the optimistic switch applied).
    pub devices: &'a [Device],
    pub hidden: &'a [String],
    pub can_switch: bool,
    /// The text of the failure row.
    pub failed: Option<&'a str>,
    pub expanded: bool,
    pub reveal: bool,
    /// The apps that capture, in the order the state gives them.
    pub users: &'a [UserRow],
}

/// How many other inputs the list would show with no room limit.
pub fn listed(i: &Inputs<'_>) -> usize {
    list_of(i.devices, i.hidden).shown.len()
}

/// The view with room for `devices` inputs in the list and `users` app rows.
pub fn view_of(i: &Inputs<'_>, devices: usize, users: usize) -> View {
    let listing = list_of(i.devices, i.hidden);
    let opts = Opts {
        failed: i.failed,
        can_switch: i.can_switch,
        reveal: i.reveal,
        fit: devices,
    };
    let under = expanded_rows(&listing, opts);
    let expandable = !under.is_empty();
    let expanded = i.expanded && expandable;
    let mut list = standing_rows(opts);
    if expanded {
        list.extend(under);
    }
    View {
        current: listing.current,
        expanded,
        expandable,
        list,
        users: i.users[..users.min(MAX_USERS).min(i.users.len())].to_vec(),
    }
}

/// The shape the layout makes boxes for.
pub fn shape_of(v: &View) -> Shape {
    Shape {
        expandable: v.expandable,
        list: v.list.iter().map(|r| r.kind).collect(),
        users: v.users.iter().map(UserRow::can_ignore).collect(),
    }
}

/// "No default input".
pub const NO_INPUT: &str = "No default input";

/// The widths the layout needs from the text of `v`.
pub fn widths_of(v: &View, measure: Measurer, dpi: u32) -> Widths {
    let s = style::styles(dpi);
    let w = |t: &str| measure(t, &s.label).0;
    let pair = |e: &Entry| w(&e.main) + dim_text(e).map_or(0, |d| px(DIM_GAP, dpi) + w(&d));
    let list = v
        .list
        .iter()
        .map(|r| match (r.kind, &r.entry) {
            (RowKind::Message, _) => 0,
            (_, Some(e)) => pair(e),
            _ => w(&r.text),
        })
        .max()
        .unwrap_or(0);
    let users = v
        .users
        .iter()
        .map(|u| w(&u.name) + u.tag().map_or(0, |t| px(DIM_GAP, dpi) + w(t)))
        .max()
        .unwrap_or(0);
    Widths {
        percent: w(PERCENT_WIDEST),
        current: v.current.as_ref().map_or_else(|| w(NO_INPUT), pair),
        list,
        users,
        action: w(SOUND_LABEL)
            .max(w(PRIVACY_LABEL))
            .max(w(NO_USERS))
            .max(measure(IN_USE, &s.header).0),
    }
}
