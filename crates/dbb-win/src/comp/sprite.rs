//! One glass shape: a `SpriteVisual` painted by the host backdrop brush through an effect graph,
//! with a rounded `CompositionGeometricClip`.
//!
//! Made by [`GlassTarget::add_sprite`](super::GlassTarget::add_sprite). The sprite's brush is one
//! of:
//!
//! * the effect graph of its [`GlassLook`] over the host backdrop (blur floor σ 29.5 px, the
//!   host backdrop refreshes at about 31 to 35 Hz, so a fast drag behind it shows a glass up to
//!   about 23 ms stale; the backdrop cannot be read back);
//! * an **opaque** colour brush, when [`set_fallback`](GlassSprite::set_fallback) is on
//!   ("transparency effects off", energy saver).
//!
//! Geometry changes per frame go through [`set_rect`](GlassSprite::set_rect): plain property
//! sets, never WinComp keyframe or expression animations (S1a-2: the sprite then moved on 26 % of
//! the frames). Call it from the frame tick, then `commit`.

use windows::{
    core::Interface,
    UI::{
        Color,
        Composition::{
            CompositionBrush, CompositionClip, CompositionGeometry,
            CompositionRoundedRectangleGeometry, Compositor, SpriteVisual, Visual,
        },
    },
};
use windows_numerics::Vector3;

use dbb_glass::RectF;

use super::effect::glass_brush;
use super::error::CompError;
use super::look::GlassLook;
use super::place::{place, Placement, RectMode};
use super::target::vec2;

/// A glass shape on a [`GlassTarget`](super::GlassTarget). Methods take `&mut self`: they keep
/// what they last set and skip property sets that would change nothing.
pub struct GlassSprite {
    compositor: Compositor,
    visual: SpriteVisual,
    /// `visual` as the `Visual` the container's children list takes.
    base: Visual,
    geometry: CompositionRoundedRectangleGeometry,
    backdrop: CompositionBrush,
    look: GlassLook,
    /// The brush for `look` over `backdrop`; built lazily, dropped on `set_look`.
    glass_brush: Option<CompositionBrush>,
    fallback: bool,
    /// What the visual's `IsVisible` is now (a new visual is visible): the property is not set again for the same value.
    visible: bool,
    mode: RectMode,
    bounds: RectF,
    rect: RectF,
    radius: f32,
    /// What the compositor has now.
    placed: Option<Placement>,
}

const EMPTY: RectF = RectF {
    x: 0.0,
    y: 0.0,
    w: 0.0,
    h: 0.0,
};

impl GlassSprite {
    pub(super) fn new(
        compositor: &Compositor,
        backdrop: CompositionBrush,
        look: &GlassLook,
    ) -> Result<Self, CompError> {
        let visual = compositor
            .CreateSpriteVisual()
            .map_err(CompError::at("CreateSpriteVisual"))?;
        let geometry = compositor
            .CreateRoundedRectangleGeometry()
            .map_err(CompError::at("CreateRoundedRectangleGeometry"))?;
        let as_geometry: CompositionGeometry = geometry
            .cast()
            .map_err(CompError::at("geometry as CompositionGeometry"))?;
        let clip = compositor
            .CreateGeometricClipWithGeometry(&as_geometry)
            .map_err(CompError::at("CreateGeometricClipWithGeometry"))?;
        let clip: CompositionClip = clip
            .cast()
            .map_err(CompError::at("clip as CompositionClip"))?;
        visual
            .SetClip(&clip)
            .map_err(CompError::at("sprite.SetClip"))?;
        let base: Visual = visual.cast().map_err(CompError::at("sprite as Visual"))?;
        let mut sprite = Self {
            compositor: compositor.clone(),
            visual,
            base,
            geometry,
            backdrop,
            look: *look,
            glass_brush: None,
            fallback: false,
            visible: true,
            mode: RectMode::Resize,
            bounds: EMPTY,
            rect: EMPTY,
            radius: 0.0,
            placed: None,
        };
        sprite.apply_opacity()?;
        sprite.apply_brush()?;
        sprite.apply_placement()?;
        Ok(sprite)
    }

    pub(super) fn visual(&self) -> &Visual {
        &self.base
    }

    /// The look in use.
    pub fn look(&self) -> &GlassLook {
        &self.look
    }

    /// Changes the look: blur, saturation, veil, opacity, fallback colour. Rebuilds the effect
    /// brush when the graph changed; call it on a setting change, not per frame.
    pub fn set_look(&mut self, look: &GlassLook) -> Result<(), CompError> {
        if *look == self.look {
            return Ok(());
        }
        let graph_changed = look.graph() != self.look.graph();
        let opacity_changed = look.opacity != self.look.opacity;
        self.look = *look;
        if graph_changed {
            self.glass_brush = None;
        }
        if opacity_changed {
            self.apply_opacity()?;
        }
        self.apply_brush()
    }

