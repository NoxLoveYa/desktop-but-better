//! Prints the system stats once a second (`dbb_win::stats`) and, at the end, what each source cost per sample. Read
//! only: no window, no input, nothing written. Compare the values with Task Manager's Performance tab.
//!
//! `cargo run -p dbb-win --example stats-dump -- [--seconds N]` (default 30).
#![cfg(windows)]

use std::sync::mpsc::{channel, RecvTimeoutError};
use std::time::{Duration, Instant};

use dbb_win::stats::{self, Rate, Sample, Support, Wanted};

fn seconds_arg() -> u64 {
    let args: Vec<String> = std::env::args().collect();
    args.iter()
        .position(|a| a == "--seconds")
        .and_then(|i| args.get(i + 1))
        .and_then(|v| v.parse().ok())
        .unwrap_or(30)
}

fn show<T: std::fmt::Display>(v: Option<T>, unit: &str) -> String {
    v.map_or("-".to_string(), |v| format!("{v}{unit}"))
}

fn rate(v: Option<u64>) -> String {
    v.map_or("-".to_string(), |b| {
        format!("{:.1} KB/s", b as f64 / 1024.0)
    })
}

fn line(t: f64, s: &Sample) -> String {
    let gib = |b: u64| b as f64 / f64::from(1u32 << 30);
    let ram = match (s.ram_used, s.ram_total) {
        (Some(u), Some(t)) => format!(
            "{:.1}/{:.1} GiB ({:.0} %)",
            gib(u),
            gib(t),
            100.0 * u as f64 / t as f64
        ),
        _ => "-".into(),
    };
    format!(
        "{t:5.1}s  cpu {:>8}  ram {ram:<24}  gpu {:>8}  temp {:>8}  down {:>12}  up {:>12}  cost {} us",
        show(s.cpu.map(|c| format!("{c:.1}")), " %"),
        show(s.gpu.map(|g| format!("{g:.1}")), " %"),
        show(s.gpu_temp_c.map(|c| format!("{c:.1}")), " C"),
        rate(s.net_down),
        rate(s.net_up),
        s.costs.total(),
    )
}

/// p50 and max of `values`, in microseconds.
fn summary(name: &str, mut values: Vec<u32>) {
    if values.is_empty() {
        println!("  {name:<10} no sample");
        return;
    }
    values.sort_unstable();
    println!(
        "  {name:<10} p50 {:>5} us   p95 {:>5} us   max {:>5} us   ({} samples)",
        values[values.len() / 2],
        values[(values.len() * 95 / 100).min(values.len() - 1)],
        values[values.len() - 1],
        values.len()
    );
}

fn main() {
    let total = Duration::from_secs(seconds_arg());
    let (tx, rx) = channel::<Sample>();
    stats::start(move |s| {
        if let Some(s) = s {
            let _ = tx.send(*s);
        }
    })
    .expect("start the stats worker");
    stats::set_rate(Rate::Every(Duration::from_secs(1)), Wanted::ALL);

    let begin = Instant::now();
    let mut samples = Vec::new();
    while let Some(left) = total.checked_sub(begin.elapsed()) {
        match rx.recv_timeout(left) {
            Ok(s) => {
                println!("{}", line(begin.elapsed().as_secs_f64(), &s));
                samples.push(s);
            }
            Err(RecvTimeoutError::Timeout) => break,
            Err(RecvTimeoutError::Disconnected) => break,
        }
    }
    let info = stats::info();
    stats::stop();

    println!("\nGPU: {:?}, {} engines", info.gpu_name, info.gpu_nodes);
    println!(
        "  load: {:?}, temperature: {:?}, temperature max: {}",
        info.gpu_load,
        info.gpu_temp,
        show(info.temp_max_c, " C")
    );
    if info.gpu_temp == Support::Yes {
        println!("  D3DKMT reports the temperature: compare it with Task Manager's GPU tab");
    }
    println!(
        "\ncost per sample (thread CPU time of each read, {} samples):",
        samples.len()
    );
    let col = |f: fn(&Sample) -> u32| samples.iter().map(f).collect::<Vec<u32>>();
    summary("cpu", col(|s| s.costs.cpu_us));
    summary("ram", col(|s| s.costs.ram_us));
    summary("gpu", col(|s| s.costs.gpu_us));
    summary("gpu temp", col(|s| s.costs.gpu_temp_us));
    summary("net", col(|s| s.costs.net_us));
    summary("no net", col(|s| s.costs.without_net()));
    summary("all five", col(|s| s.costs.total()));
}
