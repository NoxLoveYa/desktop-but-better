//! What a glass window shows above its glass, as a CPU model: images (icons, text), quads that place them, and the
//! glass pieces themselves. The model holds no GPU object (docs/shell-design.md 5.5): after a device loss the window
//! builds a new scene from it. The GPU side (`gpu.rs`) copies the model into a `Scene` on every draw; the scene's own
//! equality checks make an unchanged item free.
//!
//! Slots: the caller numbers its images, quads and text labels itself (the dock uses one per icon, the top bar one per
//! island item). Text labels take their own slot space and make an image and a quad from it.

use std::collections::BTreeMap;

use dbb_glass::{Alpha, Fill, RectF};
use dbb_win::text::{self, TextError, TextStyle};

/// Where an image or a quad lives: a caller's slot, or one made for a text label.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Slot {
    User(usize),
    Text(usize),
    TextShadow(usize),
}

/// A quad: a rounded rectangle, filled, optionally textured with an image slot. Pixel = image texel (white without an
/// image) * fill * coverage * opacity, in window pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct QuadSpec {
    /// Stacking above the glass (higher draws later). Glass pieces sit at 0 and up; content should use 100 and up.
    pub z: i32,
    pub rect: RectF,
    pub radius: f32,
    pub fill: Fill,
    /// A slot given to [`Content::set_image`]; a slot with no image draws the fill alone.
    pub image: Option<usize>,
    pub opacity: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct ImageData {
    pub rgba: Vec<u8>,
    pub size: [u32; 2],
    pub alpha: Alpha,
    /// Bumped on every change, so the GPU side knows when to upload again.
    pub version: u64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct QuadData {
    pub z: i32,
    pub rect: RectF,
    pub radius: f32,
    pub fill: Fill,
    pub image: Option<Slot>,
    pub opacity: f32,
}

/// One piece of glass in window pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct PieceData {
    pub rect: RectF,
    pub radius: f32,
    /// `Some`: the sprite stays at these bounds and only its clip follows `rect` (the magnifying dock).
    pub bounds: Option<RectF>,
    /// A flat panel (the top bar's full-width strip): the body of the glass without its edge. No rim, no glow, no dark
    /// line, no shadow, no lens; in option B no overlay at all, so the piece may touch the window's edges.
    pub flat: bool,
    /// Refraction: the glass reads the plain backdrop, not the pieces under it (`Scene::set_reads_backdrop`). The top
    /// bar's plates over its strip, and plates beside each other, would otherwise each be a dependent glass.
    pub reads_backdrop: bool,
}

/// A line of text above the glass.
#[derive(Clone, Copy, Debug)]
pub struct TextSpec<'a> {
    pub text: &'a str,
    pub style: TextStyle,
    /// Top-left of the text image, window pixels.
    pub origin: [f32; 2],
    /// Straight RGBA the white coverage is tinted with.
    pub colour: [f32; 4],
    /// The quad is at `z`, its shadow (when the style has one) at `z - 1`.
    pub z: i32,
    pub opacity: f32,
    /// Straight RGBA of the shadow, used when `style.shadow` is set.
    pub shadow_colour: [f32; 4],
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct TextKey {
    text: String,
    style: TextStyle,
}

/// What a text slot was rasterised from, and where its shadow image lies against the text image.
struct TextState {
    key: TextKey,
    shadow_origin: [i32; 2],
}

/// The model of one glass window's content.
#[derive(Default)]
pub struct Content {
    pub(super) pieces: Vec<PieceData>,
    pub(super) images: BTreeMap<Slot, ImageData>,
    pub(super) quads: BTreeMap<Slot, QuadData>,
    texts: BTreeMap<usize, TextState>,
    stamp: u64,
}

impl Content {
    fn next_version(&mut self) -> u64 {
        self.stamp += 1;
        self.stamp
    }

    /// Puts glass piece `i` at `rect` with corner `radius`, growing the list with empty pieces when `i` is past its
    /// end. Returns `true` when something changed.
    pub fn set_piece(&mut self, i: usize, rect: RectF, radius: f32) -> bool {
        if self.pieces.len() <= i {
            let empty = PieceData {
                rect: RectF {
                    x: 0.0,
                    y: 0.0,
                    w: 0.0,
                    h: 0.0,
                },
                radius: 0.0,
                bounds: None,
                flat: false,
                reads_backdrop: false,
            };
            self.pieces.resize(i + 1, empty);
        }
        let new = PieceData {
            rect,
            radius,
            ..self.pieces[i]
        };
        let changed = self.pieces[i] != new;
        self.pieces[i] = new;
        changed
    }

