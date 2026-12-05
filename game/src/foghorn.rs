//! Not retail: a bow-mounted sonic Foghorn. Present only when the overlay has `data/foghorn.json`; without it nothing here runs.
//!
//! The gun uses the Nova cannon's `Non-Selectable Special Mount` slot type. It is fitted only on the ship classes named in the
//! file (the bundled mod lists `extends` copies, so the retail hulls stay unchanged), not offered as an outfitting swap. The
//! turret is a procedural brass horn, not a retail mesh. A shot is a projectile packet of staggered rings whose radius swells
//! and shrinks over the flight, not a shell and not an ever-widening cone: Low frequency knocks and slows, High frequency hurts
//! sails and stuns gunners. Numbers are the mod's; every value is provisional.
use std::collections::HashMap;
use std::path::Path;

use bevy::asset::RenderAssetUsages;
use bevy::math::ops;
use bevy::mesh::{Indices, PrimitiveTopology};
use bevy::prelude::*;
use serde_json::Value;

use crate::audio::Sfx;
use crate::bindings::{Act, Bindings};
use crate::collision::Drift;
use crate::combat::{DamageScale, GunDef, GunStates, Health, Hit, Library, SimRng, Transient, damage_section, material_key};
use crate::data::{BulletDef, Class, GunFamily, Mount, Payload};
use crate::fx::{self, Fx, FxLib};
use crate::{Joining, Scenario, Ship, Side};

/// Gun entry installed from `data/foghorn.json`.
pub const GUN: &str = "Gun_Foghorn";
/// Bullet entry the gun names (the shot itself is a [`Wave`], not a shell).
pub const BULLET: &str = "Bullet_Foghorn";

const BOW_BANKS: [usize; 9] = [73, 72, 74, 71, 70, 75, 76, 68, 67];
/// Unit annulus: outer radius 1, inner `RING_INNER`. Scaled by the packet radius so the centre is empty.
const RING_INNER: f32 = 0.97;
const PULSE_SECS: f32 = 0.2;
/// How long the horn's scale kick lasts after a shot.
const FLARE_SECS: f32 = 0.22;

fn num(v: &Value, default: f32) -> f32 {
    v.as_f64().map_or(default, |x| x as f32)
}
fn u32n(v: &Value, default: u32) -> u32 {
    v.as_u64().map_or(default, |x| x as u32)
}
fn pair(v: &Value, default: [f32; 2]) -> [f32; 2] {
    v.as_array().filter(|a| a.len() >= 2).map(|a| [num(&a[0], default[0]), num(&a[1], default[1])]).unwrap_or(default)
}
fn color(v: &Value, default: Vec3) -> Vec3 {
    v.as_array().filter(|a| a.len() >= 3).map(|a| Vec3::new(num(&a[0], default.x), num(&a[1], default.y), num(&a[2], default.z))).unwrap_or(default)
}
fn sound(v: &Value, default: (String, f32, f32)) -> (String, f32, f32) {
    v.as_array().and_then(|a| Some((a.first()?.as_str()?.to_string(), a.get(1)?.as_f64()? as f32, a.get(2)?.as_f64()? as f32))).unwrap_or(default)
}

/// One frequency mode's packet, rings and effects.
#[derive(Clone, Debug, PartialEq)]
pub struct Mode {
    pub range: f32,
    pub speed: f32,
    /// Widest ring radius, reached near mid-flight. Low is the larger disc; High is tighter.
    pub peak_radius: f32,
    pub rings: u32,
    pub ring_gap: f32,
    /// Tube thickness of each ring, in world units.
    pub ring_size: f32,
    pub color: Vec3,
    pub alpha: f32,
    /// Additive glow gain on the rings.
    pub emissive: f32,
    /// Fraction of range at the end over which the rings fade out.
    pub fade: f32,
    /// World size of the brief muzzle pulse.
    pub muzzle_pulse: f32,
    pub hull: [f32; 2],
    pub cloth: [f32; 2],
    pub knock: f32,
    pub slow_time: f32,
    /// Share of speed an energy net would dissipate (0..1).
    pub slow: f32,
    pub stun_time: f32,
    /// Multiplier on every gun's reload while the stun lasts (>= 1).
    pub stun_reload: f32,
    pub sound: Option<(String, f32, f32)>,
}

impl Mode {
    fn parse(v: &Value, d: &Mode) -> Mode {
        Mode {
            range: num(&v["range"], d.range).max(1.0),
            speed: num(&v["speed"], d.speed).max(1.0),
            peak_radius: num(&v["peak_radius"], d.peak_radius).max(0.5),
            rings: u32n(&v["rings"], d.rings).clamp(1, 12),
            ring_gap: num(&v["ring_gap"], d.ring_gap).max(0.02),
            ring_size: num(&v["ring_size"], d.ring_size).max(0.02),
            color: color(&v["color"], d.color),
            alpha: num(&v["alpha"], d.alpha).clamp(0.05, 1.0),
            emissive: num(&v["emissive"], d.emissive).max(0.0),
            fade: num(&v["fade"], d.fade).clamp(0.0, 0.95),
            muzzle_pulse: num(&v["muzzle_pulse"], d.muzzle_pulse).max(0.0),
            hull: pair(&v["hull"], d.hull),
            cloth: pair(&v["cloth"], d.cloth),
            knock: num(&v["knock"], d.knock).max(0.0),
            slow_time: num(&v["slow_time"], d.slow_time).max(0.0),
            slow: num(&v["slow"], d.slow).clamp(0.0, 0.95),
            stun_time: num(&v["stun_time"], d.stun_time).max(0.0),
            stun_reload: num(&v["stun_reload"], d.stun_reload).max(1.0),
            sound: v.get("sound").filter(|s| !s.is_null()).map(|s| sound(s, d.sound.clone().unwrap_or_else(|| (String::new(), 1.0, 600.0)))),
        }
    }
}

fn default_low() -> Mode {
    Mode {
        range: 200.0,
        speed: 55.0,
        peak_radius: 48.0,
        rings: 4,
        ring_gap: 0.22,
        ring_size: 1.6,
        color: Vec3::new(1.0, 0.55, 0.12),
        alpha: 1.0,
        emissive: 0.45,
        fade: 0.3,
        muzzle_pulse: 8.0,
        hull: [40.0, 60.0],
        cloth: [20.0, 30.0],
        knock: 28.0,
        slow_time: 7.0,
        slow: 0.5,
        stun_time: 0.0,
        stun_reload: 1.0,
        sound: None,
    }
}
fn default_high() -> Mode {
    Mode {
        range: 280.0,
        speed: 90.0,
        peak_radius: 18.0,
        rings: 4,
        ring_gap: 0.16,
        ring_size: 1.1,
        color: Vec3::new(0.15, 0.85, 1.0),
        alpha: 1.0,
        emissive: 0.55,
        fade: 0.3,
        muzzle_pulse: 8.0,
        hull: [10.0, 16.0],
        cloth: [40.0, 60.0],
        knock: 8.0,
        slow_time: 0.0,
        slow: 0.0,
        stun_time: 8.0,
        stun_reload: 2.5,
        sound: None,
    }
}

