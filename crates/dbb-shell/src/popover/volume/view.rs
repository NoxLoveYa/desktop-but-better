//! What the Sound popover shows, as data: the current output, the rows under it, the apps and the links. Pure: the
//! popover's state goes in, a [`View`] and its [`Shape`] come out, and the sizes are made from the shape.

use dbb_win::audio::Device;

use super::apps::{self, AppRow, MAX_APPS};
use super::devices::{
    expanded_rows, list_of, standing_rows, Entry, ListRow, Opts, RowKind, NO_DEFAULT,
};
use super::layout::{Shape, Widths};
use super::{px, style, Measurer, PERCENT_WIDEST, SETTINGS_LABEL};

/// The space between an output's name and its dimmed adapter, at 100 % scale.
pub const DIM_GAP: i32 = 6;

/// The dimmed text after an output's name: "· Arctis Nova 7".
pub fn dim_text(e: &Entry) -> Option<String> {
    e.dim.as_ref().map(|d| format!("· {d}"))
}

/// How a row's room is shared between an output's name and its dimmed adapter: the name keeps its width when both fit,
/// else the name gets the larger of what the adapter leaves and 55 % of the room; the adapter is dropped when what is
/// left is under a fifth of the room. `(room of the name, room of the adapter)`.
pub fn split_room(room: i32, main: i32, dim: i32, gap: i32) -> (i32, Option<i32>) {
    if dim <= 0 {
        return (room, None);
    }
    if main + gap + dim <= room {
        return (main, Some(dim));
    }
    let main_room = main.min((room - gap - dim).max(room * 55 / 100));
    let dim_room = room - main_room - gap;
    (main_room, (dim_room >= room / 5).then_some(dim_room))
}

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
    Widths {
        percent: w(PERCENT_WIDEST),
        current: v.current.as_ref().map_or_else(|| w(NO_DEFAULT), pair),
        list,
        action: w(SETTINGS_LABEL)
            .max(w(&mixer_text(v.apps_more)))
            .max(measure("Apps", &s.header).0),
    }
}

/// "Volume mixer…" and "(+n)" for the apps that did not fit.
pub fn mixer_text(more: usize) -> String {
    if more > 0 {
        format!("Volume mixer… (+{more})")
    } else {
        "Volume mixer…".to_string()
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct View {
    pub current: Option<Entry>,
    /// The list is open (only when there is something to open).
    pub expanded: bool,
    /// The current row opens a list.
    pub expandable: bool,
    /// The rows under the current output: the failure row, and the list when it is open.
    pub list: Vec<ListRow>,
    /// The Apps section; `None` when it is off.
    pub apps: Option<Vec<AppRow>>,
    /// Apps that did not fit.
    pub apps_more: usize,
    pub mixer: bool,
}

/// What a [`View`] is made from.
#[derive(Clone, Copy)]
pub struct Inputs<'a> {
    /// The outputs as shown (the optimistic switch applied).
    pub devices: &'a [Device],
    pub hidden: &'a [String],
    pub can_switch: bool,
    /// The text of the failure row.
    pub failed: Option<&'a str>,
    pub expanded: bool,
    pub reveal: bool,
    /// The app rows in the order they keep; `None` when the section is off.
    pub apps: Option<&'a [AppRow]>,
}

/// How many other outputs the list would show with no room limit.
pub fn listed(i: &Inputs<'_>) -> usize {
    list_of(i.devices, i.hidden).shown.len()
}

/// The view with room for `devices` outputs in the list and `apps` app rows.
pub fn view_of(i: &Inputs<'_>, devices: usize, apps: usize) -> View {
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
    let shown = i
        .apps
        .map(|all| apps::shown(all, apps.min(MAX_APPS).min(all.len())));
    let apps_more = i
        .apps
        .zip(shown.as_ref())
        .map_or(0, |(all, s)| all.len() - s.len());
    View {
        current: listing.current,
        expanded,
        expandable,
        list,
        mixer: i.apps.is_some(),
        apps: shown,
        apps_more,
    }
}

/// The shape the layout makes boxes for.
pub fn shape_of(v: &View) -> Shape {
    Shape {
        expandable: v.expandable,
        list: v.list.iter().map(|r| r.kind).collect(),
        apps: v
            .apps
            .as_ref()
            .map(|rows| rows.iter().map(|r| r.on.is_some()).collect()),
        mixer: v.mixer,
    }
}
