//! Not retail: sails of the render profile (part of render/mod.rs's look). glTF materials whose name contains one of
//! `sails.match` get a material of their own: the retail StandardMaterial (made solid with `opaque`) extended by the shader
//! `shaders/sail.wesl`, which the mod ships. The engine feeds it the profile's numbers, the sun, the sail's UV
//! stretch and its ship's speed (see `SailGlowUniform` for the contract); with `billow` the mesh is cut finer and bellies
//! out between its edges, more with speed; with `furl` each sail folds up to its top edge (the yard) while its ship is
//! ordered to All Stop, as the film's solar sails fold away. With `fan` a Navy sail does not fold like a roller blind but
//! like a hand fan: its ribs swing in from both sides and up onto the mast while its hub slides onto the mast, so the shut sail
//! lies against it (side sails close flat), and the cloth between the ribs pleats.
//!
//! The bellying and folding run on the GPU: the engine's vertex stage (`sail_vertex.wesl`, `sail_prepass.wesl` for depth and shadows,
//! both through `sail_fold.wesl`) moves the cut mesh from per-vertex data baked once into a storage buffer of the sail's material
//! (`fold_data`), so the mesh is never rebuilt (on the CPU that cost about 1 to 1.7 ms a ship a frame). `belly`, `furled` and
//! `fanned` here are the reference the shader repeats, and give the sail's bounds.

use bevy::asset::RenderAssetUsages;
use bevy::camera::primitives::Aabb;
use bevy::camera::visibility::NoAutoAabb;
use bevy::gltf::GltfMaterialName;
use bevy::light::NotShadowCaster;
use bevy::math::ops;
use bevy::mesh::{Indices, PrimitiveTopology, VertexAttributeValues};
use bevy::pbr::{ExtendedMaterial, MaterialExtension};
use bevy::prelude::*;
use bevy::render::render_resource::{AsBindGroup, ShaderType};
use bevy::render::storage::ShaderBuffer;
use bevy::shader::ShaderRef;
use serde_json::Value;

use super::surfaces::Restyled;
use super::{Look, names, num, rgb};

/// The sail shader's asset path; the mod ships it.
pub const SHADER: &str = "shaders/sail.wesl";

/// The sails' look: which materials are sails, the glow the shader draws and the cloth's motion.
#[derive(Clone, Debug, PartialEq)]
pub struct Sails {
    /// glTF material names (lower case fragments) that are sails; default `["sail"]`.
    pub matching: Vec<String>,
    /// Sails whose material name contains one of these billow but get glow colour 0 (patched pirate cloth, civilian canvas).
    pub plain: Vec<String>,
    /// Glow colour (linear) times strength; black = no glow. A race in `colors` uses that colour instead.
    pub glow: Vec3,
    /// Glow colour per ship race (the class's `race` string). A race with no entry keeps `glow`. Not hardcoded per hull.
    pub colors: std::collections::HashMap<String, Vec3>,
    /// Not retail: honeycomb cells from one crest of the energy wave to the next. 0 unless the profile sets `wave` next to a `params` array.
    pub wave: f32,
    /// Not retail: how far a crest slides the honeycomb, in cells. 0 unless the profile sets `distort`.
    pub distort: f32,
    /// Not retail: additive glow on the honeycomb edges. 0 unless the profile sets `glow_strength`.
    pub glow_strength: f32,
    /// Not retail: how much each sail's energy strength may differ from `glow_strength`, as a share (0.25 is ±25%). 0 unless the
    /// profile sets `glow_vary`. Stable per sail (from its entity index). Other looks that omit it are unchanged.
    pub glow_vary: f32,
    /// Not retail: width of that edge, in cell units (0 on the edge, 0.5 at the centre). 0 unless the profile sets `line_width`.
    pub line_width: f32,
    /// Not retail: travelling ripple as a share of the sail's size. 0 unless the profile sets `motion`.
    pub motion: f32,
    /// Not retail: how fast that ripple advances, in radians per second of the sail clock. 0 unless the profile sets `motion_speed`.
    pub motion_speed: f32,
    /// How fast the sail's clock runs at full speed.
    pub speed: f32,
    /// Pattern cells across the sail's longer side; the shader gets cells per UV unit, kept regular however the texture is
    /// stretched.
    pub cells: f32,
    /// Four numbers for the shader, whose meaning is the shader's (aliases `line`, `wave`, `steady`, `fill`).
    pub params: Vec4,
    /// Extra glow when the sun shines through the sail from behind.
    pub backlit: f32,
    /// Sunlight passing through the cloth (StandardMaterial diffuse_transmission).
    pub transmission: f32,
    /// How far the cloth bellies out, as a share of the sail's size; 0 = rigid as in classic.
    pub billow: f32,
    /// Solid cloth instead of retail's see-through sails (they then also cast shadows).
    pub opaque: bool,
    /// Share of a sail's height folded away when the sail is fully furled; 0 = never, as in classic.
    pub furl: f32,
    /// Seconds the crew takes to fold or unfold a sail. Not retail: default 1.5 (the previous engine guess).
    pub fold_seconds: f32,
    /// Share of full speed at which furl begins, with `furl_full` the share at which the sail is fully open.
    /// Not retail: neither set, the sail still folds only on the All Stop order, as before.
    pub furl_start: Option<f32>,
    pub furl_full: Option<f32>,
    /// Sails that fold like a hand fan instead of a roller blind.
    pub fan: Option<Fan>,
    /// Not retail: the cut cloth bellies and folds as one smooth sheet (`smooth` in `subdivide_with`): pinned only at its
    /// outline, along one outward axis per sail, with pleats no steeper than `PLEAT_SLOPE` and normals taken from the folded
    /// shape. false (the default) keeps the previous cut, as Remaster has it.
    pub smooth: bool,
}

/// The `fan` part of the `sails` block.
#[derive(Clone, Debug, PartialEq)]
pub struct Fan {
    /// glTF material name fragments (lower case) of the sails that fan; none by default.
    pub matching: Vec<String>,
    /// Ship races (lower case) whose sails all fan (the Navy's sail materials share names with other fleets' canvas).
    pub races: Vec<String>,
    /// Ribs the cloth pleats into.
    pub pleats: f32,
    /// How far the pleats wave out of the sail's plane, a share of the sail's size.
    pub depth: f32,
    /// Not retail: share of the fold at which the fan close begins. 0 (the default) keeps the close in step with the fold
    /// amount, as before. A positive value leaves the cloth a smooth billow until the sail is that far furled, then the hand-fan
    /// close and its pleats run from there to fully gathered. A look that furls with speed can then sail without the mid-fold dip.
    pub close_start: f32,
}

impl Fan {
    fn applies(&self, material: &GltfMaterialName, race: Option<&str>) -> bool {
        let n = material.0.to_lowercase();
        self.matching.iter().any(|m| n.contains(m)) || race.is_some_and(|r| self.races.iter().any(|x| x.eq_ignore_ascii_case(r)))
    }
}

impl Sails {
    pub fn matches(&self, name: &GltfMaterialName) -> bool {
        let n = name.0.to_lowercase();
        self.matching.iter().any(|m| n.contains(m))
    }
    fn is_plain(&self, name: &GltfMaterialName) -> bool {
        let n = name.0.to_lowercase();
        self.plain.iter().any(|m| n.contains(m))
    }

    /// The energy colour for a ship's race: its `colors` entry, or `glow` when the race is missing or unknown.
    fn glow_for(&self, race: Option<&str>) -> Vec3 {
        let Some(race) = race else { return self.glow };
        self.colors.iter().find(|(k, _)| k.eq_ignore_ascii_case(race)).map(|(_, c)| *c).unwrap_or(self.glow)
    }
}

/// The `sails` block. The shader's four numbers are `params`, or one by one `line`, `wave`, `steady` and `fill`.
pub fn parse(s: &Value) -> Option<Sails> {
    let params = match s["params"].as_array() {
        Some(a) => Vec4::from_array(std::array::from_fn(|i| a.get(i).and_then(Value::as_f64).unwrap_or(0.0) as f32)),
        None => Vec4::new(num(&s["line"], 0.06), num(&s["wave"], 12.0), num(&s["steady"], 0.05), num(&s["fill"], 0.25)),
    };
    s.is_object().then(|| Sails {
        matching: names(&s["match"], &["sail"]),
        plain: names(&s["plain"], &[]),
        glow: rgb(&s["glow"]).unwrap_or(Vec3::ZERO),
        colors: s["colors"].as_object().into_iter().flatten().filter_map(|(k, c)| Some((k.clone(), rgb(c)?))).collect(),
        // `wave` beside a `params` array is the honeycomb spacing. Without that array, `wave` is the shader alias
        // (`line` / `wave` / `steady` / `fill`) and the honeycomb stays off, so a profile that did not ask for it is unchanged.
        wave: if s["params"].is_array() { num(&s["wave"], 0.0).clamp(0.0, 64.0) } else { 0.0 },
        distort: if s.get("distort").and_then(Value::as_f64).is_some() { num(&s["distort"], 0.0).clamp(0.0, 2.0) } else { 0.0 },
        glow_strength: num(&s["glow_strength"], 0.0).clamp(0.0, 2.0),
        glow_vary: num(&s["glow_vary"], 0.0).clamp(0.0, 1.0),
        line_width: num(&s["line_width"], 0.0).clamp(0.0, 0.2),
        motion: num(&s["motion"], 0.0).clamp(0.0, 0.15),
        motion_speed: num(&s["motion_speed"], 0.0).clamp(0.0, 12.0),
        speed: num(&s["speed"], 0.6),
        cells: num(&s["cells"], 16.0),
        params,
        backlit: num(&s["backlit"], 1.5),
        transmission: num(&s["transmission"], 0.0),
        billow: num(&s["billow"], 0.0),
        opaque: s["opaque"].as_bool().unwrap_or(false),
        furl: num(&s["furl"], 0.0).clamp(0.0, 1.0),
        fold_seconds: num(&s["fold_seconds"], FOLD_SECONDS).max(0.05),
        furl_start: s.get("furl_start").and_then(Value::as_f64).map(|x| (x as f32).clamp(0.0, 1.0)),
        furl_full: s.get("furl_full").and_then(Value::as_f64).map(|x| (x as f32).clamp(0.0, 1.0)),
        fan: s["fan"].is_object().then(|| Fan {
            matching: names(&s["fan"]["match"], &[]),
            races: names(&s["fan"]["races"], &["navy"]),
            pleats: num(&s["fan"]["pleats"], 6.0).clamp(1.0, 24.0),
            depth: num(&s["fan"]["depth"], 0.02).clamp(0.0, 0.2),
            close_start: num(&s["fan"]["close_start"], 0.0).clamp(0.0, 0.95),
        }),
        smooth: s["smooth"].as_bool().unwrap_or(false),
    })
}

