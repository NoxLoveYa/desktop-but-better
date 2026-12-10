use std::time::Instant;

use dbb_win::stats::Costs;

use super::*;

fn on() -> TopBar {
    TopBar {
        stats: true,
        stats_cpu: true,
        stats_ram: false,
        stats_gpu: true,
        stats_gpu_temp: true,
        stats_net: false,
        ..TopBar::default()
    }
}

fn info() -> Info {
    Info {
        available: true,
        gpu_load: Support::Yes,
        gpu_temp: Support::Yes,
        ..Info::default()
    }
}

fn shown() -> Shown {
    Shown {
        cpu: Some(12),
        ram: Some(41),
        gpu: Some(40),
        temp_c: Some(62),
        net: Some(("1.2M".into(), "80K".into())),
    }
}

/// The item in text style, with no samples.
fn inputs(top: &TopBar, shown: &Shown, info: &Info) -> Option<StatsInputs> {
    segments(top, shown, info, &[])
}

fn kinds(i: &StatsInputs) -> Vec<StatKind> {
    i.segments.iter().map(|s| s.kind).collect()
}

fn values(i: &StatsInputs) -> Vec<&str> {
    i.segments.iter().map(|s| s.value.as_str()).collect()
}

fn widest(i: &StatsInputs) -> Vec<&str> {
    i.segments.iter().map(|s| s.widest.as_str()).collect()
}

const ALL_KINDS: [StatKind; 5] = [
    StatKind::Cpu,
    StatKind::Ram,
    StatKind::Gpu,
    StatKind::GpuTemp,
    StatKind::Net,
];

fn all() -> TopBar {
    TopBar {
        stats_ram: true,
        stats_net: true,
        ..on()
    }
}

#[test]
fn the_default_values_are_cpu_gpu_and_the_temperature() {
    let i = inputs(&on(), &shown(), &info()).unwrap();
    assert_eq!(kinds(&i), [StatKind::Cpu, StatKind::Gpu, StatKind::GpuTemp]);
    assert_eq!(values(&i), ["12%", "40%", "62°"]);
    // The release default is those three.
    let d = TopBar::default();
    assert!(d.stats_cpu && d.stats_gpu && d.stats_gpu_temp && !d.stats_ram && !d.stats_net);
}

#[test]
fn all_five_values_come_in_their_order() {
    let i = inputs(&all(), &shown(), &info()).unwrap();
    assert_eq!(kinds(&i), ALL_KINDS);
    assert_eq!(values(&i), ["12%", "41%", "40%", "62°", "↓1.2M ↑80K"]);
}

#[test]
fn the_unit_setting_picks_the_temperature_and_the_width_of_its_cell() {
    // Celsius is the default: 62° in a cell for 100°.
    let c = inputs(&on(), &shown(), &info()).unwrap();
    assert_eq!(on().stats_temp_unit, StatsTempUnit::Celsius);
    assert_eq!(values(&c), ["12%", "40%", "62°"]);
    assert_eq!(widest(&c), ["100%", "100%", "100°"]);
    let top = TopBar {
        stats_temp_unit: StatsTempUnit::Fahrenheit,
        ..on()
    };
    let f = inputs(&top, &shown(), &info()).unwrap();
    assert_eq!(values(&f), ["12%", "40%", "144°"]);
    assert_eq!(widest(&f), ["100%", "100%", "212°"]);
}

#[test]
fn the_setting_off_or_no_value_on_or_a_failed_worker_gives_no_item() {
    assert_eq!(
        inputs(
            &TopBar {
                stats: false,
                ..on()
            },
            &shown(),
            &info()
        ),
        None
    );
    let none = TopBar {
        stats_cpu: false,
        stats_gpu: false,
        stats_gpu_temp: false,
        ..on()
    };
    assert_eq!(inputs(&none, &shown(), &info()), None);
    let failed = Info {
        available: false,
        ..info()
    };
    assert_eq!(inputs(&on(), &shown(), &failed), None);
}

#[test]
fn a_source_the_gpu_does_not_give_is_left_out() {
    let no_temp = Info {
        gpu_temp: Support::No,
        ..info()
    };
    let i = inputs(&on(), &shown(), &no_temp).unwrap();
    assert_eq!(kinds(&i), [StatKind::Cpu, StatKind::Gpu]);
    let no_gpu = Info {
        gpu_load: Support::No,
        gpu_temp: Support::No,
        ..info()
    };
    let i = inputs(&on(), &shown(), &no_gpu).unwrap();
    assert_eq!(kinds(&i), [StatKind::Cpu]);
    // Nothing else is left: the item goes.
    let only_gpu = TopBar {
        stats_cpu: false,
        ..on()
    };
    assert_eq!(inputs(&only_gpu, &shown(), &no_gpu), None);
}

