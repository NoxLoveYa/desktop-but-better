use std::time::{Duration, Instant};

use super::cpu::{busy_percent, Cpu, CpuTimes};
use super::gpu::{celsius, Gpu};
use super::meter::{cycles_to_us, timed};
use super::net::{sum, Net, NetCounters, Row};
use super::ring::Ring;
use super::worker::{Action, Control, Sampler, Sources, Timer, RESUME_DELAY};
use super::{Rate, Support, Wanted};

fn times(idle: u64, kernel: u64, user: u64) -> CpuTimes {
    CpuTimes { idle, kernel, user }
}

fn secs(base: Instant, s: u64) -> Instant {
    base + Duration::from_secs(s)
}

// --- CPU ----------------------------------------------------------------------------------------------------------

#[test]
fn cpu_busy_share_of_the_delta() {
    // Kernel time includes idle: 1000 ticks in all, 750 of them idle.
    let p = busy_percent(times(0, 0, 0), times(750, 800, 200)).unwrap();
    assert!((p - 25.0).abs() < 1e-4, "{p}");
    assert_eq!(
        busy_percent(times(0, 0, 0), times(0, 500, 500)),
        Some(100.0)
    );
    assert_eq!(
        busy_percent(times(0, 0, 0), times(1000, 1000, 0)),
        Some(0.0)
    );
}

#[test]
fn cpu_zero_or_negative_denominator_gives_nothing() {
    let t = times(10, 100, 50);
    assert_eq!(busy_percent(t, t), None);
    // Counters that went backwards.
    assert_eq!(busy_percent(times(10, 100, 50), times(5, 60, 30)), None);
    assert_eq!(busy_percent(times(0, 100, 0), times(0, 40, 30)), None);
}

#[test]
fn cpu_idle_above_total_is_clamped() {
    assert_eq!(
        busy_percent(times(0, 0, 0), times(1100, 1000, 0)),
        Some(0.0)
    );
}

#[test]
fn cpu_first_step_is_a_baseline_and_a_bad_delta_keeps_the_last_value() {
    let mut cpu = Cpu::default();
    assert_eq!(cpu.step(times(0, 0, 0)), None);
    assert_eq!(cpu.step(times(50, 100, 0)), Some(50.0));
    // The same counters twice: no usable delta, the last value stays.
    assert_eq!(cpu.step(times(50, 100, 0)), Some(50.0));
    cpu.reset();
    assert_eq!(cpu.step(times(60, 120, 0)), None);
}

// --- GPU ----------------------------------------------------------------------------------------------------------

#[test]
fn gpu_load_is_the_busiest_node() {
    let t0 = Instant::now();
    let mut gpu = Gpu::default();
    assert_eq!(gpu.step(&[0, 0, 0], t0), None);
    // Over 1 s (10_000_000 ticks): 50 %, 10 % and 0 %.
    let load = gpu.step(&[5_000_000, 1_000_000, 0], secs(t0, 1)).unwrap();
    assert!((load - 50.0).abs() < 1e-3, "{load}");
}

#[test]
fn gpu_load_is_clamped_to_100() {
    let t0 = Instant::now();
    let mut gpu = Gpu::default();
    gpu.step(&[0], t0);
    assert_eq!(gpu.step(&[30_000_000], secs(t0, 1)), Some(100.0));
}

#[test]
fn gpu_counter_going_backwards_restarts_the_baseline_and_shows_the_last_value() {
    let t0 = Instant::now();
    let mut gpu = Gpu::default();
    gpu.step(&[0, 0], t0);
    let first = gpu.step(&[2_000_000, 0], secs(t0, 1));
    assert!((first.unwrap() - 20.0).abs() < 1e-3);
    // A driver reset: node 0 restarts from a small number.
    assert_eq!(gpu.step(&[100, 9_000_000], secs(t0, 2)), first);
    // The baseline is the reset reading: 3_000_000 more on node 1 over a second.
    let next = gpu.step(&[100, 12_000_000], secs(t0, 3)).unwrap();
    assert!((next - 30.0).abs() < 1e-3, "{next}");
}