/// Procedural horn: a lathe of a flared bell, a throat and a small mount. Sizes are world units; the bell opens along local -Z
/// (forward, the same axis a retail barrel fires along).
#[derive(Clone, Debug, PartialEq)]
pub struct HornShape {
    pub length: f32,
    pub bell_radius: f32,
    pub throat_radius: f32,
    pub mount_radius: f32,
    pub mount_length: f32,
    /// Extra scale at the top of the firing pulse (0.12 grows the horn by 12%).
    pub flare: f32,
}

impl Default for HornShape {
    fn default() -> Self {
        HornShape { length: 2.8, bell_radius: 0.62, throat_radius: 0.16, mount_radius: 0.36, mount_length: 0.34, flare: 0.12 }
    }
}

impl HornShape {
    fn parse(v: &Value) -> HornShape {
        let d = HornShape::default();
        HornShape {
            length: num(&v["length"], d.length).clamp(0.4, 12.0),
            bell_radius: num(&v["bell_radius"], d.bell_radius).clamp(0.05, 4.0),
            throat_radius: num(&v["throat_radius"], d.throat_radius).clamp(0.02, 2.0),
            mount_radius: num(&v["mount_radius"], d.mount_radius).clamp(0.05, 3.0),
            mount_length: num(&v["mount_length"], d.mount_length).clamp(0.05, 4.0),
            flare: num(&v["flare"], d.flare).clamp(0.0, 0.5),
        }
    }
}

/// Where one listed ship carries the Foghorn.
#[derive(Clone, Debug, PartialEq)]
pub struct Fit {
    pub pos: Option<Vec3>,
    pub bank: Option<usize>,
    pub arc_deg: f32,
    pub layer: Option<String>,
}

/// `data/foghorn.json`.
#[derive(Resource, Clone, Debug, PartialEq)]
pub struct Foghorn {
    pub reload: f32,
    pub points: u32,
    pub arc_deg: f32,
    /// Older files set this as the cone slab. Accepted so they still parse; the packet hit is the disc (`peak_radius`).
    pub thickness: f32,
    pub ai_high_beyond: f32,
    pub sound: (String, f32, f32),
    pub hit_sound: (String, f32, f32),
    pub impact_fx: String,
    pub impact_scale: f32,
    pub horn: HornShape,
    pub pivot: Vec3,
    pub muzzles: Vec<Vec3>,
    pub low: Mode,
    pub high: Mode,
    pub ships: HashMap<String, Fit>,
}

impl Foghorn {
    pub fn parse(v: &Value) -> Foghorn {
        let arc_deg = num(&v["arc_deg"], 50.0).clamp(5.0, 180.0);
        let visual = &v["visual"];
        let horn = HornShape::parse(&visual["horn"]);
        let mouth = crate::data::conv(0.0, horn.length, 0.0);
        let muzzles = visual["muzzles"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|p| p.as_array().filter(|a| a.len() == 3).map(|a| crate::data::conv(num(&a[0], 0.0), num(&a[1], 0.0), num(&a[2], 0.0))))
            .collect::<Vec<_>>();
        let mut ships = HashMap::new();
        for (name, s) in v["ships"].as_object().into_iter().flatten() {
            let pos = s["pos"].as_array().filter(|a| a.len() == 3).map(|a| crate::data::conv(num(&a[0], 0.0), num(&a[1], 0.0), num(&a[2], 0.0)));
            let bank = s["bank"].as_u64().map(|b| b as usize).filter(|b| *b < 80);
            let layer = s["layer"].as_str().or_else(|| s["parent_layer"].as_str()).map(str::to_string);
            ships.insert(name.clone(), Fit { pos, bank, arc_deg: num(&s["arc_deg"], arc_deg).clamp(5.0, 180.0), layer });
        }
        Foghorn {
            reload: num(&v["reload"], 14.0).max(1.0),
            points: u32n(&v["points"], 25),
            arc_deg,
            thickness: num(&v["thickness"], 8.0).max(1.0),
            ai_high_beyond: num(&v["ai_high_beyond"], 110.0).max(0.0),
            sound: sound(&v["sound"], ("Weapon_GravCharge_Fire".into(), 0.95, 800.0)),
            hit_sound: sound(&v["hit_sound"], ("Damage_EtheriumShock_Wood".into(), 0.85, 600.0)),
            impact_fx: v["impact_fx"].as_str().unwrap_or("Damage_EtheriumShock_Wood").to_string(),
            impact_scale: num(&v["impact_scale"], 2.5).max(0.5),
            horn,
            pivot: visual["pivot"].as_array().filter(|a| a.len() == 3).map(|a| crate::data::conv(num(&a[0], 0.0), num(&a[1], 0.0), num(&a[2], 0.0))).unwrap_or(Vec3::ZERO),
            // Game (0, length, 0) is the bell mouth: Bevy (0, 0, -length), forward along the barrel.
            muzzles: if muzzles.is_empty() { vec![mouth] } else { muzzles },
            low: Mode::parse(&v["low"], &default_low()),
            high: Mode::parse(&v["high"], &default_high()),
            ships,
        }
    }
    pub fn load(root: &Path) -> Option<Foghorn> {
        let v = crate::data::try_json(&root.join("data/foghorn.json"))?;
        let fog = Foghorn::parse(&v);
        info!("foghorn: {} ships (data/foghorn.json)", fog.ships.len());
        Some(fog)
    }
    pub fn of(&self, class: &Class) -> Option<&Fit> {
        self.ships.get(&class.name).or_else(|| class.scene.as_ref().and_then(|s| self.ships.get(s)))
    }
    pub fn mode(&self, high: bool) -> &Mode {
        if high { &self.high } else { &self.low }
    }
}

/// Install the gun, the bullet and the listed bow mounts into a library loaded from the same overlay.
pub fn install(root: &Path, guns: &mut HashMap<String, GunDef>, bullets: &mut HashMap<String, BulletDef>, classes: &mut [Class]) {
    let Some(fog) = Foghorn::load(root) else { return };
    bullets.insert(BULLET.into(), bullet_def(&fog));
    guns.insert(GUN.into(), gun_def(&fog));
    for class in classes {
        let Some(fit) = fog.of(class).cloned() else { continue };
        attach(class, &fit, fog.arc_deg);
    }
}