    /// Makes piece `i` a flat panel (see [`PieceData::flat`]) or a normal glass again. Returns `true` when something
    /// changed; a piece that does not exist yet is left alone.
    pub fn set_piece_flat(&mut self, i: usize, flat: bool) -> bool {
        match self.pieces.get_mut(i) {
            Some(p) if p.flat != flat => {
                p.flat = flat;
                true
            }
            _ => false,
        }
    }

    /// Piece `i` reads the plain backdrop in refraction, whatever pieces lie under it (see [`PieceData::reads_backdrop`]).
    /// Returns `true` when something changed; a piece that does not exist yet is left alone.
    pub fn set_piece_reads_backdrop(&mut self, i: usize, reads: bool) -> bool {
        match self.pieces.get_mut(i) {
            Some(p) if p.reads_backdrop != reads => {
                p.reads_backdrop = reads;
                true
            }
            _ => false,
        }
    }

    /// Fixes the largest rectangle piece `i` will have: its sprite then stays still and only its clip follows
    /// `set_piece` (`None`: the sprite follows the rectangle). Returns `true` when something changed.
    pub fn set_piece_bounds(&mut self, i: usize, bounds: Option<RectF>) -> bool {
        match self.pieces.get_mut(i) {
            Some(p) if p.bounds != bounds => {
                p.bounds = bounds;
                true
            }
            _ => false,
        }
    }

    /// Keeps the first `n` pieces. Returns `true` when pieces were dropped.
    pub fn truncate_pieces(&mut self, n: usize) -> bool {
        let dropped = self.pieces.len() > n;
        self.pieces.truncate(n);
        dropped
    }

    pub fn piece_count(&self) -> usize {
        self.pieces.len()
    }

    /// Drops the images, quads and text labels (not the glass pieces). The version stamp goes on counting, so an image
    /// put in a slot later never has the version of one the GPU side still holds for it.
    pub fn clear_overlay(&mut self) -> bool {
        let any = !(self.images.is_empty() && self.quads.is_empty() && self.texts.is_empty());
        self.images.clear();
        self.quads.clear();
        self.texts.clear();
        any
    }

    /// Adds or replaces an image (`w * h * 4` bytes). Replacing it with the same pixels does nothing. A wrong length
    /// is refused, so the GPU side never sees one.
    pub fn set_image(
        &mut self,
        slot: usize,
        rgba: &[u8],
        w: u32,
        h: u32,
        alpha: Alpha,
    ) -> Result<bool, String> {
        self.put_image(Slot::User(slot), rgba, w, h, alpha)
    }

    fn put_image(
        &mut self,
        slot: Slot,
        rgba: &[u8],
        w: u32,
        h: u32,
        alpha: Alpha,
    ) -> Result<bool, String> {
        if w == 0 || h == 0 || rgba.len() as u64 != u64::from(w) * u64::from(h) * 4 {
            return Err(format!("image {slot:?}: {} bytes for {w}x{h}", rgba.len()));
        }
        if let Some(old) = self.images.get(&slot) {
            if old.size == [w, h] && old.alpha == alpha && old.rgba == rgba {
                return Ok(false);
            }
        }
        let version = self.next_version();
        self.images.insert(
            slot,
            ImageData {
                rgba: rgba.to_vec(),
                size: [w, h],
                alpha,
                version,
            },
        );
        Ok(true)
    }

    /// Removes an image. Quads that still name the slot draw their fill alone.
    pub fn clear_image(&mut self, slot: usize) -> bool {
        self.images.remove(&Slot::User(slot)).is_some()
    }

    pub fn set_quad(&mut self, slot: usize, q: QuadSpec) -> bool {
        self.put_quad(
            Slot::User(slot),
            QuadData {
                z: q.z,
                rect: q.rect,
                radius: q.radius,
                fill: q.fill,
                image: q.image.map(Slot::User),
                opacity: q.opacity,
            },
        )
    }

    fn put_quad(&mut self, slot: Slot, q: QuadData) -> bool {
        self.quads.insert(slot, q) != Some(q)
    }

    pub fn clear_quad(&mut self, slot: usize) -> bool {
        self.quads.remove(&Slot::User(slot)).is_some()
    }

