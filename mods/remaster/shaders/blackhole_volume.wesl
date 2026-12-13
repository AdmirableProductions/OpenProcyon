// Not retail: a black hole of the render profile drawn as a volume (game/src/render/holes.rs, `volume`; contract: `HoleUniform` there,
// our own work under the project licence). Like the storm clouds (volume.wesl): the box round the hole is drawn on its back faces
// only, and this shader ray-marches the gas inside it with emission and absorption (Beer-Lambert), composited premultiplied over the
// scene, ending at the scene's depth. The gas is a thin accretion disc with real thickness, pinched in the middle and flaring toward
// the rim, so from the side it is a body, not a plate. It does not turn as one texture: it is sampled turned back by how far its
// radius has gone round, faster near the core (Keplerian), in two phases blended so it never winds up, as the storms are. The gas is
// the baked noise looked up along log spirals (two arms, drawn out into fibres), carries thin hot veins, and is hottest at the core:
// dark crimson at the rim, orange, amber, pale cream. In the middle is a solid black ball the size of the visual horizon
// (shape.x; the default horizon is the kill core, so an unset horizon is the earlier ball). The march ends
// on it, so it hides the gas behind it and is seen from every side, with a thin ring of light round its edge.
// Not retail, and off or neutral by default: disc.sharpness (shape.w, 1 = this sheet) tightens the falloff and, above 1,
// marches only the thin slab; disc.detail (params.w, 1 = these strands) raises their frequency; disc.particles (motes,
// count 0 = none) adds specks that spiral clockwise with the gas; volume.opacity (params.z, 0 = this thin sheet) veils
// what sits behind the gas. Setting disc.inner or disc.outer (motes.w = 1) sizes the gas as an annulus; otherwise it
// still fills the pull radius.
import openprocyon::render::frame::frame;
import bevy_pbr::render::{
    forward_io::{VertexOutput, FragmentOutput},
    mesh_view_bindings::view,
};
import bevy_pbr::prepass::utils as prepass_utils;

struct Hole {
    // xyz: centre (world), w: pull radius
    centre: vec4<f32>,
    // x: horizon (lip) radius, y: core radius, z: ring thickness (world units), w: disc.sharpness (1 = the earlier sheet)
    shape: vec4<f32>,
    // x: disc inner radius, y: outer radius, z: spin (turns a second, positive = clockwise from above), w: brightness
    disc: vec4<f32>,
    // rgb: the hot colour
    color: vec4<f32>,
    // x: swallow flash 0..1, y: glow, z: volume.opacity 0..1, w: disc.detail (1 = the earlier strands)
    params: vec4<f32>,
    // x: the box's half height (world units), y: ray steps, z: the gas's half thickness at the rim, w: drop under the ship plane
    funnel: vec4<f32>,
    // rgb: the outer gas
    rim: vec4<f32>,
    // Not retail: x disc.particles.count, y mote radius (world units), z mote brightness, w 1 when disc.inner or disc.outer is set
    motes: vec4<f32>,
}

@group(constants::MATERIAL_BIND_GROUP) @binding(100) var<uniform> hole: Hole;
@group(constants::MATERIAL_BIND_GROUP) @binding(101) var noise_tex: texture_3d<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(102) var noise_samp: sampler;
const CELLS: f32 = 8.0;
const TAU: f32 = 6.2831853;

fn bake(p: vec3<f32>) -> vec4<f32> {
    return textureSampleLevel(noise_tex, noise_samp, p / CELLS, 0.0);
}

// the noise along a log spiral: the angle `a` goes round a circle of `k` cells (no seam), `along` runs along the third axis
fn spiral(a: f32, k: f32, along: f32, at: vec2<f32>) -> vec4<f32> {
    return bake(vec3<f32>(cos(a) * k + at.x, sin(a) * k + at.y, along));
}