/// The engine's vertex stages of a sail (they move the mesh the engine cut; the mod's shader only draws the cloth).
const VERTEX_SHADER: &str = "embedded://openprocyon/render/sail_vertex.wesl";
const PREPASS_SHADER: &str = "embedded://openprocyon/render/sail_prepass.wesl";

pub fn plugin(app: &mut App, look: &Look) {
    if look.sails.is_some() {
        bevy::shader::load_shader_library!(app, "sail_fold.wesl");
        bevy::asset::embedded_asset!(app, "sail_vertex.wesl");
        bevy::asset::embedded_asset!(app, "sail_prepass.wesl");
        app.add_plugins(MaterialPlugin::<SailMaterial>::default())
            .add_systems(Startup, make_state)
            .add_systems(Update, (sails, sail_motion, sail_energy, super::surfaces::cloaked::<SailMaterial>).chain());
    }
}

/// What moves on a sail, for every sail at once: one row each (x the ship's smoothed share of full speed 0..1, y the sail's
/// clock in seconds, running faster with speed, z how far the cloth bellies in mesh units, eased out while folding, w how far it
/// is folded, 0 open .. `furl`), bound at `@binding(102)` of every sail material; `SailGlowUniform::motion.w` is the sail's row.
/// Written once a frame at a fixed size (so Bevy rewrites it in place), which leaves the sail materials untouched after they are
/// made: a material that changes is prepared again by Bevy, and doing that for every sail every frame cost 4.6 ms on a busy port.
pub const STATE: Handle<ShaderBuffer> = bevy::asset::uuid_handle!("2d9a6c1f-3b58-4e7a-8c21-7f4e0a9b6d35");

/// Rows in `STATE`.
// Rows are handed out round-robin, so sails share a row only once more than this many are alive at once; give a
// despawned sail's row back if a battle ever gets there.
const MAX_SAILS: usize = 1024;

fn make_state(mut buffers: ResMut<Assets<ShaderBuffer>>) {
    let _ = buffers.insert(&STATE, ShaderBuffer::new(vec![Vec4::ZERO; MAX_SAILS], default()));
}

/// What the sail shader gets at `@group(MATERIAL_BIND_GROUP) @binding(100)`, besides the StandardMaterial bindings.
#[derive(Clone, Copy, Default, Debug, ShaderType)]
pub struct SailGlowUniform {
    /// rgb: `glow` (0 for a plain sail)
    pub color: Vec4,
    /// the profile's four `params`
    pub params: Vec4,
    /// w: `backlit` (the sun's direction is the frame data's)
    pub sun: Vec4,
    /// x: Not retail: `fan.close_start` (0 = the fan close follows the fold amount, as before). y: a per-sail phase (radians).
    /// z: the profile's `furl` (0 if none), so a delayed fan close and the travel ripple can finish at the fold's peak.
    /// w: the sail's row in `STATE`, which holds what moves (speed share, clock, bulge, fold)
    pub motion: Vec4,
    /// xy: pattern cells per UV unit along u and v. z: `wave` (cells between energy crests). w: `distort` (cells the honeycomb slides at a crest).
    pub pattern: Vec4,
    /// x: `glow_strength`, y: `line_width`, z: pleats, w: pleat depth (mesh units). A sail shader may ignore it.
    pub fold: Vec4,
    /// x: the sail's size (mesh units), y: 1 when `fold_data` holds the sail's fold data (else the mesh is drawn as it is).
    /// z: `motion` (a share of the size), w: `motion_speed`. Both stay 0 unless the profile sets them.
    pub shape: Vec4,
}

/// The sail extension; see `SailGlowUniform`. A cut sail's mesh (`billow` or `furl` on) also carries `uv_b`, the cloth from where
/// its light gathers: x 0 at a fan's hub .. 1 at its rim, else 0 along the sail's bottom edge .. 1 at its top; y 0..1 across (a
/// fan's span, else the sail's width).
#[derive(Asset, AsBindGroup, TypePath, Clone, Default)]
pub struct SailGlow {
    #[uniform(100)]
    pub u: SailGlowUniform,
    /// The frame data (`frame.rs`) at `@binding(99)`.
    #[storage(99, read_only)]
    pub frame: super::frame::FrameBinding,
    /// The sail's fold data (`fold_data`), read by the vertex stages at `@binding(101)`.
    #[storage(101, read_only)]
    pub fold: Handle<ShaderBuffer>,
    /// Every sail's moving numbers (`STATE`) at `@binding(102)`.
    #[storage(102, read_only)]
    pub state: Handle<ShaderBuffer>,
}

impl MaterialExtension for SailGlow {
    fn fragment_shader() -> ShaderRef {
        SHADER.into()
    }
    fn vertex_shader() -> ShaderRef {
        VERTEX_SHADER.into()
    }
    fn prepass_vertex_shader() -> ShaderRef {
        PREPASS_SHADER.into()
    }
}

pub type SailMaterial = ExtendedMaterial<StandardMaterial, SailGlow>;

/// Not retail: the retail mesh kept when the profile cuts a finer one, so the compare master can put it back.
#[derive(Component)]
pub(super) struct CutMesh {
    pub original: Handle<Mesh>,
    pub fine: Handle<Mesh>,
}

/// One sail mesh (with a material of its own) and the ship whose speed drives its glow and billowing.
#[derive(Component)]
struct Sail {
    ship: Option<Entity>,
    /// Smoothed share of the ship's full speed.
    wind: f32,
    clock: f32,
    /// Its row in `STATE`.
    row: usize,
    /// 0 = set, 1 = furled (eased in `fold`).
    furl: f32,
    /// The cut sail's size, pleats and pleat depth (shares of the size); size 0 = not cut, drawn as it is.
    size: f32,
    pleats: f32,
    depth: f32,
    /// This sail's energy strength (`glow_strength`, varied per sail when the profile sets `glow_vary`).
    glow: f32,
}

impl Sail {
    /// The vertex stage's `fold` numbers now: the bulge eased out as the sail folds and how far it is folded (both go to the
    /// sail's `STATE` row), then the pleats and their depth (the uniform's, set once).
    fn fold(&self, s: &Sails) -> Vec4 {
        let f = self.furl * self.furl * (3.0 - 2.0 * self.furl); // smoothstep
        Vec4::new(s.billow * self.size * (1.0 - f), s.furl * f, self.pleats, self.depth * self.size)
    }
}

/// A sail cut into a finer mesh of its own, with the rest shape it bellies out from and folds up from.
struct Billow {
    rest: Vec<Vec3>,
    normal: Vec<Vec3>,
    /// 0 at the sail's edges (held by yards and lines), 1 in its middle.
    pin: Vec<f32>,
    /// Height (mesh up, +Y) of the top edge of the sail each vertex belongs to; one mesh holds several sails.
    top: Vec<f32>,
    size: f32,
    /// For a fan sail, each vertex's place in its fan (None where the sail is too small to have one); empty otherwise.
    fan: Vec<Option<FanPoint>>,
    pleats: f32,
    depth: f32,
    /// Not retail: cut with `smooth` (pin, billow axis and fan pleats as `subdivide_with` says; the vertex stage takes its
    /// normals from the folded shape).
    smooth: bool,
}

