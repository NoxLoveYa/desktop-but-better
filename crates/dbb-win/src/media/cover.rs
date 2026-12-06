//! Cover art as the worker publishes it: premultiplied RGBA squares in the sizes the UI asked for, the caps that keep a
//! hostile or huge picture out, the hash that makes a repeated read free, and the box arithmetic. No WinRT here (the
//! reading and decoding is `cover_load`).

use std::sync::Arc;

/// A cover stream above this many bytes is "no cover".
pub const MAX_BYTES: u64 = 8 * 1024 * 1024;
/// A cover picture wider or taller than this many pixels is "no cover".
pub const MAX_PIXELS: u32 = 8192;

/// A square image, premultiplied RGBA, 4 bytes per pixel, `size * size * 4` bytes. A picture that is not square is
/// fitted inside and centred; the rest is transparent.
#[derive(Clone, Debug)]
pub struct Image {
    pub size: u32,
    pub rgba: Arc<[u8]>,
}

/// The cover of one track: the same picture in up to two sizes.
#[derive(Clone, Debug)]
pub struct Cover {
    /// FNV-1a 64 of the stream's bytes: the same hash is the same picture.
    pub hash: u64,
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
            small: self.small.clone(),
            big: None,
        }
    }
}

/// The cover after `image` of the kind `small` was decoded for `hash`: it joins the held cover of that hash, else it
/// starts a new one.
pub(super) fn with_image(cached: Option<&Cover>, hash: u64, small: bool, image: Image) -> Cover {
    let mut cover = match cached.filter(|c| c.hash == hash) {
        Some(c) => c.clone(),
        None => Cover {
            hash,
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

/// The picture of `width` × `height` scaled to fit a `side` × `side` box, the longer side being `side` (a small picture
/// is scaled up as well, so the UI gets one pixel size per box). Both sides are at least 1.
pub(super) fn fit(width: u32, height: u32, side: u32) -> Option<(u32, u32)> {
    if width == 0 || height == 0 || side == 0 {
        return None;
    }
    let scaled = |v: u32, long: u32| {
        ((u64::from(v) * u64::from(side) + u64::from(long) / 2) / u64::from(long)).max(1) as u32
    };
    let long = width.max(height);
    Some((
        scaled(width, long).min(side),
        scaled(height, long).min(side),
    ))
}

/// `bgra` (`width` × `height`, premultiplied, as the decoder gives it) placed in the middle of a transparent
/// `side` × `side` square, as RGBA. `None` when `bgra` is not exactly `width * height * 4` bytes or the picture does not
/// fit the square.
pub(super) fn letterbox(bgra: &[u8], width: u32, height: u32, side: u32) -> Option<Image> {
    let (w, h, s) = (width as usize, height as usize, side as usize);
    if w == 0 || h == 0 || w > s || h > s || bgra.len() != w * h * 4 {
        return None;
    }
    let mut out = vec![0_u8; s * s * 4];
    let (x0, y0) = ((s - w) / 2, (s - h) / 2);
    for y in 0..h {
        let src = &bgra[y * w * 4..(y + 1) * w * 4];
        let dst = &mut out[((y0 + y) * s + x0) * 4..((y0 + y) * s + x0 + w) * 4];
        // Both slices are whole pixels: their lengths are `w * 4`.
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
        rgba: out.into(),
    })
}

#[cfg(test)]
mod tests;
