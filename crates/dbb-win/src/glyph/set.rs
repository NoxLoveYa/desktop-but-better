//! The drawings of the first glyph set, on a 24 by 24 grid. Everything stays at least 1.5
//! units from the edge, so strokes and antialiasing never touch the image border.

use std::f32::consts::PI;

use super::{
    shape::{Op, Shape, Vec2},
    Glyph,
};

/// Grid units on a side.
pub const GRID: f32 = 24.0;

const C: Vec2 = [12.0, 12.0];
/// Half width of the normal stroke.
const HW: f32 = 1.2;

pub(super) fn line(a: Vec2, b: Vec2, half_width: f32) -> Op {
    Op::Add(Shape::Line { a, b, half_width })
}

/// A stroked path through `points`.
pub(super) fn path(points: &[Vec2], half_width: f32) -> Vec<Op> {
    points
        .windows(2)
        .map(|w| line(w[0], w[1], half_width))
        .collect()
}

pub(super) fn circle(center: Vec2, radius: f32) -> Shape {
    Shape::Circle { center, radius }
}

pub(super) fn round_rect(center: Vec2, half: Vec2, radius: f32) -> Shape {
    Shape::RoundRect {
        center,
        half,
        radius,
    }
}

/// `p` turned by `turns` quarter turns clockwise on screen around the centre of the grid.
fn turn(p: Vec2, turns: u8) -> Vec2 {
    let (mut dx, mut dy) = (p[0] - C[0], p[1] - C[1]);
    for _ in 0..turns % 4 {
        (dx, dy) = (-dy, dx);
    }
    [C[0] + dx, C[1] + dy]
}

fn turned(points: &[Vec2], turns: u8) -> Vec<Vec2> {
    points.iter().map(|&p| turn(p, turns)).collect()
}

/// A point at `angle_deg` and `radius` around the centre of the grid.
fn polar(radius: f32, angle_deg: f32) -> Vec2 {
    let a = angle_deg * PI / 180.0;
    [C[0] + radius * a.cos(), C[1] + radius * a.sin()]
}

/// `count` radial strokes from `inner` to `outer` radius.
fn rays(count: u32, inner: f32, outer: f32, half_width: f32) -> Vec<Op> {
    (0..count)
        .map(|i| {
            let angle = 360.0 * i as f32 / count as f32;
            line(polar(inner, angle), polar(outer, angle), half_width)
        })
        .collect()
}

/// Chevron pointing right, turned for the other directions.
fn chevron(turns: u8) -> Vec<Op> {
    path(
        &turned(&[[9.0, 5.0], [16.0, 12.0], [9.0, 19.0]], turns),
        1.25,
    )
}

/// Arrow pointing right, turned for the other directions.
fn arrow(turns: u8) -> Vec<Op> {
    let mut ops = path(&turned(&[[5.0, 12.0], [19.0, 12.0]], turns), HW);
    ops.extend(path(
        &turned(&[[13.0, 6.0], [19.0, 12.0], [13.0, 18.0]], turns),
        HW,
    ));
    ops
}

/// The push pin: plate, body, base plate and needle (filled).
fn pin() -> Vec<Op> {
    vec![
        Op::Add(round_rect([12.0, 4.8], [5.5, 1.3], 1.3)),
        Op::Add(round_rect([12.0, 9.4], [3.4, 4.2], 1.0)),
        Op::Add(round_rect([12.0, 13.6], [5.5, 1.2], 1.2)),
        line([12.0, 14.5], [12.0, 20.5], 0.9),
    ]
}

fn power() -> Vec<Op> {
    vec![
        Op::Add(Shape::Arc {
            center: [12.0, 13.0],
            radius: 7.5,
            half_width: HW,
            start_deg: -50.0,
            sweep_deg: 280.0,
        }),
        line([12.0, 4.2], [12.0, 12.5], HW),
    ]
}

