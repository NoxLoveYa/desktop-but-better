//! The device half of the Sound popover (docs/audio-items.md 3.2, 4.2), all pure: which outputs the list shows and in
//! which order, the rows of the expanded list, the optimistic switch and how it settles, and how many rows fit.

use dbb_win::audio::{label_of, Device, DeviceKind, State, SwitchStatus};
use dbb_win::glyph::Glyph;

/// The most other outputs the expanded list shows; the rest are behind "More in Sound settings…".
pub const MAX_LISTED: usize = 6;
/// The most hidden outputs shown (dimmed) when "Hidden (n)" is opened.
pub const MAX_HIDDEN_SHOWN: usize = 8;
/// The fewest app rows and device rows `fit_rows` keeps.
const MIN_APPS: usize = 1;
const MIN_DEVICES: usize = 1;

pub const NOTE: &str = "Switch in Sound settings";
pub const MORE: &str = "More in Sound settings…";
pub const NO_DEFAULT: &str = "No default output";

/// One output as a row shows it: the main text and the dimmed one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub id: String,
    pub kind: DeviceKind,
    pub main: String,
    pub dim: Option<String>,
}

impl Entry {
    pub fn of(d: &Device) -> Self {
        let (main, dim) = label_of(Some(&d.desc), d.adapter.as_deref(), &d.name);
        Self {
            id: d.id.clone(),
            kind: d.kind,
            main,
            dim,
        }
    }
}

/// The glyph of a kind of output.
pub fn glyph_of(kind: DeviceKind) -> Glyph {
    match kind {
        DeviceKind::Headset => Glyph::Headset,
        DeviceKind::Microphone => Glyph::Mic,
        DeviceKind::Headphones => Glyph::Headphones,
        DeviceKind::Speakers | DeviceKind::Unknown => Glyph::SpeakerDevice,
        DeviceKind::Display => Glyph::Monitor,
        DeviceKind::Digital => Glyph::Digital,
        DeviceKind::Virtual => Glyph::Virtual,
        DeviceKind::Remote => Glyph::Remote,
    }
}

/// The outputs sorted for the popover: the current one on its own, the others by kind then name, the hidden ones apart.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Listing {
    pub current: Option<Entry>,
    /// The other outputs that are not hidden, at most [`MAX_LISTED`].
    pub shown: Vec<Entry>,
    /// How many more there are than `shown` holds.
    pub more: usize,
    /// The other outputs the user hid (a hidden output that is the default is the current row, not here).
    pub hidden: Vec<Entry>,
}

fn sorted(mut v: Vec<Entry>) -> Vec<Entry> {
    v.sort_by_cached_key(|e| (e.kind, e.main.to_lowercase(), e.id.clone()));
    v
}

/// Sorts and caps `devices`. The default device is the current row whatever the cap and the hidden list say, so it can
/// never fall off; `hidden` is a list of endpoint ids (ids that are not enumerated are ignored).
pub fn list_of(devices: &[Device], hidden: &[String]) -> Listing {
    let current = devices.iter().find(|d| d.is_default).map(Entry::of);
    let others = devices.iter().filter(|d| !d.is_default).map(Entry::of);
    let (hid, vis): (Vec<Entry>, Vec<Entry>) = others.partition(|e| hidden.contains(&e.id));
    let mut shown = sorted(vis);
    let more = shown.len().saturating_sub(MAX_LISTED);
    shown.truncate(MAX_LISTED);
    Listing {
        current,
        shown,
        more,
        hidden: sorted(hid),
    }
}

/// What a row of the expanded list is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RowKind {
    /// "Couldn't switch to …": opens the Sound settings.
    Message,
    /// The dimmed "Switch in Sound settings" of a read-only list: no target.
    Note,
    Device,
    /// "More in Sound settings…".
    More,
    /// "Hidden (n)": shows or folds the hidden outputs.
    HiddenToggle,
    HiddenDevice,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ListRow {
    pub kind: RowKind,
    /// The output of a `Device` or `HiddenDevice` row.
    pub entry: Option<Entry>,
    /// The text of the other kinds.
    pub text: String,
}

impl ListRow {
    fn text(kind: RowKind, text: impl Into<String>) -> Self {
        Self {
            kind,
            entry: None,
            text: text.into(),
        }
    }

    fn device(kind: RowKind, e: &Entry) -> Self {
        Self {
            kind,
            entry: Some(e.clone()),
            text: String::new(),
        }
    }
}

/// What the rows of the list depend on besides the listing.
#[derive(Clone, Copy, Debug)]
pub struct Opts<'a> {
    /// The text of the failure row (`None`: the last switch did not fail).
    pub failed: Option<&'a str>,
    pub can_switch: bool,
    /// The hidden outputs are shown (dimmed).
    pub reveal: bool,
    /// How many of `Listing::shown` fit.
    pub fit: usize,
}

