use super::*;

#[test]
fn the_bar_texts_are_short() {
    assert_eq!(percent(12), "12%");
    assert_eq!(percent(100), "100%");
    assert_eq!(temperature(62, false), "62°");
    assert_eq!(network("1.2M", "80K"), "↓1.2M ↑80K");
}

#[test]
fn the_us_system_counts_in_fahrenheit() {
    assert_eq!(temperature(62, true), "144°");
    assert_eq!(temperature(0, true), "32°");
    assert_eq!(temperature(100, true), "212°");
    assert_eq!(temperature(-5, true), "23°");
    assert_eq!(temperature_line(62.0, true), "144 °F");
    assert_eq!(temperature_line(61.6, false), "62 °C");
    assert_eq!(degrees(36.6, true), 98);
}

#[test]
fn the_widest_temperature_is_the_widest_each_system_gives() {
    assert_eq!(temperature_widest(false), "100°");
    assert_eq!(temperature_widest(true), "212°");
}

#[test]
fn the_system_of_measurement_is_asked_once_until_the_settings_change() {
    let cell = AtomicU8::new(UNASKED);
    let asked = std::cell::Cell::new(0);
    let ask = |us: bool| {
        asked.set(asked.get() + 1);
        us
    };
    assert!(!cached_us(&cell, || ask(false)));
    assert!(
        !cached_us(&cell, || ask(true)),
        "kept: the system is not asked"
    );
    assert_eq!(asked.get(), 1);
    // `forget_locale` empties the global cell the same way.
    cell.store(UNASKED, Ordering::Relaxed);
    assert!(cached_us(&cell, || ask(true)));
    assert!(cached_us(&cell, || ask(false)));
    assert_eq!(asked.get(), 2);
}

#[test]
fn locale_measure_one_is_the_us_system() {
    let text = |s: &str| s.encode_utf16().collect::<Vec<u16>>();
    assert!(is_us_measure(&text("1")));
    assert!(!is_us_measure(&text("0")));
    assert!(!is_us_measure(&[]));
    assert!(!is_us_measure(&text("10")));
}

#[test]
fn memory_is_in_gb_with_one_decimal_and_its_share() {
    let gib = 1u64 << 30;
    assert_eq!(gigabytes(gib * 11 + gib / 5), "11.2");
    assert_eq!(gigabytes(0), "0.0");
    assert_eq!(
        memory_line(gib * 11 + gib / 5, gib * 32 - gib / 10),
        "11.2 of 31.9 GB · 35 %"
    );
    assert_eq!(memory_line(0, 0), "0.0 of 0.0 GB · 0 %");
}

#[test]
fn the_popover_rates_name_the_unit() {
    assert_eq!(rate(0), "0 KB/s");
    assert_eq!(rate(80 * 1024), "80 KB/s");
    assert_eq!(rate(1_258_291), "1.2 MB/s");
    assert_eq!(rate(3 << 30), "3.0 GB/s");
    assert_eq!(network_line(1_258_291, 80 * 1024), "↓ 1.2 MB/s  ↑ 80 KB/s");
}

#[test]
fn the_popover_percentage_is_rounded_and_clamped() {
    assert_eq!(percent_line(12.4), "12 %");
    assert_eq!(percent_line(12.6), "13 %");
    assert_eq!(percent_line(140.0), "100 %");
    assert_eq!(percent_line(-3.0), "0 %");
}