/// One vertex of a fan sail: where it sits about the fan's pivot, in the sail's plane.
#[derive(Clone, Copy, Debug)]
struct FanPoint {
    pivot: Vec3,
    /// The sail's normal (the pleats zig-zag along it).
    n: Vec3,
    /// This point's place across the fan's span (0..1), for the pleats.
    span: f32,
    /// This radius over the sail's longest rib (pleats are deepest at the rim).
    rim: f32,
    /// The point from the pivot at rest.
    rest: Vec3,
    /// The turn that swings it, about the pivot, onto the line the fan closes onto (the mast, or the spar's line).
    shut: Quat,
    /// Where the pivot goes when the fan is shut, from where it is (onto the mast).
    to_mast: Vec3,
    /// The line the fan closes onto, from the pivot (`shut` turns `rest` onto it), and the fan's longest rib.
    target: Vec3,
    radius: f32,
    /// Not retail: (`smooth`) the most the pleats wave out at the rim for each share of the fan still open (mesh units), so
    /// they never get steeper than `PLEAT_SLOPE` as the fan narrows. 0 = no limit, as before.
    cap: f32,
    /// Not retail: (`smooth`) this fan's size over the cut mesh's (`Billow::size`), which scales its pleats. 1 = the whole
    /// mesh's size, as before.
    scale: f32,
}

/// Materials named like retail sail textures ("sail.tga", "square sails orange.tga") become sail materials, one per sail
/// mesh so each follows its own ship's speed.
pub(super) fn sails(
    mut commands: Commands,
    look: Res<Look>,
    new: Query<(Entity, &GltfMaterialName, &MeshMaterial3d<StandardMaterial>, &Mesh3d), (Added<MeshMaterial3d<StandardMaterial>>, Without<Restyled<SailMaterial>>)>,
    parents: Query<&ChildOf>,
    children: Query<&Children>,
    siblings: Query<(&Mesh3d, &GltfMaterialName)>,
    ships: Query<&crate::Ship>,
    lib: Option<Res<crate::combat::Library>>,
    standard: Res<Assets<StandardMaterial>>,
    mut sail_mats: ResMut<Assets<SailMaterial>>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut buffers: ResMut<Assets<ShaderBuffer>>,
    mut next_row: Local<usize>,
) {
    let Some(s) = &look.sails else { return };
    for (e, name, mat, mesh) in &new {
        if !s.matches(name) {
            continue;
        }
        let Some(base) = standard.get(&mat.0) else { continue };
        let span = meshes.get(&mesh.0).and_then(uv_world_scale).unwrap_or(Vec2::ONE);
        let cells = span / span.max_element().max(1e-6) * s.cells;
        let mut base = StandardMaterial { diffuse_transmission: s.transmission, reflectance: 0.25, ..base.clone() };
        base.perceptual_roughness = base.perceptual_roughness.max(0.7);
        if s.opaque {
            base.alpha_mode = AlphaMode::Opaque;
            base.base_color = base.base_color.with_alpha(1.0);
        }
        let phase = (e.index().index() as f32 * 0.618).fract() * std::f32::consts::TAU;
        let glow = glow_strength_for(s, e.index().index());
        let row = *next_row;
        *next_row = (row + 1) % MAX_SAILS;
        let ship = parents.iter_ancestors(e).find(|a| ships.contains(*a));
        let race = ship.and_then(|e| ships.get(e).ok()).and_then(|sh| lib.as_ref().map(|l| l.classes[sh.class].race.as_str()));
        let fan = s.fan.as_ref().filter(|f| f.applies(name, race));
        let handle = sail_mats.add(SailMaterial {
            base,
            extension: SailGlow {
                u: SailGlowUniform {
                    color: if s.is_plain(name) { Vec4::ZERO } else { s.glow_for(race).extend(0.0) },
                    params: s.params,
                    sun: Vec4::new(0.0, 0.0, 0.0, s.backlit),
                    motion: Vec4::new(fan.map_or(0.0, |f| f.close_start), phase, s.furl, row as f32),
                    pattern: cells.extend(s.wave).extend(s.distort),
                    fold: Vec4::new(glow, s.line_width, 0.0, 0.0),
                    shape: Vec4::new(0.0, 0.0, s.motion, s.motion_speed),
                },
                frame: default(),
                fold: buffers.add(ShaderBuffer::new(vec![Vec4::ZERO], RenderAssetUsages::RENDER_WORLD)),
                state: STATE,
            },
        });
        // a ship that starts stopped starts with its sails folded
        let furl = ship.and_then(|e| ships.get(e).ok()).map_or(0.0, |sh| f32::from(u8::from(sh.ordered() == 0.0)));
        let restyled = Restyled { original: mat.0.clone(), styled: handle.clone(), ship };
        let mut entity = super::kit::swap::<StandardMaterial, _>(&mut commands, e, handle.clone());
        entity.try_insert(restyled);
        let mut sail = Sail { ship, wind: 0.0, clock: 0.0, row, furl, size: 0.0, pleats: 0.0, depth: 0.0, glow };
        if !s.opaque {
            entity.try_insert(NotShadowCaster);
        }
        // the mast the fans fold onto: the centre-line geometry of the other parts of this sail's model node
        let mast: Vec<Vec3> = match (fan, parents.get(e)) {
            (Some(_), Ok(parent)) => children
                .get(parent.parent())
                .into_iter()
                .flat_map(|c| c.iter())
                .filter(|&c| c != e)
                .filter_map(|c| siblings.get(c).ok())
                .filter(|(_, n)| !s.matches(n))
                .filter_map(|(m, _)| meshes.get(&m.0))
                .flat_map(|m| match m.attribute(Mesh::ATTRIBUTE_POSITION) {
                    Some(VertexAttributeValues::Float32x3(p)) => p.iter().map(|&q| Vec3::from(q)).filter(|q| q.x.abs() < MAST_HALF_WIDTH).collect(),
                    _ => vec![],
                })
                .collect(),
            _ => vec![],
        };
        if (s.billow > 0.0 || s.furl > 0.0 || s.motion > 0.0)
            && let Some((fine, billow)) = meshes.get(&mesh.0).and_then(|m| subdivide_with(m, fan, &mast, s.smooth))
        {
            // the fold data goes to the GPU once; the bounds hold the sail open, bellied and shut, so culling never cuts it off
            let data = fold_data(&billow, &triangles(&fine, billow.rest.len()));
            let bounds = fold_bounds(&billow, s);
            if let Some(mut m) = sail_mats.get_mut(&handle) {
                m.extension.fold = buffers.add(ShaderBuffer::new(data, RenderAssetUsages::RENDER_WORLD));
                // shape.y: 1 = fold data as before, 2 = `smooth` (sail_fold.wesl's `smooth_fold`)
                m.extension.u.shape = Vec4::new(billow.size, if billow.smooth { 2.0 } else { 1.0 }, s.motion, s.motion_speed);
                m.extension.u.fold = Vec4::new(glow, s.line_width, billow.pleats, billow.depth * billow.size);
            }
            (sail.size, sail.pleats, sail.depth) = (billow.size, billow.pleats, billow.depth);
            // the cut already shares one normal across coincident vertices, so the belly does not split a seam
            let fine = meshes.add(fine);
            entity.try_insert((Mesh3d(fine.clone()), bounds, NoAutoAabb, CutMesh { original: mesh.0.clone(), fine }));
        }
        entity.try_insert(sail);
    }
}

/// Rows a vertex takes in `fold_data` (`ROWS` in sail_fold.wesl).
const FOLD_ROWS: usize = 5;

/// The gradient of a scalar over each vertex's triangles (area-weighted), in mesh units: how fast `f` changes along the surface.
/// Triangles with a vertex `f` has no value for are left out.
fn gradients(pos: &[Vec3], tris: &[[usize; 3]], f: impl Fn(usize) -> Option<f32>) -> Vec<Vec3> {
    let (mut sum, mut weight) = (vec![Vec3::ZERO; pos.len()], vec![0.0f32; pos.len()]);
    for &[a, b, c] in tris {
        let (Some(fa), Some(fb), Some(fc)) = (f(a), f(b), f(c)) else { continue };
        let (e1, e2) = (pos[b] - pos[a], pos[c] - pos[a]);
        let n = e1.cross(e2);
        let n2 = n.length_squared();
        if n2 < 1e-12 {
            continue;
        }
        // in the triangle's plane, grad . e1 = fb - fa and grad . e2 = fc - fa
        let g = ((fb - fa) * e2.cross(n) + (fc - fa) * n.cross(e1)) / n2;
        let area = n2.sqrt();
        for i in [a, b, c] {
            sum[i] += g * area;
            weight[i] += area;
        }
    }
    sum.iter().zip(&weight).map(|(g, w)| if *w > 0.0 { *g / *w } else { Vec3::ZERO }).collect()
}

/// Rows a fan takes in the table at the head of `fold_data` (`FAN_ROWS` in sail_fold.wesl).
const FAN_ROWS: usize = 4;

