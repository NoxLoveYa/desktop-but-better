//! Tests of the stats item in the bar: its glyphs, divider and dimmer temperature, and its fixed width (`docs/status-items-extra.md` 6.4).

use super::super::stats::{StatGlyph, TEMP_OPACITY};
use super::status::everything;
use super::*;

fn seg(kind: StatKind, value: &str, widest: &str) -> StatSegment {
    StatSegment {
        kind,
        value: value.into(),
        widest: widest.into(),
        graph: None,
    }
}

/// CPU, GPU and the temperature (the default values) showing `values`.
pub(super) fn stats_of(values: [&str; 3]) -> StatsInputs {
    StatsInputs {
        segments: vec![
            seg(StatKind::Cpu, values[0], "100%"),
            seg(StatKind::Gpu, values[1], "100%"),
            seg(StatKind::GpuTemp, values[2], "100°"),
        ],
    }
}

/// The frame of the item made of `segments`.
fn stats_frame(segments: Vec<StatSegment>) -> Frame {
    frame(&Inputs {
        stats: Some(StatsInputs { segments }),
        ..everything()
    })
}

/// The glyphs of a placed item: what they draw and their boxes' sides.
fn drawn(placed: &StatsPlaced) -> Vec<(Glyph, i32)> {
    placed
        .glyphs
        .iter()
        .map(|g| (g.glyph, g.rect.width()))
        .collect()
}

#[test]
fn the_stats_item_is_innermost_of_the_status_items_and_wraps_its_segments() {
    let f = frame(&everything());
    let (stats, display) = (f.area(Item::Stats).unwrap(), f.area(Item::Display).unwrap());
    assert_eq!(stats.right, display.left);
    // CPU: a 16 px glyph, 2 px, a 28 px cell. GPU: a gap of 8, the same. The temperature, joined to the GPU: 5 px, a 1 px
    // divider, 1 px, a 12 px thermometer, 1 px, a 28 px cell. A padding of 7 each side.
    assert_eq!(
        stats.width(),
        (16 + 2 + 28) + (8 + 16 + 2 + 28) + (5 + 1 + 1 + 12 + 1 + 28) + 2 * 7
    );
    let placed = f.stats.as_ref().unwrap();
    let texts: Vec<&str> = placed.texts.iter().map(|l| l.text.as_str()).collect();
    assert_eq!(texts, ["12%", "40%", "62°"]);
    // No text label any more; the temperature is in dimmer ink, the other values are not.
    let opacities: Vec<f32> = placed.texts.iter().map(|l| l.opacity).collect();
    assert_eq!(opacities, [1.0, 1.0, TEMP_OPACITY]);
    // Left to right inside the plate: glyph, value, glyph, value, divider, thermometer, value.
    let (cpu, gpu, therm) = (placed.glyphs[0], placed.glyphs[1], placed.glyphs[2]);
    assert_eq!(
        drawn(placed),
        [
            (Glyph::StatCpu, 16),
            (Glyph::StatGpu, 16),
            (Glyph::StatTemp, 12)
        ]
    );
    assert_eq!(cpu.rect.left, stats.left + 7);
    let cell = |glyph: &StatGlyph| glyph.rect.right + 2;
    assert_eq!(
        placed.texts[0].origin[0],
        (cell(&cpu) + 28 - 21 - TEXT_PAD) as f32
    );
    assert_eq!(gpu.rect.left, cell(&cpu) + 28 + 8);
    let divider = placed.divider.unwrap();
    assert_eq!(divider.left, cell(&gpu) + 28 + 5);
    assert_eq!(therm.rect.left, divider.right + 1);
    assert_eq!(
        placed.texts[2].origin[0],
        (therm.rect.right + 1 + 28 - 21 - TEXT_PAD) as f32
    );
    assert_eq!(stats.right - 7, therm.rect.right + 1 + 28);
    // The glyphs are 100 % ink, the thermometer dimmer; every glyph is centred in the strip.
    assert_eq!(
        [cpu.opacity, gpu.opacity, therm.opacity],
        [1.0, 1.0, TEMP_OPACITY]
    );
    for g in &placed.glyphs {
        assert_eq!(g.rect.top, (37 - g.rect.height()) / 2);
    }
    assert!(placed.sparks.is_empty());
}

#[test]
fn the_divider_is_one_pixel_wide_about_55_percent_of_the_text_tall_and_centred() {
    let f = stats_frame(stats_of(["12%", "40%", "62°"]).segments);
    let divider = f.stats.unwrap().divider.unwrap();
    // The text's ink is 21 - 2 * 2 = 17 px tall: 55 % is 9 px.
    assert_eq!((divider.width(), divider.height()), (1, 9));
    assert_eq!(divider.top, (37 - 9) / 2);
}

