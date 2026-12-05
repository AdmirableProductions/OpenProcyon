//! Not retail: a bow-mounted sonic Foghorn. Present only when the overlay has `data/foghorn.json`; without it nothing here runs.
//!
//! The gun uses the Nova cannon's `Non-Selectable Special Mount` slot type and turret model. It is added to the ships listed in
//! the file, not offered as an outfitting swap (that mount type cannot be swapped). A shot is a cone of expanding rings that
//! travel forward, not a shell: Low frequency knocks and slows, High frequency hurts sails and stuns gunners. Numbers are the
//! mod's; every value is provisional.
use std::collections::HashMap;
use std::path::Path;

use bevy::math::ops;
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
/// Unit annulus: outer radius 1, inner `RING_INNER`. Scaled by the cone radius so the centre is empty.
const RING_INNER: f32 = 0.97;
/// Starting ring radius (about a bow's width) so the first outlines are visible.
const RING_BOW: f32 = 5.0;
const PULSE_SECS: f32 = 0.2;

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

/// One frequency mode's cone, rings and effects.
#[derive(Clone, Debug, PartialEq)]
pub struct Mode {
    pub range: f32,
    pub speed: f32,
    /// Half-angle of the cone, degrees.
    pub cone: f32,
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
            cone: num(&v["cone"], d.cone).clamp(1.0, 89.0),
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
    fn cone_rad(&self) -> f32 {
        self.cone.to_radians()
    }
}

fn default_low() -> Mode {
    Mode {
        range: 200.0,
        speed: 55.0,
        cone: 40.0,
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
        cone: 18.0,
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
    pub thickness: f32,
    pub ai_high_beyond: f32,
    pub sound: (String, f32, f32),
    pub hit_sound: (String, f32, f32),
    pub impact_fx: String,
    pub impact_scale: f32,
    pub base: Option<String>,
    pub barrel: Option<String>,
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
            base: visual["base"].as_str().map(str::to_string),
            barrel: visual["barrel"].as_str().map(str::to_string),
            pivot: visual["pivot"].as_array().filter(|a| a.len() == 3).map(|a| crate::data::conv(num(&a[0], 0.0), num(&a[1], 0.0), num(&a[2], 0.0))).unwrap_or(Vec3::ZERO),
            muzzles: if muzzles.is_empty() { vec![crate::data::conv(0.0, 0.93, 2.42)] } else { muzzles },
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
        base: fog.base.clone(),
        barrel: fog.barrel.clone(),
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

/// One expanding ring of a wave.
#[derive(Component)]
struct Ring {
    delay: f32,
}

/// A Foghorn shot travelling forward as a cone of rings.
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
}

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
}

/// A point lies in the travelling front slab of a cone (the unflattened test, used by unit checks).
pub fn in_front(offset: Vec3, dir: Vec3, reach: f32, thick: f32, half: f32) -> bool {
    let along = offset.dot(dir);
    if along < (reach - thick).max(0.0) || along > reach || along <= 0.0 {
        return false;
    }
    let sideways = (offset - dir * along).length();
    sideways <= along * ops::tan(half)
}

