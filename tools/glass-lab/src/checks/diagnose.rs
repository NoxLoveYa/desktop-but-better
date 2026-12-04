//! CPU replicas of the shading maths, in f32, with the same formulas as the shaders:
//!
//! - `run` prints the reference normal (`shaders/reference.wgsl`) and the reworked lens normal
//!   next to it, evaluated on the 400x160 glass (canvas == glass box, as in the reference
//!   demo): the numbers behind "the reference normal is ~(0,0,1) everywhere". The reference
//!   shader still ships (`reference.png`), so its table stays.
//! - `flat_composite` replicates the whole reworked fragment of `shaders/glass.wgsl` on a flat
//!   grey backdrop, where refraction and blur change nothing and what remains is the edge
//!   model: edge light, dark line, film, veil. `checks/edge.rs` prints it next to the values
//!   measured on the GPU (check A, "CPU replica vs GPU"). The two share no code, so a
//!   difference beyond 8-bit rounding means the shader no longer computes the documented
//!   formulas (`docs/liquid-glass-look.md`, "Overview of the glass fragment").

use dbb_glass::{
    params::{GLASS_H, GLASS_W},
    GlassParams, RefParams,
};

type V3 = [f32; 3];

fn dot(a: V3, b: V3) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn norm(a: V3) -> V3 {
    let l = dot(a, a).sqrt();
    [a[0] / l, a[1] / l, a[2] / l]
}

fn saturate(x: f32) -> f32 {
    x.clamp(0.0, 1.0)
}

fn rounded_box(p: [f32; 2], half: [f32; 2], r: f32) -> f32 {
    let q = [p[0].abs() - half[0] + r, p[1].abs() - half[1] + r];
    let outside = (q[0].max(0.0).powi(2) + q[1].max(0.0).powi(2)).sqrt();
    outside + q[0].max(q[1]).min(0.0) - r
}

fn rounded_box_gradient(p: [f32; 2], half: [f32; 2], r: f32) -> [f32; 2] {
    let s = [
        if p[0] >= 0.0 { 1.0 } else { -1.0 },
        if p[1] >= 0.0 { 1.0 } else { -1.0 },
    ];
    let q = [p[0].abs() - half[0] + r, p[1].abs() - half[1] + r];
    let o = [q[0].max(0.0), q[1].max(0.0)];
    let l = (o[0] * o[0] + o[1] * o[1]).sqrt();
    let d = if l > 0.0 {
        [o[0] / l, o[1] / l]
    } else if q[0] > q[1] {
        [1.0, 0.0]
    } else {
        [0.0, 1.0]
    };
    [d[0] * s[0], d[1] * s[1]]
}

// ---- reference ----------------------------------------------------------------------

struct Reference {
    p: RefParams,
    h: f32, // canvas height in px: the unit of "position"
}

impl Reference {
    fn new() -> Self {
        Self {
            p: RefParams::default(),
            h: GLASS_H as f32,
        }
    }
    fn aspect(&self) -> f32 {
        GLASS_W as f32 / GLASS_H as f32
    }
    fn dist(&self, pos: [f32; 2]) -> f32 {
        let a = self.aspect();
        rounded_box(
            pos,
            [self.p.width / 2.0 * a, self.p.height / 2.0 * a],
            self.p.radius / 2.0 * a,
        )
    }
    fn normal(&self, pos: [f32; 2]) -> V3 {
        let e = 0.001;
        let sx = self.dist([pos[0] + e, pos[1]]) - self.dist([pos[0] - e, pos[1]]);
        let sy = self.dist([pos[0], pos[1] + e]) - self.dist([pos[0], pos[1] - e]);
        norm([sx, sy, 1.0])
    }
    fn coverage(&self, d: f32, sharpness: f32) -> f32 {
        saturate(-d / self.p.sharp * sharpness)
    }
    fn ring(&self, d: f32) -> f32 {
        self.coverage(d - 1.0 / self.h, 16.0) - self.coverage(d, 16.0)
    }
    fn specular(&self, n: V3) -> f32 {
        let l = norm([0.3, -0.5, 1.0]);
        let h = norm([l[0], l[1], l[2] + 1.0]);
        dot(n, h).max(0.0).powf(self.p.spec_power)
    }
    fn fresnel(&self, facing: f32) -> f32 {
        self.p.f0 + (1.0 - self.p.f0) * (1.0 - facing).powi(5)
    }
}

// ---- reworked -----------------------------------------------------------------------

/// Lens normal and Fresnel of the reworked glass (used for the Fresnel factor and the colour
/// spread only).
struct Reworked<'a> {
    p: &'a GlassParams,
    lens_depth_px: f32,
}

