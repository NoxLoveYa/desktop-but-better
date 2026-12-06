//! Cover art as the worker publishes it: premultiplied RGBA pictures in the sizes the UI asked for (squares cut from the
//! middle for the small one, the picture's own shape for the large one), the caps that keep a hostile or huge picture
//! out, the hash that makes a repeated read free, and the box arithmetic. No WinRT here (the reading and decoding is
//! `cover_load`).

use std::sync::Arc;

/// A cover stream above this many bytes is "no cover".
pub const MAX_BYTES: u64 = 8 * 1024 * 1024;
/// A cover picture wider or taller than this many pixels is "no cover".
pub const MAX_PIXELS: u32 = 8192;

/// An image, premultiplied RGBA, 4 bytes per pixel, `width * height * 4` bytes. `size` is the box it was made for (the
/// width the UI asked for): the small image is a `size` square cut from the middle of the picture; the large one is
/// `size` wide and as tall as the picture's shape says ([`cover_height`]).
#[derive(Clone, Debug)]
pub struct Image {
    pub size: u32,
    pub width: u32,
    pub height: u32,
    pub rgba: Arc<[u8]>,
}

/// The cover of one track: the same picture in up to two sizes.
#[derive(Clone, Debug)]
pub struct Cover {
    /// FNV-1a 64 of the stream's bytes: the same hash is the same picture.
    pub hash: u64,
    /// The picture's own width and height as it is shown: the popover sizes its cover box from them before the large image
    /// is decoded.
    pub source: (u32, u32),
    /// The size for the bar and the popover's rows.
    pub small: Option<Image>,
    /// The size for the popover's large cover; only for the shown session while the popover is open.
    pub big: Option<Image>,
}

impl PartialEq for Cover {
    /// The same hash and the same sizes are the same cover: the pixels follow from them.
    fn eq(&self, other: &Self) -> bool {
        let size = |i: &Option<Image>| i.as_ref().map(|i| i.size);
        self.hash == other.hash
            && self.source == other.source
            && size(&self.small) == size(&other.small)
            && size(&self.big) == size(&other.big)
    }
}

/// The box sizes the UI wants, in physical pixels. `None`: not wanted.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Want {
    pub small: Option<u32>,
    pub big: Option<u32>,
}

/// Which sizes still have to be decoded.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Todo {
    pub small: Option<u32>,
    pub big: Option<u32>,
}

impl Todo {
    pub fn is_empty(self) -> bool {
        self.small.is_none() && self.big.is_none()
    }
}

/// What is left to decode for a stream with `hash`, given the cover already held and what is wanted. The same hash
/// with the sizes present is nothing; a new hash is every wanted size; the same hash with a size missing or of another
/// box is that size alone.
pub(super) fn todo(cached: Option<&Cover>, hash: u64, want: Want) -> Todo {
    let same = cached.filter(|c| c.hash == hash);
    let missing = |want: Option<u32>, have: Option<&Image>| match (want, same) {
        (Some(px), Some(_)) if have.map(|i| i.size) == Some(px) => None,
        (px, _) => px,
    };
    Todo {
        small: missing(want.small, same.and_then(|c| c.small.as_ref())),
        big: missing(want.big, same.and_then(|c| c.big.as_ref())),
    }
}

/// `true` when a read of the thumbnail can still add something: nothing is wanted → no; no cover yet → yes; a wanted
/// size that is missing or of another box → yes.
pub(super) fn needs_read(cached: Option<&Cover>, want: Want) -> bool {
    if want == Want::default() {
        return false;
    }
    let Some(cover) = cached else { return true };
    let lacks = |want: Option<u32>, have: &Option<Image>| {
        want.is_some() && want != have.as_ref().map(|i| i.size)
    };
    lacks(want.small, &cover.small) || lacks(want.big, &cover.big)
}

impl Cover {
    /// The same cover without its large image.
    pub(super) fn without_big(&self) -> Cover {
        Cover {
            hash: self.hash,
            source: self.source,
            small: self.small.clone(),
            big: None,
        }
    }
}

/// The cover after `image` of the kind `small` was decoded for `hash`: it joins the held cover of that hash, else it
/// starts a new one.
pub(super) fn with_image(
    cached: Option<&Cover>,
    hash: u64,
    small: bool,
    (image, source): (Image, (u32, u32)),
) -> Cover {
    let mut cover = match cached.filter(|c| c.hash == hash) {
        Some(c) => c.clone(),
        None => Cover {
            hash,
            source,
            small: None,
            big: None,
        },
    };
    if small {
        cover.small = Some(image);
    } else {
        cover.big = Some(image);
    }
    cover
}

