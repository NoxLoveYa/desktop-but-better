//! The motion of the tray row in the top bar (docs/visual-design.md 4). Pure: no clock, no window.
//!
//! `compose` says where every element of the row ends up ([`Layout`]). This module says where each one is on the way
//! there ([`Drawn`]), as a function of a progress from 0 to 1 that the caller takes from its animator
//! (`crate::anim::Animator`, one tween per bar, driven by the frame clock). Elements are told apart by their key, not their
//! index, so an icon that stays keeps its picture while its neighbours come and go.
//!
//! * **An icon comes** ([`LIST_DURATION`]): it fades in and grows from [`ENTER_SCALE`] where it will stay, and its
//!   neighbours slide over to make room. **An icon goes**: it shrinks and fades first, then the gap closes.
//! * **The row is shown or hidden** ([`TOGGLE_DURATION`]): the icons slide out from behind the chevron one after another,
//!   the nearest to the chevron first, while the chevron turns from `‹` to `›`; hiding is the same backwards (the farthest
//!   icon first, the nearest last).
//! * A change that only moves what is there (the battery's text got wider) and a layout of another size are not animated:
//!   [`Motion::retarget`] snaps. So does everything while animations are off, and the first layout of a bar.
//! * A new target while a run is on starts from what is drawn now, so nothing jumps.
//!
//! * The media item, left of the row, slides with the row's drawn left edge over the same run
//!   ([`Motion::neighbour_shift`]); nothing else of the bar moves.
//!
//! While a run is on the icons and the media item are not under the pointer: [`live`] says which items of the bar take it.

use std::time::Duration;

use dbb_win::tray::table::IconKey;

use super::compose::{Frame, Item};
use super::tray_row::MAX_INLINE;
use crate::anim::ease_out;
use crate::bar::Rect;
use crate::tray::IconView;

/// An icon that comes or goes, with its neighbours: about 180 ms, ease-out (the dock's reorder is 150, its slide 200).
pub const LIST_DURATION: Duration = Duration::from_millis(180);
/// The whole row shown or hidden, the chevron included: about 200 ms.
pub const TOGGLE_DURATION: Duration = Duration::from_millis(200);
/// The size an element has when it is not there yet or no more (a share of its size).
pub const ENTER_SCALE: f32 = 0.6;
/// The room of pictures during a run: the icons that stay, the ones that leave and the ones that come.
pub const MAX_SLOTS: usize = 2 * MAX_INLINE;
/// Of a list change with a leaving icon, the share that goes to it alone before the gap closes.
const LEAD: f32 = 0.35;
/// The share of the time a leaving icon takes to shrink and fade.
const LEAVE_SPAN: f32 = 0.5;
/// The share of the time each icon's own travel takes when the row is shown or hidden; what is left is the stagger.
const ITEM_SPAN: f32 = 0.7;
/// A leaving element that is already this clear is not carried into a new run.
const GONE: f32 = 0.01;

/// What the row is made of: an icon (told apart by its key) or the "more" item.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Elem {
    Icon(IconKey),
    More,
}

/// Where an element ends up: the centre of its picture's box and the side of it, window pixels.
#[derive(Clone, Debug, PartialEq)]
pub struct Slot {
    pub elem: Elem,
    pub cx: f32,
    pub cy: f32,
    pub side: f32,
}

/// The row as `compose` laid it out: whether it is open, the centre of the chevron (where icons come out from and go back
/// to) and the elements, the icons in the order of the list, then the "more" item.
#[derive(Clone, Debug, PartialEq)]
pub struct Layout {
    pub open: bool,
    pub origin: f32,
    /// The padding inside an element's plate, left and right of its picture.
    pub pad: f32,
    /// The left edge of the chevron's plate: where the row begins when it has no icon.
    pub base: f32,
    pub slots: Vec<Slot>,
}