fn gun_def(fog: &Foghorn) -> GunDef {
    let (eff, long, max) = (fog.low.range, (fog.low.range + fog.high.range) * 0.5, fog.low.range.max(fog.high.range));
    GunDef {
        mount_type: Some("Non-Selectable Special Mount".into()),
        points: Some(fog.points),
        exclusion: None,
        point_defense: false,
        torpedo_launcher: false,
        muzzle: fog.low.speed,
        reload: fog.reload,
        burst: 1,
        burst_reload: 0.0,
        dev_per_shot: false,
        range: [eff, long, max],
        ricochet: [0.0; 3],
        deviation: [0.01, 0.02, 0.03],
        gravity: false,
        bullet: BULLET.into(),
        family: GunFamily::Cannon,
        bullet_family: GunFamily::Cannon,
        bullet_torpedo: false,
        // The horn mesh is hung on the barrel by `dress_horns`, not a retail turret glb.
        base: None,
        barrel: None,
        pivot: fog.pivot,
        muzzles: fog.muzzles.clone(),
        yaw_speed: 0.8,
        pitch_speed: 0.8,
        pitch_limits: [-0.2, 0.4],
        muzzle_fx: Some("Universal_MuzzleFlash".into()),
        sound: Some(fog.sound.clone()),
        lob: None,
        cloak_fire: false,
        beam: None,
    }
}

fn bullet_def(fog: &Foghorn) -> BulletDef {
    let dmg = |lo: f32, hi: f32| [lo, hi, 0.0, 0.0, 0.0];
    let mut damage = HashMap::new();
    for mat in crate::combat::MATERIALS {
        damage.insert(mat.to_string(), if mat == "Cloth" { dmg(fog.high.cloth[0], fog.high.cloth[1]) } else { dmg(fog.low.hull[0], fog.low.hull[1]) });
    }
    BulletDef {
        physics: None,
        glb: None,
        lifetime: 0.1,
        hitpoints: 1.0,
        impact_vol: fog.hit_sound.1,
        impact_max: fog.hit_sound.2,
        impact_snd: HashMap::new(),
        family: GunFamily::Cannon,
        torpedo: false,
        net: None,
        hit_fx: None,
        bullet_fx: None,
        payload: Payload::Shell,
        travel_snd: None,
        decal: None,
        ricochet_snd: HashMap::new(),
        damage,
    }
}

fn attach(class: &mut Class, fit: &Fit, _default_arc: f32) {
    if class.mounts.iter().any(|m| m.gun == GUN) {
        return;
    }
    let pos = fit.pos.unwrap_or(class.tow_points[1] + Vec3::Y * 1.2);
    let used: Vec<usize> = class.mounts.iter().map(|m| m.bank).collect();
    let bank = fit.bank.filter(|b| *b < 80 && !used.contains(b)).or_else(|| BOW_BANKS.into_iter().find(|b| !used.contains(b))).unwrap_or(73);
    let parent =
        fit.layer.as_ref().and_then(|layer| class.sections.iter().position(|s| s.layer == *layer)).or_else(|| crate::collision::nearest_section(class, &Transform::IDENTITY, pos));
    class.mounts.push(Mount { pos, rot: Quat::IDENTITY, arc: fit.arc_deg.to_radians(), gun: GUN.into(), bank, parent });
}

/// Whether this gun definition is the Foghorn (its shot is a wave, not a shell).
pub fn is_gun(g: &GunDef) -> bool {
    g.bullet == BULLET
}

/// Reload multiplier while a gunner stun lasts (1 when none).
pub fn reload_scale(stun: Option<&Stun>) -> f32 {
    stun.filter(|s| s.left > 0.0).map(|s| s.reload.max(1.0)).unwrap_or(1.0)
}

/// Low or High frequency on one ship.
#[derive(Component, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FreqMode {
    pub high: bool,
}

/// Gunner stun: remaining seconds and the reload multiplier.
#[derive(Component, Clone, Copy, Debug)]
pub struct Stun {
    pub left: f32,
    pub reload: f32,
}

/// The Horn plate (a view draws it with this marker; `HornPlate` on what it shows and hides).
#[derive(Component)]
pub struct HornButton;
#[derive(Component)]
pub struct HornPlate;
#[derive(Component)]
pub struct HornLabel;

/// One ring of a packet, held back `delay` seconds so the four outlines pulse instead of sitting on one circle.
#[derive(Component)]
struct Ring {
    delay: f32,
}

/// A Foghorn shot: a projectile packet of rings travelling forward. The entity stays at the muzzle; each ring moves along `dir`.
#[derive(Component)]
struct Wave {
    shooter: Entity,
    side: Side,
    dir: Vec3,
    origin: Vec3,
    high: bool,
    age: f32,
    hit: Vec<Entity>,
}

#[derive(Resource, Clone)]
pub(crate) struct HornMeshes {
    ring: Handle<Mesh>,
    horn: Handle<Mesh>,
    brass: Handle<StandardMaterial>,
}

/// Scale kick on the ship that just fired. The horn child reads it.
#[derive(Component)]
struct HornFlare {
    age: f32,
}
/// The procedural horn mesh, a child of the gun's barrel so it pitches with it.
#[derive(Component)]
struct HornMesh;
/// Marks a barrel that already has its horn child.
#[derive(Component)]
struct HornFitted;

/// Take over a Foghorn shot: play its fire sound and muzzle flash, spawn the wave, and skip the shell.
pub fn try_launch(
    commands: &mut Commands,
    fog: Option<&Foghorn>,
    fxl: &FxLib,
    sfx: &mut MessageWriter<Sfx>,
    g: &GunDef,
    from: Vec3,
    dir: Vec3,
    side: Side,
    shooter: Entity,
    mgt: Option<GlobalTransform>,
    mz: Entity,
    modes: Option<&FreqMode>,
) -> bool {
    if !is_gun(g) {
        return false;
    }
    let Some(fog) = fog else { return false };
    let high = modes.is_some_and(|m| m.high);
    spawn_wave(commands, fog, fxl, sfx, from, dir, side, shooter, high, g.muzzle_fx.as_deref().zip(mgt).map(|(n, mg)| (n, mz, mg)));
    true
}

/// Spawn a travelling Foghorn wave at `from` along `dir` (flattened onto the horizontal plane).
pub fn spawn_wave(
    commands: &mut Commands,
    fog: &Foghorn,
    fxl: &FxLib,
    sfx: &mut MessageWriter<Sfx>,
    from: Vec3,
    dir: Vec3,
    side: Side,
    shooter: Entity,
    high: bool,
    muzzle: Option<(&str, Entity, GlobalTransform)>,
) {
    let mode = fog.mode(high);
    let (name, vol, max) = mode.sound.as_ref().unwrap_or(&fog.sound);
    sfx.write(Sfx { name: name.clone(), at: Some(from), vol: *vol, max: *max });
    if let Some((n, mz, mg)) = muzzle {
        fx::spawn_with(commands, fxl, n, Some(mz), Transform::default(), mg.compute_transform(), false, fx::Origin { host: Some(shooter), ..default() });
    }
    let dir = dir.normalize_or(Vec3::NEG_Z).with_y(0.0).normalize_or(Vec3::NEG_Z);
    commands.spawn((
        Wave { shooter, side, dir, origin: from, high, age: 0.0, hit: vec![] },
        Transform::from_translation(from),
        Visibility::Inherited,
        Transient,
        Scenario,
        Joining,
    ));
    // The horn on this ship kicks out for a moment. A missing shooter (a script) just drops the command.
    commands.entity(shooter).insert(HornFlare { age: 0.0 });
}