/// FNV-1a, 64 bits.
pub(super) fn fnv1a64(bytes: &[u8]) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325_u64;
    for &b in bytes {
        hash ^= u64::from(b);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

/// At most this many sessions hold a cover at once (`docs/media-player.md` 4.4).
pub(super) const MAX_COVERS: usize = 8;

/// The ids of the sessions that may hold a cover: the `max` with the highest rank (`ranks` is `(id, rank)`; a larger
/// rank wins, a lower id wins a tie). In the order of `ranks`.
pub(super) fn keep_covers(ranks: &[(u64, u64)], max: usize) -> Vec<u64> {
    let mut order: Vec<(u64, u64)> = ranks.to_vec();
    order.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    order.truncate(max);
    ranks
        .iter()
        .filter(|(id, _)| order.iter().any(|(kept, _)| kept == id))
        .map(|(id, _)| *id)
        .collect()
}

/// A stream is read only when it is at most [`MAX_BYTES`] and not empty. The loader asks for one byte more than the cap
/// and so also tells a stream of exactly the cap from a longer one.
pub(super) fn stream_size_ok(bytes: u64) -> bool {
    bytes > 0 && bytes <= MAX_BYTES
}

/// A picture is decoded only when neither side is 0 or above [`MAX_PIXELS`].
pub(super) fn pixels_ok(width: u32, height: u32) -> bool {
    (1..=MAX_PIXELS).contains(&width) && (1..=MAX_PIXELS).contains(&height)
}

/// The widest and the tallest the large cover gets, as its height over its width (16:9 wide, 9:16 tall).
pub const TALLEST: (u32, u32) = (16, 9);
pub const WIDEST: (u32, u32) = (9, 16);

/// The height of a cover of `width` that shows a picture of `w` × `h`: the picture's shape, between 16:9 wide and 9:16
/// tall (a picture beyond that is cut). At least 1.
pub fn cover_height(width: u32, w: u32, h: u32) -> u32 {
    let width = u64::from(width.max(1));
    let (w, h) = (u64::from(w.max(1)), u64::from(h.max(1)));
    let by =
        |(num, den): (u32, u32)| (width * u64::from(num) + u64::from(den) / 2) / u64::from(den);
    let shape = (width * h + w / 2) / w;
    shape.clamp(by(WIDEST), by(TALLEST)).max(1) as u32
}

/// What to ask of the decoder and what to keep: the picture (`source`, as it is shown, EXIF orientation applied) is scaled
/// to `scaled` (it covers `target`, the shape is kept) and the middle `target` is cut out of it, for the box `side`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Plan {
    pub side: u32,
    pub source: (u32, u32),
    pub scaled: (u32, u32),
    pub target: (u32, u32),
}

/// The plan for a picture of `width` × `height` and a `side` box. `square`: the bar's and the rows' cover, a `side` square
/// cut from the middle of the picture. Else the large cover: `side` wide, as tall as [`cover_height`] says. A small
/// picture is scaled up as well, so the UI gets one pixel size per box. The scaled picture is at most 4 × `side` a side
/// (a very long picture is squeezed rather than held in memory).
pub(super) fn plan(width: u32, height: u32, side: u32, square: bool) -> Option<Plan> {
    if width == 0 || height == 0 || side == 0 {
        return None;
    }
    let target = (
        side,
        if square {
            side
        } else {
            cover_height(side, width, height)
        },
    );
    let f = (f64::from(target.0) / f64::from(width)).max(f64::from(target.1) / f64::from(height));
    let cap = side.saturating_mul(4);
    // Rounded, and never below the target: the bitmap covers the target to within a pixel, `crop` cuts what is left.
    let grown = |v: u32, t: u32| ((f64::from(v) * f).round() as u32).clamp(t, cap.max(t));
    Some(Plan {
        side,
        source: (width, height),
        scaled: (grown(width, target.0), grown(height, target.1)),
        target,
    })
}

/// The middle `plan.target` of `bgra` (`width` × `height`, premultiplied, as the decoder gives it), as RGBA. A target larger
/// than the bitmap is cut down to it. `None` when `bgra` is not exactly `width * height * 4` bytes.
pub(super) fn crop(bgra: &[u8], width: u32, height: u32, plan: &Plan) -> Option<Image> {
    let (w, h) = (width as usize, height as usize);
    let side = plan.side;
    if w == 0 || h == 0 || bgra.len() != w * h * 4 {
        return None;
    }
    let (tw, th) = (
        (plan.target.0 as usize).clamp(1, w),
        (plan.target.1 as usize).clamp(1, h),
    );
    let (x0, y0) = ((w - tw) / 2, (h - th) / 2);
    let mut out = vec![0_u8; tw * th * 4];
    for y in 0..th {
        let from = ((y0 + y) * w + x0) * 4;
        let src = &bgra[from..from + tw * 4];
        let dst = &mut out[y * tw * 4..(y + 1) * tw * 4];
        // Both slices are whole pixels: their lengths are `tw * 4`.
        for (d, p) in dst
            .as_chunks_mut::<4>()
            .0
            .iter_mut()
            .zip(src.as_chunks::<4>().0)
        {
            *d = [p[2], p[1], p[0], p[3]];
        }
    }
    Some(Image {
        size: side,
        width: tw as u32,
        height: th as u32,
        rgba: out.into(),
    })
}

#[cfg(test)]
mod tests;
