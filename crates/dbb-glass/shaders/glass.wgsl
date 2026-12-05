// Liquid Glass pass (pixel-space rewrite), macOS 27 look.
//
// Derived from https://github.com/arya3d/liquid-glass-webgpu (src/glassPassShader.ts),
// Copyright (c) 2026 arya3d, MIT License. See THIRD_PARTY_NOTICES.md at the repo root.
// Credits listed upstream: Inigo Quilez (rounded box signed distance), Christophe
// Schlick (Fresnel approximation).
//
// What is kept from the reference: the rounded-box SDF, the `pow(depth, 0.25)` lens profile
// (as `sin(t^0.25 * pi/2)`), Schlick Fresnel and the colour-spread formula.
//
// What changed (look spec: ../../../docs/liquid-glass-look.md, which has the numbers):
//   1. All geometry is in real pixels, not canvas-normalised units.
//   2. The backdrop is read from a pre-blurred texture.
//   3. Output is premultiplied alpha (rgb * coverage, coverage). Blend it over the backdrop
//      for the composited image, or write it as-is for a DirectComposition layer.
//   4. Edge light: one hairline plus a soft inner glow, driven by a vertical light
//      (`max(+-normal . light, 0)^power`), replacing the diagonal key/back lobes and the rim.
//   5. Darkened edge: a thin dark Gaussian line on the silhouette. Inside it multiplies the
//      body; outside it is part of a "film" (premultiplied black with alpha) under the glass.
//   6. Veil: the refracted backdrop is mixed toward a colour that depends on its own luma and
//      on the light/dark scheme.
//   7. Lens: the lookup moves inward along the edge normal by an amount that depends only on
//      the distance to the edge, the same all around the perimeter.
//   8. Chromatic dispersion only when `chroma` or `dispersion` is non-zero; otherwise the body
//      takes one texture fetch.
//   9. Faint drop shadow outside the shape (part of the film), optional colour spill.
//  10. Glass opacity multiplies the whole premultiplied output (`shape.w`, default 1).
//  11. Overlay-only output (`misc.z`): the hairlines, glow and dark line as one white or black
//      layer over a body that DWM draws, plus the film; no backdrop read at all.

struct Glass {
    // xy: top-left of the draw rect in render-target pixels, zw: draw rect size in pixels.
    target_rect: vec4f,
    // xy: top-left of the draw rect on the backdrop (pixels), zw: backdrop size (pixels).
    backdrop: vec4f,
    // Region of the backdrop that the blurred texture covers: xy origin, zw size (pixels).
    blur_region: vec4f,
    // x,y: glass half size, z: corner radius (pixels), w: glass opacity 0..1.
    shape: vec4f,
    // x: lens band (px), y: lens_height_px, z: lens travel at the edge (px), w: dispersion.
    lens: vec4f,
    // x: hairline width (px), y: hairline peak, z: bottom hairline relative to the top, w: power.
    rim: vec4f,
    // x: glow width (px), y: glow gain facing the light, z: glow gain facing away, w: chroma.
    glow: vec4f,
    // x: dark edge strength, y: dark line width (px), z: dark line inset (px), w: spill.
    edge: vec4f,
    // xyz: veil base colour, w: veil amount.
    veil: vec4f,
    // x: veil slope, y: saturation, z: f0, w: fresnel gain.
    tone: vec4f,
    // x: shadow opacity, y: shadow radius (px), z: shadow offset down (px), w: light cut.
    shadow: vec4f,
    // x: spill distance (px), y: draw the draw-rect outline when > 0.5, z: overlay-only output
    // when > 0.5, w: overlay body `b0` (the body the overlay is matched at, 0..1).
    misc: vec4f,
    // xy: unit direction towards the light (x right, y down), zw: unused.
    light: vec4f,
};

@group(0) @binding(0) var<uniform> glass: Glass;
@group(0) @binding(1) var backdrop_sampler: sampler;
@group(0) @binding(2) var backdrop_texture: texture_2d<f32>;