/// Whether a ship's origin, plus a hull radius, is inside the wave front. The cone is horizontal so a raised muzzle does not miss.
pub fn wave_hits(origin: Vec3, dir: Vec3, reach: f32, thick: f32, half: f32, target: Vec3, radius: f32) -> bool {
    let dir = dir.with_y(0.0).normalize_or(Vec3::NEG_Z);
    let offset = (target - origin).with_y(0.0);
    let along = offset.dot(dir);
    let depth = thick.max(1.0) + radius;
    if along <= 0.0 || along < (reach - depth).max(0.0) || along > reach + radius {
        return false;
    }
    let sideways = (offset - dir * along).length();
    sideways <= along * ops::tan(half) + radius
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
        let reach = mode.speed * wave.age;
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
                if t <= 0.0 || t * mode.speed > mode.range {
                    *vis = Visibility::Hidden;
                    continue;
                }
                let dist = mode.speed * t;
                let radius = (dist * ops::tan(mode.cone_rad())).max(RING_BOW);
                *tf = Transform { translation: wave.dir * dist, rotation: face_dir(wave.dir), scale: Vec3::splat(radius) };
                *vis = Visibility::Inherited;
                if let Some(mut mat) = mats.get_mut(handle) {
                    tint(&mut mat, mode.color, mode.emissive, mode.alpha, travel_fade(dist, mode.range, mode.fade));
                }
            }
        }
        if reach > 0.0 {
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
                let radius = class.sphere.1.max(class.radius);
                if !wave_hits(wave.origin, wave.dir, reach, fog.thickness, mode.cone_rad(), at, radius) {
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

pub fn plugin(app: &mut App) {
    if let Some(fog) = Foghorn::load(crate::assets_dir()) {
        app.insert_resource(fog);
        app.add_systems(Startup, setup_meshes);
        app.add_systems(
            FixedUpdate,
            (ensure_mode, ai_mode, tick_stun, dress_waves, tick_waves, scale_spawned_fx).chain().in_set(crate::battle::Step::AlwaysOn).in_set(crate::battle::BattleActive),
        );
        app.add_systems(Update, toggle.in_set(crate::battle::BattleActive));
    }
}

fn setup_meshes(mut commands: Commands, mut meshes: ResMut<Assets<Mesh>>) {
    // Flat annulus (hole is empty geometry). Torus::new is (inner, outer); the old (1.0, RING_MINOR) call was reversed and bloated into discs.
    let ring = Annulus::new(RING_INNER, 1.0).mesh().resolution(72).build();
    commands.insert_resource(HornMeshes { ring: meshes.add(ring) });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_file_parses_ships_and_modes() {
        let fog = Foghorn::parse(&serde_json::json!({
            "reload": 10,
            "ai_high_beyond": 90,
            "low": {"range": 100, "cone": 40, "hull": [4, 5]},
            "high": {"range": 200, "stun_time": 3, "stun_reload": 2},
            "ships": {
                "Ship_A": {"pos": [0, 8, 2], "bank": 73},
                "Ship_B": {"pos": [1, 2, 3]}
            }
        }));
        assert_eq!(fog.reload, 10.0);
        assert_eq!(fog.ai_high_beyond, 90.0);
        assert_eq!((fog.low.range, fog.low.cone, fog.low.hull), (100.0, 40.0, [4.0, 5.0]));
        assert_eq!((fog.high.range, fog.high.stun_time, fog.high.stun_reload), (200.0, 3.0, 2.0));
        let a = &fog.ships["Ship_A"];
        assert_eq!(a.pos, Some(crate::data::conv(0.0, 8.0, 2.0)));
        assert_eq!(a.bank, Some(73));
        let b = &fog.ships["Ship_B"];
        assert_eq!(b.pos, Some(crate::data::conv(1.0, 2.0, 3.0)));
        assert!(Foghorn::parse(&serde_json::json!({})).ships.is_empty());
    }

    #[test]
    fn a_point_is_in_the_wave_front_cone() {
        let dir = Vec3::NEG_Z;
        let half = 45.0_f32.to_radians();
        assert!(in_front(Vec3::new(0.0, 0.0, -50.0), dir, 52.0, 8.0, half), "dead ahead on the front");
        assert!(!in_front(Vec3::new(0.0, 0.0, -50.0), dir, 40.0, 8.0, half), "the front has not reached it");
        assert!(!in_front(Vec3::new(80.0, 0.0, -50.0), dir, 52.0, 8.0, half), "outside a 45 degree cone");
        assert!(in_front(Vec3::new(10.0, 0.0, -50.0), dir, 52.0, 8.0, half), "inside the cone");
        assert!(!in_front(Vec3::new(0.0, 0.0, 10.0), dir, 52.0, 8.0, half), "behind the muzzle");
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
    fn mid_range_target_in_the_cone_takes_damage_in_both_modes() {
        let fog = Foghorn::parse(&serde_json::json!({}));
        let origin = Vec3::ZERO;
        let dir = Vec3::NEG_Z;
        for high in [false, true] {
            let mode = fog.mode(high);
            let mid = mode.range * 0.5;
            let target = origin + dir * mid + Vec3::Y * 8.0; // a raised hull origin must still be hit
            assert!(wave_hits(origin, dir, mid, fog.thickness, mode.cone_rad(), target, 10.0), "{} mid-range point is inside the cone", if high { "high" } else { "low" });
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
    fn a_raised_muzzle_still_hits_on_the_horizontal_cone() {
        let origin = Vec3::new(0.0, 6.0, 0.0);
        let dir = Vec3::NEG_Z;
        let target = Vec3::new(0.0, 0.0, -80.0);
        let half = 18.0_f32.to_radians();
        assert!(wave_hits(origin, dir, 80.0, 12.0, half, target, 13.0));
        assert!(!wave_hits(origin, dir, 40.0, 12.0, half, target, 13.0), "the front has not reached it");
        assert!(!wave_hits(origin, dir, 80.0, 12.0, half, Vec3::new(80.0, 0.0, -80.0), 5.0), "outside the cone");
    }
}