/// The failure row: the output's name is its main text.
pub fn failed_text(name: Option<&str>) -> String {
    match name {
        Some(n) => format!("Couldn't switch to {n}. Sound settings…"),
        None => "Couldn't switch the output. Sound settings…".to_string(),
    }
}

/// "Hidden (n)".
pub fn hidden_text(n: usize) -> String {
    format!("Hidden ({n})")
}

/// The rows that sit under the current row when the list is expanded: the other outputs, the "More" and "Hidden (n)"
/// rows, and (read-only) the note. `None` when there is nothing to expand.
pub fn expanded_rows(l: &Listing, o: Opts<'_>) -> Vec<ListRow> {
    let mut rows = Vec::new();
    let shown = &l.shown[..o.fit.min(l.shown.len())];
    if !o.can_switch && !(shown.is_empty() && l.hidden.is_empty()) {
        rows.push(ListRow::text(RowKind::Note, NOTE));
    }
    rows.extend(shown.iter().map(|e| ListRow::device(RowKind::Device, e)));
    let left = l.more + (l.shown.len() - shown.len());
    if left > 0 {
        rows.push(ListRow::text(RowKind::More, MORE));
    }
    if !l.hidden.is_empty() {
        rows.push(ListRow::text(
            RowKind::HiddenToggle,
            hidden_text(l.hidden.len()),
        ));
        if o.reveal {
            rows.extend(
                l.hidden
                    .iter()
                    .take(MAX_HIDDEN_SHOWN)
                    .map(|e| ListRow::device(RowKind::HiddenDevice, e)),
            );
        }
    }
    rows
}

/// The rows that always show under the current row: the failure of the last switch.
pub fn standing_rows(o: Opts<'_>) -> Vec<ListRow> {
    o.failed
        .map(|t| ListRow::text(RowKind::Message, t))
        .into_iter()
        .collect()
}

/// `devices` with the device `to` the default (the optimistic switch); unchanged when `to` is not there.
pub fn show_default(devices: &[Device], to: Option<&str>) -> Vec<Device> {
    let mut v = devices.to_vec();
    if let Some(to) = to.filter(|to| v.iter().any(|d| d.id == *to)) {
        for d in &mut v {
            d.is_default = d.id == to;
        }
    }
    v
}

/// A switch the user asked for that the system has not answered yet; the popover already shows it done.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Optimistic {
    pub to: String,
    /// A failure of the same output was in the state when the switch was asked: it is not the answer to this one.
    pub stale: bool,
}

impl Optimistic {
    pub fn new(to: &str, state: &State) -> Self {
        Self {
            to: to.to_string(),
            stale: matches!(&state.switch, SwitchStatus::Failed { id, .. } if id == to),
        }
    }
}

/// What the state says of a pending switch.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// No switch is pending.
    None,
    Waiting,
    /// The default is the output now.
    Done,
    /// The switch to this output failed (the shown default goes back).
    Failed(String),
}

/// Settles the pending switch against the state just read: done when the default is the output, failed when the state
/// says so (a failure that was there before the ask is not the answer), dropped when the output went away or switching
/// became impossible.
pub fn settle(pending: &mut Option<Optimistic>, state: &State) -> Outcome {
    let Some(p) = pending.as_mut() else {
        return Outcome::None;
    };
    if state.devices.iter().any(|d| d.is_default && d.id == p.to) {
        *pending = None;
        return Outcome::Done;
    }
    let failed_now = matches!(&state.switch, SwitchStatus::Failed { id, .. } if *id == p.to);
    if failed_now && !p.stale {
        let to = p.to.clone();
        *pending = None;
        return Outcome::Failed(to);
    }
    if !failed_now {
        p.stale = false;
    }
    if !state.devices.iter().any(|d| d.id == p.to) || !state.can_switch {
        *pending = None;
        return Outcome::None;
    }
    Outcome::Waiting
}

/// How many device rows and app rows fit: apps give way first (down to one), then devices (down to one). `height` is
/// the popover's height for a count of device rows and app rows; `budget` the room it has.
pub fn fit_rows(
    budget: i32,
    devices: usize,
    apps: usize,
    height: impl Fn(usize, usize) -> i32,
) -> (usize, usize) {
    let (mut d, mut a) = (devices, apps);
    while height(d, a) > budget {
        if a > MIN_APPS {
            a -= 1;
        } else if d > MIN_DEVICES {
            d -= 1;
        } else {
            break;
        }
    }
    (d, a)
}