const FACE_ON_SPREAD_CUT = 0.909;
const FLAT_TOP_POWER = 0.25;
const HALF_PI = 1.5707964;
const VIEW_DIRECTION = vec3f(0.0, 0.0, 1.0);
// Smallest depth used for the normal, so the slope stays finite on the very edge pixel.
const MIN_NORMAL_DEPTH_PX = 0.5;
const LUMA = vec3f(0.2126, 0.7152, 0.0722);
// Film alpha below this is dropped (under half an 8-bit level).
const FILM_CUT = 1.0 / 512.0;

@vertex
fn vert_main(@builtin(vertex_index) vertex_index: u32) -> @builtin(position) vec4f {
    // One triangle that covers the whole viewport; the viewport and scissor are the draw rect.
    let uv = vec2f(f32((vertex_index << 1u) & 2u), f32(vertex_index & 2u));
    return vec4f(uv * 2.0 - 1.0, 0.0, 1.0);
}

// Reads stay within the draw rect: every caller passes a position inside it, and the blur region
// covers it plus the blur's reach. A moved or resized glass (BlurChain::set_region) relies on
// that: the blurred texture holds nothing beyond the region it was last set to.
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
// Only the Fresnel factor and the colour spread use it.
fn lens_normal(depth_px: f32, gradient: vec2f) -> vec3f {
    let lens_depth = max(glass.lens.x, 0.001);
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
    let reflectance = glass.tone.z;
    return reflectance + (1.0 - reflectance) * pow(grazing, SCHLICK_POWER);
}

fn colour_spread(facing_viewer: f32) -> f32 {
    return glass.lens.w * (1.0 - facing_viewer * FACE_ON_SPREAD_CUT);
}

fn luma(colour: vec3f) -> f32 {
    return dot(colour, LUMA);
}

// How far the lookup moves inward at this depth: lens_disp_px at the edge, 0 from the band's
// inner side, smooth at the join.
fn lens_travel(depth_px: f32) -> f32 {
    let t = saturate(depth_px / max(glass.lens.x, 0.001));
    return glass.lens.z * (1.0 - sin(pow(t, FLAT_TOP_POWER) * HALF_PI));
}

// Refracted backdrop at `position`: one fetch, or three when the channels travel differently
// (chroma at ultra-clear, or the normal-driven spread).
fn refract_backdrop(position: vec2f, gradient: vec2f, depth_px: f32, travel: f32) -> vec3f {
    let chroma = glass.glow.w;
    if (chroma == 0.0 && glass.lens.w == 0.0) {
        return sample_backdrop(position - gradient * travel);
    }
    let normal = lens_normal(depth_px, gradient);
    let split = chroma + colour_spread(max(dot(normal, VIEW_DIRECTION), 0.0));
    let red = sample_backdrop(position - gradient * travel * (1.0 - split)).r;
    let green = sample_backdrop(position - gradient * travel).g;
    let blue = sample_backdrop(position - gradient * travel * (1.0 + split)).b;
    return vec3f(red, green, blue);
}

// `facing^power` for the edge light: 0 where the edge does not face the light. `pow(0, 0)` is NaN
// (and a negative base is undefined), so the base is only used when it is positive and the power
// has a floor (the CPU clamps it too).
fn angle_falloff(facing: f32) -> f32 {
    if (facing <= 0.0) {
        return 0.0;
    }
    return pow(facing, max(glass.rim.w, 0.001));
}

// Alpha of the film under (and around) the glass: the dark line plus the drop shadow, as black
// with this alpha. Needed only where coverage < 1.
fn film_alpha(position: vec2f, dark: f32) -> f32 {
    var shadow = 0.0;
    if (glass.shadow.x > 0.0) {
        let radius = max(glass.shadow.y, 0.001);
        let shifted = rounded_box_distance(
            position - vec2f(0.0, glass.shadow.z), glass.shape.xy, glass.shape.z);
        shadow = glass.shadow.x * (1.0 - smoothstep(0.0, radius, shifted));
        if (shadow > 0.0 && glass.shadow.w > 0.0) {
            // Weaker over bright backdrops (one fetch, outside pixels only).
            let backdrop_luma = luma(sample_backdrop(position));
            shadow = shadow * (1.0 - glass.shadow.w * smoothstep(0.70, 0.95, backdrop_luma));
        }
    }
    return 1.0 - (1.0 - dark) * (1.0 - shadow);
}

