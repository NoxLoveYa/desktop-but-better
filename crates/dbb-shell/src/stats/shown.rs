//! What the bar shows of the stats, with the hysteresis of `docs/status-items-extra.md` 6.4: a shown percentage moves only
//! when the new one differs by 2 points or more (or is 0 or 100), a temperature moves with each whole degree, a speed with
//! its text. A tick that moves none of them redraws nothing.

use dbb_win::stats::{Sample, Wanted};

/// Two points: below this a percentage keeps what is shown (owner decision D10).
const HYSTERESIS: u8 = 2;

/// The values as the bar shows them. `None`: not wanted, not read yet, or its source failed.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Shown {
    pub cpu: Option<u8>,
    pub ram: Option<u8>,
    pub gpu: Option<u8>,
    /// Whole degrees Celsius.
    pub temp_c: Option<i16>,
    /// The texts of the download and upload speeds ([`speed_text`]).
    pub net: Option<(String, String)>,
}

impl Shown {
    /// Nothing shown (a `static` cannot call `Default`).
    pub const EMPTY: Shown = Shown {
        cpu: None,
        ram: None,
        gpu: None,
        temp_c: None,
        net: None,
    };

    /// Takes `sample` for the values in `wanted`; the others are dropped. `true` when something shown changed.
    pub fn update(&mut self, sample: &Sample, wanted: &Wanted) -> bool {
        let ram = sample
            .ram_used
            .zip(sample.ram_total)
            .filter(|(_, total)| *total > 0)
            .map(|(used, total)| used as f64 * 100.0 / total as f64);
        let temp = sample.gpu_temp_c.map(|t| t.round() as i16);
        let net = sample
            .net_down
            .zip(sample.net_up)
            .map(|(down, up)| (speed_text(down), speed_text(up)));
        let next = Shown {
            cpu: settle(self.cpu, wanted.cpu, sample.cpu.map(f64::from)),
            ram: settle(self.ram, wanted.ram, ram),
            gpu: settle(self.gpu, wanted.gpu, sample.gpu.map(f64::from)),
            temp_c: wanted.gpu_temp.then(|| temp.or(self.temp_c)).flatten(),
            net: wanted
                .net
                .then(|| net.or_else(|| self.net.clone()))
                .flatten(),
        };
        let changed = next != *self;
        *self = next;
        changed
    }
}

/// The percentage to show: `new` rounded, kept at `shown` while it is within [`HYSTERESIS`] points of it, except 0 and 100.
/// A value that is not wanted is dropped; one that is wanted but missing from this sample (the first one after a pause has
/// no second point to take a difference with, a counter went backwards) keeps what is shown.
fn settle(shown: Option<u8>, wanted: bool, new: Option<f64>) -> Option<u8> {
    if !wanted {
        return None;
    }
    let Some(new) = new else { return shown };
    let new = new.round().clamp(0.0, 100.0) as u8;
    match shown {
        Some(old) if new != 0 && new != 100 && old.abs_diff(new) < HYSTERESIS => Some(old),
        _ => Some(new),
    }
}

/// A speed in bytes per second as the bar writes it: K, M or G (steps of 1024), one decimal under 10, whole above
/// (`1.2M`, `80K`, `0K`).
pub fn speed_text(bytes_per_second: u64) -> String {
    let mut value = bytes_per_second as f64 / 1024.0;
    let mut unit = 0;
    // 1000 and over would be four digits: the next unit takes it.
    while value.round() >= 1000.0 && unit < 2 {
        value /= 1024.0;
        unit += 1;
    }
    let letter = ['K', 'M', 'G'][unit];
    if value < 0.05 {
        format!("0{letter}")
    } else if value < 9.95 {
        format!("{value:.1}{letter}")
    } else {
        format!("{value:.0}{letter}")
    }
}

#[cfg(test)]
mod tests;