#[test]
fn gpu_node_count_change_restarts_the_baseline() {
    let t0 = Instant::now();
    let mut gpu = Gpu::default();
    gpu.step(&[0, 0], t0);
    assert_eq!(gpu.step(&[1, 2, 3], secs(t0, 1)), None);
    assert!(gpu.step(&[1, 2, 3], secs(t0, 2)).is_some());
}

#[test]
fn deci_celsius_to_degrees() {
    assert_eq!(celsius(625), Some(62.5));
    assert_eq!(celsius(0), None);
    // A driver that fills garbage is not believed.
    assert_eq!(celsius(u32::MAX), None);
}

// --- network --------------------------------------------------------------------------------------------------------

fn row(flags: u8, up: bool, down: u64, out: u64) -> Row {
    Row {
        flags,
        up,
        in_octets: down,
        out_octets: out,
    }
}

#[test]
fn net_sums_hardware_interfaces_that_are_up() {
    let rows = [
        row(0b01, true, 100, 10),  // hardware, up: counted
        row(0b01, false, 500, 50), // hardware, down
        row(0b00, true, 700, 70),  // virtual
        row(0b11, true, 900, 90),  // hardware but a filter
        row(0b101, true, 1, 2),    // hardware with the connector bit: counted
    ];
    assert_eq!(sum(rows), NetCounters { down: 101, up: 12 });
}

#[test]
fn net_rate_is_the_delta_over_the_wall_time() {
    let t0 = Instant::now();
    let mut net = Net::default();
    assert_eq!(
        net.step(
            NetCounters {
                down: 1000,
                up: 100
            },
            t0
        ),
        None
    );
    let rate = net.step(
        NetCounters {
            down: 3000,
            up: 300,
        },
        secs(t0, 2),
    );
    assert_eq!(rate, Some((1000, 100)));
}

#[test]
fn net_counter_reset_restarts_the_baseline_and_shows_the_last_value() {
    let t0 = Instant::now();
    let mut net = Net::default();
    net.step(NetCounters { down: 0, up: 0 }, t0);
    let first = net.step(NetCounters { down: 2000, up: 0 }, secs(t0, 1));
    assert_eq!(first, Some((2000, 0)));
    // An interface left: the sum dropped.
    assert_eq!(
        net.step(NetCounters { down: 500, up: 0 }, secs(t0, 2)),
        first
    );
    assert_eq!(
        net.step(NetCounters { down: 1500, up: 0 }, secs(t0, 3)),
        Some((1000, 0))
    );
}

// --- ring -----------------------------------------------------------------------------------------------------------

#[test]
fn ring_keeps_the_newest_first_and_drops_the_oldest() {
    let mut ring = Ring::new(3);
    assert!(ring.newest().is_none());
    for i in 1..=2 {
        ring.push(i);
    }
    assert_eq!(ring.newest_first().copied().collect::<Vec<_>>(), [2, 1]);
    for i in 3..=7 {
        ring.push(i);
    }
    assert_eq!(ring.newest_first().copied().collect::<Vec<_>>(), [7, 6, 5]);
    assert_eq!(ring.newest(), Some(&7));
    ring.clear();
    assert_eq!(ring.newest_first().count(), 0);
}

#[test]
fn ring_of_the_history_size_wraps() {
    let mut ring = Ring::new(super::HISTORY);
    for i in 0..super::HISTORY * 2 + 5 {
        ring.push(i);
    }
    let all: Vec<usize> = ring.newest_first().copied().collect();
    assert_eq!(all.len(), 128);
    assert_eq!(all[0], 128 * 2 + 4);
    assert_eq!(all[127], 128 + 5);
}

// --- the meter ------------------------------------------------------------------------------------------------------

#[test]
fn cycles_become_microseconds_rounded_up() {
    assert_eq!(cycles_to_us(3_000, 3_000.0), 1);
    assert_eq!(cycles_to_us(3_001, 3_000.0), 2);
    assert_eq!(cycles_to_us(1, 3_000.0), 1);
    assert_eq!(cycles_to_us(0, 3_000.0), 0);
    assert_eq!(cycles_to_us(5, 0.0), 0);
}

