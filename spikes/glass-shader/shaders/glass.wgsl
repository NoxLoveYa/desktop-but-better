// Liquid Glass pass (pixel-space rewrite).
//
// Derived from https://github.com/arya3d/liquid-glass-webgpu (src/glassPassShader.ts),
// Copyright (c) 2026 arya3d, MIT License. See THIRD_PARTY_NOTICES.md at the repo root.
// Credits listed upstream: Inigo Quilez (rounded box signed distance), Christophe
// Schlick (Fresnel approximation).
//
// What is kept from the reference: the rounded-box SDF, the `lens_bend` profile
// (`pow(depth, 0.25)` through `position * sin(bend)`), the red/blue split at 0.98/1.02 of
// the bend, Schlick Fresnel, the colour-spread formula and the rim term.
//
// What changed (see ../README.md for the numbers):
//   1. All geometry is in real pixels, not canvas-normalised units, so the look does not
//      depend on the draw size.
//   2. The 1-pixel `edge_ring` is replaced by a soft band `rim_width_px` wide.
//   3. The surface normal comes from the lens height field, not from SDF finite
//      differences with a 0.001 probe (which gave a normal of ~(0,0,1) everywhere).
//   4. The specular is directional (key light + weaker opposite light) and limited to
//      the rim band.
//   5. The backdrop is read from a pre-blurred texture.
//   6. Output is premultiplied alpha (rgb * coverage, coverage). Blend it over the
//      backdrop for the composited image, or write it as-is for a DirectComposition layer.

struct Glass {
    // xy: top-left of the draw rect in render-target pixels, zw: draw rect size in pixels.
    target_rect: vec4f,
    // xy: top-left of the draw rect on the backdrop (pixels), zw: backdrop size (pixels).
    backdrop: vec4f,
    // Region of the backdrop that the blurred texture covers: xy origin, zw size (pixels).
    blur_region: vec4f,
    // x,y: glass half size, z: corner radius, w: unused (pixels).
    shape: vec4f,
    // x: lens_depth_px, y: lens_height_px, z: f0, w: dispersion.
    lens: vec4f,
    // x: rim_width_px, y: rim_falloff, z: rim_intensity, w: edge_highlight.
    rim: vec4f,
    // x: spec_strength, y: spec_power, z: spec_back, w: fresnel gain.
    spec: vec4f,
    // x: rim_strength (inner glow), y: draw the draw-rect outline when > 0.5, zw: unused.
    misc: vec4f,
    // xyz: key light direction (x right, y down, z toward the viewer), w unused.
    light: vec4f,
};

@group(0) @binding(0) var<uniform> glass: Glass;
@group(0) @binding(1) var backdrop_sampler: sampler;
@group(0) @binding(2) var backdrop_texture: texture_2d<f32>;

const FACE_ON_SPREAD_CUT = 0.909;
const RIM_POWER = 3.0;
const FLAT_TOP_POWER = 0.25;
const QUARTER_TURN = 1.57;
const VIEW_DIRECTION = vec3f(0.0, 0.0, 1.0);
// Smallest depth used for the normal, so the slope stays finite on the very edge pixel.
const MIN_NORMAL_DEPTH_PX = 0.5;

@vertex
fn vert_main(@builtin(vertex_index) vertex_index: u32) -> @builtin(position) vec4f {
    // One triangle that covers the whole viewport; the viewport and scissor are the draw rect.
    let uv = vec2f(f32((vertex_index << 1u) & 2u), f32(vertex_index & 2u));
    return vec4f(uv * 2.0 - 1.0, 0.0, 1.0);
}

fn sample_backdrop(offset_from_centre: vec2f) -> vec3f {
    let centre_on_backdrop = glass.backdrop.xy + glass.target_rect.zw * 0.5;
    let uv = (centre_on_backdrop + offset_from_centre - glass.blur_region.xy) / glass.blur_region.zw;
    return textureSampleLevel(backdrop_texture, backdrop_sampler, uv, 0.0).rgb;
}

fn rounded_box_distance(point: vec2f, half_size: vec2f, corner_radius: f32) -> f32 {
    let from_corner = abs(point) - half_size + corner_radius;
    let outside = length(max(from_corner, vec2f(0.0)));
    let inside = min(max(from_corner.x, from_corner.y), 0.0);
    return outside + inside - corner_radius;
}

// Unit gradient of the distance above (points out of the shape).
fn rounded_box_gradient(point: vec2f, half_size: vec2f, corner_radius: f32) -> vec2f {
    let sign_of_point = select(vec2f(-1.0), vec2f(1.0), point >= vec2f(0.0));
    let from_corner = abs(point) - half_size + corner_radius;
    let outside = max(from_corner, vec2f(0.0));
    let outside_length = length(outside);
    var direction = vec2f(0.0, 1.0);
    if (outside_length > 0.0) {
        direction = outside / outside_length;
    } else if (from_corner.x > from_corner.y) {
        direction = vec2f(1.0, 0.0);
    }
    return direction * sign_of_point;
}