#[test]
fn the_temperature_without_the_gpu_load_is_still_the_gpu_temperature() {
    // The segment's kind is what compose draws the thermometer for, with or without the GPU's load before it.
    let no_load = Info {
        gpu_load: Support::No,
        ..info()
    };
    let i = inputs(&on(), &shown(), &no_load).unwrap();
    assert_eq!(kinds(&i), [StatKind::Cpu, StatKind::GpuTemp]);
    assert_eq!(values(&i), ["12%", "62°"]);
}

#[test]
fn a_value_not_read_yet_shows_a_dash_in_the_same_cell() {
    let i = inputs(&all(), &Shown::default(), &info()).unwrap();
    assert_eq!(values(&i), ["–"; 5]);
    let read = inputs(&all(), &shown(), &info()).unwrap();
    assert_eq!(
        widest(&i),
        widest(&read),
        "the cell does not depend on the value"
    );
    assert_eq!(
        widest(&read),
        ["100%", "100%", "100%", "100°", "↓999M ↑999M"]
    );
    // A long reading and a short one give the same cells.
    let long = Shown {
        cpu: Some(100),
        net: Some(("999M".into(), "999M".into())),
        ..shown()
    };
    let short = Shown {
        cpu: Some(0),
        net: Some(("0K".into(), "0K".into())),
        ..shown()
    };
    assert_eq!(
        widest(&inputs(&all(), &long, &info()).unwrap()),
        widest(&inputs(&all(), &short, &info()).unwrap())
    );
}

fn sample(cpu: Option<f32>, gpu: Option<f32>, ram: Option<(u64, u64)>) -> Sample {
    Sample {
        at: Instant::now(),
        cpu,
        ram_used: ram.map(|r| r.0),
        ram_total: ram.map(|r| r.1),
        gpu,
        gpu_temp_c: Some(60.0),
        net_down: Some(1),
        net_up: Some(1),
        costs: Costs::default(),
    }
}

fn graph_top() -> TopBar {
    TopBar {
        stats_style: StatsStyle::Graph,
        stats_ram: true,
        stats_net: true,
        ..on()
    }
}

#[test]
fn the_bars_are_the_last_ten_readings_oldest_on_the_left() {
    // Newest first, as the ring gives them.
    let h: Vec<Sample> = (0..12)
        .map(|n| sample(Some(100.0 - 10.0 * n as f32), None, None))
        .collect();
    let bars = spark_bars(&h, |s| s.cpu);
    assert_eq!(bars.len(), SPARK_BARS);
    // 100 is the newest (rightmost); the oldest of the ten is 10; the two older samples are not drawn.
    assert_eq!(bars, [10, 20, 30, 40, 50, 60, 70, 80, 90, 100]);
}

#[test]
fn the_bars_before_the_first_sample_and_missing_readings_are_empty() {
    let h = [
        sample(Some(50.0), None, None),
        sample(None, None, None),
        sample(Some(250.0), None, None),
    ];
    // Three samples: the newest on the right, the rest empty; a reading past the ends is clamped.
    assert_eq!(spark_bars(&h, |s| s.cpu), [0, 0, 0, 0, 0, 0, 0, 100, 0, 50]);
    assert_eq!(spark_bars(&[], |s| s.cpu), [0; SPARK_BARS]);
}

#[test]
fn a_reading_is_rounded_to_a_height_of_the_graph() {
    let h = [
        sample(Some(12.4), None, None),
        sample(Some(12.6), None, None),
    ];
    assert_eq!(spark_bars(&h, |s| s.cpu)[8..], [13, 12]);
}

#[test]
fn the_graph_style_gives_the_percentages_bars_and_keeps_the_rest_as_text() {
    let h = [sample(Some(40.0), Some(70.0), Some((8 << 30, 32 << 30)))];
    let i = segments(&graph_top(), &shown(), &info(), &h).unwrap();
    let graphs: Vec<Option<u8>> = i
        .segments
        .iter()
        .map(|s| s.graph.map(|g| g[SPARK_BARS - 1]))
        .collect();
    // CPU, RAM and GPU have bars (the newest one is the last); the temperature and the network stay text.
    assert_eq!(graphs, [Some(40), Some(25), Some(70), None, None]);
    assert_eq!(kinds(&i), ALL_KINDS);
    // The cells do not change with the style but for the graphs' own width, which compose measures.
    assert_eq!(
        widest(&i),
        widest(&inputs(&all(), &shown(), &info()).unwrap())
    );
}

#[test]
fn the_text_style_has_no_bars() {
    let h = [sample(Some(40.0), Some(70.0), None)];
    let i = segments(&all(), &shown(), &info(), &h).unwrap();
    assert!(i.segments.iter().all(|s| s.graph.is_none()));
}