/// The tray row of a frame as a layout: `None` when the bar has no tray row. `icons` is the list the frame's icon boxes are of.
pub fn layout_of(frame: &Frame, icons: &[IconView]) -> Option<Layout> {
    let chevron = frame.tray?;
    let slot = |elem: Elem, r: Rect| Slot {
        elem,
        cx: (r.left + r.right) as f32 / 2.0,
        cy: (r.top + r.bottom) as f32 / 2.0,
        side: r.width() as f32,
    };
    let slots = frame
        .tray_icons
        .iter()
        .zip(icons)
        .map(|(r, v)| slot(Elem::Icon(v.key.clone()), *r))
        .chain(frame.tray_more.map(|r| slot(Elem::More, r)))
        .collect();
    let plate = frame.area(Item::Tray).unwrap_or(chevron);
    Some(Layout {
        open: frame.tray_open,
        origin: (chevron.left + chevron.right) as f32 / 2.0,
        pad: (plate.width() - chevron.width()) as f32 / 2.0,
        base: plate.left as f32,
        slots,
    })
}

/// Where an element is, how big (a share of its slot's side) and how opaque.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pose {
    pub cx: f32,
    pub scale: f32,
    pub alpha: f32,
}

impl Pose {
    fn rest(s: &Slot) -> Self {
        Self {
            cx: s.cx,
            scale: 1.0,
            alpha: 1.0,
        }
    }

    /// Not there yet or not there any more, at `cx`.
    fn away(cx: f32) -> Self {
        Self {
            cx,
            scale: ENTER_SCALE,
            alpha: 0.0,
        }
    }

    fn lerp(self, to: Self, t: f32) -> Self {
        let mix = |a: f32, b: f32| a + (b - a) * t;
        Self {
            cx: mix(self.cx, to.cx),
            scale: mix(self.scale, to.scale),
            alpha: mix(self.alpha, to.alpha),
        }
    }
}

/// One element as it is drawn now.
#[derive(Clone, Debug, PartialEq)]
pub struct Shown {
    pub elem: Elem,
    /// The picture slot of the window the element is drawn in (icons only): the index in the list for an icon that stays,
    /// after those for one that leaves, so a picture is uploaded once per run.
    pub slot: usize,
    pub cy: f32,
    pub side: f32,
    pub pose: Pose,
}

/// What the row looks like at one moment: its elements and the chevron's turn (0: `‹`, 1: `›`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Drawn {
    pub items: Vec<Shown>,
    pub chevron: f32,
}

impl Drawn {
    fn rest(l: &Layout) -> Self {
        let mut next = 0;
        let items = l
            .slots
            .iter()
            .map(|s| Shown {
                elem: s.elem.clone(),
                slot: slot_of(&s.elem, &mut next),
                cy: s.cy,
                side: s.side,
                pose: Pose::rest(s),
            })
            .collect();
        Self {
            items,
            chevron: if l.open { 1.0 } else { 0.0 },
        }
    }
}

/// The picture slot of the next icon (the "more" item has its own quad).
fn slot_of(elem: &Elem, next: &mut usize) -> usize {
    match elem {
        Elem::Icon(_) => {
            *next += 1;
            *next - 1
        }
        Elem::More => 0,
    }
}

/// One element's way from where it is drawn to where it goes, in shares of the run.
#[derive(Clone, Debug)]
struct Move {
    from: Shown,
    to: Pose,
    delay: f32,
    span: f32,
}

#[derive(Clone, Debug)]
struct Run {
    moves: Vec<Move>,
    chevron: (f32, f32),
    duration: Duration,
}

impl Run {
    fn at(&self, p: f32) -> Drawn {
        let items = self
            .moves
            .iter()
            .map(|m| {
                let local = if m.span > 0.0 {
                    ((p - m.delay) / m.span).clamp(0.0, 1.0)
                } else {
                    1.0
                };
                Shown {
                    pose: m.from.pose.lerp(m.to, ease_out(local)),
                    ..m.from.clone()
                }
            })
            .collect();
        let (a, b) = self.chevron;
        Drawn {
            items,
            chevron: a + (b - a) * ease_out(p),
        }
    }
}

/// What [`Motion::retarget`] did.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Retarget {
    /// The layout is the one it was.
    Same,
    /// The new layout is drawn at once; no run is on.
    Snapped,
    /// A run begins and lasts this long: the caller drives [`Motion::set_progress`] from 0 to 1 over it.
    Started(Duration),
}

