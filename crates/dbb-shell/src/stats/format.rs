//! The texts of the stats (`docs/status-items-extra.md` 6.4, 6.5): the bar's short forms (`12%`, `62°`, `↓1.2M ↑80K`) and
//! the popover's long ones (`12 %`, `62 °C`, `11.2 of 31.9 GB · 35 %`, `↓ 1.2 MB/s  ↑ 80 KB/s`). Pure: the unit of the
//! temperatures is an argument (`top_bar.stats_temp_unit`).

use super::shown::speed_text;

/// Bytes in the unit Windows calls GB (it counts in 1024s).
const GIB: f64 = (1u64 << 30) as f64;

/// A bar percentage: `12%`.
pub fn percent(value: u8) -> String {
    format!("{value}%")
}

/// A popover percentage: `12 %`.
pub fn percent_line(value: f32) -> String {
    format!("{} %", value.round().clamp(0.0, 100.0) as u8)
}

/// Whole degrees in the chosen unit.
pub fn degrees(celsius: f32, fahrenheit: bool) -> i32 {
    let value = if fahrenheit {
        celsius * 9.0 / 5.0 + 32.0
    } else {
        celsius
    };
    value.round() as i32
}

/// The bar's temperature: `62°` (no letter).
pub fn temperature(celsius: i16, fahrenheit: bool) -> String {
    format!("{}°", degrees(f32::from(celsius), fahrenheit))
}

/// The widest bar temperature, which sets its cell: 100 °C and 212 °F (water boils).
pub fn temperature_widest(fahrenheit: bool) -> &'static str {
    if fahrenheit {
        "212°"
    } else {
        "100°"
    }
}

/// The popover's temperature: `62 °C`, `144 °F`.
pub fn temperature_line(celsius: f32, fahrenheit: bool) -> String {
    let unit = if fahrenheit { 'F' } else { 'C' };
    format!("{} °{unit}", degrees(celsius, fahrenheit))
}

/// The bar's network text from the two speeds' texts (`shown::speed_text`): `↓1.2M ↑80K`.
pub fn network(down: &str, up: &str) -> String {
    format!("↓{down} ↑{up}")
}

/// A speed for the popover: `1.2 MB/s`, `80 KB/s`.
pub fn rate(bytes_per_second: u64) -> String {
    let short = speed_text(bytes_per_second);
    let split = short.len() - 1;
    format!("{} {}B/s", &short[..split], &short[split..])
}

/// The popover's network line: `↓ 1.2 MB/s  ↑ 80 KB/s`.
pub fn network_line(down: u64, up: u64) -> String {
    format!("↓ {}  ↑ {}", rate(down), rate(up))
}

/// Bytes as GB with one decimal: `11.2`.
pub fn gigabytes(bytes: u64) -> String {
    format!("{:.1}", bytes as f64 / GIB)
}

/// The share of `total` that `used` is, in percent (0 when there is no total).
pub fn share(used: u64, total: u64) -> f32 {
    if total == 0 {
        return 0.0;
    }
    (used as f64 * 100.0 / total as f64) as f32
}

/// The popover's memory line: `11.2 of 31.9 GB · 35 %`.
pub fn memory_line(used: u64, total: u64) -> String {
    format!(
        "{} of {} GB · {}",
        gigabytes(used),
        gigabytes(total),
        percent_line(share(used, total))
    )
}

#[cfg(test)]
mod tests;
