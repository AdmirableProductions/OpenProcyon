// Not retail: how a sail of the render profile bellies out and folds, on the GPU (game/src/render/sails.rs, our own work under the
// project licence). The engine ships this stage, since it moves the mesh the engine cut (`subdivide`); the mod's `shaders/sail.wesl`
// only draws the cloth. The math repeats `belly`, `furled` and `fanned` in sails.rs, which stay the tested reference: keep them alike.
//
// Per vertex (mesh-local space, rest shape = the mesh's own position and normal) the sail's storage buffer holds four rows after
// a header and a table of its fans:
//   row 0 (header): x fans in the table
//   per fan, 4 rows (`FAN_ROWS`): pivot (xyz) and pleat cap (w, `smooth` only), the fan's plane normal (xyz) and its pleat scale
//   (w, 1 unless `smooth`), where its pivot goes when it is shut (xyz), the line it closes onto (xyz) and its longest rib (w)
//   per vertex, 5 rows: (pin, top, span, rim), (gradient of pin xyz, 1 for a fan point), (gradient of span xyz, fan index), the
//   quaternion that swings the point about its pivot onto the line the fan closes onto (`FanPoint::shut`), the direction the cloth
//   bellies out along (xyz: one billow axis at coincident vertices; here because the depth and shadow passes get no normals)
// The cloth bellies along one direction at coincident vertices (wedges, or the two sides of a two-sided sail,
// do not share the index; shading may still use a normal per side). The fold tilts and turns that one billow
// direction, so a seam does not open.
// The normals follow the bulge and the fold analytically (gradients baked once), so nothing is rebuilt on the CPU.

struct SailGlow {
    color: vec4<f32>,
    params: vec4<f32>,
    sun: vec4<f32>,
    // x: `fan.close_start` (0 = close follows the fold amount). y: phase. z: the profile's `furl` (0 if none).
    // w: the sail's row in `sail_state`
    motion: vec4<f32>,
    pattern: vec4<f32>,
    // x: glow strength, y: line width, z: pleats, w: pleat depth (mesh units)
    fold: vec4<f32>,
    // x: the sail's size (mesh units), y: 1 when the buffer holds fold data
    // z: travelling-ripple amplitude as a share of the size (0 unless the profile sets `motion`)
    // w: radians of that ripple per second of the sail clock (0 unless `motion_speed` is set)
    shape: vec4<f32>,
}

@group(constants::MATERIAL_BIND_GROUP) @binding(100) var<uniform> sail: SailGlow;
@group(constants::MATERIAL_BIND_GROUP) @binding(101) var<storage, read> fold_data: array<vec4<f32>>;
// What moves, a row for every sail (`STATE` in sails.rs): x the ship's smoothed share of full speed, y the sail's clock, z how far
// the cloth bellies (mesh units, already eased out while folding), w how far it is folded (0 open .. `furl`)
@group(constants::MATERIAL_BIND_GROUP) @binding(102) var<storage, read> sail_state: array<vec4<f32>>;

struct Folded {
    position: vec3<f32>,
    normal: vec3<f32>,
}

// `Quat::IDENTITY.slerp(q, a)` for a turn `q` of at most half a turn (w >= 0, as `Quat::from_rotation_arc` gives)
fn turn_part(q: vec4<f32>, a: f32) -> vec4<f32> {
    let half = acos(clamp(q.w, -1.0, 1.0));
    let s = sin(half);
    if s < 1.0e-5 {
        return vec4<f32>(0.0, 0.0, 0.0, 1.0);
    }
    let h = half * a;
    return vec4<f32>(q.xyz / s * sin(h), cos(h));
}

fn rotate(q: vec4<f32>, v: vec3<f32>) -> vec3<f32> {
    let t = 2.0 * cross(q.xyz, v);
    return v + q.w * t + cross(q.xyz, t);
}

