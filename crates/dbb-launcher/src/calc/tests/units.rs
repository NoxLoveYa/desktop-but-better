use super::super::units::convert;
use super::evaluate;

#[track_caller]
fn conv(q: &str, text: &str) {
    let a = evaluate(q, '.').unwrap_or_else(|| panic!("no answer for {q:?}"));
    assert_eq!(a.text, text, "query {q:?}");
}

#[test]
fn length() {
    conv("12 in to cm", "30.48");
    conv("1 mi to km", "1.609344");
    conv("1 km in mi", "0.621371192237");
    conv("12 in in ft", "1");
    conv("3 ft to yd", "1");
    conv("1 yd to in", "36");
    conv("1 m to mm", "1000");
    conv("1 mm to cm", "0.1");
}

#[test]
fn mass() {
    conv("1 lb to oz", "16");
    conv("1 kg in lb", "2.20462262185");
    conv("1 oz to g", "28.349523125");
    conv("1500 g to kg", "1.5");
}

#[test]
fn temperature() {
    conv("100 c to f", "212");
    conv("32 f to c", "0");
    conv("0 c to k", "273.15");
    conv("300 k in c", "26.85");
    conv("212 f to k", "373.15");
    conv("-40 c to f", "-40");
    conv("-40 f to c", "-40");
    conv("98.6 °F to °C", "37");
    conv("0 k to c", "-273.15");
    assert_eq!(evaluate("-300 c to k", '.'), None, "below absolute zero");
    assert_eq!(evaluate("-1 k to c", '.'), None);
}

#[test]
fn data() {
    conv("1 GB to MB", "1000");
    conv("1 GiB to MiB", "1024");
    conv("1 KiB to B", "1024");
    conv("1 TiB to GiB", "1024");
    conv("1 TB to GB", "1000");
    conv("1 MB to KiB", "976.5625");
    conv("1 kB to B", "1000");
    conv("1 KB to bytes", "1000");
    conv("2 Bytes to byte", "2");
}

#[test]
fn bits_and_bytes_are_not_confused() {
    for q in [
        "1 Mb to MB",
        "1 MB to Mb",
        "1 kb to b",
        "1 kb to B",
        "1 mb to gb",
        "1 gb to GB",
        "1 b to B",
        "1 kib to KiB",
        "1 MIB to KiB",
    ] {
        assert_eq!(evaluate(q, '.'), None, "query {q:?}");
    }
}

#[test]
fn celsius_and_fahrenheit_signs() {
    conv("100 ℃ to ℉", "212");
    conv("100℃ to k", "373.15");
    conv("32 ℉ to ℃", "0");
}

#[test]
fn time() {
    conv("1 d to h", "24");
    conv("1 h to min", "60");
    conv("2 min to s", "120");
    conv("1 d to s", "86400");
    conv("90 min in h", "1.5");
}

#[test]
fn shape_and_case() {
    conv("12 IN TO CM", "30.48");
    conv("12in to cm", "30.48");
    conv("  12   in   to   cm ", "30.48");
    conv("5 miles to km", "8.04672");
    conv("2 hours in minutes", "120");
    conv("+3 ft to in", "36");
    conv("-3 ft to in", "-36");
    conv("1e3 m to km", "1");
}

#[test]
fn answer_fields() {
    let a = evaluate("12 in to cm", '.').unwrap();
    assert_eq!(a.text, "30.48");
    assert_eq!(a.detail, "12 in → 30.48 cm");
    assert!((a.value - 30.48).abs() < 1e-12);
    let b = evaluate("1,5 m to cm", ',').unwrap();
    assert_eq!(b.text, "150");
    assert_eq!(b.detail, "1,5 m → 150 cm");
    let c = evaluate("100 c to f", '.').unwrap();
    assert_eq!(c.detail, "100 °C → 212 °F");
}

#[test]
fn not_a_unit_answer() {
    for q in [
        "5 kg to m",
        "5 m to",
        "5 m cm",
        "5 m to cm to km",
        "5 foo to bar",
        "5 to cm",
        "m to cm",
        "5 usd to eur",
        "5 m or cm",
        "5 + 3 m to km",
    ] {
        assert_eq!(evaluate(q, '.'), None, "query {q:?}");
    }
}

#[test]
fn every_pair_round_trips() {
    let groups: [&[&str]; 5] = [
        &["mm", "cm", "m", "km", "in", "ft", "yd", "mi"],
        &["g", "kg", "oz", "lb"],
        &["c", "f", "k"],
        &["B", "kB", "MB", "GB", "TB", "KiB", "MiB", "GiB", "TiB"],
        &["s", "min", "h", "d"],
    ];
    for group in groups {
        for x in group {
            for y in group {
                let there = evaluate(&format!("2.5 {x} to {y}"), '.')
                    .unwrap_or_else(|| panic!("2.5 {x} to {y}"));
                let back = evaluate(&format!("{} {y} to {x}", there.value), '.')
                    .unwrap_or_else(|| panic!("{y} to {x}"));
                assert!(
                    (back.value - 2.5).abs() < 1e-9 * 2.5,
                    "{x} to {y} and back gave {}",
                    back.value
                );
            }
        }
    }
}

#[test]
fn different_dimensions_never_convert() {
    let all = ["mm", "g", "c", "B", "s"];
    for (i, x) in all.iter().enumerate() {
        for (j, y) in all.iter().enumerate() {
            assert_eq!(convert(1.0, x, y).is_some(), i == j, "{x} to {y}");
        }
    }
}