    /// Switches the opaque fallback colour on or off. DWM does not do it itself: it keeps blurring
    /// when "transparency effects" are off, so the shell calls this from
    /// `SystemEvent::AdvancedEffects` (and once at start when the setting is off).
    pub fn set_fallback(&mut self, on: bool) -> Result<(), CompError> {
        if on == self.fallback {
            return Ok(());
        }
        self.fallback = on;
        self.apply_brush()
    }

    /// True while the fallback colour is shown.
    pub fn fallback(&self) -> bool {
        self.fallback
    }

    /// Shows or hides the sprite: refraction mode hides it and draws the glass itself. Content from
    /// the DirectComposition tree is unaffected.
    pub fn set_visible(&mut self, visible: bool) -> Result<(), CompError> {
        if visible == self.visible {
            return Ok(());
        }
        self.visual
            .SetIsVisible(visible)
            .map_err(CompError::at("sprite.SetIsVisible"))?;
        self.visible = visible;
        Ok(())
    }

    /// How [`set_rect`](Self::set_rect) moves the sprite; the rectangle is applied again.
    pub fn set_mode(&mut self, mode: RectMode) -> Result<(), CompError> {
        if mode == self.mode {
            return Ok(());
        }
        self.mode = mode;
        self.apply_placement()
    }

    /// The largest rectangle the glass will have, window pixels: in [`RectMode::ClipOnly`] the
    /// sprite sits there and only the clip moves. Ignored in [`RectMode::Resize`].
    pub fn set_bounds(&mut self, bounds: RectF) -> Result<(), CompError> {
        self.bounds = bounds;
        if self.mode == RectMode::ClipOnly {
            self.apply_placement()?;
        }
        Ok(())
    }

    /// Places the glass at `rect` (window pixels, fractional edges allowed) with corner `radius`:
    /// size, offset and clip in one go, without rebuilding the brush. In [`RectMode::ClipOnly`]
    /// only the clip changes (two property sets), and the part of `rect` outside the bounds is
    /// not shown.
    pub fn set_rect(&mut self, rect: RectF, radius: f32) -> Result<(), CompError> {
        self.rect = rect;
        self.radius = radius;
        self.apply_placement()
    }

    fn apply_opacity(&self) -> Result<(), CompError> {
        self.visual
            .SetOpacity(self.look.opacity)
            .map_err(CompError::at("sprite.SetOpacity"))
    }

    fn apply_brush(&mut self) -> Result<(), CompError> {
        let brush = if self.fallback {
            let [r, g, b, a] = self.look.fallback;
            let c = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
            self.compositor
                .CreateColorBrushWithColor(Color {
                    A: c(a),
                    R: c(r),
                    G: c(g),
                    B: c(b),
                })
                .and_then(|b| b.cast::<CompositionBrush>())
                .map_err(CompError::at("CreateColorBrushWithColor"))?
        } else if let Some(brush) = &self.glass_brush {
            brush.clone()
        } else {
            let brush = glass_brush(&self.compositor, &self.backdrop, &self.look.graph())?;
            self.glass_brush = Some(brush.clone());
            brush
        };
        self.visual
            .SetBrush(&brush)
            .map_err(CompError::at("sprite.SetBrush"))
    }

    fn apply_placement(&mut self) -> Result<(), CompError> {
        let now = place(self.mode, self.bounds, self.rect, self.radius);
        let old = self.placed;
        let changed = |f: fn(&Placement) -> [f32; 2]| old.is_none_or(|o| f(&o) != f(&now));
        if changed(|p| p.sprite_size) {
            self.visual
                .SetSize(vec2(now.sprite_size))
                .map_err(CompError::at("sprite.SetSize"))?;
        }
        if changed(|p| p.sprite_offset) {
            let [x, y] = now.sprite_offset;
            self.visual
                .SetOffset(Vector3 { X: x, Y: y, Z: 0.0 })
                .map_err(CompError::at("sprite.SetOffset"))?;
        }
        if changed(|p| p.clip_offset) {
            self.geometry
                .SetOffset(vec2(now.clip_offset))
                .map_err(CompError::at("clip.SetOffset"))?;
        }
        if changed(|p| p.clip_size) {
            self.geometry
                .SetSize(vec2(now.clip_size))
                .map_err(CompError::at("clip.SetSize"))?;
        }
        if old.is_none_or(|o| o.radius != now.radius) {
            self.geometry
                .SetCornerRadius(vec2([now.radius, now.radius]))
                .map_err(CompError::at("clip.SetCornerRadius"))?;
        }
        self.placed = Some(now);
        Ok(())
    }
}
