use super::*;
use crate::popover::stats::graph::{bars, rows, Scale, DOWN, SLOTS, UP};

fn source<'a>(history: &'a [Sample], info: &'a Info, fahrenheit: bool) -> Source<'a> {
    Source {
        history,
        info,
        now: now(),
        interval: interval(),
        fahrenheit,
    }
}

fn graph_box() -> IRect {
    IRect {
        x: 16,
        y: 100,
        w: 240,
        h: 28,
    }
}

// --- the scales ---------------------------------------------------------------------------------------------------

#[test]
fn a_percentage_graph_runs_from_zero_to_a_hundred() {
    let s = Scale::PERCENT;
    assert_eq!(
        (s.fraction(0.0), s.fraction(50.0), s.fraction(100.0)),
        (0.0, 0.5, 1.0)
    );
    assert_eq!((s.fraction(-5.0), s.fraction(140.0)), (0.0, 1.0));
}

#[test]
fn the_temperature_graph_runs_from_20_to_the_gpus_maximum_or_100() {
    let top = |info: &Info| Scale::temperature(info.temp_top_c());
    let unknown = top(&Info::default());
    assert_eq!((unknown.min, unknown.max), (20.0, 100.0));
    assert_eq!(unknown.fraction(60.0), 0.5);
    let reported = top(&Info {
        temp_max_c: Some(92.0),
        ..Info::default()
    });
    assert_eq!((reported.min, reported.max), (20.0, 92.0));
    assert_eq!(reported.fraction(56.0), 0.5);
    assert_eq!(reported.fraction(10.0), 0.0, "below the floor");
    // A maximum that is no use cannot make the range empty.
    let broken = Scale::temperature(5.0);
    assert!(broken.max > broken.min);
    assert!(broken.fraction(50.0).is_finite());
}

#[test]
fn the_network_graph_tops_at_the_windows_maximum_and_at_least_one_megabyte() {
    let mb = 1024.0 * 1024.0;
    let quiet = vec![vec![Some(1000.0), None], vec![Some(0.0), Some(5.0)]];
    assert_eq!(
        Scale::network(&quiet).max,
        mb,
        "a trickle does not fill the graph"
    );
    assert_eq!(Scale::network(&[]).max, mb);
    // The download or the upload sets the top, whichever is higher.
    let busy = vec![
        vec![Some(3.0 * mb), Some(9.0 * mb), None],
        vec![Some(20.0 * mb)],
    ];
    let scale = Scale::network(&busy);
    assert_eq!((scale.min, scale.max), (0.0, 20.0 * mb));
    assert_eq!(scale.fraction(10.0 * mb), 0.5);
}

// --- the bars -----------------------------------------------------------------------------------------------------

#[test]
fn every_slot_has_a_bar_on_the_bottom_edge_as_high_as_its_value() {
    let values: Vec<Option<f32>> = (0..SLOTS).map(|i| Some(i as f32 / 0.59)).collect();
    let boxes = bars(graph_box(), &values, Scale::PERCENT, 96);
    assert_eq!(boxes.len(), SLOTS);
    let g = graph_box();
    for (i, b) in boxes.iter().enumerate() {
        let b = b.unwrap();
        assert_eq!(b.y + b.h, g.y + g.h, "stands on the bottom edge");
        assert!(b.h >= 1 && b.h <= g.h);
        assert!(b.x >= g.x && b.x + b.w <= g.x + g.w, "{i}: {b:?}");
    }
    // 0 % is a line a pixel high; 100 % fills the box; 50 % is half of it.
    assert_eq!(boxes[0].unwrap().h, 1);
    assert_eq!(boxes[SLOTS - 1].unwrap().h, g.h);
    let half = bars(g, &[Some(50.0)], Scale::PERCENT, 96)[0].unwrap();
    assert_eq!(half.h, g.h / 2);
}