/// What the vertex stage reads to belly and fold the cut sail (layout in sail_fold.wesl): a header with the number of fans, each
/// fan (`FAN_ROWS`: pivot and pleat cap, plane normal and pleat scale, where its pivot goes when shut, the line it closes onto
/// and its longest rib), then `FOLD_ROWS` rows a vertex. The cut mesh's patches each come from one retail triangle, so a
/// triangle never mixes two fans.
fn fold_data(b: &Billow, tris: &[[usize; 3]]) -> Vec<Vec4> {
    let point = |i: usize| b.fan.get(i).copied().flatten();
    let mut fans: Vec<[Vec4; FAN_ROWS]> = vec![];
    let fan_of: Vec<Option<usize>> = (0..b.rest.len())
        .map(|i| {
            let p = point(i)?;
            let key = [p.pivot.extend(p.cap), p.n.extend(p.scale), p.to_mast.extend(0.0), p.target.extend(p.radius)];
            Some(fans.iter().position(|f| *f == key).unwrap_or_else(|| {
                fans.push(key);
                fans.len() - 1
            }))
        })
        .collect();
    let mut pin = gradients(&b.rest, tris, |i| Some(b.pin[i]));
    let mut span = gradients(&b.rest, tris, |i| point(i).map(|p| p.span));
    if b.smooth {
        // one slope at coincident copies (wedge seams, both sides), so the normals the vertex stage takes from the folded
        // shape agree across a seam
        weld_vectors(&b.rest, &mut pin);
        weld_vectors(&b.rest, &mut span);
    }
    let mut out = Vec::with_capacity(1 + FAN_ROWS * fans.len() + FOLD_ROWS * b.rest.len());
    out.push(Vec4::new(fans.len() as f32, 0.0, 0.0, 0.0));
    for rows in &fans {
        out.extend(rows);
    }
    for i in 0..b.rest.len() {
        let p = point(i);
        out.extend([
            Vec4::new(b.pin[i], b.top[i], p.map_or(0.0, |p| p.span), p.map_or(0.0, |p| p.rim)),
            pin[i].extend(if p.is_some() { 1.0 } else { 0.0 }),
            span[i].extend(fan_of[i].map_or(0.0, |f| f as f32)),
            Vec4::from(p.map_or(Quat::IDENTITY, |p| p.shut)),
            b.normal[i].extend(0.0),
        ]);
    }
    out
}

/// Bounds holding the sail in every shape it takes: at rest, bellied out as far as it goes either way, and shut.
fn fold_bounds(b: &Billow, s: &Sails) -> Aabb {
    let bulge = s.billow * b.size * BELLY_MAX + s.motion * b.size;
    let (mut lo, mut hi) = (Vec3::MAX, Vec3::MIN);
    for i in 0..b.rest.len() {
        let shut = match b.fan.get(i).copied().flatten() {
            Some(p) => fanned(&p, fan_amount(s.furl, s.fan.as_ref().map_or(0.0, |f| f.close_start), s.furl), b.pleats, b.depth * b.size),
            None => furled(b.rest[i], b.top[i], s.furl),
        };
        for q in [b.rest[i] + b.normal[i] * bulge, b.rest[i] - b.normal[i] * bulge, shut] {
            (lo, hi) = (lo.min(q), hi.max(q));
        }
    }
    if b.smooth {
        // the smooth fold turns the belly with the closing fan, so it may stand out any way while it shuts
        (lo, hi) = (lo - Vec3::splat(bulge), hi + Vec3::splat(bulge));
    }
    Aabb::from_min_max(lo, hi)
}

/// The mesh's triangles as vertex index triples.
fn triangles(mesh: &Mesh, vertices: usize) -> Vec<[usize; 3]> {
    match mesh.indices() {
        Some(i) => i.iter().collect::<Vec<_>>().as_chunks::<3>().0.to_vec(),
        None => (0..vertices / 3).map(|t| [3 * t, 3 * t + 1, 3 * t + 2]).collect(),
    }
}

/// World length per UV unit along u and along v over the mesh (area-weighted from each triangle's UV mapping), so the
/// shader's pattern keeps square-ish cells of one size however the sail's texture is stretched.
fn uv_world_scale(mesh: &Mesh) -> Option<Vec2> {
    let Some(VertexAttributeValues::Float32x3(pos)) = mesh.attribute(Mesh::ATTRIBUTE_POSITION) else { return None };
    let Some(VertexAttributeValues::Float32x2(uv)) = mesh.attribute(Mesh::ATTRIBUTE_UV_0) else { return None };
    let (mut sum, mut weight) = (Vec2::ZERO, 0.0);
    for [a, b, c] in triangles(mesh, pos.len()) {
        let (e1, e2) = (Vec3::from(pos[b]) - Vec3::from(pos[a]), Vec3::from(pos[c]) - Vec3::from(pos[a]));
        let (d1, d2) = (Vec2::from(uv[b]) - Vec2::from(uv[a]), Vec2::from(uv[c]) - Vec2::from(uv[a]));
        let det = d1.x * d2.y - d2.x * d1.y;
        let area = e1.cross(e2).length();
        if det.abs() < 1e-8 || area < 1e-8 {
            continue;
        }
        // position derivatives along u and v
        let du = (e1 * d2.y - e2 * d1.y) / det;
        let dv = (e2 * d1.x - e1 * d2.x) / det;
        sum += Vec2::new(du.length(), dv.length()) * area;
        weight += area;
    }
    (weight > 0.0).then(|| sum / weight)
}

/// Vertices that land on the same point (a sail's wedges do, without sharing the index) take one averaged normal for each
/// side. The two faces of a two-sided sail are kept apart: their normals point opposite ways, and averaging them together
/// left a tiny leftover pointing anywhere, which the cloth was then shaded with.
fn smooth_coincident(pos: &[Vec3], nor: &mut [Vec3]) {
    let mut sides: std::collections::HashMap<[i64; 3], Vec<Vec3>> = std::collections::HashMap::new();
    let mut side = vec![0usize; pos.len()];
    for (i, (p, n)) in pos.iter().zip(nor.iter()).enumerate() {
        let acc = sides.entry(coincident_key(*p)).or_default();
        side[i] = acc.iter().position(|a| a.dot(*n) >= 0.0).unwrap_or_else(|| {
            acc.push(Vec3::ZERO);
            acc.len() - 1
        });
        acc[side[i]] += *n;
    }
    for (i, (p, n)) in pos.iter().zip(nor.iter_mut()).enumerate() {
        let s = sides[&coincident_key(*p)][side[i]];
        if s.length_squared() > 1e-8 {
            *n = s.normalize();
        }
    }
}

/// Each vector averaged over the vertices that land on its point (see `coincident_key`).
fn weld_vectors(pos: &[Vec3], v: &mut [Vec3]) {
    let mut acc: std::collections::HashMap<[i64; 3], (Vec3, f32)> = std::collections::HashMap::new();
    for (p, x) in pos.iter().zip(v.iter()) {
        let e = acc.entry(coincident_key(*p)).or_insert((Vec3::ZERO, 0.0));
        *e = (e.0 + *x, e.1 + 1.0);
    }
    for (p, x) in pos.iter().zip(v.iter_mut()) {
        let (sum, n) = acc[&coincident_key(*p)];
        *x = sum / n;
    }
}

/// A millimetre grid: close enough to catch a retail wedge seam, coarse enough that a cut edge stays distinct.
fn coincident_key(p: Vec3) -> [i64; 3] {
    p.to_array().map(|c| (c * 1000.0).round() as i64)
}

/// Vertices that land on the same point also take one position and one pin. Each wedge has its own UV island, so the
/// UV pin at a shared rib can differ from one side to the other; the belly would then push only one side and open a
/// hole. Averaging both, and snapping the rest points together, keeps the cloth a single sheet. Two fans that touch
/// stay two: this only unifies copies of one point, not the fold they follow.
/// The direction the cloth bellies at each vertex. Coincident copies (wedge seams, or the two sides of a
/// two-sided sail) are aligned to one hemisphere and averaged, so opposite shading normals cannot send
/// the belly both ways and open a hole. The mesh's own drawn normals are left alone.
fn billow_normals(pos: &[Vec3], nor: &[Vec3]) -> Vec<Vec3> {
    let mut refer: std::collections::HashMap<[i64; 3], Vec3> = std::collections::HashMap::new();
    let score = |n: Vec3| (n.z, n.y, n.x);
    for (p, n) in pos.iter().zip(nor) {
        let k = coincident_key(*p);
        let r = refer.entry(k).or_insert(*n);
        if score(*n) > score(*r) {
            *r = *n;
        }
    }
    let mut acc: std::collections::HashMap<[i64; 3], Vec3> = std::collections::HashMap::new();
    for (p, n) in pos.iter().zip(nor) {
        let k = coincident_key(*p);
        let r = refer[&k];
        *acc.entry(k).or_default() += if n.dot(r) < 0.0 { -*n } else { *n };
    }
    pos.iter()
        .map(|p| {
            let k = coincident_key(*p);
            let s = acc[&k];
            if s.length_squared() > 1e-8 { s.normalize() } else { refer[&k].normalize_or_zero() }
        })
        .collect()
}

fn weld_coincident(pos: &mut [Vec3], pin: &mut [f32]) {
    let mut acc: std::collections::HashMap<[i64; 3], (Vec3, f32, u32)> = std::collections::HashMap::new();
    for (p, s) in pos.iter().zip(pin.iter()) {
        let e = acc.entry(coincident_key(*p)).or_insert((Vec3::ZERO, 0.0, 0));
        *e = (e.0 + *p, e.1 + *s, e.2 + 1);
    }
    for (p, s) in pos.iter_mut().zip(pin.iter_mut()) {
        let (sum_p, sum_s, n) = acc[&coincident_key(*p)];
        let n = n as f32;
        *p = sum_p / n;
        *s = sum_s / n;
    }
}

/// The sail mesh cut so no triangle edge is longer than about a 14th of the sail, keeping position, normal and UV.
#[cfg(test)]
fn subdivide(mesh: &Mesh, fan: Option<&Fan>, mast: &[Vec3]) -> Option<(Mesh, Billow)> {
    subdivide_with(mesh, fan, mast, false)
}