    /// Shows `t` in text slot `slot`: rasterised again only when the text or style changed; moving or recolouring it
    /// only moves the quad. An empty line clears the slot. Fails when GDI refuses (the slot is then cleared).
    pub fn set_text(&mut self, slot: usize, t: &TextSpec<'_>) -> Result<bool, TextError> {
        let key = TextKey {
            text: t.text.to_string(),
            style: t.style,
        };
        let mut changed = false;
        let fresh = self.texts.get(&slot).is_none_or(|s| s.key != key)
            || !self.images.contains_key(&Slot::Text(slot));
        if fresh {
            let image = match text::rasterize(t.text, t.style) {
                Ok(i) => i,
                Err(e) => {
                    self.clear_text(slot);
                    return Err(e);
                }
            };
            let [w, h] = image.size;
            // The sizes come from GDI itself, so a refusal here would be a bug: treat it as one.
            changed |= self
                .put_image(Slot::Text(slot), &image.rgba, w, h, Alpha::Straight)
                .map_err(|_| TextError::Gdi)?;
            let mut shadow_origin = [0, 0];
            match &image.shadow {
                Some(s) => {
                    changed |= self
                        .put_image(
                            Slot::TextShadow(slot),
                            &s.rgba,
                            s.size[0],
                            s.size[1],
                            Alpha::Straight,
                        )
                        .map_err(|_| TextError::Gdi)?;
                    shadow_origin = s.origin;
                }
                None => changed |= self.drop_text_part(Slot::TextShadow(slot)),
            }
            self.texts.insert(slot, TextState { key, shadow_origin });
        }
        // Geometry and colour follow the call even when the pixels stay.
        let size = self
            .images
            .get(&Slot::Text(slot))
            .map_or([0, 0], |i| i.size);
        let q = self.text_quad(Slot::Text(slot), t.origin, size, t.z, t.colour, t.opacity);
        changed |= self.put_quad(Slot::Text(slot), q);
        if let (Some(state), Some(shadow)) = (
            self.texts.get(&slot),
            self.images.get(&Slot::TextShadow(slot)),
        ) {
            let at = [
                t.origin[0] + state.shadow_origin[0] as f32,
                t.origin[1] + state.shadow_origin[1] as f32,
            ];
            let q = self.text_quad(
                Slot::TextShadow(slot),
                at,
                shadow.size,
                t.z - 1,
                t.shadow_colour,
                t.opacity,
            );
            changed |= self.put_quad(Slot::TextShadow(slot), q);
        }
        Ok(changed)
    }

    fn text_quad(
        &self,
        image: Slot,
        at: [f32; 2],
        size: [u32; 2],
        z: i32,
        colour: [f32; 4],
        opacity: f32,
    ) -> QuadData {
        QuadData {
            z,
            rect: RectF {
                x: at[0],
                y: at[1],
                w: size[0] as f32,
                h: size[1] as f32,
            },
            radius: 0.0,
            fill: Fill::Solid(colour),
            image: Some(image),
            opacity,
        }
    }

    fn drop_text_part(&mut self, slot: Slot) -> bool {
        let a = self.images.remove(&slot).is_some();
        let b = self.quads.remove(&slot).is_some();
        a || b
    }