/// Swell over a flight fraction in 0..=1: closed at the muzzle and at max range, 1 at mid-flight.
pub fn envelope(u: f32) -> f32 {
    ops::sin(u.clamp(0.0, 1.0) * std::f32::consts::PI)
}

/// Ring radius after travelling `dist` of `range`. Zero before the muzzle and past max range.
pub fn packet_radius(peak: f32, dist: f32, range: f32) -> f32 {
    if range <= 0.0 || dist <= 0.0 || dist > range {
        return 0.0;
    }
    peak.max(0.0) * envelope(dist / range)
}

/// One staggered ring: distance along the shot and its current radius. `None` before it leaves the bell or after max range.
pub fn ring_flight(mode: &Mode, age: f32, index: u32) -> Option<(f32, f32)> {
    let t = age - index as f32 * mode.ring_gap;
    if t <= 0.0 {
        return None;
    }
    let dist = mode.speed * t;
    if dist <= 0.0 || dist > mode.range {
        return None;
    }
    Some((dist, packet_radius(mode.peak_radius, dist, mode.range)))
}

/// The packet disc on the horizontal plane: centre plus current radius, grown by the target's hull radius. Height is ignored,
/// so a raised muzzle still meets a hull.
pub fn packet_hits(origin: Vec3, dir: Vec3, dist: f32, radius: f32, target: Vec3, hull: f32) -> bool {
    let dir = dir.with_y(0.0).normalize_or(Vec3::NEG_Z);
    let center = origin.with_y(0.0) + dir * dist;
    (target.with_y(0.0) - center).length() <= radius.max(0.0) + hull.max(0.0)
}

/// Apply one wave's hull and sail rolls to every section. Returns the total hit-point loss.
pub fn apply_wave_damage(class: &crate::data::Class, hp: &mut Health, mode: &Mode, scale: f32, invuln: f32, rng: &mut SimRng) -> f32 {
    let mut total = 0.0;
    for k in 0..class.sections.len() {
        let before = hp.sections.get(k).copied().unwrap_or(0.0);
        let cloth = material_key(&class.sections[k].material) == "Cloth";
        let [lo, hi] = if cloth { mode.cloth } else { mode.hull };
        damage_section(class, hp, k, lo * scale, hi * scale, invuln, rng);
        total += (before - hp.sections[k]).max(0.0);
    }
    total
}

fn travel_fade(dist: f32, range: f32, fade: f32) -> f32 {
    if fade <= 0.0 || range <= 0.0 {
        return 1.0;
    }
    let start = range * (1.0 - fade);
    if dist <= start { 1.0 } else { (1.0 - (dist - start) / (range * fade)).clamp(0.0, 1.0) }
}

fn glow_material(color: Vec3, gain: f32, alpha: f32) -> StandardMaterial {
    // Blend, not Add: additive unlit + emissive filled the annulus hole with bloom.
    let emit = (gain * 0.35).max(0.0);
    StandardMaterial {
        base_color: Color::LinearRgba(LinearRgba::new(color.x, color.y, color.z, alpha)),
        emissive: LinearRgba::rgb(color.x * emit, color.y * emit, color.z * emit),
        unlit: true,
        alpha_mode: AlphaMode::Blend,
        cull_mode: None,
        double_sided: true,
        ..default()
    }
}

fn tint(mat: &mut StandardMaterial, color: Vec3, gain: f32, alpha: f32, fade: f32) {
    let emit = (gain * 0.35 * fade).max(0.0);
    let a = (alpha * fade).clamp(0.0, 1.0);
    mat.base_color = Color::LinearRgba(LinearRgba::new(color.x, color.y, color.z, a));
    mat.emissive = LinearRgba::rgb(color.x * emit, color.y * emit, color.z * emit);
}

fn face_dir(dir: Vec3) -> Quat {
    // Annulus lies in XY with its hole along +Z; face it along the wave so it reads as a sound-wave front.
    Quat::from_rotation_arc(Vec3::Z, dir)
}

/// Scales a just-spawned impact effect (`Fx::size_scale`).
#[derive(Component)]
struct FxSize(f32);

fn scale_spawned_fx(mut q: Query<(&FxSize, &mut Fx), Added<FxSize>>) {
    for (scale, mut fx) in &mut q {
        fx.size_scale = scale.0;
    }
}

fn tick_stun(time: Res<Time>, mut commands: Commands, mut stuns: Query<(Entity, &mut Stun)>) {
    let dt = time.delta_secs();
    for (e, mut s) in &mut stuns {
        s.left -= dt;
        if s.left <= 0.0 {
            commands.entity(e).remove::<Stun>();
        }
    }
}

fn ensure_mode(mut commands: Commands, fog: Res<Foghorn>, lib: Res<Library>, ships: Query<(Entity, &Ship), Without<FreqMode>>) {
    for (e, ship) in &ships {
        if lib.classes.get(ship.class).is_some_and(|c| fog.of(c).is_some() || c.mounts.iter().any(|m| m.gun == GUN)) {
            commands.entity(e).insert(FreqMode { high: false });
        }
    }
}

fn ai_mode(
    fog: Res<Foghorn>,
    mut ships: Query<(&Ship, &Transform, &GunStates, Option<&crate::commands::Commander>, Option<&crate::ship::TargetSlot>, &mut FreqMode)>,
    targets: Query<&Transform>,
) {
    for (_ship, tf, guns, commander, slot, mut mode) in &mut ships {
        if commander.is_some() {
            continue;
        }
        if !guns.names().iter().any(|n| n == GUN) {
            continue;
        }
        let Some(held) = slot.and_then(|s| s.0) else { continue };
        let Ok(target) = targets.get(held.target) else { continue };
        let range = tf.translation.distance(target.translation);
        let high = range > fog.ai_high_beyond;
        if mode.high != high {
            mode.high = high;
        }
    }
}

