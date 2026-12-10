use std::time::{Duration, Instant};

use super::super::gpu::{celsius, Gpu, NodeRun};
use super::secs;

// --- GPU ----------------------------------------------------------------------------------------------------------

/// Every node read, numbered from 0.
fn all(runs: &[i64]) -> Vec<NodeRun> {
    runs.iter()
        .enumerate()
        .map(|(n, &r)| (n as u32, r))
        .collect()
}

/// A read of the nodes the sampler would read: all of them when a full scan is due, else the active ones.
fn read(gpu: &mut Gpu, runs: &[i64], at: Instant) -> Option<f32> {
    let full = gpu.full_scan_due(at);
    let nodes: Vec<NodeRun> = if full {
        all(runs)
    } else {
        gpu.active()
            .iter()
            .map(|&n| (n, runs[n as usize]))
            .collect()
    };
    gpu.step(&nodes, full, at)
}

#[test]
fn gpu_load_is_the_busiest_node() {
    let t0 = Instant::now();
    let mut gpu = Gpu::default();
    assert_eq!(read(&mut gpu, &[0, 0, 0], t0), None);
    // Over 1 s (10_000_000 ticks): 50 %, 10 % and 0 %.
    let load = read(&mut gpu, &[5_000_000, 1_000_000, 0], secs(t0, 1)).unwrap();
    assert!((load - 50.0).abs() < 1e-3, "{load}");
}

#[test]
fn gpu_load_is_clamped_to_100() {
    let t0 = Instant::now();
    let mut gpu = Gpu::default();
    read(&mut gpu, &[0], t0);
    assert_eq!(read(&mut gpu, &[30_000_000], secs(t0, 1)), Some(100.0));
}

#[test]
fn gpu_counter_going_backwards_restarts_the_baseline_and_shows_the_last_value() {
    let t0 = Instant::now();
    let mut gpu = Gpu::default();
    read(&mut gpu, &[0, 0], t0);
    let first = read(&mut gpu, &[2_000_000, 1_000_000], secs(t0, 1));
    assert!((first.unwrap() - 20.0).abs() < 1e-3);
    // A driver reset: node 0 restarts from a small number.
    assert_eq!(read(&mut gpu, &[100, 9_000_000], secs(t0, 2)), first);
    // The baseline is the reset reading: 3_000_000 more on node 1 over a second.
    let next = read(&mut gpu, &[100, 12_000_000], secs(t0, 3)).unwrap();
    assert!((next - 30.0).abs() < 1e-3, "{next}");
}

#[test]
fn gpu_negative_running_times_are_deltas_like_any_other() {
    // The 3D engine of some drivers counts from a negative number.
    let t0 = Instant::now();
    let mut gpu = Gpu::default();
    read(&mut gpu, &[-5_000_000], t0);
    let load = read(&mut gpu, &[-4_000_000], secs(t0, 1)).unwrap();
    assert!((load - 10.0).abs() < 1e-3, "{load}");
}

#[test]
fn gpu_reads_every_node_until_the_first_decision_then_only_the_active_ones() {
    let t0 = Instant::now();
    let mut gpu = Gpu::default();
    assert!(gpu.full_scan_due(t0));
    read(&mut gpu, &[0, 0, 0, 0], t0);
    // Not yet: 100 ms after the baseline.
    assert!(!gpu.full_scan_due(t0 + Duration::from_millis(100)));
    // 1 s later: node 1 ran 30 %, node 3 ran 0.1 %, the others nothing.
    let at = secs(t0, 1);
    assert!(gpu.full_scan_due(at));
    read(&mut gpu, &[0, 3_000_000, 0, 10_000], at);
    assert_eq!(gpu.active(), [1]);
    assert!(!gpu.full_scan_due(secs(t0, 2)));
    assert!(!gpu.full_scan_due(secs(t0, 20)));
    assert!(gpu.full_scan_due(secs(t0, 21)));
}