/// Not retail: steepest slope (rise over run across the cloth) the pleats of a closing `smooth` fan reach. Engine choice.
const PLEAT_SLOPE: f32 = 0.35;

/// `subdivide`. With `smooth` (Not retail:) the cloth is shaped as one sheet instead: its pin comes from where a point lies in
/// its sail, not from the texture (each wedge of a retail fan has a UV island of its own, so the UV pin held every rib still
/// and bellied each wedge into a dome of its own), each sail bellies along one outward axis (away from its mast when it has
/// one; the coincident-vertex axis could flip from one point to the next and spike the cloth), a fan's belly and pleats scale
/// with that sail rather than the whole mesh (which can hold every sail of a mast), and a fan's pleats never get steeper than
/// `PLEAT_SLOPE` as it narrows.
fn subdivide_with(mesh: &Mesh, fan: Option<&Fan>, mast: &[Vec3], smooth: bool) -> Option<(Mesh, Billow)> {
    let Some(VertexAttributeValues::Float32x3(pos)) = mesh.attribute(Mesh::ATTRIBUTE_POSITION) else { return None };
    let Some(VertexAttributeValues::Float32x3(nor)) = mesh.attribute(Mesh::ATTRIBUTE_NORMAL) else { return None };
    let Some(VertexAttributeValues::Float32x2(uv)) = mesh.attribute(Mesh::ATTRIBUTE_UV_0) else { return None };
    let tris = triangles(mesh, pos.len());
    let used: Vec<usize> = tris.iter().flatten().copied().collect();
    if used.is_empty() {
        return None;
    }
    let p = |i: usize| Vec3::from(pos[i]);
    let (lo, hi) = used.iter().fold((Vec3::MAX, Vec3::MIN), |(lo, hi), &i| (lo.min(p(i)), hi.max(p(i))));
    let size = (hi - lo).length().max(1e-3);
    let (ulo, uhi) = used.iter().fold((Vec2::MAX, Vec2::MIN), |(lo, hi), &i| (lo.min(Vec2::from(uv[i])), hi.max(Vec2::from(uv[i]))));
    let uspan = (uhi - ulo).max(Vec2::splat(1e-3));
    let sail = sail_of(pos, &tris);
    let mut top = vec![f32::MIN; pos.len()];
    for &i in &used {
        top[sail[i]] = top[sail[i]].max(p(i).y);
    }
    let (mut out_p, mut out_n, mut out_uv, mut pin, mut idx, mut out_top, mut out_sail) = (vec![], vec![], vec![], vec![], vec![], vec![], vec![]);
    for &[a, b, c] in &tris {
        let edge = p(a).distance(p(b)).max(p(b).distance(p(c))).max(p(c).distance(p(a)));
        let n = ((edge / (size / 14.0)).ceil() as usize).clamp(1, 12);
        let first = out_p.len() as u32;
        // row i from corner a toward b, column j toward c
        let at = |i: usize, j: usize| first + (i * (2 * n + 3 - i) / 2 + j) as u32;
        for i in 0..=n {
            for j in 0..=n - i {
                let (wb, wc) = (i as f32 / n as f32, j as f32 / n as f32);
                let wa = 1.0 - wb - wc;
                out_p.push(p(a) * wa + p(b) * wb + p(c) * wc);
                out_n.push((Vec3::from(nor[a]) * wa + Vec3::from(nor[b]) * wb + Vec3::from(nor[c]) * wc).normalize_or_zero());
                let t = Vec2::from(uv[a]) * wa + Vec2::from(uv[b]) * wb + Vec2::from(uv[c]) * wc;
                out_uv.push(t.to_array());
                let s = (t - ulo) / uspan;
                pin.push((16.0 * s.x * (1.0 - s.x) * s.y * (1.0 - s.y)).clamp(0.0, 1.0).sqrt());
                out_top.push(top[sail[a]]);
                out_sail.push(a);
            }
        }
        for i in 0..n {
            for j in 0..n - i {
                idx.extend([at(i, j), at(i + 1, j), at(i, j + 1)]);
                if j + 1 < n - i {
                    idx.extend([at(i + 1, j), at(i + 1, j + 1), at(i, j + 1)]);
                }
            }
        }
    }
    let mut fine = Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::default());
    // Wedges of a retail sail meet at coincident vertices they do not share. One normal, one position and one pin
    // there, so the belly (which moves along the normal, scaled by pin from each wedge's UV) and the fan close stay
    // continuous and the seam does not open into a hole.
    smooth_coincident(&out_p, &mut out_n);
    weld_coincident(&mut out_p, &mut pin);
    // Shading keeps per-side normals (a two-sided sail has opposite faces). The belly follows one
    // shared axis, or those faces would move apart and open a hole.
    let mut billow_n = billow_normals(&out_p, &out_n);
    fine.insert_attribute(Mesh::ATTRIBUTE_POSITION, out_p.iter().map(|v| v.to_array()).collect::<Vec<_>>());
    fine.insert_attribute(Mesh::ATTRIBUTE_NORMAL, out_n.iter().map(|v| v.to_array()).collect::<Vec<_>>());
    fine.insert_attribute(Mesh::ATTRIBUTE_UV_0, out_uv);
    fine.insert_indices(Indices::U32(idx));
    let pleats_of = fan.map_or(1.0, |f| f.pleats);
    let mut fans = fan.map(|_| {
        let groups = fan_groups(pos, &tris);
        let mut sails: std::collections::HashMap<usize, Option<FanSail>> = std::collections::HashMap::new();
        for &i in &used {
            if let Some((root, hub)) = groups[i] {
                sails.entry(root).or_insert_with(|| {
                    let verts: Vec<(Vec3, Vec3)> = used.iter().filter(|&&j| groups[j].is_some_and(|g| g.0 == root)).map(|&j| (p(j), Vec3::from(nor[j]))).collect();
                    FanSail::new_with(&verts, hub, smooth)
                });
            }
        }
        fold_lines(&mut sails.values_mut().flatten().collect::<Vec<_>>(), mast);
        out_p
            .iter()
            .zip(&out_sail)
            .map(|(&q, &src)| {
                let f = groups[src].and_then(|(root, _)| sails[&root].as_ref())?;
                let mut pt = f.point(q);
                if smooth {
                    pt.cap = PLEAT_SLOPE * f.rim * (f.max - f.min) / (std::f32::consts::TAU * pleats_of.max(1.0));
                }
                Some(pt)
            })
            .collect::<Vec<_>>()
    });
    if smooth {
        let piece: Vec<usize> = out_sail.iter().map(|&a| sail[a]).collect();
        let mut points = fans.take().unwrap_or_else(|| vec![None; out_p.len()]);
        (pin, billow_n) = smooth_cloth(&out_p, &out_n, &piece, &mut points, size);
        fans = fan.map(|_| points);
    }
    // the sail shader's map of the cloth (`uv_b`): x 0 at a fan's hub .. 1 at its rim, y across its span; on other cloth x 0 at
    // its sail's bottom edge .. 1 at its top, y across it (along whichever level axis it is wider)
    let mut bounds: std::collections::HashMap<usize, (Vec3, Vec3)> = std::collections::HashMap::new();
    for &i in &used {
        let e = bounds.entry(sail[i]).or_insert((Vec3::MAX, Vec3::MIN));
        *e = (e.0.min(p(i)), e.1.max(p(i)));
    }
    let place: Vec<[f32; 2]> = (0..out_p.len())
        .map(|i| match fans.as_ref().and_then(|f| f[i]) {
            Some(f) => [f.rim, f.span],
            None => {
                let (lo, hi) = bounds[&sail[out_sail[i]]];
                let ext = (hi - lo).max(Vec3::splat(1e-4));
                let r = (out_p[i] - lo) / ext;
                [r.y, if ext.x >= ext.z { r.x } else { r.z }]
            }
        })
        .collect();
    fine.insert_attribute(Mesh::ATTRIBUTE_UV_1, place);
    let (pleats, depth) = fan.map_or((0.0, 0.0), |f| (f.pleats, f.depth));
    Some((fine, Billow { rest: out_p, normal: billow_n, pin, top: out_top, size, fan: fans.unwrap_or_default(), pleats, depth, smooth }))
}

/// The plane a sail's points lie in: the direction they spread least along (the smallest axis of their covariance, by inverse
/// iteration), or None for fewer than three points or a single point.
fn plane_normal(points: &[Vec3]) -> Option<Vec3> {
    if points.len() < 3 {
        return None;
    }
    let c = points.iter().copied().sum::<Vec3>() / points.len() as f32;
    let mut m = Mat3::ZERO;
    for q in points {
        let d = *q - c;
        m += Mat3::from_cols(d * d.x, d * d.y, d * d.z);
    }
    let trace = m.x_axis.x + m.y_axis.y + m.z_axis.z;
    if trace <= 1e-12 {
        return None;
    }
    let inv = (m + Mat3::from_diagonal(Vec3::splat(1e-6 * trace))).inverse();
    let mut v = Vec3::new(0.31, 0.53, 0.79).normalize();
    for _ in 0..32 {
        v = (inv * v).try_normalize()?;
    }
    Some(v)
}

