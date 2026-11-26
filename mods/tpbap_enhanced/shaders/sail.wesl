// Not in the original game. Sail energy for this look (game/src/render/sails.rs; contract: `SailGlowUniform` there).
// The cloth is lit as a normal StandardMaterial. Over it, muted solar-energy veins run along a honeycomb.
// A soft crest of brightness, and a small slide of the cells, travels with the wind. Each sail has its own phase.
// A short warm share of the same crest also lights the fine weave already painted in the texture when the cloth
// carries one. It is not a second loud pattern. A wide sample that disagrees with the texel is a painted emblem
// edge: that energy is cut off, so the mark is not brightened and gets no halo. Gathered sails keep only a little
// of the glow. The veins fade as the sail furls.
import bevy_pbr::render::{
    forward_io::{VertexOutput, FragmentOutput},
    pbr_fragment::pbr_input_from_standard_material,
    pbr_functions::{alpha_discard, apply_pbr_lighting, main_pass_post_lighting_processing},
    pbr_bindings::{base_color_texture, base_color_sampler},
    mesh_view_bindings::view,
};

struct SailGlow {
    // rgb: energy colour (linear). Black = a plain sail, no energy.
    color: vec4<f32>,
    // x: strength, y: how far a trough of the traveling wave dims the energy (0 flat .. 1 dark),
    // z: fine sample offset (UV), w: wide sample offset (UV)
    params: vec4<f32>,
    // xyz: direction the sunlight travels (world), w: `backlit`
    sun: vec4<f32>,
    // y: a per-sail phase (radians), w: the sail's row in `sail_state`
    motion: vec4<f32>,
    // xy: pattern cells per UV unit. z: cells from one wave crest to the next. w: cell shift of the honeycomb at a crest
    pattern: vec4<f32>,
}

@group(constants::MATERIAL_BIND_GROUP) @binding(100) var<uniform> glow: SailGlow;
// What moves, a row for every sail: x the ship's smoothed share of full speed, y the sail's clock,
// z the current belly (mesh units), w how far it is folded (0 open .. `furl`).
@group(constants::MATERIAL_BIND_GROUP) @binding(102) var<storage, read> sail_state: array<vec4<f32>>;

// Level 0, so the weave is the texels and not a blurred mip. A blurred mip turns a hard painted edge into a pale ring.
fn luma(uv: vec2<f32>) -> f32 {
    let c = textureSampleLevel(base_color_texture, base_color_sampler, uv, 0.0).rgb;
    return dot(c, vec3<f32>(0.2126, 0.7152, 0.0722));
}

// Mean absolute difference between this texel and samples `d` away, across and on the diagonal.
fn contrast(uv: vec2<f32>, d: f32) -> f32 {
    let c = luma(uv);
    let a = vec2<f32>(d, 0.0);
    let b = vec2<f32>(0.0, d);
    let q = vec2<f32>(d, d) * 0.70710678;
    return (abs(c - luma(uv + a)) + abs(c - luma(uv - a)) + abs(c - luma(uv + b)) + abs(c - luma(uv - b)) + abs(c - luma(uv + q)) + abs(c - luma(uv - q))) / 6.0;
}

fn modulo(x: vec2<f32>, y: vec2<f32>) -> vec2<f32> {
    return x - y * floor(x / y);
}

// Honeycomb of cells one unit wide: xy = offset from the nearest cell centre, z = distance to that cell's edge
// (0.5 at the centre, 0 on the edge). Used for muted veins: retail sail textures are too small to carry a crisp painted hex.
fn hex(p: vec2<f32>) -> vec3<f32> {
    let r = vec2<f32>(1.0, 1.7320508);
    let h = r * 0.5;
    let a = modulo(p, r) - h;
    let b = modulo(p - h, r) - h;
    let g = select(b, a, dot(a, a) < dot(b, b));
    let q = abs(g);
    return vec3<f32>(g, 0.5 - max(dot(q, vec2<f32>(0.5, 0.8660254)), q.x));
}

@fragment
fn fragment(in: VertexOutput, @builtin(front_facing) is_front: bool) -> FragmentOutput {
    var pbr_input = pbr_input_from_standard_material(in, is_front);
    pbr_input.material.base_color = alpha_discard(pbr_input.material.flags, pbr_input.material.alpha_cutoff, pbr_input.material.base_color);
    var out: FragmentOutput;
    out.color = apply_pbr_lighting(pbr_input);

    let state = sail_state[u32(glow.motion.w)];
    let wind = state.x;
    let clock = state.y;
    let phase = glow.motion.y;
    let strength = glow.params.x;
    let band_len = glow.params.y;
    let fine_d = glow.params.z;
    let wide_d = glow.params.w;

    // The painted hex is a small local wiggle. An emblem is a large step that is still different a
    // wide sample away. Light the wiggle the wide step does not already explain, and drop the rest.
    let fine = contrast(in.uv, fine_d);
    let coarse = contrast(in.uv, wide_d);
    let weave = max(fine - coarse, 0.0);
    // PROVISIONAL: a wide step of 0.08 in luma is a painted edge, not the hex. Cut off, not faded,
    // so the edge gets no brightening and no fringe.
    let on_cloth = coarse < 0.08;
    let line = select(0.0, weave, on_cloth);

    // One soft crest travels with the wind (v, plus a little u) across the honeycomb.
    // `pattern.z` is cells from crest to crest. `pattern.w` is how far the crest slides the cells.
    // `params.y` is how far a trough dims the energy. Each sail's phase keeps neighbouring sails apart.
    let cells = max(glow.pattern.xy, vec2<f32>(8.0, 8.0));
    let dir = normalize(vec2<f32>(0.4, 1.5));
    let across = dot(in.uv * cells, dir);
    let wavelength = select(5.0, glow.pattern.z, glow.pattern.z > 0.0);
    let along = across * (6.2831853 / wavelength) - clock * 1.4 + phase;
    let wave = sin(along);
    let p = in.uv * cells + dir * (glow.pattern.w * wave);
    let h = hex(p);
    let edge_aa = max(fwidth(h.z), 1e-4);
    let edge = 1.0 - smoothstep(0.05, 0.05 + 1.5 * edge_aa, h.z);
    let dim = clamp(band_len, 0.0, 1.0);
    let crest = mix(1.0 - dim, 1.0, 0.5 + 0.5 * wave);
    let veins = select(0.0, edge, on_cloth);

    // A gathered sail must not keep a sheet of glow. PROVISIONAL: 5% of the open energy when fully folded.
    let gathered = clamp(state.w / 0.9, 0.0, 1.0);
    let open = mix(1.0, 0.05, gathered);
    // Dimmer in a calm, brighter under way, always something while the sail is set.
    let wind_lit = 0.45 + 0.55 * wind;

    // Sun through the cloth lifts the weave a little. It does not rim the silhouette or the emblem.
    let to_cam = normalize(view.world_position.xyz - in.world_position.xyz);
    let n = normalize(in.world_normal) * select(-1.0, 1.0, dot(in.world_normal, to_cam) >= 0.0);
    let backlit = clamp(dot(n, glow.sun.xyz), 0.0, 1.0);
    let through = 1.0 + 0.4 * backlit;

    // The painted weave and the honeycomb share one crest. Quiet: the hex carries the wave, the weave only hints.
    let added = (line * 6.0 + veins * 0.85) * crest * strength * open * wind_lit * through;
    out.color = vec4<f32>(out.color.rgb + glow.color.rgb * added * out.color.a, out.color.a);
    out.color = main_pass_post_lighting_processing(pbr_input, out.color);
    return out;
}
