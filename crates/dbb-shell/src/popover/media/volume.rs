//! The volume row of the media popover (docs/media-player.md 6.1): the speaker (a mute toggle), a slider and the level.
//! It sets the volume of the app behind the shown session (`crate::media::volume`), or the system's when the app has no
//! audio session (the level then says "System"). The slider looks and steps like the volume popover's.

use dbb_glass::RectF;
use dbb_win::text::TextStyle;

use super::layout::{Target, THUMB};
use super::model::{Act, Snap};
use super::paint::{centred, put_in, solid, Ink};
use super::slots::*;
use super::Media;
use crate::glass_window::GlassWindow;
use crate::media::volume::{Level, Scope};
use crate::menu::style::{faded, px};
use crate::popover::{
    IRect, VK_DOWN, VK_END, VK_HOME, VK_LEFT, VK_NEXT, VK_PRIOR, VK_RIGHT, VK_UP, Z_ICON, Z_MARK,
};
use crate::volume::{glyph_for, stepped};

/// What an arrow key and a page key change, in percent (the volume popover's).
const KEY_STEP: i32 = 2;
const PAGE_STEP: i32 = 10;

/// The volume (0.0 to 1.0, whole percent) for a pointer at glass x `x` on a track from `left` for `width` pixels: the
/// ends and everything beyond them are 0 and 100 %.
pub(super) fn volume_at(x: i32, left: i32, width: i32) -> f32 {
    if width <= 0 {
        return 0.0;
    }
    let fraction = (f64::from(x - left) / f64::from(width)).clamp(0.0, 1.0);
    (fraction * 100.0).round() as f32 / 100.0
}

/// Where the thumb's centre is (glass x) for `percent` on a track from `left` for `width` pixels.
pub(super) fn thumb_x(percent: u32, left: i32, width: i32) -> f32 {
    left as f32 + width as f32 * percent.min(100) as f32 / 100.0
}

/// The level in whole percent.
pub(super) fn percent_of(level: &Level) -> u32 {
    (level.volume.clamp(0.0, 1.0) * 100.0).round() as u32
}

/// The percent a key sets from `percent`; `None` for a key the slider does not use.
pub(super) fn key_target(vk: u32, percent: u32) -> Option<u32> {
    let by = |d: i32| (percent as i32 + d).clamp(0, 100) as u32;
    match vk {
        VK_LEFT | VK_DOWN => Some(by(-KEY_STEP)),
        VK_RIGHT | VK_UP => Some(by(KEY_STEP)),
        VK_NEXT => Some(by(-PAGE_STEP)),
        VK_PRIOR => Some(by(PAGE_STEP)),
        VK_HOME => Some(0),
        VK_END => Some(100),
        _ => None,
    }
}

/// The text right of the slider: "43 %"; "System 43 %" when the level is the output device's.
pub(super) fn level_text(level: &Level) -> String {
    let percent = percent_of(level);
    match level.scope {
        Scope::App => format!("{percent}%"),
        Scope::System => format!("System {percent}%"),
    }
}