impl Reworked<'_> {
    fn half(&self) -> [f32; 2] {
        [self.p.size_px[0] / 2.0, self.p.size_px[1] / 2.0]
    }
    fn normal(&self, depth: f32, grad: [f32; 2]) -> V3 {
        let t = depth / self.lens_depth_px;
        let slope = if t < 1.0 {
            let ts = t.max(0.5 / self.lens_depth_px);
            0.25 * self.p.lens_height_px / self.lens_depth_px * ts.powf(-0.75)
        } else {
            0.0
        };
        norm([grad[0] * slope, grad[1] * slope, 1.0])
    }
    fn fresnel(&self, facing: f32) -> f32 {
        self.p.f0 + (1.0 - self.p.f0) * (1.0 - facing).powi(5)
    }
}

fn deg(facing: f32) -> f32 {
    facing.clamp(-1.0, 1.0).acos().to_degrees()
}

fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    let t = saturate((x - edge0) / (edge1 - edge0));
    t * t * (3.0 - 2.0 * t)
}

/// Film alpha below this is dropped, as in the shader (under half an 8-bit level).
const FILM_CUT: f32 = 1.0 / 512.0;

/// The reworked glass fragment (`frag_main` of `shaders/glass.wgsl`) on a flat grey backdrop of
/// `level` (0..1), composited onto that backdrop: the value of the green channel, 0..1, at the
/// pixel whose centre is `pos` px from the glass centre (x right, y down).
///
/// On a flat grey the refracted and blurred backdrop is `level` everywhere (the luma of a
/// grey is the grey itself), so the body is the veil mix of `level` and the rest is the edge
/// model. Green is the channel measured by `checks/edge.rs`, so the veil base is its green
/// component.
pub fn flat_composite(params: &GlassParams, level: f32, pos: [f32; 2]) -> f32 {
    let r = params.resolve();
    let half = [params.size_px[0] / 2.0, params.size_px[1] / 2.0];
    let radius = params.corner_radius_px;
    let s = rounded_box(pos, half, radius);
    let coverage = saturate(0.5 - s);
    let opacity = params.opacity.clamp(0.0, 1.0);
    // Premultiplied source over the flat backdrop.
    let over = |colour: f32, alpha: f32| colour + level * (1.0 - alpha);

    // Dark line: a Gaussian `dark_offset_px` inside the silhouette.
    let dark_arg = (s + params.dark_offset_px) / params.dark_width_px.max(0.001);
    let dark = params.edge_dark * (-dark_arg * dark_arg).exp();

    // Film: dark line and drop shadow, as black with this alpha. Outside and edge pixels only.
    let mut film = 0.0;
    if coverage < 1.0 {
        let mut shadow = 0.0;
        if params.shadow_opacity > 0.0 {
            let shifted = rounded_box([pos[0], pos[1] - r.shadow_offset_px], half, radius);
            shadow = params.shadow_opacity
                * (1.0 - smoothstep(0.0, r.shadow_radius_px.max(0.001), shifted));
            if shadow > 0.0 && params.shadow_light_cut > 0.0 {
                shadow *= 1.0 - params.shadow_light_cut * smoothstep(0.70, 0.95, level);
            }
        }
        film = 1.0 - (1.0 - dark) * (1.0 - shadow);
        if coverage <= 0.0 {
            return if film > FILM_CUT {
                over(0.0, film * opacity)
            } else {
                level
            };
        }
    }

    let depth = (-s).max(0.0);
    let grad = rounded_box_gradient(pos, half, radius);

    // Body: saturation (no-op on a grey), then the veil from the body's own luma.
    // The luma of a grey is the grey itself (the weights sum to 1).
    let veil = saturate(r.veil_base_rgb[1] + r.veil_slope * level);
    let mut body = level + (veil - level) * r.veil_amount;
    if params.fresnel != 0.0 {
        let g = Reworked {
            p: params,
            lens_depth_px: r.lens_depth_px,
        };
        let facing = g.normal(depth, grad)[2].max(0.0);
        body *= 1.0 + params.fresnel * g.fresnel(facing);
    }

    // Edge light: strong where the edge faces the light or away from it, none on the sides.
    let key = {
        let [x, y, _] = params.light_dir;
        let len = x.hypot(y);
        if len > 1e-6 {
            [x / len, y / len]
        } else {
            [0.0, -1.0]
        }
    };
    let facing_light = grad[0] * key[0] + grad[1] * key[1];
    let up = facing_light.max(0.0).powf(params.rim_power);
    let down = (-facing_light).max(0.0).powf(params.rim_power);
    let core_arg = depth / params.rim_width_px.max(0.001);
    let core = (-core_arg * core_arg).exp();
    let glow = (-depth / r.glow_width_px.max(0.001)).exp();
    let mut light = core * params.rim_peak * (up + params.rim_back * down)
        + glow * (params.glow_top * up + params.glow_bottom * down);
    // Spill reads the backdrop just outside the edge: the same grey.
    light += params.spill * glow * level;

    let colour = saturate(body * (1.0 - dark) + light);
    let alpha = coverage + film * (1.0 - coverage);
    over(colour * coverage * opacity, alpha * opacity)
}