    /// Removes a text label.
    pub fn clear_text(&mut self, slot: usize) -> bool {
        self.texts.remove(&slot);
        let a = self.drop_text_part(Slot::Text(slot));
        let b = self.drop_text_part(Slot::TextShadow(slot));
        a || b
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dbb_win::text::{Shadow, TextStyle};

    fn rect(x: f32, w: f32) -> RectF {
        RectF {
            x,
            y: 5.0,
            w,
            h: 32.0,
        }
    }

    fn quad(image: Option<usize>) -> QuadSpec {
        QuadSpec {
            z: 100,
            rect: rect(10.0, 20.0),
            radius: 4.0,
            fill: Fill::Solid([1.0; 4]),
            image,
            opacity: 1.0,
        }
    }

    #[test]
    fn a_piece_changes_only_when_its_rectangle_or_radius_does() {
        let mut c = Content::default();
        assert!(
            c.set_piece(1, rect(6.0, 220.0), 16.0),
            "a new piece, past the end"
        );
        assert_eq!(c.piece_count(), 2, "piece 0 is an empty placeholder");
        assert!(!c.set_piece(1, rect(6.0, 220.0), 16.0));
        assert!(c.set_piece(1, rect(6.0, 221.0), 16.0));
        assert!(c.set_piece(1, rect(6.0, 221.0), 15.0));
        assert!(c.truncate_pieces(1));
        assert!(!c.truncate_pieces(5));
    }

    #[test]
    fn piece_bounds_survive_a_rectangle_change() {
        let mut c = Content::default();
        c.set_piece(0, rect(10.0, 100.0), 16.0);
        assert!(c.set_piece_bounds(0, Some(rect(0.0, 160.0))));
        assert!(!c.set_piece_bounds(0, Some(rect(0.0, 160.0))));
        c.set_piece(0, rect(10.0, 120.0), 16.0);
        assert_eq!(c.pieces[0].bounds, Some(rect(0.0, 160.0)));
        assert!(!c.set_piece_bounds(3, None), "no such piece");
    }

    #[test]
    fn an_image_is_uploaded_again_only_when_its_pixels_change() {
        let mut c = Content::default();
        let a = vec![255u8; 4 * 4 * 4];
        assert_eq!(c.set_image(0, &a, 4, 4, Alpha::Straight), Ok(true));
        let v = c.images[&Slot::User(0)].version;
        assert_eq!(c.set_image(0, &a, 4, 4, Alpha::Straight), Ok(false));
        assert_eq!(c.images[&Slot::User(0)].version, v);
        let b = vec![0u8; 4 * 4 * 4];
        assert_eq!(c.set_image(0, &b, 4, 4, Alpha::Straight), Ok(true));
        assert!(c.images[&Slot::User(0)].version > v);
        assert!(c.clear_image(0) && !c.clear_image(0));
    }

    #[test]
    fn a_wrong_sized_image_is_refused_and_the_old_one_stays() {
        let mut c = Content::default();
        let a = vec![9u8; 2 * 2 * 4];
        c.set_image(0, &a, 2, 2, Alpha::Straight).unwrap();
        assert!(c.set_image(0, &[0; 15], 2, 2, Alpha::Straight).is_err());
        assert!(c.set_image(0, &[], 0, 0, Alpha::Straight).is_err());
        assert_eq!(c.images[&Slot::User(0)].rgba, a);
    }

    #[test]
    fn a_quad_changes_only_when_its_values_do() {
        let mut c = Content::default();
        assert!(c.set_quad(3, quad(Some(1))));
        assert!(!c.set_quad(3, quad(Some(1))));
        assert!(c.set_quad(
            3,
            QuadSpec {
                opacity: 0.5,
                ..quad(Some(1))
            }
        ));
        assert_eq!(c.quads[&Slot::User(3)].image, Some(Slot::User(1)));
        assert!(c.clear_quad(3) && !c.clear_quad(3));
    }

    /// GDI is there on every Windows machine that builds this; the line is drawn once, then only moved.
    #[test]
    fn text_is_rasterised_once_and_then_only_moved() {
        let mut c = Content::default();
        let t = |x: f32, colour: [f32; 4]| TextSpec {
            text: "Fri 4 Dec 21:42",
            style: TextStyle::regular(13),
            origin: [x, 8.0],
            colour,
            z: 120,
            opacity: 1.0,
            shadow_colour: [0.0, 0.0, 0.0, 0.4],
        };
        assert_eq!(c.set_text(0, &t(10.0, [1.0; 4])), Ok(true));
        let v = c.images[&Slot::Text(0)].version;
        let q = c.quads[&Slot::Text(0)];
        assert_eq!((q.rect.x, q.z, q.image), (10.0, 120, Some(Slot::Text(0))));
        assert!(q.rect.w > 20.0 && q.rect.h > 5.0);
        // Same text and style at another place and colour: the quad moves, the image stays.
        assert_eq!(c.set_text(0, &t(30.0, [0.5; 4])), Ok(true));
        assert_eq!(c.images[&Slot::Text(0)].version, v);
        assert_eq!(c.quads[&Slot::Text(0)].rect.x, 30.0);
        assert_eq!(c.set_text(0, &t(30.0, [0.5; 4])), Ok(false));
        // Other text: a new image.
        let other = TextSpec {
            text: "Mon 7 Dec 09:05",
            ..t(30.0, [0.5; 4])
        };
        assert_eq!(c.set_text(0, &other), Ok(true));
        assert!(c.images[&Slot::Text(0)].version > v);
        // An empty line clears the slot.
        assert!(c.set_text(0, &TextSpec { text: "", ..other }).is_err());
        assert!(!c.images.contains_key(&Slot::Text(0)) && !c.quads.contains_key(&Slot::Text(0)));
    }

    #[test]
    fn a_text_shadow_is_a_second_image_and_a_quad_just_below() {
        let mut c = Content::default();
        let style = TextStyle::semibold(12).with_shadow(Shadow {
            offset: [0, 1],
            blur: 2,
        });
        let spec = TextSpec {
            text: "Finder",
            style,
            origin: [20.0, 10.0],
            colour: [1.0; 4],
            z: 130,
            opacity: 1.0,
            shadow_colour: [0.0, 0.0, 0.0, 0.5],
        };
        assert_eq!(c.set_text(2, &spec), Ok(true));
        let shadow = c.quads[&Slot::TextShadow(2)];
        assert_eq!(
            (shadow.z, shadow.image, shadow.fill),
            (
                129,
                Some(Slot::TextShadow(2)),
                Fill::Solid([0.0, 0.0, 0.0, 0.5])
            )
        );
        // The blurred shadow reaches past the text image on the left.
        assert!(shadow.rect.x < 20.0);
        // Without a shadow in the style the shadow parts go.
        let plain = TextSpec {
            style: TextStyle::semibold(12),
            ..spec
        };
        assert_eq!(c.set_text(2, &plain), Ok(true));
        assert!(
            !c.quads.contains_key(&Slot::TextShadow(2))
                && !c.images.contains_key(&Slot::TextShadow(2))
        );
        assert!(c.clear_text(2) && !c.clear_text(2));
    }
}