#[allow(deprecated)] // Interaction, see pointer.rs
fn toggle(
    mouse: Res<ButtonInput<MouseButton>>,
    keys: Res<ButtonInput<KeyCode>>,
    binds: Option<Res<Bindings>>,
    me: Query<Entity, With<crate::PlayerShip>>,
    buttons: Query<&Interaction, With<HornButton>>,
    mut plates: Query<&mut Visibility, With<HornPlate>>,
    mut labels: Query<&mut Text, With<HornLabel>>,
    mut modes: Query<&mut FreqMode>,
) {
    // One FreqMode query only: a second read query would conflict (B0001).
    let offer = me.single().ok().filter(|&ship| modes.contains(ship));
    for mut v in &mut plates {
        v.set_if_neq(if offer.is_some() { Visibility::Inherited } else { Visibility::Hidden });
    }
    let Some(ship) = offer else { return };
    let high = modes.get(ship).is_ok_and(|m| m.high);
    let text = if high { "Horn: High" } else { "Horn: Low" };
    for mut t in &mut labels {
        if t.0 != text {
            t.0 = text.into();
        }
    }
    let clicked = mouse.just_pressed(MouseButton::Left) && buttons.iter().any(crate::pointer::over);
    let key = binds.is_some_and(|b| b.just_pressed(&keys, Act::FoghornMode));
    if !clicked && !key {
        return;
    }
    if let Ok(mut mode) = modes.get_mut(ship) {
        mode.high = !mode.high;
    }
}

fn dress_waves(
    mut commands: Commands,
    fog: Res<Foghorn>,
    meshes: Option<Res<HornMeshes>>,
    mut mats: ResMut<Assets<StandardMaterial>>,
    waves: Query<(Entity, &Wave, Option<&Children>), Without<Dressed>>,
) {
    let Some(meshes) = meshes else { return };
    for (e, wave, children) in &waves {
        if children.is_some_and(|c| !c.is_empty()) {
            commands.entity(e).insert(Dressed);
            continue;
        }
        let mode = fog.mode(wave.high);
        let mesh = meshes.ring.clone();
        let pulse_mat = mats.add(glow_material(mode.color, mode.emissive, mode.alpha));
        commands
            .entity(e)
            .with_children(|c| {
                if mode.muzzle_pulse > 0.0 {
                    c.spawn((Pulse, Mesh3d(mesh.clone()), MeshMaterial3d(pulse_mat), Transform::from_scale(Vec3::ZERO), Visibility::Hidden));
                }
                for i in 0..mode.rings {
                    let mat = mats.add(glow_material(mode.color, mode.emissive, mode.alpha));
                    c.spawn((Ring { delay: i as f32 * mode.ring_gap }, Mesh3d(mesh.clone()), MeshMaterial3d(mat), Transform::from_scale(Vec3::ZERO), Visibility::Hidden));
                }
            })
            .insert(Dressed);
    }
}

#[derive(Component)]
struct Dressed;

#[derive(Component)]
struct Pulse;

fn tick_waves(
    mut commands: Commands,
    time: Res<Time>,
    fog: Res<Foghorn>,
    lib: Res<Library>,
    difficulty: DamageScale,
    fxl: Res<FxLib>,
    mut rng: ResMut<SimRng>,
    mut hits: MessageWriter<Hit>,
    mut sfx: MessageWriter<Sfx>,
    mut mats: ResMut<Assets<StandardMaterial>>,
    mut waves: Query<(Entity, &mut Wave, Option<&Children>)>,
    mut rings: Query<(&Ring, &mut Transform, &mut Visibility, &MeshMaterial3d<StandardMaterial>), (Without<Ship>, Without<Pulse>)>,
    mut pulses: Query<(&Pulse, &mut Transform, &mut Visibility, &MeshMaterial3d<StandardMaterial>), (Without<Ship>, Without<Ring>)>,
    mut ships: Query<(Entity, &Transform, &Ship, &mut Health, &mut Drift, Option<&crate::campaign::MissionShip>, Option<&Stun>), (Without<Wave>, Without<Ring>, Without<Pulse>)>,
    mut nets: Query<&mut crate::combat::Netted>,
) {
    let dt = time.delta_secs();
    for (e, mut wave, children) in &mut waves {
        let mode = fog.mode(wave.high).clone();
        wave.age += dt;
        if let Some(children) = children {
            for child in children.iter() {
                if let Ok((_, mut tf, mut vis, handle)) = pulses.get_mut(child) {
                    if wave.age > PULSE_SECS || mode.muzzle_pulse <= 0.0 {
                        *vis = Visibility::Hidden;
                    } else {
                        let t = (wave.age / PULSE_SECS).clamp(0.0, 1.0);
                        let size = mode.muzzle_pulse * (0.55 + 0.45 * t);
                        *tf = Transform { translation: Vec3::ZERO, rotation: face_dir(wave.dir), scale: Vec3::splat(size) };
                        *vis = Visibility::Inherited;
                        if let Some(mut mat) = mats.get_mut(handle) {
                            tint(&mut mat, mode.color, mode.emissive, mode.alpha, 1.0 - t);
                        }
                    }
                    continue;
                }
                let Ok((ring, mut tf, mut vis, handle)) = rings.get_mut(child) else { continue };
                let t = wave.age - ring.delay;
                let dist = mode.speed * t;
                let radius = packet_radius(mode.peak_radius, dist, mode.range);
                // A closed envelope is a point: keep it hidden so the packet reads as a swell, not a speck.
                if t <= 0.0 || dist > mode.range || radius < 0.15 {
                    *vis = Visibility::Hidden;
                    continue;
                }
                *tf = Transform { translation: wave.dir * dist, rotation: face_dir(wave.dir), scale: Vec3::splat(radius) };
                *vis = Visibility::Inherited;
                if let Some(mut mat) = mats.get_mut(handle) {
                    tint(&mut mat, mode.color, mode.emissive, mode.alpha, travel_fade(dist, mode.range, mode.fade));
                }
            }
        }
        let live: Vec<(f32, f32)> = (0..mode.rings).filter_map(|i| ring_flight(&mode, wave.age, i)).collect();
        if !live.is_empty() {
            let mut landed = vec![];
            for (se, stf, ship, mut hp, mut drift, ms, stun) in &mut ships {
                if se == wave.shooter || ship.side == wave.side || hp.destroyed || wave.hit.contains(&se) {
                    continue;
                }
                let class = &lib.classes[ship.class];
                if class.is_lifeboat {
                    continue;
                }
                let at = stf.translation;
                let hull = class.sphere.1.max(class.radius);
                if !live.iter().any(|&(dist, radius)| packet_hits(wave.origin, wave.dir, dist, radius, at, hull)) {
                    continue;
                }
                let scale = difficulty.of(Some((wave.shooter, wave.side)), Some((se, ship.side)), false);
                let invuln = ms.map_or(0.0, |m| m.invuln);
                let damage = apply_wave_damage(class, &mut hp, &mode, scale, invuln, &mut rng);
                debug!(
                    victim = ?se,
                    class = %class.name,
                    mode = if wave.high { "high" } else { "low" },
                    damage,
                    hull = ?mode.hull,
                    cloth = ?mode.cloth,
                    "foghorn hit"
                );
                if mode.knock > 0.0 {
                    drift.0 += wave.dir * mode.knock;
                }
                if mode.slow_time > 0.0 && mode.slow > 0.0 {
                    let (duration, dissipated) = (mode.slow_time, mode.slow);
                    if let Ok(mut n) = nets.get_mut(se) {
                        n.0.push((duration, dissipated));
                    } else {
                        commands.entity(se).insert(crate::combat::Netted(vec![(duration, dissipated)]));
                    }
                }
                if mode.stun_time > 0.0 {
                    let reload = mode.stun_reload;
                    let left = mode.stun_time.max(stun.map_or(0.0, |s| s.left));
                    commands.entity(se).insert(Stun { left, reload });
                }
                landed.push(se);
                hits.write(Hit { shooter: wave.shooter, victim: se });
                sfx.write(Sfx { name: fog.hit_sound.0.clone(), at: Some(at), vol: fog.hit_sound.1, max: fog.hit_sound.2 });
                let world = Transform::from_translation(at);
                if let Some(fx_e) = fx::spawn(&mut commands, &fxl, &fog.impact_fx, None, world, world, true) {
                    commands.entity(fx_e).insert(FxSize(fog.impact_scale));
                }
            }
            wave.hit.extend(landed);
        }
        let last = mode.ring_gap * (mode.rings.saturating_sub(1) as f32);
        if wave.age > last + mode.range / mode.speed {
            crate::queue_removal(&mut commands, e);
        }
    }
}

