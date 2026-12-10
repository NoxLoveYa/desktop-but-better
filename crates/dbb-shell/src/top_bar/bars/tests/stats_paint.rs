//! The stats item's painting decisions that do not need a window: which glyph slot is rasterised again, and what the divider
//! and the dimmed parts look like in high contrast.

use dbb_win::glyph::Glyph;

use super::super::paint_status::{divider_quad, ink_opacity, slot_work, SlotWork};
use crate::bar::Rect;
use crate::top_bar::compose::DIVIDER_OPACITY;

/// The temperature's dimmed opacity (`compose::stats::TEMP_OPACITY`).
const TEMP_OPACITY: f32 = 0.62;

#[test]
fn the_cpu_switched_off_rasterises_the_memory_stick_again_at_the_same_size() {
    // Slot 0 held the chip at 16 px; now the first glyph is the memory stick, also 16 px.
    let held = (Some(Glyph::StatCpu), 16);
    assert_eq!(
        slot_work(held, Some((Glyph::StatMemory, 16))),
        SlotWork::Rasterise
    );
}

#[test]
fn another_size_rasterises_again_and_the_same_drawing_and_size_keeps_the_image() {
    let held = (Some(Glyph::StatGpu), 16);
    // A value changed, the DPI did not: nothing is rasterised.
    assert_eq!(slot_work(held, Some((Glyph::StatGpu, 16))), SlotWork::Keep);
    assert_eq!(
        slot_work(held, Some((Glyph::StatGpu, 24))),
        SlotWork::Rasterise
    );
}

#[test]
fn a_slot_that_holds_nothing_yet_is_rasterised_and_an_unused_one_is_cleared() {
    assert_eq!(
        slot_work((None, 0), Some((Glyph::StatTemp, 12))),
        SlotWork::Rasterise
    );
    assert_eq!(
        slot_work((Some(Glyph::StatTemp), 12), None),
        SlotWork::Clear
    );
    assert_eq!(slot_work((None, 0), None), SlotWork::Clear);
}

#[test]
fn the_divider_is_a_thin_dim_line_and_gone_without_a_rect() {
    let rect = Rect {
        left: 100,
        top: 14,
        right: 101,
        bottom: 23,
    };
    let ink = [1.0, 1.0, 1.0, 1.0];
    let q = divider_quad(Some(rect), ink, false).unwrap();
    assert_eq!(q.opacity, DIVIDER_OPACITY);
    assert_eq!(
        (q.rect.x, q.rect.y, q.rect.w, q.rect.h),
        (100.0, 14.0, 1.0, 9.0)
    );
    assert!(q.image.is_none());
    assert!(divider_quad(None, ink, false).is_none());
    assert!(divider_quad(None, ink, true).is_none());
}

#[test]
fn high_contrast_draws_the_divider_and_the_dimmed_parts_solid() {
    let rect = Rect {
        left: 0,
        top: 0,
        right: 1,
        bottom: 9,
    };
    assert_eq!(
        divider_quad(Some(rect), [0.0; 4], true).unwrap().opacity,
        1.0
    );
    assert_eq!(ink_opacity(TEMP_OPACITY, true), 1.0);
    assert_eq!(ink_opacity(TEMP_OPACITY, false), TEMP_OPACITY);
    assert_eq!(ink_opacity(1.0, false), 1.0);
}