/// Not retail: (`smooth`) each cut vertex's pin (0 on its sail's outline, rising smoothly to 1 in its middle, times the sail's
/// size over the mesh's) and the one outward axis its sail bellies along, from positions only, so coincident copies (wedge
/// seams, the two sides of a two-sided sail) always agree. Each fan is a sail of its own here (fans can touch, and then share a
/// `piece`): a fan point's pin follows its place in the fan (0 at the hub, the rim and the straight edge) and its pleats take
/// the fan's size share (`FanPoint::scale`). `piece` is each vertex's sail (`sail_of`), `drawn` its shading normal, `size` the
/// mesh's (`Billow::size`).
fn smooth_cloth(pos: &[Vec3], drawn: &[Vec3], piece: &[usize], fans: &mut [Option<FanPoint>], size: f32) -> (Vec<f32>, Vec<Vec3>) {
    use std::collections::{HashMap, HashSet};
    use std::f32::consts::PI;
    struct Sheet {
        points: Vec<Vec3>,
        seen: HashSet<[i64; 3]>,
        drawn: Vec3,
        count: f32,
        /// A point on the mast its fan slides onto, if it has one.
        mast: Option<Vec3>,
    }
    // a sheet is a fan (by its pivot), or the cloth of a piece that is not in a fan
    let sheet: Vec<(usize, Option<[u32; 3]>)> = (0..pos.len()).map(|i| (piece[i], fans[i].map(|f| f.pivot.to_array().map(f32::to_bits)))).collect();
    let mut sheets: HashMap<(usize, Option<[u32; 3]>), Sheet> = HashMap::new();
    for (i, q) in pos.iter().enumerate() {
        let s = sheets.entry(sheet[i]).or_insert_with(|| Sheet { points: vec![], seen: HashSet::new(), drawn: Vec3::ZERO, count: 0.0, mast: None });
        if s.seen.insert(coincident_key(*q)) {
            s.points.push(*q);
        }
        (s.drawn, s.count) = (s.drawn + drawn[i], s.count + 1.0);
        if let Some(f) = fans[i].filter(|f| f.to_mast != Vec3::ZERO) {
            s.mast.get_or_insert(f.pivot + f.to_mast);
        }
    }
    // each sail's plane, its in-plane box (for cloth that is not a fan) and its share of the mesh's size
    struct Frame {
        axis: Vec3,
        e1: Vec3,
        e2: Vec3,
        lo: Vec2,
        hi: Vec2,
        share: f32,
        decided: bool,
    }
    let mut frames: HashMap<(usize, Option<[u32; 3]>), Frame> = HashMap::new();
    for (&k, s) in &sheets {
        let (lo, hi) = s.points.iter().fold((Vec3::MAX, Vec3::MIN), |(lo, hi), q| (lo.min(*q), hi.max(*q)));
        let extent = (hi - lo).length();
        let centre = s.points.iter().copied().sum::<Vec3>() / s.points.len().max(1) as f32;
        let mut axis = plane_normal(&s.points).or_else(|| s.drawn.try_normalize()).unwrap_or(Vec3::Z);
        // outward: away from the mast, when the sail hangs off one by more than a sliver
        let away = s.mast.map(|m| centre - m).filter(|a| a.dot(axis).abs() > 0.02 * extent);
        if let Some(a) = away
            && a.dot(axis) < 0.0
        {
            axis = -axis;
        }
        let up = Vec3::Y - axis * axis.y;
        let e1 = if up.length_squared() > 0.05 { up.normalize() } else { (Vec3::X - axis * axis.x).normalize_or(Vec3::X) };
        let e2 = axis.cross(e1);
        let flat = |q: &Vec3| Vec2::new(q.dot(e1), q.dot(e2));
        let (blo, bhi) = s.points.iter().fold((Vec2::MAX, Vec2::MIN), |(lo, hi), q| (lo.min(flat(q)), hi.max(flat(q))));
        frames.insert(k, Frame { axis, e1, e2, lo: blo, hi: bhi, share: (extent / size.max(1e-6)).min(1.0), decided: away.is_some() });
    }
    // sails with no mast to go by belly the way the ones that have one do, else the way their faces mostly look, else +z
    let reference = frames.values().filter(|f| f.decided).map(|f| f.axis).sum::<Vec3>().normalize_or_zero();
    let mut keys: Vec<(usize, Option<[u32; 3]>)> = frames.keys().copied().collect();
    keys.sort_unstable();
    for k in keys {
        let s = &sheets[&k];
        let f = frames.get_mut(&k).expect("a frame per sheet");
        if f.decided {
            continue;
        }
        let a = f.axis;
        let by_faces = s.drawn.dot(a);
        let flip = if reference.dot(a).abs() > 0.1 {
            reference.dot(a) < 0.0
        } else if by_faces.abs() > 0.25 * s.count {
            by_faces < 0.0
        } else {
            (a.z, a.y, a.x) < (0.0, 0.0, 0.0)
        };
        if flip {
            f.axis = -a;
            f.e2 = -f.e2;
            (f.lo.y, f.hi.y) = (-f.hi.y, -f.lo.y);
        }
    }
    let mut pin = vec![0.0; pos.len()];
    let mut axis = vec![Vec3::Z; pos.len()];
    for (i, q) in pos.iter().enumerate() {
        let f = &frames[&sheet[i]];
        let (shape, dir) = match &mut fans[i] {
            Some(p) => {
                p.scale = f.share;
                (ops::sin(PI * p.span) * ops::sin(PI * p.rim.min(1.0)), if p.n.dot(f.axis) < 0.0 { -p.n } else { p.n })
            }
            None => {
                let t = (Vec2::new(q.dot(f.e1), q.dot(f.e2)) - f.lo) / (f.hi - f.lo).max(Vec2::splat(1e-6));
                (ops::sin(PI * t.x.clamp(0.0, 1.0)) * ops::sin(PI * t.y.clamp(0.0, 1.0)), f.axis)
            }
        };
        pin[i] = shape.max(0.0) * f.share;
        axis[i] = dir;
    }
    (pin, axis)
}

/// The fan a sail makes: its pivot (where the ribs meet), plane and span.
struct FanSail {
    pivot: Vec3,
    e1: Vec3,
    e2: Vec3,
    n: Vec3,
    min: f32,
    max: f32,
    closed: f32,
    rim: f32,
    /// The line the fan closes onto, from the pivot: the mast for a main sail (`fold_lines`).
    target: Vec3,
    /// How far the hub moves as the fan shuts: a main sail's hub hangs aft of its mast on the yard, and a folded fan lies
    /// against the mast.
    to_mast: Vec3,
}

/// Half the width (mesh units across the ship) of the centre-line strip the mast is looked for in.
const MAST_HALF_WIDTH: f32 = 0.35;

/// Triangles that meet at one point for it to be the hub of a fan (the ribs' meeting point).
const HUB_MIN: usize = 8;

/// Fewest distinct vertices of a fan sail (the retail Navy fans have 89 to 119; the jib pieces 13 to 26).
const MIN_FAN_VERTS: usize = 40;

/// The fans of a sail mesh: for each vertex, the fan it belongs to (a representative vertex) and the fan's hub, or None for cloth
/// that is not a fan. The retail fans are cut into wedges that share only their hub position, so wedges are joined through it
/// (and through shared vertices); other coincident vertices do not join, so two fans that touch stay two.
fn fan_groups(pos: &[[f32; 3]], tris: &[[usize; 3]]) -> Vec<Option<(usize, Vec3)>> {
    let key = |i: usize| pos[i].map(|c| (c * 1000.0).round() as i64);
    let mut valence: std::collections::HashMap<[i64; 3], usize> = std::collections::HashMap::new();
    for t in tris {
        for &i in t {
            *valence.entry(key(i)).or_default() += 1;
        }
    }
    let mut parent: Vec<usize> = (0..pos.len()).collect();
    let mut first_at_hub: std::collections::HashMap<[i64; 3], usize> = std::collections::HashMap::new();
    for t in tris {
        join(&mut parent, t[0], t[1]);
        join(&mut parent, t[1], t[2]);
        for &i in t {
            if valence[&key(i)] >= HUB_MIN {
                let first = *first_at_hub.entry(key(i)).or_insert(i);
                join(&mut parent, i, first);
            }
        }
    }
    // each group's hub: the most-met position in it
    let mut best: std::collections::HashMap<usize, (usize, usize)> = std::collections::HashMap::new();
    for t in tris {
        for &i in t {
            let v = valence[&key(i)];
            if v >= HUB_MIN {
                let r = root(&mut parent, i);
                let e = best.entry(r).or_insert((i, v));
                if v > e.1 {
                    *e = (i, v);
                }
            }
        }
    }
    let mut out = vec![None; pos.len()];
    for t in tris {
        for &i in t {
            let r = root(&mut parent, i);
            out[i] = best.get(&r).map(|&(h, _)| (r, Vec3::from(pos[h])));
        }
    }
    out
}

impl FanSail {
    /// The fan's vertices (position, normal) and its hub -> the fan, or None for a sail with no area or length to fold. A Navy
    /// fan sail is a half disc: its straight edge (the yard under the main sail, the spar beside a side sail) is the diameter,
    /// the two vertices farthest apart, and the ribs meet at the hub in its middle. The fan closes from both sides onto its
    /// middle rib: the main sail folds up against the mast, the side sails close to a horizontal line.
    #[cfg(test)]
    fn new(verts: &[(Vec3, Vec3)], hub: Vec3) -> Option<FanSail> {
        Self::new_with(verts, hub, false)
    }