/// (radial, axial) normal of a lathe profile. A cylinder heading toward -Z points outward.
fn profile_normal(dz: f32, dr: f32) -> Vec2 {
    Vec2::new(-dz, dr).normalize_or(Vec2::X)
}

/// Stations of the horn in the barrel frame: (z, radius). z = 0 is the mount, z = -length is the bell mouth (forward).
/// The strip goes out along the outside and back along the bore so the bell is hollow.
fn horn_stations(h: &HornShape) -> Vec<(f32, f32)> {
    let l = h.length.max(0.2);
    let mouth = -l;
    let mount = h.mount_length.clamp(0.05, l * 0.45);
    let bell = h.bell_radius.max(h.throat_radius + 0.02).max(0.05);
    let throat = h.throat_radius.clamp(0.02, bell - 0.01);
    let foot = h.mount_radius.max(throat + 0.02);
    let along = |s: f32| -s * l;
    let inset = 0.76;
    vec![
        (0.045, foot * 0.9),
        (0.0, foot),
        (-mount * 0.62, foot),
        (-mount, foot * 0.72),
        (-mount - 0.05 * l, throat * 1.22),
        (along(0.48), throat),
        (along(0.66), throat * 1.28),
        (along(0.82), bell * 0.55),
        (along(0.93), bell * 0.84),
        (mouth + 0.025, bell),
        (mouth, bell * 1.045),
        (mouth, bell * inset),
        (along(0.93), bell * 0.84 * inset),
        (along(0.82), bell * 0.55 * inset),
        (along(0.66), throat * 1.28 * inset),
        (along(0.48), throat * inset),
        (along(0.48) + 0.05, throat * inset * 0.35),
    ]
}

fn horn_mesh(h: &HornShape) -> Mesh {
    const AROUND: usize = 28;
    let stations = horn_stations(h);
    let rows = stations.len();
    let row = (AROUND + 1) as u32;
    let mut pos = Vec::with_capacity(rows * (AROUND + 1) + 2);
    let mut nor = Vec::with_capacity(pos.capacity());
    let mut uv = Vec::with_capacity(pos.capacity());
    for i in 0..rows {
        let prev = if i == 0 { 0 } else { i - 1 };
        let next = if i + 1 == rows { i } else { i + 1 };
        let (dz, dr) = (stations[next].0 - stations[prev].0, stations[next].1 - stations[prev].1);
        let n = profile_normal(dz, dr);
        let (z, r) = stations[i];
        let v = i as f32 / (rows - 1) as f32;
        for j in 0..=AROUND {
            let a = j as f32 / AROUND as f32 * std::f32::consts::TAU;
            let (c, s) = (ops::cos(a), ops::sin(a));
            pos.push([r * c, r * s, z]);
            nor.push(Vec3::new(n.x * c, n.x * s, n.y).normalize_or(Vec3::Y).to_array());
            uv.push([j as f32 / AROUND as f32, v]);
        }
    }
    let cap = pos.len() as u32;
    pos.push([0.0, 0.0, stations[0].0]);
    nor.push([0.0, 0.0, 1.0]);
    uv.push([0.5, 0.0]);
    let bore = pos.len() as u32;
    pos.push([0.0, 0.0, stations[rows - 1].0]);
    nor.push([0.0, 0.0, -1.0]);
    uv.push([0.5, 1.0]);
    let mut idx = Vec::with_capacity((rows - 1) * AROUND * 6 + AROUND * 6);
    for i in 0..(rows as u32 - 1) {
        for j in 0..AROUND as u32 {
            let a = i * row + j;
            idx.extend([a, a + row, a + 1, a + 1, a + row, a + row + 1]);
        }
    }
    // Back of the mount faces aft (+Z). The bore wall faces the mouth (-Z).
    let first = 0;
    let last = (rows as u32 - 1) * row;
    for j in 0..AROUND as u32 {
        idx.extend([cap, first + j, first + j + 1]);
        idx.extend([bore, last + j + 1, last + j]);
    }
    let mut mesh = Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::default());
    mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, pos);
    mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, nor);
    mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, uv);
    mesh.insert_indices(Indices::U32(idx));
    mesh
}

fn brass_material() -> StandardMaterial {
    StandardMaterial {
        base_color: Color::srgb(0.74, 0.51, 0.24),
        metallic: 1.0,
        perceptual_roughness: 0.36,
        reflectance: 0.5,
        emissive: LinearRgba::rgb(0.06, 0.03, 0.01),
        double_sided: true,
        cull_mode: None,
        ..default()
    }
}

/// Hang the horn on each Foghorn barrel. A refit spawns a new barrel, so a barrel without the marker is dressed again.
fn dress_horns(mut commands: Commands, meshes: Option<Res<HornMeshes>>, guns: Query<&GunStates>, fitted: Query<(), With<HornFitted>>) {
    let Some(meshes) = meshes else { return };
    for states in &guns {
        for (name, barrel) in states.barrels() {
            if name != GUN || fitted.get(barrel).is_ok() {
                continue;
            }
            commands.entity(barrel).insert(HornFitted).with_children(|c| {
                c.spawn((HornMesh, Mesh3d(meshes.horn.clone()), MeshMaterial3d(meshes.brass.clone()), Transform::default()));
            });
        }
    }
}