#[test]
fn at_144_dpi_the_glyphs_are_24_px_and_the_thermometer_18() {
    let f = frame(&Inputs {
        dpi: 144,
        strip_h: scale(37, 144),
        stats: Some(stats_of(["12%", "40%", "62°"])),
        ..everything()
    });
    let placed = f.stats.unwrap();
    assert_eq!(
        drawn(&placed),
        [
            (Glyph::StatCpu, 24),
            (Glyph::StatGpu, 24),
            (Glyph::StatTemp, 18)
        ]
    );
    // The divider's 1 px scales like every design size.
    assert_eq!(placed.divider.unwrap().width(), scale(1, 144));
    for g in &placed.glyphs {
        assert_eq!(g.rect.top, (scale(37, 144) - g.rect.height()) / 2);
    }
}

#[test]
fn the_temperature_without_the_gpu_load_follows_a_gpu_glyph_with_no_divider() {
    let f = stats_frame(vec![
        seg(StatKind::Cpu, "12%", "100%"),
        seg(StatKind::GpuTemp, "62°", "100°"),
    ]);
    let (stats, placed) = (f.area(Item::Stats).unwrap(), f.stats.unwrap());
    assert!(placed.divider.is_none());
    assert_eq!(
        drawn(&placed),
        [
            (Glyph::StatCpu, 16),
            (Glyph::StatGpu, 16),
            (Glyph::StatTemp, 12)
        ]
    );
    // The GPU glyph is a segment of its own (a gap of 8 after the CPU's cell), the thermometer follows it, the value is dim.
    let (cpu, gpu, therm) = (placed.glyphs[0], placed.glyphs[1], placed.glyphs[2]);
    assert_eq!(gpu.rect.left, cpu.rect.right + 2 + 28 + 8);
    assert_eq!(therm.rect.left, gpu.rect.right + 2);
    assert_eq!([gpu.opacity, therm.opacity], [1.0, TEMP_OPACITY]);
    assert_eq!(placed.texts[1].opacity, TEMP_OPACITY);
    assert_eq!(
        stats.width(),
        (16 + 2 + 28) + (8 + 16 + 2 + 12 + 1 + 28) + 2 * 7
    );
}

#[test]
fn the_temperature_alone_starts_the_item_with_a_gpu_glyph_and_no_gap() {
    let f = stats_frame(vec![seg(StatKind::GpuTemp, "62°", "100°")]);
    let (stats, placed) = (f.area(Item::Stats).unwrap(), f.stats.unwrap());
    assert!(placed.divider.is_none());
    assert_eq!(placed.glyphs[0].glyph, Glyph::StatGpu);
    assert_eq!(placed.glyphs[0].rect.left, stats.left + 7);
    assert_eq!(stats.width(), 16 + 2 + 12 + 1 + 28 + 2 * 7);
}

#[test]
fn memory_has_its_glyph_and_the_network_keeps_its_arrows_as_text_with_no_glyph() {
    let f = stats_frame(vec![
        seg(StatKind::Ram, "41%", "100%"),
        seg(StatKind::Net, "↓1.2M ↑80K", "↓999M ↑999M"),
    ]);
    let (stats, placed) = (f.area(Item::Stats).unwrap(), f.stats.unwrap());
    assert_eq!(drawn(&placed), [(Glyph::StatMemory, 16)]);
    let texts: Vec<&str> = placed.texts.iter().map(|l| l.text.as_str()).collect();
    assert_eq!(texts, ["41%", "↓1.2M ↑80K"]);
    assert_eq!(placed.texts[1].opacity, 1.0);
    // The network: a gap of 8 and the cell of its widest text (11 characters), no glyph in front.
    assert_eq!(stats.width(), (16 + 2 + 28) + (8 + 77) + 2 * 7);
}

#[test]
fn every_value_on_makes_at_most_the_glyphs_the_bar_has_slots_for() {
    let f = stats_frame(vec![
        seg(StatKind::Cpu, "12%", "100%"),
        seg(StatKind::Ram, "41%", "100%"),
        seg(StatKind::Gpu, "40%", "100%"),
        seg(StatKind::GpuTemp, "62°", "100°"),
        seg(StatKind::Net, "↓1.2M ↑80K", "↓999M ↑999M"),
    ]);
    assert_eq!(f.stats.unwrap().glyphs.len(), MAX_STAT_GLYPHS);
    // Without the GPU's load the temperature brings a GPU glyph: still within the slots.
    let f = stats_frame(vec![
        seg(StatKind::Cpu, "12%", "100%"),
        seg(StatKind::Ram, "41%", "100%"),
        seg(StatKind::GpuTemp, "62°", "100°"),
    ]);
    assert_eq!(f.stats.unwrap().glyphs.len(), MAX_STAT_GLYPHS);
}