#[test]
fn the_bars_share_the_width_without_touching() {
    let values = vec![Some(10.0); SLOTS];
    let boxes: Vec<IRect> = bars(graph_box(), &values, Scale::PERCENT, 96)
        .into_iter()
        .flatten()
        .collect();
    for pair in boxes.windows(2) {
        assert!(pair[0].x + pair[0].w < pair[1].x, "a gap between {pair:?}");
    }
    // The first starts at the left edge and the last ends within a pixel of the right one.
    let g = graph_box();
    assert_eq!(boxes[0].x, g.x);
    let last = boxes[SLOTS - 1];
    assert!((g.x + g.w) - (last.x + last.w) <= 1);
    // Four pixels a slot: a three-pixel bar and one pixel of space.
    assert_eq!(boxes[0].w, 3);
}

#[test]
fn a_gap_is_no_bar_and_a_value_off_the_scale_is_clamped() {
    let boxes = bars(
        graph_box(),
        &[Some(250.0), None, Some(-4.0)],
        Scale::PERCENT,
        96,
    );
    assert_eq!(boxes[0].unwrap().h, graph_box().h);
    assert_eq!(boxes[1], None);
    assert_eq!(boxes[2].unwrap().h, 1);
}

#[test]
fn a_narrow_slot_keeps_a_bar_and_the_scale_grows_the_pixel() {
    let narrow = IRect {
        w: 60,
        ..graph_box()
    };
    let boxes = bars(narrow, &[Some(50.0); SLOTS], Scale::PERCENT, 96);
    assert!(boxes.iter().flatten().all(|b| b.w >= 1));
    let x2 = bars(graph_box(), &[Some(0.0)], Scale::PERCENT, 192)[0].unwrap();
    assert_eq!(x2.h, 2, "a pixel at 200 % is two");
    assert!(bars(graph_box(), &[], Scale::PERCENT, 96).is_empty());
}

// --- the rows -----------------------------------------------------------------------------------------------------

#[test]
fn a_value_whose_source_works_has_a_row_with_a_reading_and_sixty_slots() {
    let h = [sample(300, 12.0), sample(1300, 10.0)];
    let i = gpu_info(Support::Yes, Support::Yes);
    let all = rows(&source(&h, &i, false));
    let kinds: Vec<Section> = all.iter().map(|r| r.section).collect();
    assert_eq!(kinds, Section::ALL);
    let values: Vec<&str> = all.iter().map(|r| r.value.as_str()).collect();
    assert_eq!(
        values,
        [
            "12 %",
            "8.0 of 32.0 GB · 25 %",
            "40 %",
            "62 °C",
            "↓ 1.2 MB/s  ↑ 80 KB/s"
        ]
    );
    assert!(all.iter().all(|r| r.series[0].len() == SLOTS));
    assert_eq!(all[4].series.len(), 2, "the download and the upload");
    assert_eq!(all[0].series.len(), 1);
    // The newest slot is the last: 12 % now, 10 % a second before.
    let cpu = &all[0].series[0];
    assert_eq!((cpu[SLOTS - 1], cpu[SLOTS - 2]), (Some(12.0), Some(10.0)));
    assert_eq!(cpu[0], None, "no sample a minute ago");
    assert_eq!(all[2].sub, "NVIDIA GeForce RTX 5080");
    assert_eq!(all[0].sub, "");
}

#[test]
fn a_gpu_value_the_gpu_does_not_give_is_left_out() {
    let h = [sample(300, 12.0)];
    let kinds = |load, temp| {
        let i = gpu_info(load, temp);
        rows(&source(&h, &i, false))
            .iter()
            .map(|r| r.section)
            .collect::<Vec<_>>()
    };
    assert_eq!(
        kinds(Support::No, Support::Yes),
        [
            Section::Cpu,
            Section::Memory,
            Section::Temperature,
            Section::Network
        ]
    );
    assert_eq!(
        kinds(Support::Yes, Support::No),
        [
            Section::Cpu,
            Section::Memory,
            Section::Gpu,
            Section::Network
        ]
    );
    assert_eq!(
        kinds(Support::No, Support::No),
        [Section::Cpu, Section::Memory, Section::Network]
    );
    // Not read yet is not failed: the block waits with a dash.
    assert_eq!(kinds(Support::Unknown, Support::Unknown), Section::ALL);
}