    /// `new`. With `smooth` (Not retail:), a two-sided fan, whose faces' normals cancel when summed, takes the plane its points
    /// lie in instead of whatever the sum leaves (or no fan at all when they cancel exactly).
    fn new_with(verts: &[(Vec3, Vec3)], hub: Vec3, smooth: bool) -> Option<FanSail> {
        // a fan has many wedges; a handful of triangles about a point is a jib or a scrap: it keeps the roller fold
        if verts.len() < MIN_FAN_VERTS {
            return None;
        }
        let sum = verts.iter().map(|v| v.1).sum::<Vec3>();
        let mass = verts.iter().map(|v| v.1.length()).sum::<f32>();
        let n = if smooth && sum.length() <= 0.25 * mass {
            let points: Vec<Vec3> = verts.iter().map(|v| v.0).collect();
            plane_normal(&points).unwrap_or(Vec3::ZERO)
        } else {
            sum.normalize_or_zero()
        };
        if n == Vec3::ZERO {
            return None;
        }
        let centre = verts.iter().map(|v| v.0).sum::<Vec3>() / verts.len() as f32;
        let flat = |q: Vec3| q - n * (q - centre).dot(n);
        let (mut a, mut b, mut far) = (centre, centre, 0.0);
        // the straight edge: the two vertices farthest apart in the sail's plane
        for (i, (p, _)) in verts.iter().enumerate() {
            for (q, _) in &verts[i + 1..] {
                let d = flat(*p).distance_squared(flat(*q));
                if d > far {
                    (a, b, far) = (*p, *q, d);
                }
            }
        }
        let pivot = hub;
        // the middle rib points from the pivot into the sail, square to the straight edge
        let edge = flat(b) - flat(a);
        let into = flat(centre) - flat(pivot);
        let e1 = (into - edge * into.dot(edge) / edge.length_squared().max(1e-8)).try_normalize()?;
        let e2 = n.cross(e1);
        let angle = |q: Vec3| ops::atan2((q - pivot).dot(e2), (q - pivot).dot(e1));
        let (min, max) = verts.iter().filter(|(q, _)| (*q - pivot).length() > 1e-4).fold((f32::MAX, f32::MIN), |(lo, hi), (q, _)| (lo.min(angle(*q)), hi.max(angle(*q))));
        // a real fan is about a half disc about its hub; wider is cloth of another shape (jibs, pennants): it keeps the roller fold
        if max - min < 1e-3 || max - min > 190f32.to_radians() {
            return None;
        }
        let closed = 0.5 * (min + max);
        let rim = verts.iter().map(|(q, _)| (*q - pivot).length()).fold(1e-4, f32::max);
        let target = e1 * ops::cos(closed) + e2 * ops::sin(closed);
        Some(FanSail { pivot, e1, e2, n, min, max, closed, rim, target, to_mast: Vec3::ZERO })
    }

    /// The middle rib's direction from the pivot.
    fn middle(&self) -> Vec3 {
        self.e1 * ops::cos(self.closed) + self.e2 * ops::sin(self.closed)
    }

    fn point(&self, q: Vec3) -> FanPoint {
        let d = q - self.pivot;
        let radius = d.length();
        let angle = if radius > 1e-4 { ops::atan2(d.dot(self.e2), d.dot(self.e1)) } else { self.closed };
        let shut = d.try_normalize().map_or(Quat::IDENTITY, |dir| Quat::from_rotation_arc(dir, self.target));
        FanPoint {
            pivot: self.pivot,
            n: self.n,
            span: ((angle - self.min) / (self.max - self.min)).clamp(0.0, 1.0),
            rim: radius / self.rim,
            rest: d,
            shut,
            to_mast: self.to_mast,
            target: self.target,
            radius: self.rim,
            cap: 0.0,
            scale: 1.0,
        }
    }
}

/// Not retail: this sail's energy strength. `glow_vary` 0 (the default) is `glow_strength` on every sail, as before. A positive
/// vary shifts each sail by up to that share, from a stable hash of its entity index.
fn glow_strength_for(s: &Sails, index: u32) -> f32 {
    let signed = (index as f32 * 0.754_877_7).fract() * 2.0 - 1.0;
    (s.glow_strength * (1.0 + s.glow_vary * signed)).max(0.0)
}

/// Not retail: the fan close amount for a fold `amount` (0 open .. the profile's `furl`). `start` 0 keeps the close in step
/// with the fold, as before. A positive start leaves the cloth un-folded as a fan until then, then eases the close so it
/// finishes at `peak` (the profile's `furl`, or 1 when `peak` is 0). The fold amount itself never goes past `furl`, so ending
/// the ease at 1 left a delayed close short of shut and put a dip in the gathered fan.
fn fan_amount(amount: f32, start: f32, peak: f32) -> f32 {
    if start <= 1e-4 {
        amount
    } else {
        let hi = if peak > 1e-4 { peak } else { 1.0 };
        let lo = start.min(hi - 1e-3);
        let t = ((amount - lo) / (hi - lo).max(1e-3)).clamp(0.0, 1.0);
        hi * t * t * (3.0 - 2.0 * t)
    }
}

/// A fan sail point folded `amount` (0 open, 1 shut) about its pivot: the angle closes onto the edge, the radius stays, and
/// the cloth between the ribs waves smoothly out of the plane (`pleats` ribs, `depth` units at the rim) as it closes.
fn fanned(p: &FanPoint, amount: f32, pleats: f32, depth: f32) -> Vec3 {
    let tri = ops::sin(p.span * pleats * std::f32::consts::TAU);
    p.pivot + p.to_mast * amount + Quat::IDENTITY.slerp(p.shut, amount) * p.rest + p.n * (pleat_depth(p, amount, depth) * p.rim * tri)
}

/// How far the pleats wave out at the rim (mesh units) with the fan `amount` shut: `depth` (the profile's, in mesh units)
/// times the fan's size share (1 unless `smooth`), and with `smooth` never more than the narrowing fan keeps under
/// `PLEAT_SLOPE` (`FanPoint::cap`).
fn pleat_depth(p: &FanPoint, amount: f32, depth: f32) -> f32 {
    let d = depth * p.scale * amount;
    if p.cap > 0.0 { d.min(p.cap * (1.0 - amount).max(0.0)) } else { d }
}

/// Where the fans of one sail mesh close to. A main sail (middle rib pointing up) folds inward and upward onto its mast and
/// its hub slides onto it, so the shut fan lies against the mast; a fan hanging under the hull folds down along the same line,
/// and a side sail closes flat: its middle rib laid level. The mast is the straight line fitted (depth against height) through
/// `mast`, the centre-line points of the model's other parts beside the sail, over the main fans' heights; without enough of
/// them it is the line through the lowest and highest hub (straight up for one), and the hubs stay where they are.
fn fold_lines(fans: &mut [&mut FanSail], mast: &[Vec3]) {
    let mains: Vec<(Vec3, f32)> = fans.iter().filter(|f| f.middle().y > 0.5).map(|f| (f.pivot, f.rim)).collect();
    let line = mast_line(&mains, mast);
    let mut hubs: Vec<Vec3> = mains.iter().map(|m| m.0).collect();
    hubs.sort_by(|a, b| a.y.total_cmp(&b.y));
    let up = match (line, hubs.first(), hubs.last()) {
        (Some((_, dir)), ..) => dir,
        (None, Some(lo), Some(hi)) if hi.y - lo.y > 1e-2 => (*hi - *lo).normalize(),
        _ => Vec3::Y,
    };
    for f in fans.iter_mut() {
        let m = f.middle();
        (f.target, f.to_mast) = if m.y > 0.5 {
            // onto the mast at the hub's height; a hub far off any mast (a sail on a boom) stays put
            let on = line.map(|(at, dir)| at + dir * ((f.pivot.y - at.y) / dir.y) - f.pivot).filter(|d| d.length() < f.rim);
            (up, on.unwrap_or(Vec3::ZERO))
        } else if m.y < -0.5 {
            (-up, Vec3::ZERO)
        } else {
            (Vec3::new(m.x, 0.0, m.z).try_normalize().unwrap_or(m), Vec3::ZERO)
        };
    }
}