fn tick_flare(
    time: Res<Time>,
    fog: Res<Foghorn>,
    mut commands: Commands,
    mut flares: Query<(Entity, &mut HornFlare, &GunStates)>,
    children: Query<&Children>,
    mut horns: Query<&mut Transform, With<HornMesh>>,
) {
    let dt = time.delta_secs();
    for (e, mut flare, states) in &mut flares {
        flare.age += dt;
        let t = (flare.age / FLARE_SECS).clamp(0.0, 1.0);
        let scale = 1.0 + fog.horn.flare * ops::sin(t * std::f32::consts::PI);
        for (name, barrel) in states.barrels() {
            if name != GUN {
                continue;
            }
            let Ok(kids) = children.get(barrel) else { continue };
            for child in kids.iter() {
                if let Ok(mut tf) = horns.get_mut(child) {
                    tf.scale = Vec3::splat(scale);
                }
            }
        }
        if flare.age >= FLARE_SECS {
            commands.entity(e).remove::<HornFlare>();
        }
    }
}

pub fn plugin(app: &mut App) {
    if let Some(fog) = Foghorn::load(crate::assets_dir()) {
        app.insert_resource(fog);
        app.add_systems(Startup, setup_meshes);
        app.add_systems(
            FixedUpdate,
            (ensure_mode, ai_mode, tick_stun, dress_waves, dress_horns, tick_flare, tick_waves, scale_spawned_fx)
                .chain()
                .in_set(crate::battle::Step::AlwaysOn)
                .in_set(crate::battle::BattleActive),
        );
        app.add_systems(Update, toggle.in_set(crate::battle::BattleActive));
    }
}