#[test]
fn the_stats_item_does_not_change_its_width_when_the_values_change() {
    let narrow = frame(&Inputs {
        stats: Some(stats_of(["5%", "7%", "9°"])),
        ..everything()
    });
    let wide = frame(&Inputs {
        stats: Some(stats_of(["100%", "100%", "100°"])),
        ..everything()
    });
    let dashes = frame(&Inputs {
        stats: Some(stats_of(["–", "–", "–"])),
        ..everything()
    });
    for other in [&wide, &dashes] {
        // The plate and everything around it stay where they are.
        assert_eq!(narrow.areas, other.areas);
        assert_eq!(narrow.area(Item::Stats), other.area(Item::Stats));
    }
    // The glyphs and the divider do not move either; the values are right-aligned in their cells: a shorter text starts
    // further right.
    let (a, b) = (narrow.stats.unwrap(), wide.stats.unwrap());
    assert_eq!(a.glyphs, b.glyphs);
    assert_eq!(a.divider, b.divider);
    let ink_end = |l: &Label| l.origin[0] as i32 + TEXT_PAD + 7 * l.text.chars().count() as i32;
    for (x, y) in a.texts.iter().zip(&b.texts) {
        assert_eq!(ink_end(x), ink_end(y), "{:?} / {:?}", x.text, y.text);
        assert!(x.origin[0] > y.origin[0]);
    }
}

#[test]
fn another_set_of_values_changes_the_width() {
    // The width follows the kinds: one value fewer is a narrower item (the user switched it off).
    let two = frame(&Inputs {
        stats: Some(StatsInputs {
            segments: stats_of(["12%", "40%", "62°"]).segments[..2].to_vec(),
        }),
        ..everything()
    });
    let three = frame(&everything());
    assert!(two.area(Item::Stats).unwrap().width() < three.area(Item::Stats).unwrap().width());
    assert_eq!(
        two.area(Item::Stats).unwrap().right,
        three.area(Item::Stats).unwrap().right
    );
    // No segment, no item.
    let none = frame(&Inputs {
        stats: Some(StatsInputs { segments: vec![] }),
        ..everything()
    });
    assert!(none.stats.is_none() && none.area(Item::Stats).is_none());
}

#[test]
fn a_graph_segment_is_a_row_of_bars_in_a_cell_of_its_own_width() {
    let graph = |bars: [u8; SPARK_BARS]| StatSegment {
        graph: Some(bars),
        ..seg(StatKind::Cpu, "12%", "100%")
    };
    let item = |bars| Inputs {
        stats: Some(StatsInputs {
            segments: vec![graph(bars), seg(StatKind::GpuTemp, "62°", "100°")],
        }),
        ..everything()
    };
    let (low, high) = (
        frame(&item([5; SPARK_BARS])),
        frame(&item([95; SPARK_BARS])),
    );
    assert_eq!(low.area(Item::Stats), high.area(Item::Stats));
    let placed = low.stats.as_ref().unwrap();
    // The chip 16 + 2, ten bars of 2 and nine gaps of 1 (29); the temperature without the GPU's load: a gap of 8, a GPU glyph
    // 16 + 2, the thermometer 12 + 1, the cell 28; the paddings.
    assert_eq!(
        low.area(Item::Stats).unwrap().width(),
        (16 + 2 + 29) + (8 + 16 + 2 + 12 + 1 + 28) + 2 * 7
    );
    let spark = placed.sparks[0];
    assert_eq!((spark.rect.width(), spark.bar_w, spark.gap), (29, 2, 1));
    assert_eq!(spark.rect.height(), 14);
    assert_eq!(spark.rect.top, (37 - 14) / 2);
    // The graph's text is not drawn: the temperature is, and the chip stands before the bars.
    let texts: Vec<&str> = placed.texts.iter().map(|l| l.text.as_str()).collect();
    assert_eq!(texts, ["62°"]);
    assert_eq!(placed.glyphs[0].glyph, Glyph::StatCpu);
    assert_eq!(spark.rect.left, placed.glyphs[0].rect.right + 2);
    assert_eq!(
        high.stats.as_ref().unwrap().sparks[0].bars,
        [95; SPARK_BARS]
    );
}

#[test]
fn the_temperature_keeps_its_divider_and_thermometer_after_the_gpu_graph() {
    let gpu = StatSegment {
        graph: Some([40; SPARK_BARS]),
        ..seg(StatKind::Gpu, "40%", "100%")
    };
    let f = stats_frame(vec![gpu, seg(StatKind::GpuTemp, "62°", "100°")]);
    let placed = f.stats.unwrap();
    let (spark, divider) = (placed.sparks[0], placed.divider.unwrap());
    assert_eq!(
        drawn(&placed),
        [(Glyph::StatGpu, 16), (Glyph::StatTemp, 12)]
    );
    assert_eq!(spark.rect.left, placed.glyphs[0].rect.right + 2);
    assert_eq!(divider.left, spark.rect.right + 5);
    assert_eq!(placed.glyphs[1].rect.left, divider.right + 1);
    assert_eq!(placed.texts[0].opacity, TEMP_OPACITY);
    assert_eq!(placed.texts.len(), 1);
}