/// The mast through the main fans (hub, rim): a point on it and its upward direction, or None when no mast stands beside them. A
/// mast is a long, nearly upright spar of centre-line points (`mast`; a cylinder has vertices only at its ends) at one depth for
/// its height (raked a little), where a yard or a rail only crosses the centre line at about one height: so it is the line,
/// among slopes of up to 0.12 depth per height, whose points span the most height near the fans (at least half of theirs). A stay
/// running up to the masthead spans as much and more, so of the lines spanning nearly the most, the most upright one wins.
fn mast_line(mains: &[(Vec3, f32)], mast: &[Vec3]) -> Option<(Vec3, Vec3)> {
    const BIN: f32 = 0.3; // depth bins
    let lo = mains.iter().map(|m| m.0.y).fold(f32::MAX, f32::min);
    let hi = mains.iter().map(|m| m.0.y + m.1).fold(f32::MIN, f32::max);
    // the mast may run on well above and below the fans: any height, but fore and aft no farther than a fan reaches
    let near = |q: &&Vec3| mains.iter().any(|m| (q.z - m.0.z).abs() < m.1);
    let pts: Vec<&Vec3> = mast.iter().filter(near).collect();
    if pts.len() < 4 || hi <= lo {
        return None;
    }
    // the height a line's points span, counted only over the fans' heights
    let mut lines: Vec<(f32, f32, i32)> = vec![];
    for step in -6..=6 {
        let slope = step as f32 * 0.02;
        let mut bins: std::collections::HashMap<i32, (f32, f32)> = std::collections::HashMap::new();
        for q in &pts {
            let bin = ((q.z - slope * q.y) / BIN).round() as i32;
            let e = bins.entry(bin).or_insert((f32::MAX, f32::MIN));
            *e = (e.0.min(q.y), e.1.max(q.y));
        }
        for (bin, (a, b)) in bins {
            lines.push((b.min(hi) - a.max(lo), slope, bin));
        }
    }
    let most = lines.iter().map(|l| l.0).fold(f32::MIN, f32::max);
    let (span, slope, bin) = lines.into_iter().filter(|l| l.0 >= 0.8 * most).min_by(|a, b| a.1.abs().total_cmp(&b.1.abs()).then(b.0.total_cmp(&a.0)))?;
    if span < 0.5 * (hi - lo) {
        return None;
    }
    let on: Vec<&&Vec3> = pts.iter().filter(|q| (((q.z - slope * q.y) / BIN).round() as i32) == bin).collect();
    let k = on.len() as f32;
    let (x, z0) = (on.iter().map(|q| q.x).sum::<f32>() / k, on.iter().map(|q| q.z - slope * q.y).sum::<f32>() / k);
    Some((Vec3::new(x, 0.0, z0), Vec3::new(0.0, 1.0, slope).normalize()))
}

/// Union-find over vertex indices (path halving).
fn root(parent: &mut [usize], mut i: usize) -> usize {
    while parent[i] != i {
        parent[i] = parent[parent[i]];
        i = parent[i];
    }
    i
}
fn join(parent: &mut [usize], a: usize, b: usize) {
    let (ra, rb) = (root(parent, a), root(parent, b));
    parent[ra] = rb;
}

/// Which sail each vertex belongs to (a representative vertex index): triangles joined by shared or coincident corners.
pub(crate) fn sail_of(pos: &[[f32; 3]], tris: &[[usize; 3]]) -> Vec<usize> {
    let mut parent: Vec<usize> = (0..pos.len()).collect();
    let mut seen = std::collections::HashMap::new();
    for (i, v) in pos.iter().enumerate() {
        let key = v.map(|c| (c * 1000.0).round() as i64);
        let first = *seen.entry(key).or_insert(i);
        join(&mut parent, i, first);
    }
    for &[a, b, c] in tris {
        join(&mut parent, a, b);
        join(&mut parent, b, c);
    }
    (0..pos.len()).map(|i| root(&mut parent, i)).collect()
}

/// A sail point folded up toward its sail's top edge: `amount` 0 leaves it, 1 lifts it onto the top.
fn furled(p: Vec3, top: f32, amount: f32) -> Vec3 {
    Vec3::new(p.x, top - (top - p.y) * (1.0 - amount), p.z)
}

/// The most `belly` gives (full wind, both waves at their crest): the sail's bounds allow for it. The three terms are the
/// shader's steady bulge and the amplitudes of its two waves (`shaders/sail.wesl`); engine choice, not the original's.
const BELLY_MAX: f32 = 0.65 + 0.25 + 0.12;

/// How fast a sail's wind follows its ship's share of full speed, per second. Engine choice, not the original's.
const WIND_RATE: f32 = 1.2;
/// A sail's flutter clock runs at this share of the profile's `speed` in dead calm. Engine choice, not the original's.
const CLOCK_IDLE: f32 = 0.35;
/// Further share of the profile's `speed` the clock gains at full wind (with `CLOCK_IDLE` it sums to 1). Engine choice, not the original's.
const CLOCK_WIND: f32 = 0.65;
/// PROVISIONAL: seconds the crew takes to fold or unfold a sail when the look does not set `fold_seconds`.
/// Engine choice, Not retail:
const FOLD_SECONDS: f32 = 1.5;

/// How far a sail should be furled (0 open .. 1 fully gathered) for this ship's speed and order.
/// With `furl_start` / `furl_full` (Not retail:) a ramp on the ship's share of full speed,
/// fully gathered at or below `furl_start`, fully open at or above `furl_full`. Without those keys, the
/// sail still folds only on the All Stop order.
fn furl_target(s: &Sails, speed_share: f32, ordered: f32) -> f32 {
    match (s.furl_start, s.furl_full) {
        (None, None) => {
            if ordered == 0.0 {
                1.0
            } else {
                0.0
            }
        }
        (start, full) => {
            let lo = start.unwrap_or(0.0);
            let hi = full.unwrap_or(1.0).max(lo + 1e-3);
            1.0 - ((speed_share - lo) / (hi - lo)).clamp(0.0, 1.0)
        }
    }
}

/// Each sail follows its ship's speed: the share of full speed (smoothed) and a clock that runs faster with it, written with
/// the bulge and the fold to the sail's row of `STATE`. Virtual time is used, so the fold, the wind and the clock hold while paused.
fn sail_motion(
    time: Res<Time<Virtual>>,
    look: Res<Look>,
    compare: Option<Res<super::compare::Compare>>,
    lib: Option<Res<crate::combat::Library>>,
    ships: Query<&crate::Ship>,
    mut sails: Query<&mut Sail>,
    mut buffers: ResMut<Assets<ShaderBuffer>>,
) {
    let (Some(s), Some(lib)) = (&look.sails, lib) else { return };
    let Some(mut state) = buffers.get_mut(&STATE) else { return };
    let Some(rows) = state.cast_slice_mut::<Vec4>() else { return };
    if time.is_paused() {
        return;
    }
    // Not retail: billow (and the clock) and furl each follow their own key. No compare object, and this clone does not happen.
    let billow_on = super::compare::sail_on(compare.as_deref(), super::compare::SailPart::Billow);
    let furl_on = super::compare::sail_on(compare.as_deref(), super::compare::SailPart::Furl);
    let tuned = compare.as_ref().map(|_| {
        let mut cloth = s.clone();
        if !billow_on {
            cloth.billow = 0.0;
            cloth.speed = 0.0;
            cloth.motion = 0.0;
        }
        if !furl_on {
            cloth.furl = 0.0;
        }
        cloth
    });
    let s = tuned.as_ref().unwrap_or(s);
    let dt = time.delta_secs();
    let seconds = s.fold_seconds.max(0.05);
    for mut sail in &mut sails {
        let (share, ordered) = sail.ship.and_then(|e| ships.get(e).ok()).map_or((0.0, 0.0), |sh| (crate::ship::speed_share(sh.speed, &lib.classes[sh.class]), sh.ordered()));
        sail.wind += (share - sail.wind) * (dt * WIND_RATE).min(1.0);
        sail.clock += dt * s.speed * (CLOCK_IDLE + CLOCK_WIND * sail.wind);
        let target = if furl_on { furl_target(s, share, ordered) } else { 0.0 };
        let step = dt / seconds;
        sail.furl = (sail.furl + (target - sail.furl).clamp(-step, step)).clamp(0.0, 1.0);
        let fold = sail.fold(s);
        rows[sail.row] = Vec4::new(sail.wind, sail.clock, fold.x, fold.y);
    }
}

/// Not retail: one write of the sail glow when a compare key changes it. No compare object, and this returns before any material.
fn sail_energy(
    compare: Option<Res<super::compare::Compare>>,
    look: Res<Look>,
    lib: Option<Res<crate::combat::Library>>,
    ships: Query<&crate::Ship>,
    sails: Query<(&GltfMaterialName, &Restyled<SailMaterial>, &Sail)>,
    mut mats: ResMut<Assets<SailMaterial>>,
    mut seen: Local<Option<u64>>,
) {
    let Some(compare) = compare.as_deref() else { return };
    if *seen == Some(compare.generation()) {
        return;
    }
    let first = seen.is_none();
    *seen = Some(compare.generation());
    if first {
        return;
    }
    let Some(s) = &look.sails else { return };
    let energy = compare.sail(super::compare::SailPart::Energy);
    let billow_on = compare.sail(super::compare::SailPart::Billow);
    for (name, parked, sail) in &sails {
        let Some(mut m) = mats.get_mut(&parked.styled) else { continue };
        let race = sail.ship.and_then(|e| ships.get(e).ok()).and_then(|sh| lib.as_ref().map(|l| l.classes[sh.class].race.as_str()));
        m.extension.u.color = if !energy || s.is_plain(name) { Vec4::ZERO } else { s.glow_for(race).extend(0.0) };
        m.extension.u.params = if energy { s.params } else { Vec4::ZERO };
        m.extension.u.fold.x = if !energy || s.is_plain(name) { 0.0 } else { sail.glow };
        m.extension.u.shape.z = if billow_on { s.motion } else { 0.0 };
    }
}

#[cfg(test)]
mod tests;
