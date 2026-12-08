//! The volume popover (docs/visual-design.md 4, M3): a mute button, a slider with the level in percent, the list of
//! output devices (the default one checked) and a "Sound settings…" row.
//!
//! Windows lets a program switch the default output device only through the undocumented `IPolicyConfig`; we do not use
//! it. The list shows what the system has and which device is the default, and "Sound settings…" opens
//! `ms-settings:sound`, where the user switches.
//!
//! The slider answers a press anywhere on its band and a drag (the popup host captures the mouse, so the drag goes on
//! outside the popover too), and the keys: arrows 2 %, Page Up and Down 10 %, Home 0 %, End 100 %. M mutes. Tab walks
//! the slider, the mute button and the settings row; Enter or Space presses the one that has the focus. The wheel over
//! the popover moves the slider by 2 % a notch (as over the bar item). The state comes
//! from `dbb_win::audio` (read when the popover opens and again on every `external_changed`, which the app calls when
//! the audio worker reports a change); what the popover changes goes through the injected `set_volume` and `set_muted`.
//!
//! The boxes ([`Layout`]), the slider maths and the answers to input are pure and unit-tested; the state, the setters and
//! the opener of the settings page are injected.

use dbb_glass::{Alpha, RectF};
use dbb_win::{
    audio::{self, State},
    backdrop::Rect,
    glyph::{self, Glyph},
    text::TextStyle,
};

use super::{
    accent, measure, pin::Pinnable, plan as plan_of, IRect, Measurer, VK_DOWN, VK_END, VK_ESCAPE,
    VK_HOME, VK_LEFT, VK_NEXT, VK_PRIOR, VK_RETURN, VK_RIGHT, VK_SPACE, VK_TAB, VK_UP,
};
use crate::glass_window::{GlassWindow, Look, QuadSpec};
use crate::menu::style::{self, faded, px, Hc};
use crate::popup::{place, Anchor, CloseReason, Content, Event, Plan, Reply, TimerRequest};
use crate::volume::{glyph_for, stepped, Wheel};

/// What the "Sound settings…" row opens: the Sound page of the Settings app.
pub const SOUND_SETTINGS: &str = "ms-settings:sound";
const SETTINGS_LABEL: &str = "Sound settings…";
const HEADER: &str = "Output";
const NO_DEVICE: &str = "No output device";
/// The widest text the percent box has to hold.
const PERCENT_WIDEST: &str = "100%";

// Sizes at 100 % scale, in device pixels [U: taste]; the glass, its radius, its film, the row height and the text
// sizes are the menus'.
const MIN_W: i32 = 280;
const MAX_W: i32 = 380;
const SLIDER_ROW_H: i32 = 44;
/// The mute button: a square plate with the speaker in it.
const MUTE_BTN: i32 = 30;
const MUTE_ICON: i32 = 20;
const MUTE_INSET: i32 = 4;
const GAP: i32 = 8;
/// The slider's least width when the other rows are narrow.
const TRACK_MIN_W: i32 = 130;
const TRACK_H: i32 = 4;
const THUMB: i32 = 16;
/// More devices than this are left out (the popover would not fit a small screen).
pub const MAX_DEVICES: usize = 8;
const KEY_STEP: i32 = 2;
const PAGE_STEP: i32 = 10;

mod layout;
mod paint;

use layout::next_focus;
pub use layout::{key_target, volume_at, Layout, Target, Widths};

// Slots of the window's content model.
const QUAD_PLATE: usize = 0;
const QUAD_TRACK: usize = 1;
const QUAD_FILL: usize = 2;
const QUAD_THUMB: usize = 3;
const QUAD_MUTE: usize = 4;
const QUAD_SEP: usize = 5; // and the next
const QUAD_CHECK: usize = 10; // MAX_DEVICES slots
const IMAGE_MUTE: usize = 0;
const IMAGE_CHECK: usize = 1;
const TEXT_PERCENT: usize = 0;
const TEXT_HEADER: usize = 1;
const TEXT_SETTINGS: usize = 2;
const TEXT_DEVICE: usize = 3; // MAX_DEVICES slots

