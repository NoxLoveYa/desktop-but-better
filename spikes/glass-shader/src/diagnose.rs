//! CPU replica of the reference and reworked shading maths, to put numbers on
//! "the reference normal is ~(0,0,1) everywhere" and to retune the defaults.
//!
//! Same formulas as `shaders/reference.wgsl` and `shaders/glass.wgsl`, in f32, evaluated
//! on the 400x160 glass (canvas == glass box, as in the reference demo).

use crate::params::{GlassParams, RefParams, GLASS_H, GLASS_W};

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

struct Reworked<'a> {
    p: &'a GlassParams,
}

impl Reworked<'_> {
    fn half(&self) -> [f32; 2] {
        [self.p.size_px[0] / 2.0, self.p.size_px[1] / 2.0]
    }
    fn normal(&self, depth: f32, grad: [f32; 2]) -> V3 {
        let t = depth / self.p.lens_depth_px;
        let slope = if t < 1.0 {
            let ts = t.max(0.5 / self.p.lens_depth_px);
            0.25 * self.p.lens_height_px / self.p.lens_depth_px * ts.powf(-0.75)
        } else {
            0.0
        };
        norm([grad[0] * slope, grad[1] * slope, 1.0])
    }
    fn fresnel(&self, facing: f32) -> f32 {
        self.p.f0 + (1.0 - self.p.f0) * (1.0 - facing).powi(5)
    }
    fn band(&self, depth: f32) -> f32 {
        (1.0 - saturate(depth / self.p.rim_width_px)).powf(self.p.rim_falloff)
    }
    fn lobes(&self, n: V3) -> (f32, f32) {
        let key = norm(self.p.light_dir);
        let back = norm([-key[0], -key[1], key[2]]);
        (
            dot(n, key).max(0.0).powf(self.p.spec_power),
            dot(n, back).max(0.0).powf(self.p.spec_power),
        )
    }
}

fn deg(facing: f32) -> f32 {
    facing.clamp(-1.0, 1.0).acos().to_degrees()
}

/// Prints the tables used in the README.
pub fn run(params: &GlassParams) {
    let r = Reference::new();
    let g = Reworked { p: params };
    let (hw, hh) = (GLASS_W as f32 / 2.0, GLASS_H as f32 / 2.0);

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

    println!(
        "\n## Specular around the shape at 1.5 px depth (reference Blinn vs new key+back lobes)\n"
    );
    println!("| position | ref Blinn spec | ref ring | new key lobe | new back lobe | new shine = band * strength * (key + back_gain * back) |");
    println!("|---|---|---|---|---|---|");
    let depth = 1.5f32;
    let corner_r = params.corner_radius_px;
    let c = std::f32::consts::FRAC_1_SQRT_2;
    let spots: [(&str, [f32; 2]); 6] = [
        ("top middle", [0.0, -(hh - depth)]),
        ("bottom middle", [0.0, hh - depth]),
        ("left middle", [-(hw - depth), 0.0]),
        ("right middle", [hw - depth, 0.0]),
        (
            "top-left corner",
            [
                -(hw - corner_r) - (corner_r - depth) * c,
                -(hh - corner_r) - (corner_r - depth) * c,
            ],
        ),
        (
            "bottom-right corner",
            [
                (hw - corner_r) + (corner_r - depth) * c,
                (hh - corner_r) + (corner_r - depth) * c,
            ],
        ),
    ];
    for (name, pos) in spots {
        let rpos = [pos[0] / r.h, pos[1] / r.h];
        let rn = r.normal(rpos);
        let grad = rounded_box_gradient(pos, g.half(), corner_r);
        let d = rounded_box(pos, g.half(), corner_r);
        let n = g.normal(-d, grad);
        let (key, back) = g.lobes(n);
        let shine = g.band(-d) * params.spec_strength * (key + params.spec_back * back);
        println!(
            "| {name} | {:.4} | {:.3} | {:.3} | {:.3} | {:.3} |",
            r.specular(rn),
            r.ring(r.dist(rpos)),
            key,
            back,
            shine
        );
    }

    println!("\n## Reference ring is resolution dependent (plateau = 32 / canvas height px)\n");
    println!("| canvas height px | plateau height | plateau width px |");
    println!("|---|---|---|");
    for h in [160.0f32, 400.0, 1080.0] {
        println!("| {h} | {:.3} | {:.1} |", 32.0 / h, h / 32.0);
    }

    println!("\n## Red/blue lookup separation in px at top-middle (dispersion retune)\n");
    let candidates = [0.008f32, 0.005, 0.004, 0.003, 0.002];
    print!("| depth px | reference |");
    for c in candidates {
        print!(" new {c} |");
    }
    println!();
    println!("|---|---|{}", "---|".repeat(candidates.len()));
    let mut ref_sum = 0.0;
    let mut sums = vec![0.0f32; candidates.len()];
    let depths = [0.5f32, 1.0, 2.0, 3.0, 5.0, 8.0, 12.0, 20.0, 30.0, 45.0];
    for depth in depths {
        let pos = [0.0, -(hh - depth)];
        let rn = r.normal([pos[0] / r.h, pos[1] / r.h]);
        let ref_sep = separation(pos, depth, r.p.lens_refraction * r.h, r.p.dispersion, rn[2]);
        ref_sum += ref_sep;
        print!("| {depth} | {ref_sep:.3} |");
        let nn = g.normal(depth, [0.0, -1.0]);
        for (i, c) in candidates.iter().enumerate() {
            let s = separation(pos, depth, params.lens_depth_px, *c, nn[2]);
            sums[i] += s;
            print!(" {s:.3} |");
        }
        println!();
    }
    let n = depths.len() as f32;
    print!("| mean | {:.3} |", ref_sum / n);
    for s in &sums {
        print!(" {:.3} |", s / n);
    }
    println!();
}

/// |red - blue| of the two refraction lookups, in px.
fn separation(pos: [f32; 2], depth: f32, lens_depth: f32, dispersion: f32, facing: f32) -> f32 {
    let t = saturate(depth / lens_depth);
    let bend = t.powf(0.25) * 1.57;
    let spread = dispersion * (1.0 - facing * 0.909);
    let sb = bend.sin();
    let mut sep = 0.0f32;
    for p in pos {
        let bent = p * sb;
        let off = bent * spread;
        let red = (p - off) * (bend * 0.98).sin();
        let blue = (p + off) * (bend * 1.02).sin();
        sep = sep.max((red - blue).abs());
    }
    sep
}