fn restart() -> Vec<Op> {
    let (radius, start, sweep) = (7.0, -50.0, 290.0);
    let end_angle: f32 = start + sweep;
    let a = end_angle * PI / 180.0;
    // The arc runs clockwise: the arrow head sits at its end and points along the tangent.
    let tip_dir = [-a.sin(), a.cos()];
    let radial = [a.cos(), a.sin()];
    let base = polar(radius, end_angle);
    let at = |along: f32, across: f32| {
        [
            base[0] + tip_dir[0] * along + radial[0] * across,
            base[1] + tip_dir[1] * along + radial[1] * across,
        ]
    };
    vec![
        Op::Add(Shape::Arc {
            center: C,
            radius,
            half_width: HW,
            start_deg: start,
            sweep_deg: sweep,
        }),
        Op::Add(Shape::Polygon(vec![
            at(0.0, -3.4),
            at(0.0, 3.4),
            at(4.2, 0.0),
        ])),
    ]
}

fn bell() -> Vec<Op> {
    vec![
        Op::Add(circle([12.0, 4.4], 1.3)),
        Op::Add(circle([12.0, 10.5], 5.8)),
        Op::Add(Shape::Polygon(vec![
            [6.2, 10.5],
            [17.8, 10.5],
            [19.6, 16.2],
            [4.4, 16.2],
        ])),
        Op::Add(round_rect([12.0, 16.5], [8.0, 1.2], 1.2)),
        Op::Add(circle([12.0, 20.0], 1.5)),
    ]
}

fn gear() -> Vec<Op> {
    let mut ops = vec![Op::Add(circle(C, 7.4))];
    ops.extend(rays(8, 7.0, 8.3, 1.6));
    ops.push(Op::Sub(circle(C, 3.0)));
    ops
}

fn folder() -> Vec<Op> {
    vec![
        Op::Add(round_rect([12.0, 14.0], [9.0, 5.8], 2.0)),
        Op::Add(round_rect([8.5, 7.6], [4.5, 2.6], 1.5)),
        Op::Sub(round_rect([12.0, 14.6], [7.6, 4.4], 1.0)),
    ]
}

fn window() -> Vec<Op> {
    vec![
        Op::Add(round_rect(C, [8.5, 7.5], 2.2)),
        Op::Sub(round_rect([12.0, 13.1], [7.2, 5.0], 1.0)),
        line([4.0, 9.0], [20.0, 9.0], 0.65),
    ]
}

fn info() -> Vec<Op> {
    vec![
        Op::Add(circle(C, 9.5)),
        Op::Sub(circle(C, 7.4)),
        Op::Add(circle([12.0, 7.7], 1.3)),
        line([12.0, 11.2], [12.0, 16.6], 1.1),
    ]
}

fn sun() -> Vec<Op> {
    let mut ops = vec![Op::Add(circle(C, 4.4))];
    ops.extend(rays(8, 7.2, 9.2, 0.95));
    ops
}

fn moon() -> Vec<Op> {
    vec![Op::Add(circle(C, 8.5)), Op::Sub(circle([16.2, 9.2], 7.0))]
}

/// Four flat squares with a small corner radius, 1.6 units apart: the weight of an SF Symbol at the size of the
/// bar's text. The drawing spans 3 to 21 on both axes.
fn windows() -> Vec<Op> {
    let (half, radius) = (4.1, 1.0);
    let (lo, hi) = (3.0 + half, 21.0 - half);
    [[lo, lo], [hi, lo], [lo, hi], [hi, hi]]
        .into_iter()
        .map(|c| Op::Add(round_rect(c, [half, half], radius)))
        .collect()
}

/// A ring with a filled half disc inside, on its right.
fn contrast() -> Vec<Op> {
    let inner = 5.9;
    let mut half = vec![[12.0, 12.0 - inner]];
    half.extend((0..=16).map(|i| polar(inner, -90.0 + 180.0 * i as f32 / 16.0)));
    vec![
        Op::Add(circle(C, 9.4)),
        Op::Sub(circle(C, 7.6)),
        Op::Add(Shape::Polygon(half)),
    ]
}

/// A screen outline with its top strip filled.
fn top_bar() -> Vec<Op> {
    vec![
        Op::Add(round_rect(C, [9.5, 7.2], 2.4)),
        Op::Sub(round_rect(C, [8.0, 5.7], 1.2)),
        Op::Add(round_rect([12.0, 8.2], [8.0, 1.7], 0.7)),
    ]
}