/// What the popover reads and does outside itself.
#[derive(Clone, Copy)]
struct Hooks {
    read: fn() -> State,
    set_volume: fn(f32),
    set_muted: fn(bool),
    open_settings: fn(),
}

pub struct Volume {
    state: State,
    layout: Layout,
    anchor: Anchor,
    work: Rect,
    /// The glass rectangle on the screen.
    glass: Rect,
    dpi: u32,
    hc: Hc,
    hover: Option<Target>,
    focus: Option<Target>,
    /// The slider is held: moves set the volume.
    dragging: bool,
    /// The target a press went down on (a click needs the release on it).
    pressed: Option<Target>,
    /// The glyph and size the mute button's image holds.
    uploaded: Option<(Glyph, u32)>,
    check_uploaded: bool,
    /// The wheel's added-up delta (the part of a notch that was turned).
    wheel: Wheel,
    hooks: Hooks,
    measure: Measurer,
}

impl Volume {
    /// The popover under `anchor` on the monitor with work area `work`, showing the system's state now.
    pub fn new(anchor: Anchor, work: Rect, dpi: u32) -> Self {
        let hooks = Hooks {
            read: audio::state,
            set_volume: audio::set_volume,
            set_muted: audio::set_muted,
            open_settings: open_sound_settings,
        };
        Self::with(anchor, work, dpi, hooks, measure)
    }

    fn with(anchor: Anchor, work: Rect, dpi: u32, hooks: Hooks, measure: Measurer) -> Self {
        let state = capped((hooks.read)());
        let layout = layout_of(&state, dpi, measure);
        let glass = place::place(
            anchor,
            (layout.w, layout.h),
            work,
            px(style::ANCHOR_GAP, dpi),
        );
        Self {
            state,
            layout,
            anchor,
            work,
            glass,
            dpi,
            hc: style::system_hc(),
            hover: None,
            focus: None,
            dragging: false,
            pressed: None,
            uploaded: None,
            check_uploaded: false,
            wheel: Wheel::default(),
            hooks,
            measure,
        }
    }

    fn target_at(&self, x: i32, y: i32) -> Option<Target> {
        // The placeholder row of "No output device" is no device.
        self.layout
            .target_at(x - self.glass.left, y - self.glass.top)
            .filter(|t| !matches!(t, Target::Device(i) if *i >= self.state.devices.len()))
    }

    /// Sets the volume to `volume` (0.0 to 1.0): the system through the setter, the popover's copy at once. `true` when
    /// the shown state changed.
    fn set_volume(&mut self, volume: f32) -> bool {
        let percent = (volume.clamp(0.0, 1.0) * 100.0).round() as u32;
        let unmutes = volume > 0.0 && self.state.muted;
        if percent == self.state.percent() && !unmutes {
            return false;
        }
        (self.hooks.set_volume)(volume);
        self.state.volume = volume;
        if volume > 0.0 {
            self.state.muted = false;
        }
        true
    }

    fn toggle_mute(&mut self) -> bool {
        self.state.muted = !self.state.muted;
        (self.hooks.set_muted)(self.state.muted);
        true
    }

    fn press_track(&mut self, x: i32) -> bool {
        let t = self.layout.track;
        self.set_volume(volume_at(x - self.glass.left, t.x, t.w))
    }

    /// Reads the system again; `Some(reply)` for what to do. The list of devices changing makes the popover another size.
    fn reread(&mut self) -> Reply {
        let new = capped((self.hooks.read)());
        if !new.available {
            // The last output device went away: there is nothing left to control.
            return Reply {
                redraw: false,
                close: true,
                timer: TimerRequest::Keep,
            };
        }
        if new == self.state {
            return Reply::IDLE;
        }
        let devices_changed = new.devices != self.state.devices;
        self.state = new;
        if devices_changed {
            self.layout = layout_of(&self.state, self.dpi, self.measure);
            self.glass = place::place(
                self.anchor,
                (self.layout.w, self.layout.h),
                self.work,
                px(style::ANCHOR_GAP, self.dpi),
            );
            self.hover = None;
            self.pressed = None;
        }
        Reply {
            redraw: true,
            close: false,
            timer: TimerRequest::Keep,
        }
    }