#[test]
fn a_timed_read_returns_its_value() {
    let (value, _us) = timed(|| 7);
    assert_eq!(value, 7);
}

// --- the rate control ---------------------------------------------------------------------------------------------

#[derive(Debug, PartialEq, Eq)]
enum Call {
    Arm(Duration, Duration),
    Cancel,
}

#[derive(Default)]
struct FakeTimer(Vec<Call>);

impl Timer for FakeTimer {
    fn arm(&mut self, due: Duration, period: Duration) {
        self.0.push(Call::Arm(due, period));
    }
    fn cancel(&mut self) {
        self.0.push(Call::Cancel);
    }
}

fn every(s: u64) -> Rate {
    Rate::Every(Duration::from_secs(s))
}

#[test]
fn control_arms_on_resume_with_a_baseline_and_a_short_first_wait() {
    let (mut c, mut t) = (Control::new(), FakeTimer::default());
    assert_eq!(c.apply(every(2), &mut t), Action::Baseline);
    assert_eq!(
        t.0,
        [Call::Arm(RESUME_DELAY, Duration::from_secs(2))],
        "the first values come 500 ms after the baseline, then the period"
    );
}

#[test]
fn control_off_cancels_and_pauses() {
    let (mut c, mut t) = (Control::new(), FakeTimer::default());
    c.apply(every(2), &mut t);
    t.0.clear();
    assert_eq!(c.apply(Rate::Off, &mut t), Action::Pause);
    assert_eq!(t.0, [Call::Cancel]);
}

#[test]
fn control_a_new_period_cancels_and_re_arms_without_a_baseline() {
    let (mut c, mut t) = (Control::new(), FakeTimer::default());
    c.apply(every(2), &mut t);
    t.0.clear();
    assert_eq!(c.apply(every(1), &mut t), Action::None);
    assert_eq!(
        t.0,
        [
            Call::Cancel,
            Call::Arm(Duration::from_secs(1), Duration::from_secs(1))
        ]
    );
}

#[test]
fn control_a_repeat_touches_nothing() {
    let (mut c, mut t) = (Control::new(), FakeTimer::default());
    assert_eq!(c.apply(Rate::Off, &mut t), Action::None);
    c.apply(every(2), &mut t);
    t.0.clear();
    assert_eq!(c.apply(every(2), &mut t), Action::None);
    assert!(t.0.is_empty());
}

#[test]
fn control_a_resume_after_off_takes_a_baseline_again() {
    let (mut c, mut t) = (Control::new(), FakeTimer::default());
    c.apply(every(2), &mut t);
    c.apply(Rate::Off, &mut t);
    assert_eq!(c.apply(every(2), &mut t), Action::Baseline);
}

#[test]
fn control_a_period_shorter_than_the_resume_delay_waits_one_period() {
    let (mut c, mut t) = (Control::new(), FakeTimer::default());
    c.apply(Rate::Every(Duration::from_millis(200)), &mut t);
    assert_eq!(
        t.0,
        [Call::Arm(
            Duration::from_millis(200),
            Duration::from_millis(200)
        )]
    );
}

#[test]
fn control_a_zero_period_is_raised() {
    let (mut c, mut t) = (Control::new(), FakeTimer::default());
    c.apply(Rate::Every(Duration::ZERO), &mut t);
    assert_eq!(
        t.0,
        [Call::Arm(
            Duration::from_millis(100),
            Duration::from_millis(100)
        )]
    );
}

// --- the sampler ----------------------------------------------------------------------------------------------------

/// Counters that grow by a fixed step at every read.
#[derive(Default)]
struct Fake {
    reads: u64,
    gpu_ok: bool,
    deci: u32,
}