impl Media {
    /// The speaker, the track with its fill and thumb, and the level; absent without a level.
    pub(super) fn paint_volume(&mut self, win: &mut GlassWindow, ink: Ink, snap: &Snap) {
        let Some(level) = snap.volume.filter(|_| self.layout.shape.volume) else {
            for q in [Q_MUTE, Q_VTRACK, Q_VFILL, Q_VTHUMB] {
                win.clear_quad(q);
            }
            win.clear_text(T_LEVEL);
            return;
        };
        let percent = percent_of(&level);
        let enabled = self.enabled(Target::Mute);
        self.paint_glyph(
            win,
            ink,
            Target::Mute,
            (Q_MUTE, I_MUTE),
            (glyph_for(percent, level.muted), GLYPH_MUTE),
            ink.glyph(Target::Mute, enabled, true),
        );
        let t = self.layout.vtrack;
        let radius = t.h as f32 / 2.0;
        win.set_quad(
            Q_VTRACK,
            solid(Z_MARK, ink.at(t), radius, faded(ink.pal.text, 0.22), None),
        );
        let cx = thumb_x(percent, t.x, t.w);
        let filled = if level.muted { ink.pal.dim } else { ink.accent };
        let fill = RectF {
            w: (cx - t.x as f32).max(0.0),
            ..ink.at(t)
        };
        if fill.w > 0.0 {
            win.set_quad(Q_VFILL, solid(Z_MARK + 1, fill, radius, filled, None));
        } else {
            win.clear_quad(Q_VFILL);
        }
        let side = px(THUMB, self.dpi) as f32;
        let ring = self.focus == Some(Target::Volume) || self.vdrag;
        let thumb = centred(ink.origin, [cx, t.y as f32 + t.h as f32 / 2.0], side, side);
        let fill = if ring { ink.accent } else { ink.pal.text };
        win.set_quad(Q_VTHUMB, solid(Z_ICON, thumb, side / 2.0, fill, None));
        let style = TextStyle::regular(px(LEVEL_PX as i32, self.dpi).max(1) as u32);
        let text = level_text(&level);
        let room = self.layout.level;
        let w = crate::popover::measure(&text, &style).0.min(room.w);
        let right = IRect {
            x: room.x + room.w - w,
            w,
            ..room
        };
        put_in(
            win,
            ink,
            T_LEVEL,
            &text,
            style,
            right,
            faded(ink.pal.text, 0.76),
        );
    }

    /// The shown level as the UI knows it.
    pub(super) fn level(&self) -> Option<Level> {
        self.snap.as_ref().and_then(|s| s.volume)
    }

    /// Sets the volume (0.0 to 1.0): drawn at once (the worker's answer comes later) and sent. `true` when it changed.
    pub(super) fn set_level(&mut self, volume: f32) -> bool {
        let volume = (volume.clamp(0.0, 1.0) * 100.0).round() / 100.0;
        let Some(level) = self.snap.as_mut().and_then(|s| s.volume.as_mut()) else {
            return false;
        };
        if level.volume == volume && (volume == 0.0 || !level.muted) {
            return false;
        }
        level.volume = volume;
        if volume > 0.0 {
            level.muted = false;
        }
        (self.hooks.act)(Act::SetVolume(volume));
        true
    }

    /// The speaker: mutes, or unmutes.
    pub(super) fn toggle_mute(&mut self) -> bool {
        let Some(level) = self.snap.as_mut().and_then(|s| s.volume.as_mut()) else {
            return false;
        };
        level.muted = !level.muted;
        let muted = level.muted;
        (self.hooks.act)(Act::SetMuted(muted));
        true
    }

    /// The slider's thumb goes to screen column `x`. `true` when the volume changed.
    pub(super) fn volume_drag_to(&mut self, x: i32) -> bool {
        let t = self.layout.vtrack;
        self.set_level(volume_at(x - self.glass.left, t.x, t.w))
    }

    /// A key while the slider has the focus: `Some(changed)` when it is one of the slider's.
    pub(super) fn volume_key(&mut self, vk: u32) -> Option<bool> {
        let percent = percent_of(&self.level()?);
        let target = key_target(vk, percent)?;
        Some(self.set_level(target as f32 / 100.0))
    }

    /// The wheel over the volume row moves the volume by whole notches (a precision wheel adds up).
    pub(super) fn volume_wheel(&mut self, x: i32, y: i32, delta: i32) -> bool {
        if !self.over_volume_row(x, y) {
            return false;
        }
        let Some(level) = self.level() else {
            return false;
        };
        let notches = self.wheel.push(delta);
        notches != 0 && self.set_level(stepped(percent_of(&level), notches) as f32 / 100.0)
    }

    /// The pointer (screen pixels) is in the volume row: the speaker, the slider or the level, as high as the row.
    fn over_volume_row(&self, x: i32, y: i32) -> bool {
        let (x, y) = (x - self.glass.left, y - self.glass.top);
        let row = self.layout.slider;
        self.layout.shape.volume && x >= 0 && x < self.layout.w && y >= row.y && y < row.y + row.h
    }
}