// Edge light added to the body: the hairline (core) plus the inner glow, where the edge faces
// towards or away from the light. None on the sides.
fn edge_light(depth_px: f32, gradient: vec2f) -> f32 {
    let facing_light = dot(gradient, glass.light.xy);
    let up = angle_falloff(facing_light);
    let down = angle_falloff(-facing_light);
    let core_arg = depth_px / max(glass.rim.x, 0.001);
    let core = exp(-core_arg * core_arg);
    let glow = exp(-depth_px / max(glass.glow.x, 0.001));
    return core * glass.rim.y * (up + glass.rim.z * down)
        + glow * (glass.glow.y * up + glass.glow.z * down);
}

// Overlay-only glass inside the silhouette: premultiplied (grey colour, alpha) that, over a
// body `b0` drawn by DWM, gives the body's `b0 * (1 - dark) + light`. White at alpha
// `(light - b0 * dark) / (1 - b0)` where that is positive (the hairlines), else black at alpha
// `dark - light / b0`. Over a body `b` other than `b0` it is off by `(b - b0) * (dark - alpha)`.
fn overlay_layer(depth_px: f32, gradient: vec2f, dark: f32) -> vec2f {
    let light = edge_light(depth_px, gradient);
    let body = glass.misc.w;
    let white = (light - body * dark) / max(1.0 - body, 0.001);
    if (white > 0.0) {
        let alpha = min(white, 1.0);
        return vec2f(alpha, alpha);
    }
    return vec2f(0.0, saturate(dark - light / max(body, 0.001)));
}

@fragment
fn frag_main(@builtin(position) coord: vec4f) -> @location(0) vec4f {
    let position = coord.xy - glass.target_rect.xy - glass.target_rect.zw * 0.5;
    let half_size = glass.shape.xy;
    let corner_radius = glass.shape.z;
    let opacity = glass.shape.w;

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

    // Darkened edge: a Gaussian line `dark_offset` inside the silhouette.
    let dark_arg = (edge_distance + glass.edge.z) / max(glass.edge.y, 0.001);
    let dark = glass.edge.x * exp(-dark_arg * dark_arg);

    // Film (dark line outside the silhouette, drop shadow): outside and edge pixels only.
    var film = 0.0;
    if (glass_coverage < 1.0) {
        film = film_alpha(position, dark);
        if (glass_coverage <= 0.0) {
            if (film > FILM_CUT) {
                return vec4f(0.0, 0.0, 0.0, film) * opacity;
            }
            return vec4f(0.0);
        }
    }

    let depth_px = max(-edge_distance, 0.0);
    let gradient = rounded_box_gradient(position, half_size, corner_radius);

    if (glass.misc.z > 0.5) {
        // Overlay only: the glass part weighs `coverage`, the film outside the rest.
        let drawn = overlay_layer(depth_px, gradient, dark);
        let overlay_alpha = glass_coverage * drawn.y + film * (1.0 - glass_coverage);
        return vec4f(vec3f(drawn.x * glass_coverage), overlay_alpha) * opacity;
    }

    // Glass body: refracted backdrop, saturation, veil.
    let travel = lens_travel(depth_px);
    var body = refract_backdrop(position, gradient, depth_px, travel);
    let body_luma = luma(body);
    body = mix(vec3f(body_luma), body, glass.tone.y);
    let veil = saturate(glass.veil.xyz + glass.tone.x * body_luma);
    body = mix(body, veil, glass.veil.w);
    if (glass.tone.w != 0.0) {
        let normal = lens_normal(depth_px, gradient);
        body = body * (1.0 + glass.tone.w * schlick_fresnel(max(dot(normal, VIEW_DIRECTION), 0.0)));
    }

    // Edge light: strong where the edge faces the light or away from it, none on the sides.
    var light = vec3f(edge_light(depth_px, gradient));
    if (glass.edge.w > 0.0) {
        // Optional colour spill from just outside the edge.
        let glow = exp(-depth_px / max(glass.glow.x, 0.001));
        light += glass.edge.w * glow * sample_backdrop(position + gradient * glass.misc.x);
    }

    let colour = saturate(body * (1.0 - dark) + light);
    // Premultiplied; the film sits under the glass.
    let alpha = glass_coverage + film * (1.0 - glass_coverage);
    return vec4f(colour * glass_coverage, alpha) * opacity;
}