#[test]
fn the_network_is_left_out_when_it_failed_for_three_samples() {
    let none = |ago| Sample {
        net_down: None,
        net_up: None,
        ..sample(ago, 1.0)
    };
    let i = gpu_info(Support::Yes, Support::Yes);
    let has_net = |h: &[Sample]| {
        rows(&source(h, &i, false))
            .iter()
            .any(|r| r.section == Section::Network)
    };
    // The first reading has no speed yet (it needs a second point): kept.
    assert!(has_net(&[none(100)]));
    assert!(has_net(
        &[none(100), none(1100), none(2100)].map(|s| Sample {
            net_down: Some(1),
            ..s
        })[..1]
    ));
    assert!(!has_net(&[none(100), none(1100), none(2100)]));
    assert!(has_net(&[none(100), none(1100), sample(2100, 1.0)]));
}

#[test]
fn nothing_read_yet_shows_dashes_and_no_bars() {
    let i = gpu_info(Support::Unknown, Support::Unknown);
    let all = rows(&source(&[], &i, false));
    assert!(all.iter().all(|r| r.value == "–"));
    assert!(all
        .iter()
        .all(|r| r.series.iter().all(|s| s.iter().all(Option::is_none))));
    // A reading older than two and a half intervals is no current one.
    let old = [sample(60_000, 5.0)];
    let all = rows(&source(&old, &i, false));
    assert_eq!(all[0].value, "–");
}

#[test]
fn the_temperature_is_in_the_users_unit_and_drawn_on_its_own_scale() {
    let h = [sample(300, 12.0)];
    let mut i = gpu_info(Support::Yes, Support::Yes);
    i.temp_max_c = Some(90.0);
    let c = rows(&source(&h, &i, false));
    let f = rows(&source(&h, &i, true));
    assert_eq!(
        (c[3].value.as_str(), f[3].value.as_str()),
        ("62 °C", "144 °F")
    );
    // The graph's scale does not follow the unit: the values stay in Celsius.
    assert_eq!(c[3].scale, Scale::temperature(90.0));
    assert_eq!(f[3].scale, c[3].scale);
    assert_eq!(c[3].series[0][SLOTS - 1], Some(62.0));
}

#[test]
fn the_network_rows_scale_follows_both_series() {
    let mb = 1024 * 1024;
    let h = [
        Sample {
            net_down: Some(2 * mb),
            net_up: Some(7 * mb),
            ..sample(300, 1.0)
        },
        sample(1300, 1.0),
    ];
    let i = gpu_info(Support::Yes, Support::Yes);
    let net = rows(&source(&h, &i, false)).pop().unwrap();
    assert_eq!(net.scale.max, 7.0 * mb as f32);
    assert_eq!(net.series[DOWN][SLOTS - 1], Some(2.0 * mb as f32));
    assert_eq!(net.series[UP][SLOTS - 1], Some(7.0 * mb as f32));
}

#[test]
fn a_sample_missing_one_value_leaves_a_gap_in_that_graph_only() {
    let h = [
        Sample {
            cpu: None,
            ..sample(300, 1.0)
        },
        sample(1300, 20.0),
    ];
    let i = gpu_info(Support::Yes, Support::Yes);
    let all = rows(&source(&h, &i, false));
    assert_eq!(all[0].series[0][SLOTS - 1], None);
    assert_eq!(all[0].series[0][SLOTS - 2], Some(20.0));
    assert_eq!(all[2].series[0][SLOTS - 1], Some(40.0), "the GPU is there");
    // The reading is the newest fresh one.
    assert_eq!(all[0].value, "20 %");
}