/// Prints the tables used in the README.
pub fn run(params: &GlassParams) {
    let r = Reference::new();
    let g = Reworked {
        p: params,
        lens_depth_px: params.resolve().lens_depth_px,
    };
    let hh = GLASS_H as f32 / 2.0;

    println!("## Reference normal on the top edge, x = centre (canvas 400x160)\n");
    println!("| depth px | ref normal tilt | ref facing | ref Fresnel | ref Blinn spec | ref ring | new tilt | new facing | new Fresnel |");
    println!("|---|---|---|---|---|---|---|---|---|");
    for depth in [0.5f32, 1.0, 2.0, 3.0, 5.0, 10.0, 20.0, 40.0, 79.5] {
        let pos = [0.0, -(hh - depth)];
        let rpos = [pos[0] / r.h, pos[1] / r.h];
        let rn = r.normal(rpos);
        let nn = g.normal(
            depth,
            rounded_box_gradient(pos, g.half(), params.corner_radius_px),
        );
        println!(
            "| {depth} | {:.4}° | {:.6} | {:.4} | {:.4} | {:.3} | {:.1}° | {:.3} | {:.3} |",
            deg(rn[2]),
            rn[2],
            r.fresnel(rn[2]),
            r.specular(rn),
            r.ring(r.dist(rpos)),
            deg(g.normal(depth, [0.0, -1.0])[2]),
            nn[2],
            g.fresnel(nn[2]),
        );
    }

    println!("\n## Reference ring is resolution dependent (plateau = 32 / canvas height px)\n");
    println!("| canvas height px | plateau height | plateau width px |");
    println!("|---|---|---|");
    for h in [160.0f32, 400.0, 1080.0] {
        println!("| {h} | {:.3} | {:.1} |", 32.0 / h, h / 32.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Backdrop of the check A flat grey, 122 / 255.
    const GREY: f32 = 122.0 / 255.0;

    fn glass() -> GlassParams {
        GlassParams::default()
    }

    // Green level (0..255) of the pixel `k` px inside the middle of the top, bottom and left
    // edge (negative k: outside), as `checks/edge.rs` walks them.
    fn top(k: i32) -> f32 {
        255.0 * flat_composite(&glass(), GREY, [0.5, -80.0 + k as f32 + 0.5])
    }
    fn bottom(k: i32) -> f32 {
        255.0 * flat_composite(&glass(), GREY, [0.5, 80.0 - k as f32 - 0.5])
    }
    fn left(k: i32) -> f32 {
        255.0 * flat_composite(&glass(), GREY, [-200.0 + k as f32 + 0.5, 0.5])
    }

    #[test]
    fn edge_profile_matches_the_hand_worked_numbers() {
        // docs/liquid-glass-look.md, check A: body 145 on G 122; top +74 / +44 / +18 / +7,
        // bottom +73 / +47 / +23 / +11, sides x0.50 / x0.82 / x0.99 (to about a level: the
        // doc's numbers are rounded by hand).
        let body = 255.0 * flat_composite(&glass(), GREY, [0.5, 0.5]);
        assert!((body - 145.0).abs() < 0.6, "{body}");
        for (k, want) in [(0, 74.0), (1, 44.0), (2, 18.0), (4, 5.0)] {
            let got = top(k) - body;
            assert!((got - want).abs() < 2.0, "top k={k}: {got} vs {want}");
        }
        for (k, want) in [(0, 73.0), (1, 47.0), (2, 23.0), (3, 11.0)] {
            let got = bottom(k) - body;
            assert!((got - want).abs() < 2.0, "bottom k={k}: {got} vs {want}");
        }
        for (k, want) in [(0, 0.50), (1, 0.82), (2, 0.99)] {
            let got = left(k) / body;
            assert!((got - want).abs() < 0.02, "left k={k}: {got} vs {want}");
        }
    }

    #[test]
    fn film_darkens_outside_and_fades_out() {
        // Just below the glass the dark line and the shadow darken the backdrop; far below
        // (past the shadow's reach) it is untouched, as everywhere above the draw rect.
        assert!(bottom(-1) < 0.8 * 122.0, "{}", bottom(-1));
        assert!(bottom(-8) < 122.0 && bottom(-8) > 0.9 * 122.0);
        assert!((bottom(-30) - 122.0).abs() < 1e-3);
        assert!((top(-30) - 122.0).abs() < 1e-3);
    }

    #[test]
    fn opacity_fades_the_whole_output_to_the_backdrop() {
        let faded = GlassParams {
            opacity: 0.0,
            ..glass()
        };
        for pos in [[0.5, 0.5], [0.5, -79.5], [0.5, 83.5]] {
            let got = flat_composite(&faded, GREY, pos);
            assert!((got - GREY).abs() < 1e-6, "{pos:?}: {got}");
        }
    }
}
