// Not in the original game. Sail energy for this look (game/src/render/sails.rs; contract: `SailGlowUniform` there).
// The cloth is lit as a normal StandardMaterial and left as the texture painted it. Nothing here multiplies or
// darkens that colour. Over it, a thin additive line runs along the edges of a honeycomb. The line is faint, and a
// crest of the same colour brightens it as it travels with the wind. Between crests the line is gone. Each sail has
// its own phase. The colour is the profile's glow for this sail's faction. Gathered sails keep only a little of it.
import bevy_pbr::render::{
    forward_io::{VertexOutput, FragmentOutput},
    pbr_fragment::pbr_input_from_standard_material,
    pbr_functions::{alpha_discard, apply_pbr_lighting, main_pass_post_lighting_processing},
};

struct SailGlow {
    // rgb: energy colour (linear). Black = a plain sail, no energy. Tints the line only.
    color: vec4<f32>,
    // The profile's four `params`. This look does not use them to redraw the cloth.
    params: vec4<f32>,
    // xyz: direction the sunlight travels (world), w: `backlit`
    sun: vec4<f32>,
    // y: a per-sail phase (radians), w: the sail's row in `sail_state`
    motion: vec4<f32>,
    // xy: pattern cells per UV unit. z: cells from one brightness crest to the next. w: unused here (no cell slide).
    pattern: vec4<f32>,
    // x: `glow_strength` (0 = no line), y: `line_width` in cell units, z: pleats, w: pleat depth
    fold: vec4<f32>,
    // x: sail size, y: fold data present, z: ripple amplitude, w: ripple speed. The vertex stage reads z and w.
    shape: vec4<f32>,
}

@group(constants::MATERIAL_BIND_GROUP) @binding(100) var<uniform> glow: SailGlow;
// What moves, a row for every sail: x the ship's smoothed share of full speed, y the sail's clock,
// z the current belly (mesh units), w how far it is folded (0 open .. `furl`).
@group(constants::MATERIAL_BIND_GROUP) @binding(102) var<storage, read> sail_state: array<vec4<f32>>;

fn modulo(x: vec2<f32>, y: vec2<f32>) -> vec2<f32> {
    return x - y * floor(x / y);
}

// Honeycomb of cells one unit wide: xy = offset from the nearest cell centre, z = distance to that cell's edge
// (0.5 at the centre, 0 on the edge).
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

    let strength = max(glow.fold.x, 0.0);
    let width = max(glow.fold.y, 0.0);
    let state = sail_state[u32(glow.motion.w)];
    let clock = state.y;
    let phase = glow.motion.y;

    // One crest travels with the wind (v, plus a little u). `pattern.z` is cells from crest to crest.
    // The positive half of the sine, squared, so the line is lit only as the crest passes and is gone between passes.
    let cells = max(glow.pattern.xy, vec2<f32>(8.0, 8.0));
    let dir = normalize(vec2<f32>(0.4, 1.5));
    let across = dot(in.uv * cells, dir);
    let wavelength = select(5.0, glow.pattern.z, glow.pattern.z > 0.0);
    let along = across * (6.2831853 / wavelength) - clock * 1.4 + phase;
    let envelope = pow(max(sin(along), 0.0), 2.0);

    // Thin edge only. `line_width` is how far into the cell the line reaches (the centre is 0.5). Width 0 draws none.
    let h = hex(in.uv * cells);
    let edge_aa = max(fwidth(h.z), 1e-4);
    let edge = select(0.0, 1.0 - smoothstep(width, width + edge_aa, h.z), width > 0.0);

    // A gathered sail must not keep a sheet of glow. PROVISIONAL: 5% of the open energy when fully folded.
    let gathered = clamp(state.w / 0.9, 0.0, 1.0);
    let open = mix(1.0, 0.05, gathered);

    let added = edge * envelope * strength * open;
    out.color = vec4<f32>(out.color.rgb + glow.color.rgb * added * out.color.a, out.color.a);
    out.color = main_pass_post_lighting_processing(pbr_input, out.color);
    return out;
}