/// A wide low outline, the dock seen from the front.
fn dock_bar() -> Vec<Op> {
    vec![
        Op::Add(round_rect([12.0, 14.0], [9.5, 4.6], 2.4)),
        Op::Sub(round_rect([12.0, 14.0], [8.0, 3.1], 1.2)),
    ]
}

/// Handle and a square head across its top.
fn hammer() -> Vec<Op> {
    vec![
        line([5.6, 18.4], [14.6, 9.4], 1.15),
        line([11.8, 5.8], [18.2, 12.2], 2.1),
    ]
}

/// A ring with a cross inside.
fn force_quit() -> Vec<Op> {
    let mut ops = vec![Op::Add(circle(C, 9.5)), Op::Sub(circle(C, 7.4))];
    ops.extend(path(&[[8.8, 8.8], [15.2, 15.2]], 1.1));
    ops.extend(path(&[[15.2, 8.8], [8.8, 15.2]], 1.1));
    ops
}

/// A loudspeaker (a small box and a cone opening to the right) with `waves` arcs (0 to 3) around its mouth, or a cross
/// in their place when `muted`. The drawing spans 2.8 to 22.1 on x.
fn speaker(waves: u8, muted: bool) -> Vec<Op> {
    let mouth = [11.5, 12.0];
    let mut ops = vec![
        Op::Add(round_rect([4.8, 12.0], [2.0, 2.8], 0.9)),
        Op::Add(Shape::Polygon(vec![
            [6.8, 9.2],
            [mouth[0], 5.0],
            [mouth[0], 19.0],
            [6.8, 14.8],
        ])),
    ];
    for radius in [4.0, 6.8, 9.6].into_iter().take(usize::from(waves)) {
        ops.push(Op::Add(Shape::Arc {
            center: mouth,
            radius,
            half_width: 1.0,
            start_deg: -45.0,
            sweep_deg: 90.0,
        }));
    }
    if muted {
        ops.extend(path(&[[15.6, 9.2], [21.0, 14.8]], 1.0));
        ops.extend(path(&[[21.0, 9.2], [15.6, 14.8]], 1.0));
    }
    ops
}

/// The centre of the Wi-Fi arcs and its dot.
const WIFI_BASE: Vec2 = [12.0, 19.0];

/// The Wi-Fi fan: the dot, and `bars` arcs (0 to 3) above it, each a quarter turn wide around the dot.
fn wifi(bars: u8) -> Vec<Op> {
    let mut ops = vec![Op::Add(circle(WIFI_BASE, 2.0))];
    for radius in [5.0, 9.0, 13.0].into_iter().take(usize::from(bars)) {
        ops.push(Op::Add(Shape::Arc {
            center: WIFI_BASE,
            radius,
            half_width: 1.0,
            start_deg: -135.0,
            sweep_deg: 90.0,
        }));
    }
    ops
}

/// The Wi-Fi fan with all three arcs, cut by a slash (not connected).
fn network_off() -> Vec<Op> {
    let mut ops = wifi(3);
    let (a, b) = ([4.5, 4.5], [19.5, 19.5]);
    ops.push(Op::Sub(Shape::Line {
        a,
        b,
        half_width: 2.2,
    }));
    ops.push(line(a, b, 1.0));
    ops
}

/// A wired network: a box on top, a bar under it and three boxes below, joined by lines.
fn ethernet() -> Vec<Op> {
    let mut ops = vec![
        Op::Add(round_rect([12.0, 6.0], [3.6, 2.6], 1.0)),
        line([12.0, 8.6], [12.0, 12.5], 0.9),
        line([5.0, 12.5], [19.0, 12.5], 0.9),
    ];
    for x in [5.0, 12.0, 19.0] {
        ops.push(line([x, 12.5], [x, 15.5], 0.9));
        ops.push(Op::Add(round_rect([x, 18.0], [2.4, 2.4], 0.9)));
    }
    ops
}