    /// Uploads the speaker for the level (when it changed) and the check mark (once per window).
    fn set_glyphs(&mut self, win: &mut GlassWindow) {
        let want = (
            glyph_for(self.state.percent(), self.state.muted),
            px(MUTE_ICON, self.dpi).max(1) as u32,
        );
        if self.uploaded != Some(want) {
            if let Some(img) = glyph::rasterize(want.0, want.1) {
                match win.set_image(IMAGE_MUTE, &img.rgba, want.1, want.1, Alpha::Straight) {
                    Ok(()) => self.uploaded = Some(want),
                    Err(e) => log::warn!("volume popover: glyph {:?}: {e}", want.0),
                }
            }
        }
        if !self.check_uploaded {
            let size = px(style::ICON, self.dpi).max(1) as u32;
            if let Some(img) = glyph::rasterize(Glyph::Check, size) {
                match win.set_image(IMAGE_CHECK, &img.rgba, size, size, Alpha::Straight) {
                    Ok(()) => self.check_uploaded = true,
                    Err(e) => log::warn!("volume popover: check mark: {e}"),
                }
            }
        }
    }
}

/// Only the first [`MAX_DEVICES`] devices are shown.
fn capped(mut state: State) -> State {
    state.devices.truncate(MAX_DEVICES);
    state
}

/// The text styles of the popover: the rows' label and the section header.
fn styles(dpi: u32) -> (TextStyle, TextStyle) {
    let s = style::styles(dpi);
    (s.label, s.header)
}

fn layout_of(state: &State, dpi: u32, measure: Measurer) -> Layout {
    let (label, header) = styles(dpi);
    let widths = Widths {
        percent: measure(PERCENT_WIDEST, &label).0,
        device: state
            .devices
            .iter()
            .map(|d| measure(&d.name, &label).0)
            .chain([measure(NO_DEVICE, &label).0])
            .max()
            .unwrap_or(0),
        action: measure(SETTINGS_LABEL, &label)
            .0
            .max(measure(HEADER, &header).0),
    };
    Layout::new(dpi, widths, state.devices.len())
}

fn open_sound_settings() {
    crate::actions::open_target(SOUND_SETTINGS);
}

impl Content for Volume {
    fn max_levels(&self) -> usize {
        1
    }

    fn plan(&mut self) -> Vec<Plan> {
        vec![plan_of(self.glass, self.dpi)]
    }

    fn paint(&mut self, level: usize, win: &mut GlassWindow, glass: RectF, look: &Look) {
        if level != 0 {
            return;
        }
        let dpi = self.dpi;
        let pal = style::palette(look, &self.hc);
        let (accent, _) = accent(look, &self.hc);
        let origin = [glass.x, glass.y];
        win.set_glass(0, glass, px(style::RADIUS, dpi) as f32);
        self.set_glyphs(win);
        let plated = self.paint_plate(win, origin, &pal);
        self.paint_mute(win, origin, &pal, plated);
        self.paint_track(win, origin, &pal, accent);
        self.paint_level(win, origin, &pal);
        self.paint_separators(win, origin, &pal);
        self.paint_devices(win, origin, &pal);
        self.paint_settings(win, origin, &pal, plated);
    }