// the gas at a point turned back by `turn` about the hole's axis: x density, y the hot veins, z how hot
fn gas(rel: vec3<f32>, rho: f32, half_h: f32, turn: f32, t: f32) -> vec3<f32> {
    let radius = hole.centre.w;
    let core = max(hole.shape.x, 1e-3);
    // 1 is the earlier strand frequency; higher draws finer arms
    let det = max(hole.params.w, 0.25);
    let c = cos(turn);
    let s = sin(turn);
    let r = vec2<f32>(c * rel.x - s * rel.z, s * rel.x + c * rel.z);
    // sample angle. The caller passes a turn that grows with positive spin, so the gas moves clockwise from above
    let theta = atan2(-r.y, r.x);
    let lr = log(max(rho, 1.0) / radius);
    // height in half-thicknesses
    let h = rel.y / half_h;
    let vo = h * 0.9;
    // arms wind the other way from the old sheet so the outer gas trails the clockwise flow. At detail 1 the frequencies match
    let a = spiral(2.0 * (theta + 2.0 * lr), 0.9, lr * 0.7 + 1.3 + vo, vec2<f32>(4.0));
    let wound = theta + 1.9 * lr + (a.g - 0.5) * 1.4;
    let arm = pow(0.5 + 0.5 * cos(2.0 * wound), 1.2 * det);
    let near = 1.0 - smoothstep(1.0 * core, 2.0 * core, rho);
    let arms = mix(0.04 + 0.96 * arm, 1.0, near);
    let f1 = spiral(2.0 * wound, 6.0 * det, lr * 0.5 + t * 0.03 + 2.0 + vo, vec2<f32>(4.0));
    let f2 = spiral(2.0 * (wound + (f1.r - 0.5) * 0.6) * det, 12.0 * det, lr * 0.4 + t * 0.05 + 7.0 + vo * 1.7, vec2<f32>(2.0)).r;
    let f3 = spiral(4.0 * wound * det, 24.0 * det, lr * 0.8 + t * 0.09 + 13.0 + vo * 2.2, vec2<f32>(1.5)).r;
    let strands = smoothstep(0.3, 0.75, 0.6 * f1.r + 0.4 * f2);
    let fine = smoothstep(0.35, 0.7, f3);
    // at detail 1 the fine term drops out and this is the earlier body
    let body = arms * (0.25 + 0.95 * mix(strands, strands * (0.4 + 0.9 * fine), clamp(det - 1.0, 0.0, 1.0))) * (0.55 + 0.9 * a.r);
    let dens = smoothstep(0.32, mix(0.62, 0.5, clamp(det - 1.0, 0.0, 1.0)), body + 0.12 * near);
    let vein = pow(1.0 - smoothstep(0.0, 0.06 / det, abs(f2 - 0.5)), 3.0) * arms;
    return vec3<f32>(dens, vein, strands);
}