/// A globe (ring, equator, meridian) with a badge carrying an exclamation mark: connected to a network that
/// reaches no internet.
fn no_internet() -> Vec<Op> {
    let badge = [17.4, 17.4];
    vec![
        Op::Add(circle([11.0, 11.0], 8.8)),
        Op::Sub(circle([11.0, 11.0], 7.0)),
        line([2.8, 11.0], [19.2, 11.0], 0.8),
        line([11.0, 2.8], [11.0, 19.2], 0.8),
        // Room around the badge, then the badge, then its mark cut out.
        Op::Sub(circle(badge, 5.6)),
        Op::Add(circle(badge, 4.3)),
        Op::Sub(Shape::Line {
            a: [badge[0], badge[1] - 2.3],
            b: [badge[0], badge[1] + 0.6],
            half_width: 0.65,
        }),
        Op::Sub(circle([badge[0], badge[1] + 2.3], 0.8)),
    ]
}

/// A padlock: a body and a shackle (an arc with two short legs).
fn lock() -> Vec<Op> {
    vec![
        Op::Add(round_rect([12.0, 15.2], [5.6, 4.4], 1.3)),
        Op::Add(Shape::Arc {
            center: [12.0, 10.4],
            radius: 3.6,
            half_width: 1.0,
            start_deg: 180.0,
            sweep_deg: 180.0,
        }),
        line([8.4, 10.4], [8.4, 12.0], 1.0),
        line([15.6, 10.4], [15.6, 12.0], 1.0),
    ]
}

/// What a battery carries besides its fill.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Mark {
    None,
    /// A lightning bolt over the fill (charging).
    Bolt,
    /// A plug over the fill (on mains power, not charging).
    Plug,
    /// An exclamation mark in the empty body (critical).
    Alert,
}

/// The centre of the battery's body.
const BATTERY_C: Vec2 = [11.3, 12.0];
/// The bolt's corners around [`BATTERY_C`], at the size that fits inside the body with its halo.
const BOLT: [Vec2; 6] = [
    [1.3, -3.8],
    [-2.5, 0.7],
    [-0.1, 0.7],
    [-1.3, 3.8],
    [2.5, -0.7],
    [0.1, -0.7],
];
/// How much of the bolt's full size is drawn.
const BOLT_SCALE: f32 = 0.82;

/// A battery lying on its side: an outline, the terminal on the right, a fill of `fill` fifths (0 to 5) growing from
/// the left, and a [`Mark`] over it with a gap around it so it reads on the fill. The drawing spans 2.2 to 22.3 on x.
fn battery(fill: u8, mark: Mark) -> Vec<Op> {
    let mut ops = vec![
        Op::Add(round_rect(BATTERY_C, [9.1, 5.4], 2.2)),
        Op::Sub(round_rect(BATTERY_C, [7.8, 4.1], 1.1)),
        Op::Add(round_rect([21.2, 12.0], [1.1, 2.3], 0.8)),
    ];
    if fill > 0 {
        // The room inside the outline, one stroke's gap in: 4.7 to 17.9 on x.
        let width = 13.2 * f32::from(fill.min(5)) / 5.0;
        ops.push(Op::Add(round_rect(
            [4.7 + width / 2.0, 12.0],
            [width / 2.0, 2.9],
            0.7,
        )));
    }
    match mark {
        Mark::None => {}
        Mark::Bolt => {
            let corners: Vec<Vec2> = BOLT
                .iter()
                .map(|p| {
                    [
                        BATTERY_C[0] + p[0] * BOLT_SCALE,
                        BATTERY_C[1] + p[1] * BOLT_SCALE,
                    ]
                })
                .collect();
            for (i, a) in corners.iter().enumerate() {
                ops.push(Op::Sub(Shape::Line {
                    a: *a,
                    b: corners[(i + 1) % corners.len()],
                    half_width: 0.85,
                }));
            }
            ops.push(Op::Add(Shape::Polygon(corners)));
        }
        Mark::Plug => {
            let prongs = [[10.2, 9.4], [12.4, 9.4]];
            ops.push(Op::Sub(round_rect([11.3, 12.7], [3.5, 2.5], 1.4)));
            for p in prongs {
                ops.push(Op::Sub(Shape::Line {
                    a: p,
                    b: [p[0], 11.2],
                    half_width: 1.2,
                }));
            }
            ops.push(Op::Sub(Shape::Line {
                a: [11.3, 14.0],
                b: [11.3, 15.2],
                half_width: 1.2,
            }));
            ops.push(Op::Add(round_rect([11.3, 12.7], [2.3, 1.5], 0.8)));
            for p in prongs {
                ops.push(line(p, [p[0], 11.2], 0.55));
            }
            ops.push(line([11.3, 14.0], [11.3, 15.2], 0.6));
        }
        Mark::Alert => {
            ops.push(line([11.3, 9.2], [11.3, 12.4], 0.9));
            ops.push(Op::Add(circle([11.3, 14.6], 1.0)));
        }
    }
    ops
}