// Normal of the lens height field h(t) = lens_height_px * t^0.25, t = depth / lens_depth_px.
// Slope = -dh/d(distance) = 0.25 * lens_height_px / lens_depth_px * t^-0.75, flat for t >= 1.
fn lens_normal(depth_px: f32, gradient: vec2f) -> vec3f {
    let lens_depth = glass.lens.x;
    let t = depth_px / lens_depth;
    var slope = 0.0;
    if (t < 1.0) {
        let t_safe = max(t, MIN_NORMAL_DEPTH_PX / lens_depth);
        slope = 0.25 * (glass.lens.y / lens_depth) * pow(t_safe, -0.75);
    }
    return normalize(vec3f(gradient * slope, 1.0));
}

fn schlick_fresnel(facing_viewer: f32) -> f32 {
    const SCHLICK_POWER = 5.0;
    let grazing = 1.0 - facing_viewer;
    let reflectance = glass.lens.z;
    return reflectance + (1.0 - reflectance) * pow(grazing, SCHLICK_POWER);
}

fn colour_spread(facing_viewer: f32) -> f32 {
    return glass.lens.w * (1.0 - facing_viewer * FACE_ON_SPREAD_CUT);
}

fn refract_backdrop(position: vec2f, bend: f32, spread: f32) -> vec3f {
    const RED_BEND = 0.98;
    const BLUE_BEND = 1.02;
    let bent_lookup = position * sin(bend);
    let channel_offset = bent_lookup * spread;
    let red_lookup = (position - channel_offset) * sin(bend * RED_BEND);
    let blue_lookup = (position + channel_offset) * sin(bend * BLUE_BEND);

    let red = sample_backdrop(red_lookup).r;
    let green = sample_backdrop(bent_lookup).g;
    let blue = sample_backdrop(blue_lookup).b;
    return vec3f(red, green, blue);
}

// 1 on the edge, fading to 0 at rim_width_px inside; width is in real pixels.
fn rim_band(depth_px: f32) -> f32 {
    let width = max(glass.rim.x, 0.001);
    return pow(1.0 - saturate(depth_px / width), glass.rim.y);
}

// Directional lobe from one light: strongest where the tilted normal faces the light.
fn light_lobe(normal: vec3f, light: vec3f) -> f32 {
    return pow(max(dot(normal, light), 0.0), glass.spec.y);
}

@fragment
fn frag_main(@builtin(position) coord: vec4f) -> @location(0) vec4f {
    let position = coord.xy - glass.target_rect.xy - glass.target_rect.zw * 0.5;
    let half_size = glass.shape.xy;
    let corner_radius = glass.shape.z;

    // Debug outline of the draw rect (tools only; `misc.y` is 0 in the spike CLI).
    if (glass.misc.y > 0.5) {
        let inside_rect = glass.target_rect.zw * 0.5 - abs(position);
        if (min(inside_rect.x, inside_rect.y) < 1.0) {
            return vec4f(1.0, 0.0, 1.0, 1.0);
        }
    }

    let edge_distance = rounded_box_distance(position, half_size, corner_radius);
    // One pixel wide anti-aliasing of the silhouette.
    let glass_coverage = saturate(0.5 - edge_distance);
    if (glass_coverage <= 0.0) {
        return vec4f(0.0);
    }

    let depth_px = max(-edge_distance, 0.0);
    let gradient = rounded_box_gradient(position, half_size, corner_radius);
    let normal = lens_normal(depth_px, gradient);
    let facing_viewer = max(dot(normal, VIEW_DIRECTION), 0.0);
    let fresnel = schlick_fresnel(facing_viewer);

    let t = saturate(depth_px / glass.lens.x);
    let bend = pow(t, FLAT_TOP_POWER) * QUARTER_TURN;
    let refracted = refract_backdrop(position, bend, colour_spread(facing_viewer));

    let band = rim_band(depth_px);
    let edge_light = band * glass.rim.z * (1.0 + fresnel * glass.rim.w);

    let key_light = normalize(glass.light.xyz);
    let back_light = normalize(vec3f(-key_light.xy, key_light.z));
    let shine = band * glass.spec.x
              * (light_lobe(normal, key_light) + glass.spec.z * light_lobe(normal, back_light));

    let rim = pow(1.0 - facing_viewer, RIM_POWER) * glass.misc.x;

    let lit = refracted + vec3f(edge_light + shine + rim);
    let colour = saturate(lit * (1.0 + fresnel * glass.spec.w));
    return vec4f(colour * glass_coverage, glass_coverage);
}
