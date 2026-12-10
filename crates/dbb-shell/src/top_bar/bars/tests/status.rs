//! The bars and the keyboard, Bluetooth and stats items: which monitors placed the stats, and where a graph's bars stand.

use dbb_win::text::TextStyle;

use super::*;
use crate::top_bar::compose::{self, SparkBox, StatKind, StatSegment, StatsInputs, SPARK_BARS};

/// 7 px per character.
struct Fake;

impl Measure for Fake {
    fn image(&self, text: &str, _: TextStyle) -> Option<[i32; 2]> {
        let n = text.chars().count() as i32;
        (n > 0).then(|| [7 * n + 4, 21])
    }
}

fn frame(stats: bool) -> Frame {
    let segment = StatSegment {
        kind: StatKind::Cpu,
        value: "1%".into(),
        widest: "100%".into(),
        graph: None,
    };
    compose::compose(
        &Inputs {
            window_w: 1920,
            strip_h: 37,
            dpi: 96,
            name: None,
            title: None,
            clock: "12:00".into(),
            bell: true,
            volume: None,
            display: false,
            microphone: None,
            network: None,
            bluetooth: None,
            keyboard: None,
            stats: stats.then(|| StatsInputs {
                segments: vec![segment],
            }),
            battery: None,
            tray: None,
            media: None,
        },
        &Fake,
    )
}

#[test]
fn the_monitors_that_placed_the_stats_are_the_ones_whose_frame_has_them() {
    let mut bars = TopBars::new();
    assert!(bars.stats_devices().is_empty());
    for (device, frame) in [
        ("a", Some(frame(true))),
        ("b", Some(frame(false))),
        ("c", None),
    ] {
        let mut st = BarState::new(false);
        st.frame = frame;
        bars.states.insert(device.into(), st);
    }
    assert_eq!(bars.stats_devices(), ["a"]);
    // A frame made again without the item (the bar narrowed, a value went off) takes its monitor off the list.
    bars.states.get_mut("a").unwrap().frame = Some(frame(false));
    assert!(bars.stats_devices().is_empty());
}

#[test]
fn a_text_that_did_not_change_draws_nothing_again() {
    // The bars are drawn again only when what they show differs: with no bar the setters have nobody to draw, and the
    // state is what the next layout reads.
    let mut bars = TopBars::new();
    bars.on_keyboard(&mut [], &dbb_config::Settings::default(), Some("FR".into()));
    bars.on_bluetooth(
        &mut [],
        &dbb_config::Settings::default(),
        Some(Glyph::Bluetooth),
    );
    assert_eq!(bars.status.keyboard.as_deref(), Some("FR"));
    assert_eq!(bars.status.bluetooth, Some(Glyph::Bluetooth));
    bars.on_keyboard(&mut [], &dbb_config::Settings::default(), None);
    bars.on_bluetooth(&mut [], &dbb_config::Settings::default(), None);
    assert!(bars.status.keyboard.is_none() && bars.status.bluetooth.is_none());
    let stats = Some(StatsInputs {
        segments: vec![StatSegment {
            kind: StatKind::GpuTemp,
            value: "62°".into(),
            widest: "100°".into(),
            graph: None,
        }],
    });
    bars.on_stats(&mut [], &dbb_config::Settings::default(), stats.clone());
    assert_eq!(bars.status.stats, stats);
}

#[test]
fn a_graph_bar_stands_on_the_bottom_of_its_box_as_high_as_its_value() {
    let spark = |bars: [u8; SPARK_BARS]| SparkBox {
        rect: Rect {
            left: 100,
            top: 10,
            right: 129,
            bottom: 24,
        },
        bars,
        bar_w: 2,
        gap: 1,
    };
    let mut bars = [0u8; SPARK_BARS];
    bars[0] = 100;
    bars[1] = 50;
    bars[2] = 1;
    bars[3] = 255; // a value past the end is the full height
    let s = spark(bars);
    let rect = |i| super::super::paint_status::bar_rect(&s, i);
    // The box is 14 tall.
    assert_eq!(
        rect(0),
        Rect {
            left: 100,
            top: 10,
            right: 102,
            bottom: 24
        }
    );
    assert_eq!(
        rect(1),
        Rect {
            left: 103,
            top: 17,
            right: 105,
            bottom: 24
        }
    );
    // A tiny value and an empty one are still a pixel, so an empty graph reads as a row.
    assert_eq!(rect(2).height(), 1);
    assert_eq!(rect(4).height(), 1);
    assert_eq!(rect(3), rect(0).shifted_by(9));
    // The last bar ends with the box.
    assert_eq!(rect(SPARK_BARS - 1).right, 129);
}

trait Shifted {
    fn shifted_by(self, dx: i32) -> Self;
}

impl Shifted for Rect {
    fn shifted_by(self, dx: i32) -> Self {
        Rect {
            left: self.left + dx,
            right: self.right + dx,
            ..self
        }
    }
}