    fn event(&mut self, event: Event) -> Reply {
        let mut changed = false;
        match event {
            Event::MouseMove { x, y } => {
                if self.dragging {
                    changed |= self.press_track(x);
                }
                let hit = self.target_at(x, y);
                if hit != self.hover {
                    self.hover = hit;
                    changed = true;
                }
            }
            Event::MouseDown { x, y, primary } => {
                let before = self.pressed;
                // A device row does nothing on a click: it keeps its hover plate, with no pressed colour.
                self.pressed = self
                    .target_at(x, y)
                    .filter(|t| primary && !matches!(t, Target::Device(_)));
                // The plate takes its pressed colour (or goes back to the hover one: another button went down).
                changed |= self.pressed.is_some() || before.is_some();
                if self.pressed == Some(Target::Track) {
                    self.dragging = true;
                    self.focus = Some(Target::Track);
                    self.press_track(x);
                    // The thumb takes the accent while the slider is held, even when the value did not move.
                    changed = true;
                }
            }
            Event::MouseUp { x, y, primary } => {
                if primary && self.dragging {
                    self.dragging = false;
                    changed = true;
                }
                if let Some(pressed) = self.pressed.take() {
                    // The pressed plate goes back to the hover one, whatever the button.
                    changed = true;
                    if primary && self.target_at(x, y) == Some(pressed) {
                        match pressed {
                            Target::Mute => changed |= self.toggle_mute(),
                            Target::Settings => return self.open_settings(),
                            Target::Track | Target::Device(_) => {}
                        }
                    }
                }
            }
            // Nobody will release the button: the press and the slider drag end here.
            Event::CaptureLost => {
                changed |= self.pressed.take().is_some() | std::mem::take(&mut self.dragging);
            }
            Event::Key(vk) => match self.key(vk) {
                Ok(moved) => changed |= moved,
                Err(reply) => return reply,
            },
            // The wheel over the popover moves the slider like the wheel over the bar item does: whole notches of
            // `WHEEL_STEP_PERCENT`, a precision wheel adds up.
            Event::Wheel { delta, .. } => {
                let notches = self.wheel.push(delta);
                if notches != 0 {
                    let target = stepped(self.state.percent(), notches);
                    changed |= self.set_volume(target as f32 / 100.0);
                }
            }
            Event::Char('m' | 'M') => changed |= self.toggle_mute(),
            // The middle button arrives as a non-primary press and Alt is not asked for: nothing else comes.
            Event::Char(_)
            | Event::Timer
            | Event::MiddleDown { .. }
            | Event::MiddleUp { .. }
            | Event::AltUp
            | Event::Frame { .. }
            | Event::KeyRepeat(_) => {}
        }
        Reply {
            redraw: changed,
            close: false,
            timer: TimerRequest::Keep,
        }
    }

    fn external_changed(&mut self) -> Reply {
        // A drag owns the value while it lasts: the echo of our own change would only make the thumb jitter.
        if self.dragging {
            return Reply::IDLE;
        }
        self.reread()
    }

    fn closed(&mut self, _: CloseReason) {}
}

impl Pinnable for Volume {
    fn id(&self) -> &'static str {
        "volume"
    }

    fn pin_rect(&self) -> IRect {
        self.layout.pin
    }
}

impl Volume {
    /// A key: `Ok(changed)` to go on with the reply built from it, `Err(reply)` to answer at once (close, open settings).
    fn key(&mut self, vk: u32) -> Result<bool, Reply> {
        let mut changed = false;
        match vk {
            VK_ESCAPE => {
                return Err(Reply {
                    redraw: false,
                    close: true,
                    timer: TimerRequest::Keep,
                })
            }
            VK_TAB => {
                self.focus = Some(next_focus(self.focus));
                changed = true;
            }
            VK_RETURN | VK_SPACE => match self.focus {
                Some(Target::Mute) => changed |= self.toggle_mute(),
                Some(Target::Settings) => return Err(self.open_settings()),
                _ => {}
            },
            _ => {
                if let Some(percent) = key_target(vk, self.state.percent()) {
                    changed |= self.set_volume(percent as f32 / 100.0);
                }
            }
        }
        Ok(changed)
    }

    fn open_settings(&mut self) -> Reply {
        (self.hooks.open_settings)();
        Reply {
            redraw: false,
            close: true,
            timer: TimerRequest::Keep,
        }
    }
}

#[cfg(test)]
mod tests;