/// The motion of one bar's tray row.
#[derive(Debug, Default)]
pub struct Motion {
    layout: Option<Layout>,
    drawn: Drawn,
    run: Option<Run>,
}

impl Motion {
    /// The row has a new layout. With `animate`, a change of what the row is made of or of whether it is open starts a run
    /// from what is drawn now; anything else, and the first layout, is drawn at once. A run that is on is always carried on
    /// to the new layout.
    pub fn retarget(&mut self, to: Option<Layout>, animate: bool) -> Retarget {
        if self.layout == to {
            return Retarget::Same;
        }
        let was = std::mem::replace(&mut self.layout, to.clone());
        let started = match (&was, &to) {
            (Some(old), Some(new)) if animate => self.start(old, new),
            _ => None,
        };
        match started {
            Some(duration) => Retarget::Started(duration),
            None => {
                self.finish();
                Retarget::Snapped
            }
        }
    }

    /// Plans the run from the layout `old` to `new`; `None` when there is nothing to run.
    fn start(&mut self, old: &Layout, new: &Layout) -> Option<Duration> {
        let same_row = old.open == new.open
            && old
                .slots
                .iter()
                .map(|s| &s.elem)
                .eq(new.slots.iter().map(|s| &s.elem));
        if same_row && self.run.is_none() {
            return None;
        }
        let run = plan(&self.drawn, old.open != new.open, new);
        let duration = run.duration;
        self.drawn = run.at(0.0);
        self.run = Some(run);
        Some(duration)
    }

    /// The run is at `p` (0 to 1); at 1 it is over and the layout stands.
    pub fn set_progress(&mut self, p: f32) {
        match &self.run {
            Some(run) if p < 1.0 => self.drawn = run.at(p.max(0.0)),
            Some(_) => self.finish(),
            None => {}
        }
    }

    /// Ends the run: the layout is drawn as it is.
    pub fn finish(&mut self) {
        self.run = None;
        self.drawn = self.layout.as_ref().map(Drawn::rest).unwrap_or_default();
    }

    /// A run is on.
    pub fn is_running(&self) -> bool {
        self.run.is_some()
    }

    /// What is drawn while a run is on; `None` at rest (the frame's boxes are the picture then).
    pub fn drawn(&self) -> Option<&Drawn> {
        self.run.as_ref().map(|_| &self.drawn)
    }

    /// How far (pixels, positive to the right) what is laid out left of the row, flush with it, is from where the final
    /// layout puts it: the row's drawn left edge now minus its left edge in the final layout. At the start of a run that is
    /// the old edge minus the new one (the neighbours stay where they were), at its end and at rest it is 0.
    pub fn neighbour_shift(&self) -> f32 {
        match (&self.layout, &self.run) {
            (Some(layout), Some(_)) => {
                left_edge(&self.drawn, layout) - left_edge(&Drawn::rest(layout), layout)
            }
            _ => 0.0,
        }
    }
}

/// The left edge of the row as `drawn` shows it: the chevron's plate, or further left where an element's plate reaches. An
/// element that is not there yet or not there any more takes room by its opacity: its plate is cut from the left by the
/// share it lacks, so the edge neither jumps when an icon begins to show nor when one is gone, and an icon at the left end
/// that fades while the others stay in place lets the edge pass over to its neighbour.
fn left_edge(drawn: &Drawn, layout: &Layout) -> f32 {
    drawn
        .items
        .iter()
        .map(|s| {
            let w = s.side + 2.0 * layout.pad;
            s.pose.cx - w / 2.0 + (1.0 - s.pose.alpha) * w
        })
        .fold(layout.base, f32::min)
}

