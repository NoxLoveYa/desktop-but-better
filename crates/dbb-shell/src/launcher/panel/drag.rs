//! Reordering the pinned tiles by dragging (`docs/start-launcher.md` 8.3, 11.5 L15): a press on a tile, a move past a
//! small threshold lifts it (110 %, it follows the pointer), the other tiles slide to make room (150 ms), a release drops
//! it (`Session::move_pin`), Esc or a lost capture cancels. Pure: the preview order lives here and the session only
//! hears of a finished drop, so a cancel needs no undo.

use dbb_launcher::layout::RectI;

/// The slide of a tile to its new place, in the frame clock's 100 ns units.
const SLIDE_TICKS: i64 = 150 * 10_000;
/// The scale of the lifted tile.
pub(super) const LIFT_SCALE: f32 = 1.10;

/// Where one tile is drawn, as an offset from its own place.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct TilePlace {
    pub dx: f32,
    pub dy: f32,
    pub scale: f32,
    pub lifted: bool,
}

impl TilePlace {
    pub(super) const REST: TilePlace = TilePlace {
        dx: 0.0,
        dy: 0.0,
        scale: 1.0,
        lifted: false,
    };
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State {
    Idle,
    /// The button is down on `tile` at (`x`, `y`), `grab` from the tile's top left; nothing moved far enough yet.
    Pressed {
        tile: usize,
        x: i32,
        y: i32,
        grab: (i32, i32),
    },
    Dragging {
        from: usize,
        over: usize,
        x: i32,
        y: i32,
        grab: (i32, i32),
    },
}

/// A tile on its way from one place to another.
#[derive(Clone, Copy, Debug)]
struct Slide {
    tile: usize,
    from: usize,
    to: usize,
    /// Set by the first tick of the clock after the slide began.
    start: Option<i64>,
}

#[derive(Debug)]
pub(super) struct Drag {
    state: State,
    slides: Vec<Slide>,
    /// Pixels the pointer must travel before a press becomes a drag.
    threshold: i32,
    /// The clock's last tick.
    now: i64,
}

/// The place tile `tile` has while `from` is dragged over place `over`: the dragged tile takes `over`, the ones between
/// close the gap.
fn place_of(tile: usize, from: usize, over: usize) -> usize {
    if tile == from {
        over
    } else if from < over && tile > from && tile <= over {
        tile - 1
    } else if over < from && tile >= over && tile < from {
        tile + 1
    } else {
        tile
    }
}

impl Drag {
    pub(super) fn new(threshold: i32) -> Self {
        Self {
            state: State::Idle,
            slides: Vec::new(),
            threshold: threshold.max(1),
            now: 0,
        }
    }

    /// The left button went down on `tile` (`rect`: where it is).
    pub(super) fn press(&mut self, tile: usize, x: i32, y: i32, rect: RectI) {
        self.state = State::Pressed {
            tile,
            x,
            y,
            grab: (x - rect.left, y - rect.top),
        };
        self.slides.clear();
    }

    /// The tile the button is down on, whether it moved or not.
    pub(super) fn pressed(&self) -> Option<usize> {
        match self.state {
            State::Pressed { tile, .. } => Some(tile),
            State::Dragging { from, .. } => Some(from),
            State::Idle => None,
        }
    }

    pub(super) fn dragging(&self) -> bool {
        matches!(self.state, State::Dragging { .. })
    }

    /// The pointer moved to (`x`, `y`); `over`: the tile under it. Whether the picture changed.
    pub(super) fn moved(&mut self, x: i32, y: i32, over: Option<usize>, tiles: usize) -> bool {
        match self.state {
            State::Idle => false,
            State::Pressed {
                tile,
                x: x0,
                y: y0,
                grab,
            } => {
                if (x - x0).abs().max((y - y0).abs()) < self.threshold {
                    return false;
                }
                self.state = State::Dragging {
                    from: tile,
                    over: tile,
                    x,
                    y,
                    grab,
                };
                true
            }
            State::Dragging {
                from,
                over: was,
                grab,
                ..
            } => {
                let now_over = over.filter(|o| *o < tiles).unwrap_or(was);
                if now_over != was {
                    self.begin_slides(from, was, now_over, tiles);
                }
                self.state = State::Dragging {
                    from,
                    over: now_over,
                    x,
                    y,
                    grab,
                };
                true
            }
        }
    }