#[test]
fn gpu_value_comes_from_the_active_nodes_between_full_scans() {
    let t0 = Instant::now();
    let mut gpu = Gpu::default();
    read(&mut gpu, &[0, 0, 0], t0);
    read(&mut gpu, &[0, 2_000_000, 0], secs(t0, 1)); // decides: node 1 only
    let at = secs(t0, 2);
    assert!(!gpu.full_scan_due(at));
    // Node 2 would be 100 % but is not read: the value is node 1's 40 %.
    let load = read(&mut gpu, &[0, 6_000_000, 99_000_000], at).unwrap();
    assert!((load - 40.0).abs() < 1e-3, "{load}");
}

#[test]
fn gpu_full_scan_finds_a_node_that_started_and_keeps_the_tick_value_to_the_active_nodes() {
    let t0 = Instant::now();
    let mut gpu = Gpu::default();
    read(&mut gpu, &[0, 0, 0], t0);
    read(&mut gpu, &[1_000_000, 0, 0], secs(t0, 1)); // active: node 0
    let mut runs = [1_000_000, 0, 0];
    for s in 2..21 {
        runs[0] += 1_000_000;
        read(&mut gpu, &runs, secs(t0, s));
    }
    // Node 2 ran 50 % of the last 20 s (100_000_000 ticks over 20 s): found by the scan at 21 s. The tick value
    // is still node 0's 10 %: node 2's load over 20 s is not a load over the last second.
    runs[0] += 1_000_000;
    runs[2] = 100_000_000;
    let at = secs(t0, 21);
    assert!(gpu.full_scan_due(at));
    let load = read(&mut gpu, &runs, at).unwrap();
    assert!((load - 10.0).abs() < 1e-3, "{load}");
    assert_eq!(gpu.active(), [0, 2]);
    // From the next tick on node 2 counts: 70 % more over a second.
    runs[2] += 7_000_000;
    let load = read(&mut gpu, &runs, secs(t0, 22)).unwrap();
    assert!((load - 70.0).abs() < 1e-3, "{load}");
}

#[test]
fn gpu_minor_nodes_are_dropped_and_substantial_ones_kept() {
    let t0 = Instant::now();
    let mut gpu = Gpu::default();
    read(&mut gpu, &[0; 5], t0);
    // Over 1 s: 30 %, 6 %, 4 %, 0.3 %, 0 %.
    read(
        &mut gpu,
        &[3_000_000, 600_000, 400_000, 30_000, 0],
        secs(t0, 1),
    );
    assert_eq!(
        gpu.active(),
        [0, 1],
        "under 5 % and not the busiest: not read"
    );
}

#[test]
fn gpu_idle_adapter_keeps_the_busiest_node_active() {
    let t0 = Instant::now();
    let mut gpu = Gpu::default();
    read(&mut gpu, &[0, 0, 0], t0);
    read(&mut gpu, &[0, 1_000, 10], secs(t0, 1));
    assert_eq!(gpu.active(), [1], "never an empty set");
    let load = read(&mut gpu, &[0, 2_000, 10], secs(t0, 2)).unwrap();
    assert!(load < 0.5, "{load}");
}

#[test]
fn gpu_a_counter_that_went_backwards_during_a_scan_keeps_its_node_active() {
    let t0 = Instant::now();
    let mut gpu = Gpu::default();
    read(&mut gpu, &[9_000_000, 0], t0);
    read(&mut gpu, &[5, 0], secs(t0, 1));
    assert_eq!(gpu.active(), [0]);
}

#[test]
fn gpu_reset_goes_back_to_a_full_scan() {
    let t0 = Instant::now();
    let mut gpu = Gpu::default();
    read(&mut gpu, &[0, 0], t0);
    read(&mut gpu, &[1_000_000, 0], secs(t0, 1));
    assert!(!gpu.active().is_empty());
    gpu.reset();
    assert!(gpu.full_scan_due(secs(t0, 2)));
    assert!(gpu.active().is_empty());
}

#[test]
fn deci_celsius_to_degrees() {
    assert_eq!(celsius(625), Some(62.5));
    assert_eq!(celsius(0), None);
    // A driver that fills garbage is not believed.
    assert_eq!(celsius(u32::MAX), None);
}