fn unpin() -> Vec<Op> {
    let mut ops = pin();
    let (a, b) = ([4.5, 4.5], [19.5, 19.5]);
    ops.push(Op::Sub(Shape::Line {
        a,
        b,
        half_width: 2.4,
    }));
    ops.push(line(a, b, 1.0));
    ops
}

impl Glyph {
    /// The drawing of the glyph on a [`GRID`] by [`GRID`] square.
    pub fn ops(self) -> Vec<Op> {
        match self {
            Self::Check => path(&[[5.0, 12.5], [10.0, 17.5], [19.0, 7.0]], HW),
            Self::ChevronRight => chevron(0),
            Self::ChevronDown => chevron(1),
            Self::ChevronLeft => chevron(2),
            Self::ChevronUp => chevron(3),
            Self::Window => window(),
            Self::Minimise => path(&[[6.0, 16.0], [18.0, 16.0]], HW),
            Self::Close => {
                let mut ops = path(&[[6.0, 6.0], [18.0, 18.0]], HW);
                ops.extend(path(&[[18.0, 6.0], [6.0, 18.0]], HW));
                ops
            }
            Self::Quit => power(),
            Self::Plus => {
                let mut ops = path(&[[12.0, 5.0], [12.0, 19.0]], HW);
                ops.extend(path(&[[5.0, 12.0], [19.0, 12.0]], HW));
                ops
            }
            Self::Pin => pin(),
            Self::Unpin => unpin(),
            Self::Folder => folder(),
            Self::Gear => gear(),
            Self::Sun => sun(),
            Self::Moon => moon(),
            Self::Restart => restart(),
            Self::Info => info(),
            Self::Bell => bell(),
            Self::ArrowRight => arrow(0),
            Self::ArrowDown => arrow(1),
            Self::ArrowLeft => arrow(2),
            Self::ArrowUp => arrow(3),
            Self::Windows => windows(),
            Self::Contrast => contrast(),
            Self::TopBar => top_bar(),
            Self::DockBar => dock_bar(),
            Self::Hammer => hammer(),
            Self::ForceQuit => force_quit(),
            Self::Speaker0 => speaker(0, false),
            Self::Speaker1 => speaker(1, false),
            Self::Speaker2 => speaker(2, false),
            Self::Speaker3 => speaker(3, false),
            Self::SpeakerMuted => speaker(0, true),
            Self::Wifi0 => wifi(0),
            Self::Wifi1 => wifi(1),
            Self::Wifi2 => wifi(2),
            Self::Wifi3 => wifi(3),
            Self::Ethernet => ethernet(),
            Self::NetworkOff => network_off(),
            Self::NoInternet => no_internet(),
            Self::Lock => lock(),
            Self::Battery1 => battery(1, Mark::None),
            Self::Battery2 => battery(2, Mark::None),
            Self::Battery3 => battery(3, Mark::None),
            Self::Battery4 => battery(4, Mark::None),
            Self::Battery5 => battery(5, Mark::None),
            Self::BatteryCritical => battery(0, Mark::Alert),
            Self::BatteryPlugged => battery(5, Mark::Plug),
            Self::BatteryCharging1 => battery(1, Mark::Bolt),
            Self::BatteryCharging2 => battery(2, Mark::Bolt),
            Self::BatteryCharging3 => battery(3, Mark::Bolt),
            Self::BatteryCharging4 => battery(4, Mark::Bolt),
            Self::BatteryCharging5 => battery(5, Mark::Bolt),
            Self::MediaPrevious
            | Self::MediaPlay
            | Self::MediaPause
            | Self::MediaNext
            | Self::Shuffle
            | Self::Repeat
            | Self::RepeatOne
            | Self::MusicNote => super::media::ops(self),
        }
    }
}