impl Sources for Fake {
    fn cpu_times(&mut self) -> Option<CpuTimes> {
        self.reads += 1;
        let n = self.reads * 1000;
        Some(times(n / 2, n, 0)) // half idle
    }
    fn memory(&mut self) -> Option<(u64, u64)> {
        Some((4, 16))
    }
    fn gpu_runs(&mut self) -> Option<Vec<i64>> {
        self.gpu_ok.then(|| vec![(self.reads * 5_000_000) as i64])
    }
    fn gpu_temp_deci(&mut self) -> Option<u32> {
        Some(self.deci)
    }
    fn net(&mut self) -> Option<NetCounters> {
        Some(NetCounters {
            down: self.reads * 1000,
            up: self.reads * 10,
        })
    }
    fn adapter(&self) -> Option<(String, Option<f32>, u32)> {
        self.gpu_ok.then(|| ("Test GPU".to_string(), Some(95.0), 3))
    }
}

#[test]
fn a_baseline_after_resume_shows_no_delta_value_until_the_second_sample() {
    let t0 = Instant::now();
    let mut sampler = Sampler::new(Fake {
        gpu_ok: true,
        deci: 625,
        ..Fake::default()
    });
    let wanted = Wanted::ALL;
    let baseline = sampler.sample(wanted, t0);
    assert_eq!(baseline.cpu, None);
    assert_eq!(baseline.gpu, None);
    assert_eq!((baseline.net_down, baseline.net_up), (None, None));
    // Instant values do not need a baseline.
    assert_eq!((baseline.ram_used, baseline.ram_total), (Some(4), Some(16)));
    assert_eq!(baseline.gpu_temp_c, Some(62.5));

    let second = sampler.sample(wanted, secs(t0, 1));
    assert_eq!(second.cpu, Some(50.0));
    assert!(second.gpu.is_some());
    assert_eq!(second.net_up, Some(10));

    // Paused: the next read is a baseline again.
    sampler.reset();
    let resumed = sampler.sample(wanted, secs(t0, 60));
    assert_eq!(
        (resumed.cpu, resumed.gpu, resumed.net_down),
        (None, None, None)
    );
    assert_eq!(sampler.sample(wanted, secs(t0, 61)).cpu, Some(50.0));
}

#[test]
fn a_source_that_is_not_wanted_is_not_read_and_loses_its_baseline() {
    let t0 = Instant::now();
    let mut sampler = Sampler::new(Fake::default());
    let cpu_only = Wanted {
        cpu: true,
        ..Wanted::NONE
    };
    let s = sampler.sample(cpu_only, t0);
    assert_eq!((s.ram_used, s.gpu_temp_c, s.net_down), (None, None, None));
    assert_eq!(
        s.costs.ram_us + s.costs.gpu_us + s.costs.gpu_temp_us + s.costs.net_us,
        0
    );
    assert!(sampler.sample(cpu_only, secs(t0, 1)).cpu.is_some());
    // The CPU is dropped for a tick: it needs two points again.
    sampler.sample(Wanted::NONE, secs(t0, 2));
    assert_eq!(sampler.sample(cpu_only, secs(t0, 3)).cpu, None);
}

#[test]
fn support_follows_the_last_read() {
    let t0 = Instant::now();
    let mut sampler = Sampler::new(Fake::default());
    assert_eq!(sampler.info().gpu_load, Support::Unknown);
    let s = sampler.sample(Wanted::ALL, t0);
    // No GPU engine, and a driver that reports 0 °C: both left out.
    assert_eq!((s.gpu, s.gpu_temp_c), (None, None));
    let info = sampler.info();
    assert_eq!((info.gpu_load, info.gpu_temp), (Support::No, Support::No));
    assert_eq!(info.gpu_name, "");

    sampler.sources.gpu_ok = true;
    sampler.sources.deci = 700;
    sampler.sample(Wanted::ALL, secs(t0, 1));
    let info = sampler.info();
    assert_eq!((info.gpu_load, info.gpu_temp), (Support::Yes, Support::Yes));
    assert_eq!(
        (info.gpu_name.as_str(), info.temp_top_c()),
        ("Test GPU", 95.0)
    );
    assert_eq!(info.gpu_nodes, 3);

    sampler.reset_gpu();
    assert_eq!(sampler.info().gpu_load, Support::Unknown);
}

#[test]
fn the_temperature_graph_tops_at_100_without_a_driver_maximum() {
    assert_eq!(super::Info::default().temp_top_c(), 100.0);
}