/// The run from what is `from` to `to`. `toggled`: the row opens or closes.
fn plan(from: &Drawn, toggled: bool, to: &Layout) -> Run {
    let (opening, closing) = (toggled && to.open, toggled && !to.open);
    let leaving: Vec<&Shown> = from
        .items
        .iter()
        .filter(|i| i.pose.alpha > GONE && !to.slots.iter().any(|s| s.elem == i.elem))
        .collect();
    // The elements that stay or come wait for a leaving icon to shrink before the gap closes (not when the row is toggled:
    // everything is then staggered).
    let lead = if leaving.is_empty() || toggled {
        0.0
    } else {
        LEAD
    };
    let mut next = 0;
    let rank = by_distance(to.slots.iter().map(|s| s.cx));
    let mut moves: Vec<Move> = to
        .slots
        .iter()
        .enumerate()
        .map(|(i, s)| {
            let start = match from.items.iter().find(|f| f.elem == s.elem) {
                Some(f) => f.pose,
                None if opening => Pose::away(to.origin),
                None => Pose::away(s.cx),
            };
            let (delay, span) = if opening {
                stagger(rank[i], rank.len(), false)
            } else {
                (lead, 1.0 - lead)
            };
            Move {
                from: Shown {
                    elem: s.elem.clone(),
                    slot: slot_of(&s.elem, &mut next),
                    cy: s.cy,
                    side: s.side,
                    pose: start,
                },
                to: Pose::rest(s),
                delay,
                span,
            }
        })
        .collect();
    // The leaving ones follow, in the slots after the icons that stay.
    let rank = by_distance(leaving.iter().map(|l| l.pose.cx));
    moves.extend(leaving.iter().enumerate().map(|(i, l)| {
        let (to_pose, delay, span) = if closing {
            let (delay, span) = stagger(rank[i], rank.len(), true);
            (Pose::away(to.origin), delay, span)
        } else {
            (Pose::away(l.pose.cx), 0.0, LEAVE_SPAN)
        };
        Move {
            from: Shown {
                slot: slot_of(&l.elem, &mut next),
                ..(*l).clone()
            },
            to: to_pose,
            delay,
            span,
        }
    }));
    moves.retain(|m| m.from.slot < MAX_SLOTS);
    Run {
        moves,
        chevron: (from.chevron, if to.open { 1.0 } else { 0.0 }),
        duration: if toggled {
            TOGGLE_DURATION
        } else {
            LIST_DURATION
        },
    }
}

/// The rank of each value when they are ordered from the greatest (nearest the chevron, which is at the right end of the row)
/// to the least.
fn by_distance(cx: impl Iterator<Item = f32>) -> Vec<usize> {
    let cx: Vec<f32> = cx.collect();
    let mut idx: Vec<usize> = (0..cx.len()).collect();
    idx.sort_by(|&a, &b| cx[b].total_cmp(&cx[a]));
    let mut rank = vec![0; cx.len()];
    for (r, i) in idx.into_iter().enumerate() {
        rank[i] = r;
    }
    rank
}

/// The delay and span of the element of `rank` among `n` that come out one after another, the nearest first (`reverse`: that
/// go in, the farthest first): each takes [`ITEM_SPAN`] of the run and all are over together at its end.
fn stagger(rank: usize, n: usize, reverse: bool) -> (f32, f32) {
    let step = if n > 1 {
        (1.0 - ITEM_SPAN) / (n - 1) as f32
    } else {
        0.0
    };
    let place = if reverse { n - 1 - rank } else { rank };
    (place as f32 * step, ITEM_SPAN)
}

/// Whether the pointer may act on `item` of the bar: while the row moves its icons, the "more" item and the media item (its
/// volume slider included), which slides with the row's edge ([`Motion::neighbour_shift`]), are not under it (the simplest safe rule: nothing is clicked or
/// hovered mid-slide, and a tip does not follow an item that is moving); the chevron stays where it is, so a second click on
/// it turns the run back. When the run ends the pointer is looked up again.
pub fn live(item: Item, moving: bool) -> bool {
    !(moving
        && matches!(
            item,
            Item::TrayIcon(_)
                | Item::TrayMore
                | Item::MediaInfo
                | Item::MediaPrev
                | Item::MediaPlay
                | Item::MediaNext
                | Item::MediaVolume
        ))
}

#[cfg(test)]
mod tests;