fn setup_meshes(mut commands: Commands, fog: Res<Foghorn>, mut meshes: ResMut<Assets<Mesh>>, mut mats: ResMut<Assets<StandardMaterial>>) {
    // Flat annulus (hole is empty geometry). Torus::new is (inner, outer); the old (1.0, RING_MINOR) call was reversed and bloated into discs.
    let ring = Annulus::new(RING_INNER, 1.0).mesh().resolution(72).build();
    commands.insert_resource(HornMeshes { ring: meshes.add(ring), horn: meshes.add(horn_mesh(&fog.horn)), brass: mats.add(brass_material()) });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_file_parses_ships_and_modes() {
        let fog = Foghorn::parse(&serde_json::json!({
            "reload": 10,
            "ai_high_beyond": 90,
            "visual": {"horn": {"length": 3.0, "bell_radius": 0.8, "flare": 0.2}},
            "low": {"range": 100, "peak_radius": 40, "hull": [4, 5]},
            "high": {"range": 200, "peak_radius": 12, "stun_time": 3, "stun_reload": 2},
            "ships": {
                "Ship_Navy_Frigate_Foghorn": {"pos": [0, 8, 2], "bank": 73},
                "Ship_B": {"pos": [1, 2, 3]}
            }
        }));
        assert_eq!(fog.reload, 10.0);
        assert_eq!(fog.ai_high_beyond, 90.0);
        assert_eq!((fog.low.range, fog.low.peak_radius, fog.low.hull), (100.0, 40.0, [4.0, 5.0]));
        assert_eq!((fog.high.range, fog.high.peak_radius, fog.high.stun_time, fog.high.stun_reload), (200.0, 12.0, 3.0, 2.0));
        assert!(fog.low.peak_radius > fog.high.peak_radius);
        assert_eq!((fog.horn.length, fog.horn.bell_radius, fog.horn.flare), (3.0, 0.8, 0.2));
        assert_eq!(fog.muzzles, vec![crate::data::conv(0.0, 3.0, 0.0)], "an omitted muzzle sits on the bell mouth");
        let a = &fog.ships["Ship_Navy_Frigate_Foghorn"];
        assert_eq!(a.pos, Some(crate::data::conv(0.0, 8.0, 2.0)));
        assert_eq!(a.bank, Some(73));
        let b = &fog.ships["Ship_B"];
        assert_eq!(b.pos, Some(crate::data::conv(1.0, 2.0, 3.0)));
        let empty = Foghorn::parse(&serde_json::json!({}));
        assert!(empty.ships.is_empty());
        assert_eq!(empty.thickness, 8.0);
        assert!(empty.low.peak_radius > empty.high.peak_radius);
        let variant = crate::data::Class { name: "Ship_Navy_Frigate_Foghorn".into(), ..crate::fixed_tests::synthetic_class() };
        let parent = crate::data::Class { name: "Ship_Navy_Frigate".into(), scene: Some("NavyFrigate".into()), ..crate::fixed_tests::synthetic_class() };
        assert!(fog.of(&variant).is_some(), "the variant class is fitted");
        assert!(fog.of(&parent).is_none(), "the base hull is not fitted");
    }

    #[test]
    fn the_packet_radius_peaks_at_mid_flight_and_the_rings_stay_staggered() {
        let low = default_low();
        let high = default_high();
        assert!(low.peak_radius > high.peak_radius);
        assert!(envelope(0.0).abs() < 1e-5 && envelope(1.0).abs() < 1e-5);
        assert!((envelope(0.5) - 1.0).abs() < 1e-5);
        assert!(envelope(0.25) < envelope(0.5) && (envelope(0.25) - envelope(0.75)).abs() < 1e-5);
        let mid = packet_radius(low.peak_radius, low.range * 0.5, low.range);
        let early = packet_radius(low.peak_radius, low.range * 0.15, low.range);
        assert!((mid - low.peak_radius).abs() < 1e-3);
        assert!(early > 0.0 && early < mid);
        assert_eq!(packet_radius(low.peak_radius, 0.0, low.range), 0.0);
        assert_eq!(packet_radius(low.peak_radius, low.range + 1.0, low.range), 0.0);
        assert_eq!(low.rings, 4);
        assert!(ring_flight(&low, 0.0, 0).is_none());
        assert!(ring_flight(&low, low.ring_gap * 0.5, 1).is_none(), "a later ring has not left the bell");
        let age = low.range / low.speed * 0.5 + 1.5 * low.ring_gap;
        let mut prev = f32::MAX;
        for i in 0..low.rings {
            let (dist, radius) = ring_flight(&low, age, i).expect("in flight");
            assert!(dist < prev, "ring {i} trails the one ahead of it");
            prev = dist;
            assert!((radius - packet_radius(low.peak_radius, dist, low.range)).abs() < 1e-4);
        }
        let step = low.speed * low.ring_gap;
        let (lead, _) = ring_flight(&low, age, 0).unwrap();
        let (next, _) = ring_flight(&low, age, 1).unwrap();
        assert!((lead - next - step).abs() < 1e-3);
        let past = low.ring_gap * 3.0 + low.range / low.speed + 0.05;
        assert!(ring_flight(&low, past, 3).is_none(), "a ring past max range is gone");
    }

    #[test]
    fn a_packet_hits_inside_its_current_disc_on_the_horizontal_plane() {
        let origin = Vec3::new(0.0, 6.0, 0.0);
        let dir = Vec3::NEG_Z;
        let dist = 80.0;
        let radius = 20.0;
        assert!(packet_hits(origin, dir, dist, radius, Vec3::new(0.0, 0.0, -80.0), 10.0), "dead ahead, height ignored");
        assert!(packet_hits(origin, dir, dist, radius, Vec3::new(25.0, 40.0, -80.0), 10.0), "the hull radius reaches a point inside the disc");
        assert!(!packet_hits(origin, dir, dist, radius, Vec3::new(40.0, 0.0, -80.0), 5.0), "outside the disc");
        assert!(!packet_hits(origin, dir, dist, radius, Vec3::new(0.0, 0.0, -140.0), 10.0), "the packet has not arrived");
        assert!(!packet_hits(origin, dir, 10.0, 4.0, Vec3::new(0.0, 0.0, -80.0), 10.0), "still short of the hull");
    }

    #[test]
    fn stun_scales_reload_only_while_it_lasts() {
        assert_eq!(reload_scale(None), 1.0);
        assert_eq!(reload_scale(Some(&Stun { left: 2.0, reload: 2.5 })), 2.5);
        assert_eq!(reload_scale(Some(&Stun { left: 0.0, reload: 2.5 })), 1.0);
    }

    fn initialize_system<M>(world: &mut World, sys: impl IntoSystem<(), (), M>) {
        let mut system = IntoSystem::into_system(sys);
        system.initialize(world);
    }

    #[test]
    fn foghorn_systems_initialize_without_query_conflicts() {
        let mut world = World::new();
        initialize_system(&mut world, tick_stun);
        initialize_system(&mut world, ensure_mode);
        initialize_system(&mut world, ai_mode);
        initialize_system(&mut world, toggle);
        initialize_system(&mut world, dress_waves);
        initialize_system(&mut world, dress_horns);
        initialize_system(&mut world, tick_flare);
        initialize_system(&mut world, tick_waves);
        initialize_system(&mut world, setup_meshes);
        initialize_system(&mut world, scale_spawned_fx);
    }

    fn mid_range_target() -> (crate::data::Class, Health) {
        use crate::data::Section;
        let hull = || Section { material: "Hull Wood".into(), hp: 200.0, vital: true, ..default() };
        let sail = || Section { material: "Sail Cloth".into(), hp: 100.0, vital: false, ..default() };
        let class = crate::data::Class {
            name: "Ship_Test".into(),
            sections: vec![hull(), hull(), sail()],
            sphere: (Vec3::ZERO, 10.0),
            radius: 10.0,
            ..crate::fixed_tests::synthetic_class()
        };
        let hp = Health { sections: vec![200.0, 200.0, 100.0], core: 200.0, destroyed: false };
        (class, hp)
    }

    #[test]
    fn mid_flight_disc_hits_a_raised_hull_and_both_modes_still_damage_it() {
        let fog = Foghorn::parse(&serde_json::json!({}));
        let origin = Vec3::ZERO;
        let dir = Vec3::NEG_Z;
        assert!(fog.low.peak_radius > fog.high.peak_radius);
        for high in [false, true] {
            let mode = fog.mode(high);
            let dist = mode.range * 0.5;
            let radius = packet_radius(mode.peak_radius, dist, mode.range);
            assert!((radius - mode.peak_radius).abs() < 1e-3, "mid-flight is the peak");
            let target = origin + dir * dist + Vec3::Y * 8.0;
            assert!(packet_hits(origin, dir, dist, radius, target, 10.0), "{} disc covers a raised hull", if high { "high" } else { "low" });
            let beside = origin + dir * dist + Vec3::X * (mode.peak_radius + 25.0);
            assert!(!packet_hits(origin, dir, dist, radius, beside, 10.0), "outside the peak disc");
            let (class, mut hp) = mid_range_target();
            let mut rng = SimRng::new(1);
            let damage = apply_wave_damage(&class, &mut hp, mode, 1.0, 0.0, &mut rng);
            assert!(damage > 0.0, "{} wave deals damage", if high { "high" } else { "low" });
            assert!(hp.sections[0] < 200.0 && hp.sections[1] < 200.0, "hull sections take a roll");
            assert!(hp.sections[2] < 100.0, "sail section takes a roll");
            if high {
                assert!(200.0 - hp.sections[0] >= mode.hull[0] - 0.5, "high hull is the lighter roll");
                assert!(100.0 - hp.sections[2] >= mode.cloth[0] - 0.5, "high frequency hurts cloth");
            } else {
                assert!(200.0 - hp.sections[0] >= mode.hull[0] - 0.5, "low frequency hurts hull");
            }
        }
    }

    #[test]
    fn the_horn_mesh_is_a_flared_bell_facing_forward() {
        use bevy::mesh::VertexAttributeValues;
        let horn = HornShape::default();
        let mesh = horn_mesh(&horn);
        let Some(VertexAttributeValues::Float32x3(pos)) = mesh.attribute(Mesh::ATTRIBUTE_POSITION) else { panic!("positions") };
        let Some(VertexAttributeValues::Float32x3(nor)) = mesh.attribute(Mesh::ATTRIBUTE_NORMAL) else { panic!("normals") };
        assert_eq!(pos.len(), nor.len());
        assert!(pos.len() > 50);
        let mut min_z = f32::MAX;
        let mut mouth_r = 0.0_f32;
        let mut throat_r = 0.0_f32;
        let mut foot_r = 0.0_f32;
        for p in pos {
            let r = (p[0] * p[0] + p[1] * p[1]).sqrt();
            min_z = min_z.min(p[2]);
            if (p[2] + horn.length).abs() < 0.05 {
                mouth_r = mouth_r.max(r);
            }
            if (p[2] + horn.length * 0.5).abs() < 0.2 {
                throat_r = throat_r.max(r);
            }
            if p[2].abs() < 0.08 {
                foot_r = foot_r.max(r);
            }
        }
        assert!((min_z + horn.length).abs() < 0.05, "the bell mouth is the forward end ({min_z})");
        assert!(mouth_r > horn.bell_radius * 0.9, "the mouth is the bell ({mouth_r})");
        assert!(throat_r > 0.0 && throat_r < mouth_r * 0.6, "the throat is narrower than the bell ({throat_r} vs {mouth_r})");
        assert!(foot_r > throat_r, "the mount is wider than the throat ({foot_r})");
        let widest = pos.iter().max_by(|a, b| (a[0] * a[0] + a[1] * a[1]).partial_cmp(&(b[0] * b[0] + b[1] * b[1])).unwrap()).unwrap();
        assert!(widest[2] < -horn.length * 0.8, "the widest ring is the bell, not the mount");
        for n in nor {
            let len = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
            assert!((len - 1.0).abs() < 1e-3, "unit normal {n:?}");
        }
        let Some(Indices::U32(idx)) = mesh.indices() else { panic!("indices") };
        let n = pos.len() as u32;
        assert!(idx.len() >= 3 && idx.len() % 3 == 0 && idx.iter().all(|i| *i < n));
    }
}