// `n` tilted by the gradient `g` of a displacement along it (only the part of `g` across the surface tilts it)
fn tilted(n: vec3<f32>, g: vec3<f32>) -> vec3<f32> {
    return normalize(n - (g - n * dot(n, g)));
}

/// Rows a vertex takes in the buffer.
const ROWS: u32 = 5u;
/// Rows a fan takes in the table after the header.
const FAN_ROWS: u32 = 4u;

// The rest point `p` with its shading normal `rest_normal` (any where the pass draws no normals), vertex `local` of its mesh,
// bellied out and folded as the sail is now.
fn fold(p: vec3<f32>, rest_normal: vec3<f32>, local: u32) -> Folded {
    var out: Folded;
    out.position = p;
    out.normal = rest_normal;
    if sail.shape.y < 0.5 {
        return out;
    }
    let fans = u32(fold_data[0].x);
    let at = 1u + FAN_ROWS * fans + ROWS * local;
    if sail.shape.y > 1.5 {
        return smooth_fold(p, rest_normal, at);
    }
    let n = fold_data[at + 4u].xyz;
    let r0 = fold_data[at];
    let r1 = fold_data[at + 1u];
    let r2 = fold_data[at + 2u];
    let pin = r0.x;
    let top = r0.y;
    let state = sail_state[u32(sail.motion.w)];
    let amp = state.z;
    let a = state.w;

    // sails.rs `belly`: a slow breath plus ripples running across, slacker with little wind
    let size = max(sail.shape.x, 1.0e-3);
    let wind = state.x;
    let phase = sail.motion.y;
    let clock = state.y;
    let k = 6.0 / size;
    let arg = 3.3 * clock - k * (p.y + 0.6 * p.x) + phase;
    let w = 0.3 + 0.7 * wind;
    let belly = (0.65 + 0.25 * sin(1.1 * clock + phase) + 0.12 * sin(arg)) * w;
    let d_belly = w * 0.12 * cos(arg) * -k * vec3<f32>(0.6, 1.0, 0.0);
    // Not retail: one slow wave along the cloth, on top of `belly`. `shape.z` is 0 unless the profile sets `motion`,
    // and then this term is zero, so a profile that does not ask for it is unchanged. The same welded normal, and a
    // sine, so the wave does not open a seam. Edges stay pinned (`pin` is 0 there). It eases out as the sail furls,
    // reaching zero at the profile's `furl` (`motion.z`), since `a` itself never goes past that share.
    let peak = sail.motion.z;
    let open = select(1.0 - a, 1.0 - a / peak, peak > 1e-4);
    let travel = sail.shape.z * size * max(open, 0.0);
    let kr = 6.2831853 / size;
    let rarg = phase + clock * sail.shape.w - kr * (p.y + 0.6 * p.x);
    let rs = sin(rarg);
    let rc = cos(rarg);
    // The ripple only adds on the outward side of the rest plane (`0.5*(1+sin)` is 0..1). A signed sine could
    // overpower the belly and push the cloth inward (a divot on one side of the sail, where the phase is a trough).
    let ripple = 0.5 * (1.0 + rs);
    let along = amp * belly + travel * ripple;
    let billow = n * (pin * along);
    let bent = tilted(rest_normal, along * r1.xyz + pin * (amp * d_belly + 0.5 * travel * rc * (-kr) * vec3<f32>(0.6, 1.0, 0.0)));

    if r1.w > 0.5 {
        // sails.rs `fanned`: the point swings about its fan's pivot onto the closing line, the pivot slides onto the mast and
        // the cloth between the ribs zig-zags out of the fan's plane
        let f = 1u + FAN_ROWS * u32(r2.w);
        let pivot = fold_data[f].xyz;
        let plane = fold_data[f + 1u].xyz;
        let to_mast = fold_data[f + 2u].xyz;
        let span = r0.z;
        let rim = r0.w;
        let d = p - pivot;
        // Not retail: `motion.x` is `fan.close_start`. 0 keeps the close in step with `a`, as before (the same `fan_amount` as sails.rs).
        // The ease ends at `motion.z` (the profile's `furl`), not 1, so a delayed close finishes when the fold does.
        let start = sail.motion.x;
        var fa = a;
        if start > 1e-4 {
            let hi = select(1.0, peak, peak > 1e-4);
            let lo = min(start, hi - 1e-3);
            let t = clamp((a - lo) / max(hi - lo, 1e-3), 0.0, 1.0);
            fa = hi * t * t * (3.0 - 2.0 * t);
        }
        let q = turn_part(fold_data[at + 3u], fa);
        let pleats = sail.fold.z;
        let depth = sail.fold.w;
        // a smooth wave, not a kinked zig-zag: the same sine `fanned` uses, so the cloth and its normal stay continuous
        let tri = sin(span * pleats * 6.2831853);
        out.position = pivot + to_mast * fa + rotate(q, d) + plane * (depth * fa * rim * tri) + billow;
        let d_tri = pleats * 6.2831853 * cos(span * pleats * 6.2831853);
        // rim = |d| / the fan's longest rib, so its gradient is d * rim / |d|^2 (none at the pivot itself, where d is 0)
        let d_rim = d * (rim / max(dot(d, d), 1.0e-8));
        let pleat = depth * fa * (rim * d_tri * r2.xyz + tri * d_rim);
        out.normal = rotate(q, tilted(bent, pleat));
    } else {
        // sails.rs `furled`: rolled up toward the top edge (the yard), the height under it squeezed by the fold
        let b = p + billow;
        out.position = vec3<f32>(b.x, top - (top - b.y) * (1.0 - a), b.z);
        out.normal = normalize(vec3<f32>(bent.x, bent.y / max(1.0 - a, 0.02), bent.z));
    }
    return out;
}

