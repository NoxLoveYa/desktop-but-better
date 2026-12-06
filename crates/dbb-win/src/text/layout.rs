//! Lays a line out for the label: the UTF-16 units to draw and their size, cut with an ellipsis when too wide.

use windows::Win32::Foundation::SIZE;

use super::gdi::Context;
use super::{TextError, ELLIPSIS, PAD};

/// The units to draw and their size.
pub(super) struct Layout {
    pub(super) wide: Vec<u16>,
    /// Advance width and height of `wide`.
    pub(super) extent: SIZE,
    pub(super) truncated: bool,
}

impl Layout {
    /// Width and height of the image, padding included.
    pub(super) fn image_size(&self) -> [i32; 2] {
        [self.extent.cx + 2 * PAD, self.extent.cy + 2 * PAD]
    }
}

/// Lays `text` out in one line, cutting it and ending it in an ellipsis when the image would
/// be wider than `max_width`.
pub(super) fn layout(
    ctx: &Context,
    text: &str,
    max_width: Option<u32>,
) -> Result<Layout, TextError> {
    let wide: Vec<u16> = text.encode_utf16().collect();
    if wide.is_empty() {
        return Err(TextError::Empty);
    }
    let extent = ctx.extent(&wide)?;
    let Some(max_width) = max_width else {
        return Ok(Layout {
            wide,
            extent,
            truncated: false,
        });
    };
    let budget = i32::try_from(max_width).unwrap_or(i32::MAX) - 2 * PAD;
    if extent.cx <= budget {
        return Ok(Layout {
            wide,
            extent,
            truncated: false,
        });
    }

    let ellipsis_extent = ctx.extent(&[ELLIPSIS])?;
    if ellipsis_extent.cx > budget {
        return Err(TextError::Empty);
    }
    let mut keep = ctx.fit(&wide, budget - ellipsis_extent.cx)?;
    // Kerning can make the cut text plus the ellipsis a pixel wider than the sum of the parts;
    // give units back until the whole line is inside the budget.
    loop {
        keep = trim_cut(&wide, keep);
        let mut cut: Vec<u16> = wide[..keep].to_vec();
        cut.push(ELLIPSIS);
        let extent = ctx.extent(&cut)?;
        if extent.cx <= budget || keep == 0 {
            return Ok(Layout {
                wide: cut,
                extent,
                truncated: true,
            });
        }
        keep -= 1;
    }
}

/// `keep` moved down so that the cut is not inside a surrogate pair and the kept text does not
/// end in blanks (a gap before the ellipsis).
pub(super) fn trim_cut(wide: &[u16], mut keep: usize) -> usize {
    while keep > 0 {
        let last = wide[keep - 1];
        let blank = char::from_u32(u32::from(last)).is_some_and(char::is_whitespace);
        let high_surrogate = (0xD800..0xDC00).contains(&last);
        if blank || high_surrogate {
            keep -= 1;
        } else {
            break;
        }
    }
    keep
}
