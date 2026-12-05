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
use crate::fx::{self, FxLib};
use crate::{Joining, Scenario, Ship, Side};

/// Gun entry installed from `data/foghorn.json`.
pub const GUN: &str = "Gun_Foghorn";
/// Bullet entry the gun names (the shot itself is a [`Wave`], not a shell).
pub const BULLET: &str = "Bullet_Foghorn";

const BOW_BANKS: [usize; 9] = [73, 72, 74, 71, 70, 75, 76, 68, 67];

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
    pub ring_size: f32,
    pub color: Vec3,
    pub alpha: f32,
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
        range: 130.0,
        speed: 45.0,
        cone: 35.0,
        rings: 4,
        ring_gap: 0.18,
        ring_size: 0.35,
        color: Vec3::new(1.0, 0.72, 0.25),
        alpha: 0.35,
        hull: [12.0, 18.0],
        cloth: [8.0, 12.0],
        knock: 10.0,
        slow_time: 6.0,
        slow: 0.35,
        stun_time: 0.0,
        stun_reload: 1.0,
        sound: None,
    }
}
fn default_high() -> Mode {
    Mode {
        range: 230.0,
        speed: 95.0,
        cone: 12.0,
        rings: 5,
        ring_gap: 0.1,
        ring_size: 0.15,
        color: Vec3::new(0.55, 0.85, 1.0),
        alpha: 0.4,
        hull: [3.0, 6.0],
        cloth: [16.0, 22.0],
        knock: 2.0,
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
            hit_sound: sound(&v["hit_sound"], ("Damage_EtheriumShock_Wood".into(), 0.7, 500.0)),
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
    let mode = fog.mode(high);
    let (name, vol, max) = mode.sound.as_ref().unwrap_or(&fog.sound);
    sfx.write(Sfx { name: name.clone(), at: Some(from), vol: *vol, max: *max });
    if let (Some(n), Some(mg)) = (&g.muzzle_fx, mgt) {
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
    true
}

pub fn in_front(offset: Vec3, dir: Vec3, reach: f32, thick: f32, half: f32) -> bool {
    let along = offset.dot(dir);
    if along < (reach - thick).max(0.0) || along > reach || along <= 0.0 {
        return false;
    }
    let sideways = (offset - dir * along).length();
    sideways <= along * ops::tan(half)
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
        let mat = mats.add(StandardMaterial {
            base_color: Color::srgba(mode.color.x, mode.color.y, mode.color.z, mode.alpha),
            unlit: true,
            alpha_mode: AlphaMode::Blend,
            cull_mode: None,
            double_sided: true,
            ..default()
        });
        let mesh = meshes.ring.clone();
        commands
            .entity(e)
            .with_children(|c| {
                for i in 0..mode.rings {
                    c.spawn((Ring { delay: i as f32 * mode.ring_gap }, Mesh3d(mesh.clone()), MeshMaterial3d(mat.clone()), Transform::from_scale(Vec3::ZERO), Visibility::Hidden));
                }
            })
            .insert(Dressed);
    }
}

#[derive(Component)]
struct Dressed;

fn tick_waves(
    mut commands: Commands,
    time: Res<Time>,
    fog: Res<Foghorn>,
    lib: Res<Library>,
    difficulty: DamageScale,
    mut rng: ResMut<SimRng>,
    mut hits: MessageWriter<Hit>,
    mut sfx: MessageWriter<Sfx>,
    mut waves: Query<(Entity, &mut Wave, Option<&Children>)>,
    mut rings: Query<(&Ring, &mut Transform, &mut Visibility), Without<Ship>>,
    mut ships: Query<(Entity, &Transform, &Ship, &mut Health, &mut Drift, Option<&crate::campaign::MissionShip>, Option<&Stun>), (Without<Wave>, Without<Ring>)>,
    mut nets: Query<&mut crate::combat::Netted>,
) {
    let dt = time.delta_secs();
    for (e, mut wave, children) in &mut waves {
        let mode = fog.mode(wave.high).clone();
        wave.age += dt;
        let reach = mode.speed * wave.age;
        if let Some(children) = children {
            for child in children.iter() {
                let Ok((ring, mut tf, mut vis)) = rings.get_mut(child) else { continue };
                let t = wave.age - ring.delay;
                if t <= 0.0 || t * mode.speed > mode.range {
                    *vis = Visibility::Hidden;
                    continue;
                }
                let dist = mode.speed * t;
                let radius = (dist * ops::tan(mode.cone_rad())).max(0.4);
                let pos = wave.origin + wave.dir * dist;
                let rot = Quat::from_rotation_arc(Vec3::Y, wave.dir);
                *tf = Transform { translation: pos, rotation: rot, scale: Vec3::new(radius, mode.ring_size, radius) };
                *vis = Visibility::Inherited;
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
                if !in_front(at - wave.origin, wave.dir, reach, fog.thickness, mode.cone_rad()) {
                    continue;
                }
                let scale = difficulty.of(Some((wave.shooter, wave.side)), Some((se, ship.side)), false);
                let invuln = ms.map_or(0.0, |m| m.invuln);
                for k in 0..class.sections.len() {
                    let cloth = material_key(&class.sections[k].material) == "Cloth";
                    let [lo, hi] = if cloth { mode.cloth } else { mode.hull };
                    damage_section(class, &mut hp, k, lo * scale, hi * scale, invuln, &mut rng);
                }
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
        app.add_systems(FixedUpdate, (ensure_mode, ai_mode, tick_stun, dress_waves, tick_waves).chain().in_set(crate::battle::Step::AlwaysOn).in_set(crate::battle::BattleActive));
        app.add_systems(Update, toggle.in_set(crate::battle::BattleActive));
    }
}

fn setup_meshes(mut commands: Commands, mut meshes: ResMut<Assets<Mesh>>) {
    commands.insert_resource(HornMeshes { ring: meshes.add(Torus::new(0.85, 1.0)) });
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
    }
}