@fragment
fn fragment(in: VertexOutput) -> FragmentOutput {
    var out: FragmentOutput;
    out.color = vec4<f32>(0.0);
    let eye = view.world_position;
    let c = hole.centre.xyz;
    let radius = hole.centre.w;
    // the drawn pit. At the default horizon this equals the kill core (shape.y)
    let core = max(hole.shape.x, 1e-3);
    let half_h = hole.funnel.x;
    // sharpness 1 and no annulus: the earlier full-box march. Anything else uses the thin slab and the tighter edge
    let legacy = abs(hole.shape.w - 1.0) < 1e-4 && hole.motes.w < 0.5;
    let flash = hole.params.x;
    let bright = hole.disc.w;
    let dir = normalize(in.world_position.xyz - eye);
    let oc = eye - c;

    // the ray against the box round the hole
    let ext = vec3<f32>(radius, half_h, radius);
    let inv = 1.0 / dir;
    let ta = (-ext - oc) * inv;
    let tb = (ext - oc) * inv;
    let tmin = min(ta, tb);
    let tmax = max(ta, tb);
    let t0 = max(max(max(tmin.x, tmin.y), tmin.z), 0.0);
    var t1 = min(min(tmax.x, tmax.y), tmax.z);

    // the solid ball (the drawn horizon): the ray ends on it
    let rs = core * 0.97;
    let bb = dot(oc, dir);
    let sd = bb * bb - (dot(oc, oc) - rs * rs);
    var ball = false;
    if sd > 0.0 {
        let ts = -bb - sqrt(sd);
        if ts > 0.0 && ts < t1 {
            t1 = ts;
            ball = true;
        }
    }

    // the scene: the march, the ball and the ring end at the nearest hull, sail or island (the depth prepass).
    // scene_t stays huge when the ray hits nothing, so an empty view still draws the hole.
    var scene_t = 1.0e9;
    @if(DEPTH_PREPASS)
    {
        let sdp = prepass_utils::prepass_depth(in.position, 0u);
        if sdp > 0.0 {
            let forward = -view.world_from_view[2].xyz;
            let t_scene = (view.clip_from_view[3][2] / sdp) / max(dot(dir, forward), 0.05);
            // a sharpened disc leaves only the flat water sheet in place, so the sheet cannot cancel the ball.
            // a hull, sail or railing sits above that sheet and hides the hole
            var water = false;
            if !legacy {
                let world = eye + dir * t_scene;
                let rel_s = world - c;
                let water_y = c.y + hole.funnel.w;
                water = length(vec2<f32>(rel_s.x, rel_s.z)) <= max(hole.disc.y, rs) * 1.05 && abs(world.y - water_y) <= 0.35;
            }
            if !water {
                scene_t = t_scene;
                if t_scene < t1 {
                    t1 = t_scene;
                    ball = false;
                }
            }
        }
    }

    // the ring and its glow sit at the ray's closest approach. A nearer surface hides them (t_ring < scene_t).
    let closest = length(oc - dir * bb);
    let t_ring = -bb;
    var ring_light = vec3<f32>(0.0);
    if bb < 0.0 && t_ring < scene_t {
        let w = max(0.02 * rs, 1.5 * fwidth(closest));
        let r = exp(-pow((closest - rs * 1.04) / w, 2.0));
        let halo = exp(-max(closest - rs, 0.0) / (0.25 * rs)) * smoothstep(rs * 0.9, rs * 1.0, closest) * 0.25;
        ring_light = vec3<f32>(1.0, 0.8, 0.5) * (r * (0.9 + 5.0 * flash) + halo) * bright;
    }

    var light = vec3<f32>(0.0);
    var tr = 1.0;
    // a sharpened disc marches only the thin slab, so the steps land in the gas instead of the tall box
    var t_gas0 = t0;
    var t_gas1 = t1;
    if !legacy {
        let slab = max(hole.funnel.z * 1.6, 0.05);
        if abs(dir.y) > 1e-5 {
            let t_lo = (c.y - slab - eye.y) / dir.y;
            let t_hi = (c.y + slab - eye.y) / dir.y;
            t_gas0 = max(t0, min(t_lo, t_hi));
            t_gas1 = min(t1, max(t_lo, t_hi));
        } else if abs(eye.y - c.y) > slab {
            t_gas1 = t_gas0;
        }
    }
    if t_gas1 > t_gas0 {
        let len = t_gas1 - t_gas0;
        let steps = clamp(hole.funnel.y, 8.0, 96.0);
        let dt = len / steps;
        let jitter = fract(52.9829189 * fract(dot(in.position.xy, vec2<f32>(0.06711056, 0.00583715))));
        let t = frame.clock.y;
        // two phases of the turn, blended, so the gas never winds up
        let period = 8.0;
        let pa = fract(t / period);
        let pb = fract(t / period + 0.5);
        let wa = 1.0 - abs(2.0 * pa - 1.0);
        // opacity 0: the earlier thin sheet; 1: a denser veil. At 0 this is 9 / radius
        let opacity = clamp(hole.params.z, 0.0, 1.0);
        let sigma = mix(9.0 / radius, 6.0 / max(hole.funnel.z, 1.0), opacity);
        let sh = max(hole.shape.w, 0.25);
        for (var i = 0; i < 96; i = i + 1) {
            if f32(i) >= steps {
                break;
            }
            let x = eye + dir * (t_gas0 + (f32(i) + jitter) * dt);
            let rel = x - c;
            let rho = length(vec2<f32>(rel.x, rel.z));
            var outer = radius;
            var inner = rs;
            if hole.motes.w > 0.5 {
                inner = max(hole.disc.x, rs);
                outer = max(hole.disc.y, inner + 0.01);
            }
            if rho > outer || rho < rs * 0.9 {
                continue;
            }
            let share = rho / max(outer, 1e-3);
            // thin at the core, flaring toward the rim
            let hh = hole.funnel.z * (0.2 + 0.8 * share);
            let vy = rel.y / hh;
            var vertical: f32;
            var edge: f32;
            if legacy {
                vertical = exp(-2.0 * vy * vy);
                edge = (1.0 - smoothstep(0.35, 0.95, rho / radius)) * smoothstep(rs * 0.9, rs * 1.25, rho);
            } else {
                vertical = exp(-2.0 * sh * vy * vy);
                let fade = 0.08 / sh;
                edge = (1.0 - smoothstep(outer * (1.0 - 0.12 / sh), outer, rho)) * smoothstep(inner, inner + max((outer - inner) * fade, 1.0 / sh), rho);
            }
            if vertical < 0.02 {
                continue;
            }
            // faster near the horizon. Positive spin: clockwise from above (the sample turn grows with the phase)
            let rate = hole.disc.z * TAU * period * pow(max(hole.shape.x / rho, 0.2), 1.5);
            let ga = gas(rel, rho, hh, (pa - 0.5) * rate, t);
            let gb = gas(rel, rho, hh, (pb - 0.5) * rate, t);
            let g = mix(gb, ga, wa);
            let dens = g.x * vertical * edge;
            let absorb = mix(dens, max(dens, 0.75 * edge * vertical), opacity);
            if absorb < 0.01 {
                continue;
            }
            let hot = pow(1.0 - smoothstep(rs, 0.75 * outer, rho), 2.2);
            let eyec = 1.0 - smoothstep(1.05 * hole.shape.x, 1.9 * hole.shape.x, rho);
            let lum = clamp(dens * (0.45 + 0.4 * hot) + 0.4 * eyec * eyec, 0.0, 1.0);
            var col = mix(hole.rim.rgb, vec3<f32>(0.7, 0.14, 0.03), smoothstep(0.05, 0.3, lum));
            col = mix(col, hole.color.rgb, smoothstep(0.25, 0.6, lum));
            col = mix(col, vec3<f32>(1.0, 0.42, 0.08), smoothstep(0.55, 0.9, lum));
            col = mix(col, vec3<f32>(1.0, 0.78, 0.45), eyec * smoothstep(0.5, 1.0, lum));
            // the gas toward the plane burns hotter than its fringes above and below
            let glow = (0.02 + 1.3 * pow(g.x, 1.5) * (0.4 + 0.6 * hot) + 0.6 * eyec) * bright * (0.6 + 0.4 * vertical);
            var emitted = col * glow;
            emitted += vec3<f32>(1.0, 0.6, 0.25) * g.y * vertical * (0.5 + hot) * bright * 0.6;
            emitted *= 1.0 + 2.0 * flash;
            let step_tr = exp(-absorb * sigma * dt);
            light += emitted * tr * (1.0 - step_tr);
            tr *= step_tr;
            if tr < 0.02 {
                break;
            }
        }
    }
    // sparse glowing motes on the same clockwise orbits (disc.particles; count 0 adds nothing)
    let mote_n = i32(clamp(hole.motes.x, 0.0, 64.0));
    let mote_r = max(hole.motes.y, 0.05);
    let mote_b = hole.motes.z * bright;
    var inner_m = rs;
    var outer_m = radius;
    if hole.motes.w > 0.5 {
        inner_m = max(hole.disc.x, rs);
        outer_m = max(hole.disc.y, inner_m + 0.01);
    }
    for (var i = 0; i < 64; i = i + 1) {
        if i >= mote_n {
            break;
        }
        let fi = f32(i) + 0.37;
        let h1 = fract(sin(fi * 12.9898) * 43758.5453);
        let h2 = fract(sin(fi * 78.233) * 23421.631);
        let h3 = fract(sin(fi * 45.164) * 192.231);
        let u = pow(h1, 0.55);
        let rho_m = mix(inner_m, outer_m, u);
        let kepler = pow(max(hole.shape.x / rho_m, 0.2), 1.5);
        // decreasing ang is clockwise from above: a point at +X (ang 0) moves toward -Z
        let ang = h2 * TAU - hole.disc.z * TAU * frame.clock.y * kepler;
        let pos = c + vec3<f32>(cos(ang) * rho_m, (h3 - 0.5) * hole.funnel.z * 0.55, sin(ang) * rho_m);
        let op = pos - eye;
        let t_m = dot(op, dir);
        if t_m < t0 || t_m > t1 {
            continue;
        }
        let closest_m = length(op - dir * t_m);
        let rad = mote_r * mix(1.15, 0.55, u);
        let glow_m = exp(-(closest_m * closest_m) / max(rad * rad, 1e-4));
        if glow_m < 0.03 {
            continue;
        }
        let hot_m = 1.0 - u;
        let col_m = mix(hole.color.rgb, vec3<f32>(1.0, 0.82, 0.5), hot_m * 0.85);
        light += col_m * glow_m * mote_b * (0.55 + 0.9 * hot_m);
    }
    // the ball is opaque black only while nothing nearer has already ended the ray
    let alpha = select(1.0 - tr, 1.0, ball);
    // gas in front of the ring still covers it; a surface in front of the ring has already zeroed ring_light
    let ring = ring_light * select(tr, 1.0, ball);
    out.color = vec4<f32>(light + ring, alpha);
    return out;
}
