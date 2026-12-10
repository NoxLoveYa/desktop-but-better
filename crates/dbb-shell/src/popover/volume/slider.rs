//! The slider maths of the Sound popover: pixels to percent and back, the keys of a slider, the thumb's size. Pure.

use super::{VK_DOWN, VK_END, VK_HOME, VK_LEFT, VK_NEXT, VK_PRIOR, VK_RIGHT, VK_UP};

pub const KEY_STEP: i32 = 2;
pub const PAGE_STEP: i32 = 10;

/// The volume (0.0 to 1.0, in whole percent) for a pointer at glass x `x` on a track from `left` for `width` pixels:
/// the ends and everything beyond them are 0 and 100 %.
pub fn volume_at(x: i32, left: i32, width: i32) -> f32 {
    if width <= 0 {
        return 0.0;
    }
    let fraction = (f64::from(x - left) / f64::from(width)).clamp(0.0, 1.0);
    (fraction * 100.0).round() as f32 / 100.0
}

/// Where the thumb's centre is (glass x) for a volume of `percent` on a track from `left` for `width` pixels.
pub fn thumb_x(percent: u32, left: i32, width: i32) -> f32 {
    left as f32 + width as f32 * percent.min(100) as f32 / 100.0
}

/// The percent a key sets from `percent`: `None` for a key the slider does not use.
pub fn key_target(vk: u32, percent: u32) -> Option<u32> {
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

/// The thumb's diameter in device pixels: `base`, and a quarter more while the pointer is on the slider or holds it.
pub fn thumb_size(base: i32, raised: bool) -> i32 {
    if raised {
        base + base / 4
    } else {
        base
    }
}
