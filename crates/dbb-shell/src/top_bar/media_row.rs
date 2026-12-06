//! The media item of the top bar: what it holds and what of it fits (docs/media-player.md 5). Pure.
//!
//! ```text
//! widest   [cover  Title  Artist  ⏮ ⏸ ⏭  ──●──]  | [‹ tray]   the volume slider is the first thing to go
//! wide     [cover  Title  Artist  ⏮ ⏸ ⏭]  [‹ tray]
//! narrow   [cover  Tit…  ⏮ ⏸ ⏭]            artist first, then the title cut down to MIN_TEXT
//! narrower [cover ⏮ ⏸ ⏭]                   the title goes
//! narrower [cover ⏸]                       previous and next go
//! none     (the item is gone)              the tray row's chevron goes last
//! ```
//!
//! [`fit`] is given the room the right group has left after the speaker and the width the tray chevron needs beside the
//! item: the item takes the highest level that leaves the chevron its place, and the tray row then fits into what is left
//! (its icons yield first, into "more"). The compose module measures the texts and lays the plan out.

/// What of the shown session the bar draws, after the settings (`top_bar.media_artist`, `top_bar.media_cover`) are applied.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MediaInputs {
    /// The title, or the source app's name while the title is empty.
    pub title: String,
    /// The artist after the title; `None`: the setting is off or the session has none.
    pub artist: Option<String>,
    /// A cover box before the text (`top_bar.media_cover`): the picture, else the app's icon or a note.
    pub cover: bool,
    /// The session plays: the middle button pauses.
    pub playing: bool,
    /// The buttons that can be clicked (the app enables them and the session is there).
    pub prev: bool,
    pub play: bool,
    pub next: bool,
    /// The slider for the app's own volume is wanted: `top_bar.media_volume` is on and the app has an audio session whose
    /// level is known. Whether it fits is [`fit`]'s.
    pub volume: bool,
}

/// The sizes the plan is made with, in pixels at the bar's DPI.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Sizes {
    /// Padding left and right of the cover and of the text, and inside a button's plate.
    pub pad: i32,
    pub cover: i32,
    /// Between the cover and the text.
    pub cover_gap: i32,
    /// Between the title and the artist.
    pub text_gap: i32,
    /// A button's plate.
    pub button: i32,
    /// The volume slider's plate; 0: no slider is wanted.
    pub slider: i32,
    /// Between the item and what is left of it (the tray chevron, or the speaker).
    pub after: i32,
    /// The widest title with artist.
    pub text_max: i32,
    /// A title or an artist narrower than this is dropped instead of cut.
    pub min_text: i32,
}

/// The ink widths of the texts, whole.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Texts {
    /// 0: there is no title.
    pub title: i32,
    /// 0: there is no artist.
    pub artist: i32,
}

/// Which transport buttons the item keeps.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Buttons {
    /// Previous, play/pause and next.
    All,
    /// Play/pause alone.
    PlayOnly,
}

/// What fits.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Plan {
    /// The cover box (`false`: the setting is off).
    pub cover: bool,
    /// The title's ink width, cut or whole; `None`: dropped.
    pub title: Option<i32>,
    /// The artist's ink width, cut or whole; `None`: dropped.
    pub artist: Option<i32>,
    pub buttons: Buttons,
    /// The volume slider follows the buttons.
    pub slider: bool,
    /// The item's width, from the left edge of its first plate to the right edge of the last one (the slider's included).
    pub width: i32,
}

impl Plan {
    /// The width of the info area (cover and text): 0 when it holds neither.
    pub fn info_width(&self, s: &Sizes) -> i32 {
        info_width(
            s,
            self.cover,
            self.title
                .map(|t| t + self.artist.map_or(0, |a| s.text_gap + a)),
        )
    }

    /// The room the item takes of the right group: its width and the gap after it.
    pub fn reserve(&self, s: &Sizes) -> i32 {
        self.width + s.after
    }
}

/// The info area's plate: padding, the cover and the gap before the text, the text, padding. 0 without cover and text.
fn info_width(s: &Sizes, cover: bool, text: Option<i32>) -> i32 {
    match (cover, text) {
        (false, None) => 0,
        (cover, text) => {
            let cover_w = if cover { s.cover } else { 0 };
            let gap = if cover && text.is_some() {
                s.cover_gap
            } else {
                0
            };
            2 * s.pad + cover_w + gap + text.unwrap_or(0)
        }
    }
}

/// How the title and the artist share `budget` pixels: the title whole or cut to the budget (and then no artist); the
/// artist whole, cut when at least `min_text` is left for it, else dropped. Nothing when the budget is under `min_text`.
fn fit_text(s: &Sizes, texts: Texts, budget: i32) -> (Option<i32>, Option<i32>) {
    let budget = budget.min(s.text_max);
    if texts.title <= 0 || budget < s.min_text {
        return (None, None);
    }
    if texts.title > budget {
        return (Some(budget), None);
    }
    let left = budget - texts.title - s.text_gap;
    let artist = match texts.artist {
        a if a <= 0 => None,
        a if a <= left => Some(a),
        _ if left >= s.min_text => Some(left),
        _ => None,
    };
    (Some(texts.title), artist)
}

/// What fits into `room` pixels with `beside` pixels kept for what comes after the item (the tray chevron; 0 without a tray
/// row), from the most to the least: the volume slider after the buttons (only when `s.slider` is set); cover, title and
/// artist and the three buttons, down to the title cut to `min_text`; then cover and three buttons; then cover and
/// play/pause; then nothing (`None`). The slider is the first thing dropped: it stays only while everything else is as
/// wide as it would be with all the room there is, so no title or artist is cut for it.
pub fn fit(room: i32, beside: i32, s: &Sizes, cover: bool, texts: Texts) -> Option<Plan> {
    if s.slider > 0 {
        let widest = fit_plain(i32::MAX / 4, 0, s, cover, texts);
        let with = fit_plain(room - s.slider, beside, s, cover, texts);
        if let Some(plan) = with.filter(|p| Some(*p) == widest) {
            return Some(Plan {
                slider: true,
                width: plan.width + s.slider,
                ..plan
            });
        }
    }
    fit_plain(room, beside, s, cover, texts)
}

/// [`fit`] without the slider.
fn fit_plain(room: i32, beside: i32, s: &Sizes, cover: bool, texts: Texts) -> Option<Plan> {
    let free = room - beside - s.after;
    let buttons = |b: Buttons| match b {
        Buttons::All => 3 * s.button,
        Buttons::PlayOnly => s.button,
    };
    // With text: what is not text, then the text gets what is left.
    let with_text = info_width(s, cover, Some(0)) + buttons(Buttons::All);
    let (title, artist) = fit_text(s, texts, free - with_text);
    if let Some(t) = title {
        return Some(Plan {
            cover,
            title,
            artist,
            buttons: Buttons::All,
            slider: false,
            width: with_text + t + artist.map_or(0, |a| s.text_gap + a),
        });
    }
    [Buttons::All, Buttons::PlayOnly]
        .into_iter()
        .map(|b| (b, info_width(s, cover, None) + buttons(b)))
        .find(|(_, w)| *w <= free)
        .map(|(buttons, width)| Plan {
            cover,
            title: None,
            artist: None,
            buttons,
            slider: false,
            width,
        })
}

#[cfg(test)]
mod tests;