// Not retail: (`smooth` in sails.rs `subdivide_with`) how far a sail is shut and how far it bellies, the same for every point
struct Moved {
    // the fold amount (0 open .. the profile's `furl`) and the fan close amount (`fan_amount` in sails.rs)
    a: f32,
    fa: f32,
    // the belly's size (mesh units, eased out while folding) and the travelling ripple's
    amp: f32,
    travel: f32,
}

fn moved() -> Moved {
    var m: Moved;
    let state = sail_state[u32(sail.motion.w)];
    m.a = state.w;
    m.amp = state.z;
    let peak = sail.motion.z;
    let open = select(1.0 - m.a, 1.0 - m.a / peak, peak > 1e-4);
    m.travel = sail.shape.z * max(sail.shape.x, 1.0e-3) * max(open, 0.0);
    m.fa = m.a;
    let start = sail.motion.x;
    if start > 1e-4 {
        let hi = select(1.0, peak, peak > 1e-4);
        let lo = min(start, hi - 1e-3);
        let t = clamp((m.a - lo) / max(hi - lo, 1e-3), 0.0, 1.0);
        m.fa = hi * t * t * (3.0 - 2.0 * t);
    }
    return m;
}

// The shortest turn from the unit vector `u` onto the unit vector `v` (`Quat::from_rotation_arc`; none when they are opposite)
fn arc(u: vec3<f32>, v: vec3<f32>) -> vec4<f32> {
    let w = 1.0 + dot(u, v);
    if w < 1.0e-6 {
        return vec4<f32>(0.0, 0.0, 0.0, 1.0);
    }
    return normalize(vec4<f32>(cross(u, v), w));
}