    /// Tiles whose place changes with the dragged one over `new` instead of `old` start a slide from where they are.
    fn begin_slides(&mut self, from: usize, old: usize, new: usize, tiles: usize) {
        for tile in (0..tiles).filter(|t| *t != from) {
            let (a, b) = (place_of(tile, from, old), place_of(tile, from, new));
            if a == b {
                continue;
            }
            // A tile still sliding goes on from the place it is heading to; the picture jumps at most one slot.
            self.slides.retain(|s| s.tile != tile);
            self.slides.push(Slide {
                tile,
                from: a,
                to: b,
                start: None,
            });
        }
    }

    /// The button went up: the finished drop `(from, to)`, if the tile moved to another place. Ends the drag.
    pub(super) fn release(&mut self) -> Option<(usize, usize)> {
        let drop = match self.state {
            State::Dragging { from, over, .. } if from != over => Some((from, over)),
            _ => None,
        };
        self.cancel();
        drop
    }

    /// Esc, a lost capture, a changed list: the drag is over and the order stays. Whether there was one.
    pub(super) fn cancel(&mut self) -> bool {
        let was = self.state != State::Idle;
        self.state = State::Idle;
        self.slides.clear();
        was
    }

    /// A tick of the frame clock; whether a slide is on screen. Finished slides go.
    pub(super) fn tick(&mut self, now: i64) -> bool {
        self.now = now;
        if now == i64::MAX {
            let any = !self.slides.is_empty();
            self.slides.clear();
            return any;
        }
        for s in &mut self.slides {
            s.start.get_or_insert(now);
        }
        let before = self.slides.len();
        self.slides.retain(|s| {
            s.start
                .is_some_and(|t0| now.saturating_sub(t0) < SLIDE_TICKS)
        });
        before > 0
    }

    pub(super) fn sliding(&self) -> bool {
        !self.slides.is_empty()
    }

    /// Where each of the `tiles` tiles is drawn now; `rect(i)` is the place `i`.
    pub(super) fn places(
        &self,
        tiles: usize,
        rect: &dyn Fn(usize) -> Option<RectI>,
    ) -> Vec<TilePlace> {
        let mut out = vec![TilePlace::REST; tiles];
        let State::Dragging {
            from,
            over,
            x,
            y,
            grab,
        } = self.state
        else {
            return out;
        };
        let at = |slot: usize| rect(slot).map(|r| (r.left as f32, r.top as f32));
        for (tile, place) in out.iter_mut().enumerate() {
            let Some((own_x, own_y)) = at(tile) else {
                continue;
            };
            if tile == from {
                *place = TilePlace {
                    dx: (x - grab.0) as f32 - own_x,
                    dy: (y - grab.1) as f32 - own_y,
                    scale: LIFT_SCALE,
                    lifted: true,
                };
                continue;
            }
            let (to_x, to_y) = at(place_of(tile, from, over)).unwrap_or((own_x, own_y));
            let (fx, fy) = match self.slides.iter().find(|s| s.tile == tile) {
                Some(s) => {
                    let k = self.progress(s);
                    let (ax, ay) = at(s.from).unwrap_or((to_x, to_y));
                    (ax + (to_x - ax) * k, ay + (to_y - ay) * k)
                }
                None => (to_x, to_y),
            };
            place.dx = fx - own_x;
            place.dy = fy - own_y;
        }
        out
    }

    /// How far a slide is, eased out.
    fn progress(&self, s: &Slide) -> f32 {
        let Some(t0) = s.start else {
            return 0.0;
        };
        let t = (self.now.saturating_sub(t0).max(0) as f32 / SLIDE_TICKS as f32).min(1.0);
        1.0 - (1.0 - t).powi(3)
    }
}

#[cfg(test)]
mod tests;
