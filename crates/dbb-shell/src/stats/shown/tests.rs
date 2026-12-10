use std::time::Instant;

use dbb_win::stats::Costs;

use super::*;

fn sample() -> Sample {
    Sample {
        at: Instant::now(),
        cpu: None,
        ram_used: None,
        ram_total: None,
        gpu: None,
        gpu_temp_c: None,
        net_down: None,
        net_up: None,
        costs: Costs::default(),
    }
}

fn cpu(v: f32) -> Sample {
    Sample {
        cpu: Some(v),
        ..sample()
    }
}

fn cpu_only() -> Wanted {
    Wanted {
        cpu: true,
        ..Wanted::NONE
    }
}

/// The shown cpu after each of `readings`, starting from nothing.
fn run(readings: &[f32]) -> Vec<Option<u8>> {
    let mut shown = Shown::default();
    readings
        .iter()
        .map(|&v| {
            shown.update(&cpu(v), &cpu_only());
            shown.cpu
        })
        .collect()
}

#[test]
fn a_percentage_moves_only_by_two_points_or_more() {
    // 12 -> 13: still 12. 12 -> 14: moves. Both directions.
    assert_eq!(run(&[12.0, 13.0]), [Some(12), Some(12)]);
    assert_eq!(run(&[12.0, 14.0]), [Some(12), Some(14)]);
    assert_eq!(run(&[12.0, 11.0]), [Some(12), Some(12)]);
    assert_eq!(run(&[12.0, 10.0]), [Some(12), Some(10)]);
    // It is compared with what is shown, not with the last reading: 12, 13, 13 stays at 12 and 12, 13, 14 moves.
    assert_eq!(run(&[12.0, 13.0, 14.0]), [Some(12), Some(12), Some(14)]);
    // The reading is rounded first.
    assert_eq!(run(&[12.4, 12.6]), [Some(12), Some(12)]);
}

#[test]
fn zero_and_a_hundred_are_always_shown() {
    assert_eq!(run(&[2.0, 0.0]), [Some(2), Some(0)]);
    assert_eq!(run(&[1.0, 0.0]), [Some(1), Some(0)]);
    assert_eq!(run(&[99.0, 100.0]), [Some(99), Some(100)]);
    // Only arriving there is exempt: leaving 0 for 1 is one point, so it stays.
    assert_eq!(run(&[0.0, 1.0]), [Some(0), Some(0)]);
    assert_eq!(run(&[100.0, 99.0]), [Some(100), Some(100)]);
    // A reading past the ends is clamped.
    assert_eq!(run(&[140.0]), [Some(100)]);
    assert_eq!(run(&[-3.0]), [Some(0)]);
}

#[test]
fn an_unchanged_picture_reports_no_change() {
    let mut shown = Shown::default();
    assert!(shown.update(&cpu(12.0), &cpu_only()), "the first value");
    assert!(
        !shown.update(&cpu(13.0), &cpu_only()),
        "a point is not news"
    );
    assert!(shown.update(&cpu(15.0), &cpu_only()));
    assert!(!shown.update(&cpu(15.0), &cpu_only()));
}

#[test]
fn a_value_that_is_not_wanted_is_dropped() {
    let mut shown = Shown::default();
    let s = Sample {
        cpu: Some(40.0),
        gpu: Some(60.0),
        ..sample()
    };
    shown.update(&s, &Wanted::ALL);
    assert_eq!((shown.cpu, shown.gpu), (Some(40), Some(60)));
    // The bar stops asking for the GPU: it goes at once, the CPU stays.
    assert!(shown.update(&s, &cpu_only()));
    assert_eq!((shown.cpu, shown.gpu), (Some(40), None));
}

#[test]
fn a_source_that_never_answered_shows_nothing() {
    let mut shown = Shown::default();
    shown.update(&cpu(40.0), &Wanted::ALL);
    assert_eq!(shown.gpu, None);
    assert_eq!(shown.temp_c, None);
    assert_eq!(shown.net, None);
}

#[test]
fn a_reading_that_is_missing_keeps_what_is_shown() {
    // The first sample after a pause has no second point; a counter that went backwards gives none either.
    let mut shown = Shown::default();
    let full = Sample {
        cpu: Some(40.0),
        gpu_temp_c: Some(60.0),
        net_down: Some(2048),
        net_up: Some(1024),
        ..sample()
    };
    shown.update(&full, &Wanted::ALL);
    let before = shown.clone();
    assert!(!shown.update(&sample(), &Wanted::ALL), "nothing changed");
    assert_eq!(shown, before);
}

#[test]
fn memory_is_the_share_in_use() {
    let mut shown = Shown::default();
    let s = Sample {
        ram_used: Some(8 << 30),
        ram_total: Some(32 << 30),
        ..sample()
    };
    shown.update(
        &s,
        &Wanted {
            ram: true,
            ..Wanted::NONE
        },
    );
    assert_eq!(shown.ram, Some(25));
    // No total (or a zero one) is no reading: nothing is shown, or what was shown stays.
    let none = Sample {
        ram_used: Some(1),
        ram_total: Some(0),
        ..sample()
    };
    shown.update(&none, &Wanted::ALL);
    assert_eq!(shown.ram, Some(25));
    let mut fresh = Shown::default();
    fresh.update(&none, &Wanted::ALL);
    assert_eq!(fresh.ram, None);
}

#[test]
fn a_temperature_moves_with_each_whole_degree() {
    let wanted = Wanted {
        gpu_temp: true,
        ..Wanted::NONE
    };
    let mut shown = Shown::default();
    let at = |t: f32| Sample {
        gpu_temp_c: Some(t),
        ..sample()
    };
    assert!(shown.update(&at(61.6), &wanted));
    assert_eq!(shown.temp_c, Some(62));
    assert!(!shown.update(&at(62.4), &wanted), "still 62");
    assert!(shown.update(&at(63.0), &wanted));
    assert_eq!(shown.temp_c, Some(63));
}

#[test]
fn speeds_are_written_in_k_m_and_g() {
    for (bytes, text) in [
        (0, "0K"),
        (20, "0K"),
        (60, "0.1K"),
        (1024, "1.0K"),
        (80 * 1024, "80K"),
        (1_258_291, "1.2M"),
        (999 * 1024, "999K"),
        (1000 * 1024, "1.0M"),
        (25 * 1024 * 1024, "25M"),
        (3 << 30, "3.0G"),
    ] {
        assert_eq!(speed_text(bytes), text, "{bytes}");
    }
}

#[test]
fn the_network_text_moves_with_what_is_written() {
    let wanted = Wanted {
        net: true,
        ..Wanted::NONE
    };
    let mut shown = Shown::default();
    let at = |down: u64, up: u64| Sample {
        net_down: Some(down),
        net_up: Some(up),
        ..sample()
    };
    assert!(shown.update(&at(1_258_291, 80 * 1024), &wanted));
    assert_eq!(shown.net, Some(("1.2M".into(), "80K".into())));
    // A change below the written precision is no news.
    assert!(!shown.update(&at(1_262_000, 80 * 1024 + 100), &wanted));
    assert!(shown.update(&at(1_400_000, 80 * 1024), &wanted));
}