// The cloth at the rest point `p` stepped by `delta` across it (0 for the vertex itself; the vertex's pin and fan span are
// carried along their slopes), bellied out and folded: sails.rs `smooth_shape`, which the tests check. The belly is turned
// with the closing fan, so it never sticks out of a folding sail, and the pleats keep to the fan's cap.
fn smooth_shape(p: vec3<f32>, delta: vec3<f32>, at: u32, m: Moved) -> vec3<f32> {
    let q = p + delta;
    let r0 = fold_data[at];
    let r1 = fold_data[at + 1u];
    let r2 = fold_data[at + 2u];
    let n = fold_data[at + 4u].xyz;
    let size = max(sail.shape.x, 1.0e-3);
    let wind = sail_state[u32(sail.motion.w)].x;
    let clock = sail_state[u32(sail.motion.w)].y;
    let phase = sail.motion.y;
    let k = 6.0 / size;
    let belly = (0.65 + 0.25 * sin(1.1 * clock + phase) + 0.12 * sin(3.3 * clock - k * (q.y + 0.6 * q.x) + phase)) * (0.3 + 0.7 * wind);
    let rarg = phase + clock * sail.shape.w - 6.2831853 / size * (q.y + 0.6 * q.x);
    let along = m.amp * belly + m.travel * 0.5 * (1.0 + sin(rarg));
    let lift = n * ((r0.x + dot(r1.xyz, delta)) * along);
    if r1.w > 0.5 {
        let f = 1u + FAN_ROWS * u32(r2.w);
        let pivot = fold_data[f];
        let plane = fold_data[f + 1u];
        let to_mast = fold_data[f + 2u].xyz;
        let onto = fold_data[f + 3u];
        let d = q - pivot.xyz;
        let len = length(d);
        var turn = vec4<f32>(0.0, 0.0, 0.0, 1.0);
        if len > 1.0e-6 {
            turn = turn_part(arc(d / len, onto.xyz), m.fa);
        }
        let span = r0.z + dot(r2.xyz, delta);
        let tri = sin(span * sail.fold.z * 6.2831853);
        var depth = sail.fold.w * plane.w * m.fa;
        if pivot.w > 0.0 {
            depth = min(depth, pivot.w * max(1.0 - m.fa, 0.0));
        }
        let rim = len / max(onto.w, 1.0e-6);
        return pivot.xyz + to_mast * m.fa + rotate(turn, d + lift) + plane.xyz * (depth * rim * tri);
    }
    let b = q + lift;
    let top = r0.y;
    return vec3<f32>(b.x, top - (top - b.y) * (1.0 - m.a), b.z);
}

// Not retail: `fold` for a `smooth` sail. The normal is the folded cloth's own: the shape a small step along two directions
// across the cloth, crossed, so the light follows the belly, the fan close and the pleats as they are drawn (on the side of
// `rest_normal`, so a two-sided sail keeps a normal per side). At a fan's hub, where every rib meets, it is taken a little
// way up the middle rib.
fn smooth_fold(p: vec3<f32>, rest_normal: vec3<f32>, at: u32) -> Folded {
    var out: Folded;
    let m = moved();
    out.position = smooth_shape(p, vec3<f32>(0.0), at, m);
    let e = 1.0e-3 * max(sail.shape.x, 1.0e-3);
    let rn = normalize(rest_normal);
    let t1 = normalize(cross(rn, select(vec3<f32>(0.0, 0.0, 1.0), vec3<f32>(1.0, 0.0, 0.0), abs(rn.z) > 0.9)));
    let t2 = cross(rn, t1);
    var shift = vec3<f32>(0.0);
    let r1 = fold_data[at + 1u];
    if r1.w > 0.5 {
        let f = 1u + FAN_ROWS * u32(fold_data[at + 2u].w);
        let pivot = fold_data[f].xyz;
        let plane = fold_data[f + 1u].xyz;
        let onto = fold_data[f + 3u].xyz;
        let mid = onto - plane * dot(plane, onto);
        if length(p - pivot) < 3.0 * e && dot(mid, mid) > 1.0e-8 {
            shift = 3.0 * e * normalize(mid);
        }
    }
    var base = out.position;
    if dot(shift, shift) > 0.0 {
        base = smooth_shape(p, shift, at, m);
    }
    let c = cross(smooth_shape(p, shift + e * t1, at, m) - base, smooth_shape(p, shift + e * t2, at, m) - base);
    out.normal = select(rn, normalize(c), dot(c, c) > 1.0e-20);
    return out;
}
