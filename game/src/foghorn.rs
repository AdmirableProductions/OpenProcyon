//! Not retail: a bow-mounted sonic Foghorn. Present only when the overlay has `data/foghorn.json`; without it nothing here runs.
//!
//! The gun uses the Nova cannon's `Non-Selectable Special Mount` slot type. It is fitted only on the ship classes named in the
//! file (the bundled mod lists `extends` copies, so the retail hulls stay unchanged), not offered as an outfitting swap. The
//! turret is a procedural brass horn on an iron turntable, not a retail mesh. The drawn rings are a small packet; the hit disc is wider. A shot is a projectile packet of staggered rings whose radius swells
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
/// Unit annulus scaled by the visual radius. The hole is `1 - tube/peak`, so `ring_size` is the band's width at mid-flight.
const PULSE_SECS: f32 = 0.2;
/// How long the horn's scale kick lasts after a shot.
const FLARE_SECS: f32 = 0.22;
/// Placement lines from `install`, printed once Startup has a logger.
static PLACED: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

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
    /// Widest drawn ring, reached near mid-flight. The hit disc is `hit_radius`, which can be wider.
    pub peak_radius: f32,
    /// Widest gameplay disc. Missing from a file, it stays the mode default (not the drawn radius).
    pub hit_radius: f32,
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
            hit_radius: num(&v["hit_radius"], d.hit_radius).max(0.5),
            rings: u32n(&v["rings"], d.rings).clamp(1, 12),
            ring_gap: num(&v["ring_gap"], d.ring_gap).max(0.008),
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
        speed: 85.0,
        peak_radius: 7.0,
        hit_radius: 14.0,
        rings: 4,
        ring_gap: 0.026,
        ring_size: 0.65,
        color: Vec3::new(1.0, 0.55, 0.12),
        alpha: 0.95,
        emissive: 0.75,
        fade: 0.3,
        muzzle_pulse: 4.0,
        hull: [32.0, 48.0],
        cloth: [8.0, 14.0],
        knock: 70.0,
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
        speed: 135.0,
        peak_radius: 3.5,
        hit_radius: 8.0,
        rings: 4,
        ring_gap: 0.015,
        ring_size: 0.42,
        color: Vec3::new(0.15, 0.85, 1.0),
        alpha: 0.95,
        emissive: 0.9,
        fade: 0.3,
        muzzle_pulse: 2.5,
        hull: [6.0, 12.0],
        cloth: [36.0, 54.0],
        knock: 8.0,
        slow_time: 0.0,
        slow: 0.0,
        stun_time: 8.0,
        stun_reload: 2.5,
        sound: None,
    }
}

/// Not retail: a yawing horn turret in the gun's local frame. The turntable sits on the origin, which is the hardpoint,
/// so the barrel entity's traverse spins the whole horn. The barrel runs forward (−Z, the axis a retail barrel fires along).
/// The counterweight is an upright tank on the turntable, just aft of the elbow, and it stays inside the turntable's radius.
/// Lengths are world units.
#[derive(Clone, Debug, PartialEq)]
pub struct HornShape {
    /// Short vertical post, from the turntable up to the elbow.
    pub riser_height: f32,
    pub riser_radius: f32,
    /// Centreline radius of the quarter-turn from the riser into the barrel.
    pub elbow_radius: f32,
    pub barrel_length: f32,
    /// Radius of the barrel's narrow end (the bell is about twice as wide).
    pub barrel_radius: f32,
    pub bell_radius: f32,
    /// Iron bands along the barrel.
    pub flange_count: u32,
    /// Upright compressor tank on the turntable, aft of the elbow. Taller than the barrel is long behind the pivot.
    pub tank_height: f32,
    pub tank_radius: f32,
    /// Barrel and bell, sRGB 0..1. Default is aged brass `#B08D57`.
    pub colour: Vec3,
    /// Turntable, riser, bands and tank. Default is dark iron `#3A3A3A`.
    pub trim_colour: Vec3,
    /// Extra scale at the top of the firing pulse (0.10 grows the horn by 10%).
    pub flare: f32,
}

impl Default for HornShape {
    fn default() -> Self {
        // Barrel is about 0.7 of the previous 4.05. The tank stands on the turntable instead of a drum aft.
        HornShape {
            riser_height: 0.90,
            riser_radius: 0.28,
            elbow_radius: 0.48,
            barrel_length: 2.835,
            barrel_radius: 0.30,
            bell_radius: 0.60,
            flange_count: 2,
            tank_height: 1.69,
            tank_radius: 0.22,
            colour: brass(),
            trim_colour: iron(),
            flare: 0.10,
        }
    }
}

/// `#B08D57` aged brass, sRGB.
fn brass() -> Vec3 {
    Vec3::new(0xB0 as f32 / 255.0, 0x8D as f32 / 255.0, 0x57 as f32 / 255.0)
}

/// `#3A3A3A` dark iron, sRGB.
fn iron() -> Vec3 {
    Vec3::splat(0x3A as f32 / 255.0)
}

fn colour_of(v: &Value, default: Vec3) -> Vec3 {
    if let Some(s) = v.as_str().and_then(hex_colour) {
        return s;
    }
    color(v, default)
}

fn hex_colour(s: &str) -> Option<Vec3> {
    let s = s.trim().trim_start_matches('#');
    if s.len() != 6 {
        return None;
    }
    let n = u32::from_str_radix(s, 16).ok()?;
    Some(Vec3::new(((n >> 16) & 255) as f32 / 255.0, ((n >> 8) & 255) as f32 / 255.0, (n & 255) as f32 / 255.0))
}

impl HornShape {
    fn parse(v: &Value) -> HornShape {
        let d = HornShape::default();
        // `length` is the old single-axis horn: it still sets the barrel when `barrel_length` is absent.
        let barrel_length = if v.get("barrel_length").is_some() { num(&v["barrel_length"], d.barrel_length) } else { num(&v["length"], d.barrel_length) };
        let barrel_radius = num(&v["barrel_radius"], d.barrel_radius).clamp(0.05, 2.0);
        let mut bell = num(&v["bell_radius"], d.bell_radius).clamp(0.08, 4.0);
        if bell < barrel_radius * 1.6 {
            bell = barrel_radius * 2.0;
        }
        HornShape {
            riser_height: num(&v["riser_height"], d.riser_height).clamp(0.15, 4.0),
            riser_radius: num(&v["riser_radius"], d.riser_radius).clamp(0.05, 1.5),
            elbow_radius: num(&v["elbow_radius"], d.elbow_radius).clamp(0.15, 3.0),
            barrel_length: barrel_length.clamp(0.8, 16.0),
            barrel_radius,
            bell_radius: bell,
            flange_count: u32n(&v["flange_count"], d.flange_count).clamp(0, 6),
            tank_height: num(&v["tank_height"], d.tank_height).clamp(0.3, 4.0),
            tank_radius: num(&v["tank_radius"], d.tank_radius).clamp(0.06, 1.2),
            colour: v.get("colour").or_else(|| v.get("color")).map(|c| colour_of(c, d.colour)).unwrap_or(d.colour),
            trim_colour: v.get("trim_colour").or_else(|| v.get("trim_color")).map(|c| colour_of(c, d.trim_colour)).unwrap_or(d.trim_colour),
            flare: num(&v["flare"], d.flare).clamp(0.0, 0.5),
        }
    }

    /// Round turntable under the riser. Wider than the post and wider than the tank.
    pub fn base_radius(&self) -> f32 {
        (self.riser_radius * 2.8).max(self.tank_radius * 2.6)
    }

    /// Tank centre, aft of the pivot (+Z). The tank's rim stays inside the turntable.
    pub fn tank_aft(&self) -> f32 {
        (self.base_radius() - self.tank_radius - 0.04).max(0.05)
    }

    /// Centreline radius of the bend. Kept wider than the pipe so the elbow does not cut itself.
    pub fn elbow(&self) -> f32 {
        self.elbow_radius.max(self.barrel_radius * 1.5)
    }

    /// Barrel centreline, above the deck.
    pub fn barrel_height(&self) -> f32 {
        self.riser_height + self.elbow()
    }

    /// Bell mouth, forward of the turntable (game +Y, local −Z).
    pub fn mouth_forward(&self) -> f32 {
        self.elbow() + self.barrel_length
    }

    /// Bell mouth in the gun frame.
    pub fn mouth_local(&self) -> Vec3 {
        Vec3::new(0.0, self.barrel_height(), -self.mouth_forward())
    }
}

/// Where one listed ship carries the Foghorn.
#[derive(Clone, Debug, PartialEq)]
pub struct Fit {
    /// Added to the derived mount, ship frame (Bevy). Absent when the horn sits on the hardpoint itself.
    pub pos: Option<Vec3>,
    pub bank: Option<usize>,
    pub arc_deg: f32,
    pub layer: Option<String>,
    /// Not retail: hardpoint ids this horn replaces. A bare name is that mount. `@mortar` is the forward-most
    /// Nova or Star mortar. `@forward` is the forward-most remaining gun. `@forward_center` is the forward-most gun
    /// on the centreline. `@forward_pair` is the forward-most port/starboard pair of one gun type. Ties break by
    /// height (higher deck), then by name.
    pub replaces: Vec<String>,
    /// Tried when `replaces` matches nothing. The Navy Frigate asks for a centreline gun, then its bow med pair.
    pub else_replaces: Vec<String>,
    /// Labels containing any of these (case-insensitive) are not chosen. `2Deck` drops the lower gundeck.
    pub exclude: Vec<String>,
    /// Absolute mount in the ship frame, instead of the hardpoint position. The named hardpoints are still removed.
    /// Facing becomes forward and the arc is `arc_deg`, so a new bow mount does not keep a broadside gun's yaw.
    pub mount_pos: Option<Vec3>,
    /// Uniform scale of the horn mesh and its muzzle. 1 is the authored turret.
    pub scale: f32,
}

/// `data/foghorn.json`.
#[derive(Resource, Clone, Debug, PartialEq)]
pub struct Foghorn {
    pub reload: f32,
    pub points: u32,
    pub arc_deg: f32,
    /// Older files set this as the cone slab. Accepted so they still parse; the packet hit is the disc (`hit_radius`).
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
        let mouth = crate::data::conv(0.0, horn.mouth_forward(), horn.barrel_height());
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
            let replaces = s["replaces_hardpoints"].as_array().into_iter().flatten().filter_map(|v| v.as_str().map(str::to_string)).collect();
            let else_replaces = s["else_hardpoints"].as_array().into_iter().flatten().filter_map(|v| v.as_str().map(str::to_string)).collect();
            let exclude = s["exclude_hardpoints"].as_array().into_iter().flatten().filter_map(|v| v.as_str().map(str::to_string)).collect();
            let mount_pos = s["mount"]["pos"].as_array().filter(|a| a.len() == 3).map(|a| crate::data::conv(num(&a[0], 0.0), num(&a[1], 0.0), num(&a[2], 0.0)));
            ships.insert(
                name.clone(),
                Fit {
                    pos,
                    bank,
                    arc_deg: num(&s["arc_deg"], arc_deg).clamp(5.0, 180.0),
                    layer,
                    replaces,
                    else_replaces,
                    exclude,
                    mount_pos,
                    scale: num(&s["scale"], 0.62).clamp(0.2, 2.5),
                },
            );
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

/// Install the gun, the bullet and the listed mounts into a library loaded from the same overlay.
pub fn install(root: &Path, guns: &mut HashMap<String, GunDef>, bullets: &mut HashMap<String, BulletDef>, classes: &mut [Class]) {
    let Some(fog) = Foghorn::load(root) else { return };
    bullets.insert(BULLET.into(), bullet_def(&fog));
    guns.insert(GUN.into(), gun_def(&fog));
    let parents: Vec<(String, Vec<HardpointSeat>)> = classes.iter().map(|c| (c.name.clone(), seats_of(&c.mounts))).collect();
    for class in classes.iter_mut() {
        let Some(fit) = fog.of(class).cloned() else { continue };
        if fit.replaces.is_empty() {
            attach_at(class, &fit, fog.arc_deg);
            continue;
        }
        let Some(parent_id) = model_id(&class.glb) else {
            remember(format!("foghorn: {} has no parent model to read hardpoints from", class.name));
            continue;
        };
        let Some((_, mounts)) = parents.iter().find(|(name, _)| name == parent_id) else {
            remember(format!("foghorn: {} replaces hardpoints of {parent_id}, which is not loaded", class.name));
            continue;
        };
        if !take_hardpoints(class, mounts, &fit) {
            remember(format!("foghorn: {} could not place a horn from {:?}", class.name, fit.replaces));
        }
    }
}

/// Remove the resolved hardpoints from `class` and mount the horn there. `parent` is the hull the hardpoints were read from
/// (the retail ship). Returns whether a horn was fitted.
pub fn take_hardpoints(class: &mut Class, parent: &[HardpointSeat], fit: &Fit) -> bool {
    let offset = fit.pos.unwrap_or(Vec3::ZERO);
    let mut spec = fit.replaces.clone();
    let mut placed = derive_mount(parent, &spec, &fit.exclude, offset, fit.arc_deg);
    if placed.is_none() && spec.iter().any(|s| s == "@mortar") {
        spec = vec!["@forward".into(), "@forward".into()];
        placed = derive_mount(parent, &spec, &fit.exclude, offset, fit.arc_deg);
        if placed.is_some() {
            remember(format!("foghorn: {} has no Nova or Star mortar; the horn takes the two forward-most guns instead", class.name));
        }
    }
    if placed.is_none() && !fit.else_replaces.is_empty() {
        remember(format!("foghorn: {} could not use {:?}; trying {:?}", class.name, fit.replaces, fit.else_replaces));
        spec = fit.else_replaces.clone();
        placed = derive_mount(parent, &spec, &fit.exclude, offset, fit.arc_deg);
    }
    let Some(mut placed) = placed else { return false };
    if let Some(pos) = fit.mount_pos {
        placed.pos = pos;
        placed.rot = Quat::IDENTITY;
        placed.arc = fit.arc_deg.to_radians();
    }
    class.mounts.retain(|m| !placed.removed.iter().any(|label| label == &m.label));
    let layer = fit.layer.as_ref().and_then(|layer| class.sections.iter().position(|s| &s.layer == layer));
    // Library load runs before the log plugin exists, so the line is kept and printed from `log_placements`.
    remember(format!("foghorn: {} replaces {:?} at {:?}", class.name, placed.removed, placed.pos));
    class.mounts.push(Mount {
        pos: placed.pos,
        rot: placed.rot,
        arc: placed.arc,
        gun: GUN.into(),
        bank: fit.bank.unwrap_or(placed.bank),
        parent: layer.or(placed.parent),
        label: "Foghorn".into(),
    });
    true
}

/// The ship folder a class's `model.glb` lives in (`ships/<id>/model.glb`).
fn model_id(glb: &str) -> Option<&str> {
    let rest = glb.strip_prefix("ships/")?;
    let (id, file) = rest.split_once('/')?;
    (file == "model.glb").then_some(id)
}

/// One parent hardpoint the horn may replace. `pos` is the ship frame (Bevy).
#[derive(Clone, Debug)]
pub struct HardpointSeat {
    pub label: String,
    pub gun: String,
    pub pos: Vec3,
    pub rot: Quat,
    pub arc: f32,
    pub bank: usize,
    pub parent: Option<usize>,
}

/// Where the horn ends up, and which hardpoints it took.
#[derive(Clone, Debug)]
pub struct DerivedMount {
    pub pos: Vec3,
    pub rot: Quat,
    pub arc: f32,
    pub bank: usize,
    pub parent: Option<usize>,
    pub removed: Vec<String>,
}

fn is_mortar(gun: &str) -> bool {
    matches!(crate::data::GunFamily::of(gun), crate::data::GunFamily::NovaMortar | crate::data::GunFamily::StarMortar)
}

fn kept<'a>(seats: &[&'a HardpointSeat], exclude: &[String]) -> Vec<&'a HardpointSeat> {
    seats.iter().copied().filter(|s| !exclude.iter().any(|e| s.label.to_ascii_lowercase().contains(&e.to_ascii_lowercase()))).collect()
}

/// A gun this close to the centreline (ship x, Bevy x) is a bow chaser, not one of a broadside pair.
const CENTERLINE: f32 = 0.35;

/// Forward is −Z (game +Y). A tie takes the higher deck (larger Y), then the name, so the choice does not follow load order.
fn forward_most(seats: &[&HardpointSeat]) -> Option<usize> {
    seats.iter().enumerate().min_by(|(_, a), (_, b)| a.pos.z.total_cmp(&b.pos.z).then_with(|| b.pos.y.total_cmp(&a.pos.y)).then_with(|| a.label.cmp(&b.label))).map(|(i, _)| i)
}

/// A port/starboard pair: one gun type, opposite sides, the same station and deck.
fn mirrored(a: &HardpointSeat, b: &HardpointSeat) -> bool {
    if a.gun != b.gun || a.pos.x * b.pos.x >= 0.0 {
        return false;
    }
    (a.pos.x.abs() - b.pos.x.abs()).abs() <= 0.75 && (a.pos.z - b.pos.z).abs() <= 1.5 && (a.pos.y - b.pos.y).abs() <= 1.5
}

fn best_pair<'a>(pool: &[&'a HardpointSeat], exclude: &[String]) -> Option<(&'a HardpointSeat, &'a HardpointSeat)> {
    let seats = kept(pool, exclude);
    let mut best: Option<(&HardpointSeat, &HardpointSeat)> = None;
    for i in 0..seats.len() {
        for j in (i + 1)..seats.len() {
            if !mirrored(seats[i], seats[j]) {
                continue;
            }
            let (star, port) = if seats[i].pos.x > seats[j].pos.x { (seats[i], seats[j]) } else { (seats[j], seats[i]) };
            let better = best.is_none_or(|(a, b)| {
                let z = star.pos.z.min(port.pos.z);
                let y = star.pos.y.max(port.pos.y);
                let old_z = a.pos.z.min(b.pos.z);
                let old_y = a.pos.y.max(b.pos.y);
                z.total_cmp(&old_z).then_with(|| old_y.total_cmp(&y)).then_with(|| star.label.cmp(&a.label)).is_lt()
            });
            if better {
                best = Some((star, port));
            }
        }
    }
    best
}

/// Not retail: pick `spec` out of `seats` and build the horn mount. One seat keeps that mount's facing and arc.
/// Two or more sit at their midpoint, facing forward (−Z), with `arc_deg`. `offset` is added in the ship frame.
/// `exclude` drops labels that contain one of its strings (`2Deck`).
pub fn derive_mount(seats: &[HardpointSeat], spec: &[String], exclude: &[String], offset: Vec3, arc_deg: f32) -> Option<DerivedMount> {
    let mut pool: Vec<&HardpointSeat> = seats.iter().collect();
    let mut chosen: Vec<&HardpointSeat> = Vec::new();
    for token in spec {
        if token == "@forward_pair" {
            let (star, port) = best_pair(&pool, exclude)?;
            let star_at = pool.iter().position(|s| s.label == star.label)?;
            chosen.push(pool.remove(star_at));
            let port_at = pool.iter().position(|s| s.label == port.label)?;
            chosen.push(pool.remove(port_at));
            continue;
        }
        let open = kept(&pool, exclude);
        let index = if token == "@forward" {
            forward_most(&open).and_then(|i| pool.iter().position(|s| s.label == open[i].label))
        } else if token == "@forward_center" {
            let centre: Vec<&HardpointSeat> = open.iter().copied().filter(|s| s.pos.x.abs() <= CENTERLINE).collect();
            forward_most(&centre).and_then(|i| pool.iter().position(|s| s.label == centre[i].label))
        } else if token == "@mortar" {
            let mortars: Vec<&HardpointSeat> = open.iter().copied().filter(|s| is_mortar(&s.gun)).collect();
            forward_most(&mortars).and_then(|i| pool.iter().position(|s| s.label == mortars[i].label))
        } else {
            pool.iter().position(|s| s.label == token.as_str())
        };
        let index = index?;
        chosen.push(pool.remove(index));
    }
    if chosen.is_empty() {
        return None;
    }
    let removed = chosen.iter().map(|s| s.label.clone()).collect();
    if chosen.len() == 1 {
        let seat = chosen[0];
        return Some(DerivedMount { pos: seat.pos + offset, rot: seat.rot, arc: seat.arc, bank: seat.bank, parent: seat.parent, removed });
    }
    let pos = chosen.iter().map(|s| s.pos).sum::<Vec3>() / chosen.len() as f32 + offset;
    let parent = forward_most(&chosen).and_then(|i| chosen[i].parent);
    let bank = chosen.iter().map(|s| s.bank).min().unwrap_or(0);
    Some(DerivedMount { pos, rot: Quat::IDENTITY, arc: arc_deg.to_radians(), bank, parent, removed })
}

fn remember(line: String) {
    if let Ok(mut lines) = PLACED.lock() {
        lines.push(line);
    }
}

/// Printed from Startup, after the log plugin exists. `install` runs while the library loads, which is earlier.
fn log_placements() {
    let Ok(mut lines) = PLACED.lock() else { return };
    for line in lines.drain(..) {
        info!("{line}");
    }
}

fn seats_of(mounts: &[Mount]) -> Vec<HardpointSeat> {
    mounts
        .iter()
        .filter(|m| m.gun != GUN)
        .map(|m| HardpointSeat { label: m.label.clone(), gun: m.gun.clone(), pos: m.pos, rot: m.rot, arc: m.arc, bank: m.bank, parent: m.parent })
        .collect()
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

fn attach_at(class: &mut Class, fit: &Fit, _default_arc: f32) {
    if class.mounts.iter().any(|m| m.gun == GUN) {
        return;
    }
    let pos = fit.pos.unwrap_or(class.tow_points[1] + Vec3::Y * 1.2);
    let used: Vec<usize> = class.mounts.iter().map(|m| m.bank).collect();
    let bank = fit.bank.filter(|b| *b < 80 && !used.contains(b)).or_else(|| BOW_BANKS.into_iter().find(|b| !used.contains(b))).unwrap_or(73);
    let parent =
        fit.layer.as_ref().and_then(|layer| class.sections.iter().position(|s| s.layer == *layer)).or_else(|| crate::collision::nearest_section(class, &Transform::IDENTITY, pos));
    class.mounts.push(Mount { pos, rot: Quat::IDENTITY, arc: fit.arc_deg.to_radians(), gun: GUN.into(), bank, parent, label: "Foghorn".into() });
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
    ring_low: Handle<Mesh>,
    ring_high: Handle<Mesh>,
    horn: Handle<Mesh>,
    trim: Handle<Mesh>,
    paint: Handle<StandardMaterial>,
    trim_paint: Handle<StandardMaterial>,
}

/// Scale kick on the ship that just fired. The horn child reads it.
#[derive(Component)]
struct HornFlare {
    age: f32,
}
/// The procedural horn mesh, a child of the gun's barrel so it pitches with it. `scale` is the ship's mount scale.
#[derive(Component)]
struct HornMesh {
    scale: f32,
}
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

/// One staggered ring: distance along the shot and its hit radius. `None` before it leaves the bell or after max range.
/// The drawn ring uses `peak_radius`; this disc is `hit_radius`.
pub fn ring_flight(mode: &Mode, age: f32, index: u32) -> Option<(f32, f32)> {
    let t = age - index as f32 * mode.ring_gap;
    if t <= 0.0 {
        return None;
    }
    let dist = mode.speed * t;
    if dist <= 0.0 || dist > mode.range {
        return None;
    }
    Some((dist, packet_radius(mode.hit_radius, dist, mode.range)))
}

/// The packet disc on the horizontal plane: centre plus current radius, grown by the target's hull radius. Height is ignored,
/// so a raised muzzle still meets a hull.
pub fn packet_hits(origin: Vec3, dir: Vec3, dist: f32, radius: f32, target: Vec3, hull: f32) -> bool {
    let dir = dir.with_y(0.0).normalize_or(Vec3::NEG_Z);
    let center = origin.with_y(0.0) + dir * dist;
    (target.with_y(0.0) - center).length() <= radius.max(0.0) + hull.max(0.0)
}

fn is_cloth(class: &crate::data::Class, k: usize) -> bool {
    material_key(&class.sections[k].material) == "Cloth"
}

/// The living section of `cloth` with the most hit points left. One shell strikes one section; the fullest is the one still in the fight.
fn fullest_section(class: &crate::data::Class, hp: &Health, cloth: bool) -> Option<usize> {
    (0..class.sections.len()).filter(|&k| k < hp.sections.len() && is_cloth(class, k) == cloth && hp.sections[k] > 0.0).max_by(|&a, &b| hp.sections[a].total_cmp(&hp.sections[b]))
}

/// Apply one packet. `hull` and `cloth` are each a single shell-style roll, in the same hit points as a cannon, and each lands on one section.
/// Returns the hit points actually removed. Not retail.
pub fn apply_wave_damage(class: &crate::data::Class, hp: &mut Health, mode: &Mode, scale: f32, invuln: f32, rng: &mut SimRng) -> f32 {
    let before_core = hp.core;
    let before_secs = hp.sections.clone();
    for (cloth, range) in [(false, mode.hull), (true, mode.cloth)] {
        let Some(k) = fullest_section(class, hp, cloth) else { continue };
        damage_section(class, hp, k, range[0] * scale, range[1] * scale, invuln, rng);
    }
    let sections: f32 = before_secs.iter().zip(&hp.sections).map(|(was, now)| (was - now).max(0.0)).sum();
    sections + (before_core - hp.core).max(0.0)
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
        let mesh = if wave.high { meshes.ring_high.clone() } else { meshes.ring_low.clone() };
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
                    "foghorn hit once"
                );
                apply_knock(&mut drift.0, wave.dir, mode.knock);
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

/// Not retail: knock is a drift velocity (world units per second) added whole along the shot. The sail pass damps drift at
/// 2/s, so the hull coasts about `knock / 2` units. Mass is not in it: a frigate and a man-o-war take the same shove.
pub fn apply_knock(drift: &mut Vec3, dir: Vec3, knock: f32) {
    if knock <= 0.0 {
        return;
    }
    let dir = dir.with_y(0.0).normalize_or(Vec3::NEG_Z);
    *drift += dir * knock;
}

/// One swept tube (a lathe along a polyline). A path in the YZ plane keeps a stable ring: starboard is +X.
struct Tube {
    pos: Vec<[f32; 3]>,
    nor: Vec<[f32; 3]>,
    uv: Vec<[f32; 2]>,
    idx: Vec<u32>,
}

impl Tube {
    fn new() -> Self {
        Tube { pos: Vec::new(), nor: Vec::new(), uv: Vec::new(), idx: Vec::new() }
    }

    /// Sweep a circle of the given radius along `samples`. Returns the first vertex of the first ring.
    fn sweep(&mut self, samples: &[(Vec3, f32)], around: usize) -> u32 {
        let n = samples.len();
        if n < 2 || around < 3 {
            return self.pos.len() as u32;
        }
        let row = (around + 1) as u32;
        let base = self.pos.len() as u32;
        for i in 0..n {
            let prev = if i == 0 { 0 } else { i - 1 };
            let next = if i + 1 == n { i } else { i + 1 };
            let span = samples[next].0 - samples[prev].0;
            let t = span.normalize_or(Vec3::Y);
            let bend = Vec3::X.cross(t).normalize_or(Vec3::Y);
            let side = t.cross(bend).normalize_or(Vec3::X);
            let ds = span.length().max(1e-4);
            let dr = samples[next].1 - samples[prev].1;
            let (center, r) = samples[i];
            let v = i as f32 / (n - 1) as f32;
            for j in 0..=around {
                let a = j as f32 / around as f32 * std::f32::consts::TAU;
                let (c, s) = (ops::cos(a), ops::sin(a));
                let radial = side * c + bend * s;
                self.pos.push((center + radial * r).to_array());
                self.nor.push((radial * ds - t * dr).normalize_or(radial).to_array());
                self.uv.push([j as f32 / around as f32, v]);
            }
        }
        for i in 0..(n as u32 - 1) {
            for j in 0..around as u32 {
                let a = base + i * row + j;
                self.idx.extend([a, a + row, a + 1, a + 1, a + row, a + row + 1]);
            }
        }
        base
    }

    /// Close a ring with a disc. `flip` turns the cap normal over.
    fn cap(&mut self, center: Vec3, normal: Vec3, ring: u32, around: usize, flip: bool) {
        let c = self.pos.len() as u32;
        self.pos.push(center.to_array());
        self.nor.push(normal.normalize_or(Vec3::Y).to_array());
        self.uv.push([0.5, 0.5]);
        for j in 0..around as u32 {
            let (a, b) = (ring + j, ring + j + 1);
            if flip {
                self.idx.extend([c, b, a]);
            } else {
                self.idx.extend([c, a, b]);
            }
        }
    }

    fn mesh(self) -> Mesh {
        let mut mesh = Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::default());
        mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, self.pos);
        mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, self.nor);
        mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, self.uv);
        mesh.insert_indices(Indices::U32(self.idx));
        mesh
    }
}

fn push(path: &mut Vec<(Vec3, f32)>, p: Vec3, r: f32) {
    path.push((p, r.max(0.02)));
}

/// Brass skin: quarter-torus elbow at the top of the riser, then the barrel widening to the bell. The turntable is the origin.
fn brass_path(h: &HornShape) -> Vec<(Vec3, f32)> {
    let mut p = Vec::new();
    let rr = h.riser_radius;
    let br = h.barrel_radius;
    let bell = h.bell_radius.max(br * 1.6);
    let eh = h.elbow();
    let rh = h.riser_height;
    let bl = h.barrel_length;
    let steps = 8;
    for i in 0..=steps {
        let th = i as f32 / steps as f32 * std::f32::consts::FRAC_PI_2;
        let c = Vec3::new(0.0, rh, -eh) + Vec3::new(0.0, eh * ops::sin(th), eh * ops::cos(th));
        let rad = rr + (br - rr) * (i as f32 / steps as f32);
        push(&mut p, c, rad);
    }
    let segs = 14;
    for i in 1..segs {
        let u = i as f32 / segs as f32;
        let z = -eh - bl * u;
        let rad = br + (bell - br) * ops::powf(u, 1.35);
        push(&mut p, Vec3::new(0.0, rh + eh, z), rad);
    }
    let mouth = Vec3::new(0.0, rh + eh, -eh - bl);
    push(&mut p, mouth + Vec3::new(0.0, 0.0, 0.06), bell);
    push(&mut p, mouth, bell * 1.04);
    p
}

/// Iron: a squat riser on a round turntable. The yaw pivot is the origin, under the barrel.
fn pedestal_path(h: &HornShape) -> Vec<(Vec3, f32)> {
    let mut p = Vec::new();
    let rr = h.riser_radius;
    let foot = h.base_radius();
    let rh = h.riser_height;
    push(&mut p, Vec3::ZERO, foot);
    push(&mut p, Vec3::new(0.0, 0.05, 0.0), foot);
    push(&mut p, Vec3::new(0.0, 0.09, 0.0), foot * 0.72);
    push(&mut p, Vec3::new(0.0, 0.14, 0.0), rr * 1.2);
    push(&mut p, Vec3::new(0.0, rh * 0.55, 0.0), rr);
    push(&mut p, Vec3::new(0.0, rh, 0.0), rr);
    p
}

/// Iron tank standing on the turntable, just aft of the elbow. Its rim stays inside `base_radius`.
fn tank_path(h: &HornShape) -> Vec<(Vec3, f32)> {
    let r = h.tank_radius.max(0.08);
    let z = h.tank_aft();
    let top = h.tank_height.max(h.barrel_height() + 0.15);
    vec![
        (Vec3::new(0.0, 0.06, z), r),
        (Vec3::new(0.0, 0.12, z), r * 0.92),
        (Vec3::new(0.0, top * 0.7, z), r * 0.92),
        (Vec3::new(0.0, top * 0.94, z), r * 0.84),
        (Vec3::new(0.0, top, z), r * 0.32),
    ]
}

/// Iron bands on the barrel, each a short raised ring. Not part of the brass sweep, so they can take the trim colour.
fn band_paths(h: &HornShape) -> Vec<Vec<(Vec3, f32)>> {
    let n = h.flange_count;
    if n == 0 {
        return Vec::new();
    }
    let eh = h.elbow();
    let bl = h.barrel_length;
    let br = h.barrel_radius;
    let bell = h.bell_radius.max(br * 1.6);
    let y = h.barrel_height();
    (0..n)
        .map(|i| {
            let u = (i as f32 + 1.0) / (n as f32 + 1.0);
            let z = -eh - bl * u;
            let rad = (br + (bell - br) * ops::powf(u, 1.35)) * 1.2;
            vec![(Vec3::new(0.0, y, z + 0.055), rad), (Vec3::new(0.0, y, z), rad * 1.05), (Vec3::new(0.0, y, z - 0.055), rad)]
        })
        .collect()
}

/// The open bore, swept on its own so the bell lip stays square to the barrel.
fn bore_path(h: &HornShape) -> Vec<(Vec3, f32)> {
    let bell = h.bell_radius.max(h.barrel_radius * 1.6);
    let mouth = h.mouth_local();
    let back = Vec3::new(0.0, 0.0, h.barrel_length * 0.2);
    vec![(mouth, bell * 0.78), (mouth + back, bell * 0.5), (mouth + back + Vec3::new(0.0, 0.0, h.barrel_length * 0.06), h.barrel_radius * 0.72)]
}

/// Brass barrel and bell, and the iron turntable, tank and bands. The pivot is the turntable.
fn horn_parts(h: &HornShape) -> (Mesh, Mesh) {
    const AROUND: usize = 24;
    let mut brass = Tube::new();
    let path = brass_path(h);
    let first = brass.sweep(&path, AROUND);
    brass.cap(path[0].0, Vec3::NEG_Y, first, AROUND, true);
    brass.sweep(&bore_path(h), AROUND);
    let mut iron = Tube::new();
    let foot = iron.sweep(&pedestal_path(h), AROUND);
    iron.cap(Vec3::ZERO, Vec3::NEG_Y, foot, AROUND, true);
    iron.sweep(&tank_path(h), AROUND);
    for band in band_paths(h) {
        iron.sweep(&band, AROUND);
    }
    (brass.mesh(), iron.mesh())
}

fn metal(colour: Vec3, metallic: f32, roughness: f32) -> StandardMaterial {
    StandardMaterial {
        base_color: Color::srgb(colour.x, colour.y, colour.z),
        metallic,
        perceptual_roughness: roughness,
        reflectance: 0.5,
        double_sided: true,
        cull_mode: None,
        ..default()
    }
}

/// Hang the horn on each Foghorn barrel and put the muzzle at the scaled bell. A refit spawns a new barrel, so a barrel
/// without the marker is dressed again.
fn dress_horns(
    fog: Res<Foghorn>,
    lib: Res<Library>,
    mut commands: Commands,
    meshes: Option<Res<HornMeshes>>,
    ships: Query<(&Ship, &GunStates)>,
    children: Query<&Children>,
    fitted: Query<(), With<HornFitted>>,
    mut parts: Query<&mut Transform, (With<crate::combat::GunPart>, Without<HornMesh>)>,
) {
    let Some(meshes) = meshes else { return };
    for (ship, states) in &ships {
        let Some(class) = lib.classes.get(ship.class) else { continue };
        let Some(fit) = fog.of(class) else { continue };
        let mouth = fog.horn.mouth_local() * fit.scale;
        for (name, barrel) in states.barrels() {
            if name != GUN || fitted.get(barrel).is_ok() {
                continue;
            }
            commands.entity(barrel).insert(HornFitted).with_children(|c| {
                let scale = Transform::from_scale(Vec3::splat(fit.scale));
                c.spawn((HornMesh { scale: fit.scale }, Mesh3d(meshes.horn.clone()), MeshMaterial3d(meshes.paint.clone()), scale));
                c.spawn((HornMesh { scale: fit.scale }, Mesh3d(meshes.trim.clone()), MeshMaterial3d(meshes.trim_paint.clone()), scale));
            });
            let Ok(kids) = children.get(barrel) else { continue };
            for child in kids.iter() {
                if let Ok(mut tf) = parts.get_mut(child) {
                    tf.translation = mouth;
                }
            }
        }
    }
}

fn tick_flare(
    time: Res<Time>,
    fog: Res<Foghorn>,
    mut commands: Commands,
    mut flares: Query<(Entity, &mut HornFlare, &GunStates)>,
    children: Query<&Children>,
    mut horns: Query<(&HornMesh, &mut Transform)>,
) {
    let dt = time.delta_secs();
    for (e, mut flare, states) in &mut flares {
        flare.age += dt;
        let t = (flare.age / FLARE_SECS).clamp(0.0, 1.0);
        let pulse = 1.0 + fog.horn.flare * ops::sin(t * std::f32::consts::PI);
        for (name, barrel) in states.barrels() {
            if name != GUN {
                continue;
            }
            let Ok(kids) = children.get(barrel) else { continue };
            for child in kids.iter() {
                if let Ok((horn, mut tf)) = horns.get_mut(child) {
                    tf.scale = Vec3::splat(horn.scale * pulse);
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
        app.add_systems(Startup, (log_placements, setup_meshes));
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

/// Outer radius 1. The hole leaves a band of `tube/peak`, which becomes `tube` world units when the ring is scaled to `peak`.
fn ring_annulus(peak: f32, tube: f32) -> Mesh {
    let frac = (tube / peak.max(tube + 0.2)).clamp(0.08, 0.4);
    Annulus::new((1.0 - frac).clamp(0.55, 0.92), 1.0).mesh().resolution(72).build()
}

fn setup_meshes(mut commands: Commands, fog: Res<Foghorn>, mut meshes: ResMut<Assets<Mesh>>, mut mats: ResMut<Assets<StandardMaterial>>) {
    let (horn, trim) = horn_parts(&fog.horn);
    // Aged brass, moderately rough. The fittings are darker and duller.
    commands.insert_resource(HornMeshes {
        ring_low: meshes.add(ring_annulus(fog.low.peak_radius, fog.low.ring_size)),
        ring_high: meshes.add(ring_annulus(fog.high.peak_radius, fog.high.ring_size)),
        horn: meshes.add(horn),
        trim: meshes.add(trim),
        paint: mats.add(metal(fog.horn.colour, 0.84, 0.44)),
        trim_paint: mats.add(metal(fog.horn.trim_colour, 0.62, 0.62)),
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_file_parses_ships_and_modes() {
        let fog = Foghorn::parse(&serde_json::json!({
            "reload": 10,
            "ai_high_beyond": 90,
            "visual": {"horn": {"barrel_length": 4.0, "bell_radius": 0.9, "barrel_radius": 0.4, "flare": 0.2, "colour": "#B3261E"}},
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
        assert_eq!((fog.horn.barrel_length, fog.horn.bell_radius, fog.horn.barrel_radius, fog.horn.flare), (4.0, 0.9, 0.4, 0.2));
        assert!((fog.horn.colour - Vec3::new(0xB3 as f32 / 255.0, 0x26 as f32 / 255.0, 0x1E as f32 / 255.0)).length() < 1e-3);
        assert_eq!(fog.muzzles, vec![crate::data::conv(0.0, fog.horn.mouth_forward(), fog.horn.barrel_height())], "an omitted muzzle sits on the bell mouth");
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
        assert!(low.hit_radius > low.peak_radius && high.hit_radius > high.peak_radius, "the hit disc is wider than the drawn packet");
        assert!(low.speed * low.ring_gap * 3.0 < 10.0, "the four rings sit in a short packet");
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
            assert!((radius - packet_radius(low.hit_radius, dist, low.range)).abs() < 1e-4, "the flight disc is the hit radius");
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
        initialize_system(&mut world, log_placements);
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
    fn one_packet_rolls_each_material_once() {
        use crate::data::Section;
        let hull = || Section { material: "Hull Wood".into(), hp: 500.0, vital: true, ..default() };
        let sail = || Section { material: "Sail Cloth".into(), hp: 200.0, vital: false, ..default() };
        let class = crate::data::Class {
            name: "Ship_Pirate_Schooner".into(),
            sections: vec![hull(), hull(), hull(), hull(), sail(), sail(), sail()],
            ..crate::fixed_tests::synthetic_class()
        };
        let mut hp = Health { sections: vec![500.0, 500.0, 500.0, 500.0, 200.0, 200.0, 200.0], core: 400.0, destroyed: false };
        let mode = default_low();
        let mut rng = SimRng::new(4);
        let damage = apply_wave_damage(&class, &mut hp, &mode, 1.0, 0.0, &mut rng);
        let hurt_hull = hp.sections[..4].iter().filter(|h| **h < 500.0).count();
        let hurt_sail = hp.sections[4..].iter().filter(|h| **h < 200.0).count();
        assert_eq!((hurt_hull, hurt_sail), (1, 1), "a packet is one hull hit and one sail hit");
        assert!(damage + 0.5 >= mode.hull[0] + mode.cloth[0] && damage <= mode.hull[1] + mode.cloth[1] + 0.5, "the total is the two rolls, not one per section ({damage})");
    }

    #[test]
    fn mid_flight_disc_hits_a_raised_hull_and_both_modes_still_damage_it() {
        let fog = Foghorn::parse(&serde_json::json!({}));
        let origin = Vec3::ZERO;
        let dir = Vec3::NEG_Z;
        assert!(fog.low.peak_radius > fog.high.peak_radius);
        assert!(fog.low.hit_radius > fog.low.peak_radius);
        for high in [false, true] {
            let mode = fog.mode(high);
            let dist = mode.range * 0.5;
            let drawn = packet_radius(mode.peak_radius, dist, mode.range);
            let radius = packet_radius(mode.hit_radius, dist, mode.range);
            assert!((drawn - mode.peak_radius).abs() < 1e-3, "mid-flight is the visual peak");
            assert!(radius > drawn, "gameplay reaches past the drawn ring");
            let target = origin + dir * dist + Vec3::Y * 8.0;
            assert!(packet_hits(origin, dir, dist, radius, target, 10.0), "{} disc covers a raised hull", if high { "high" } else { "low" });
            let beside = origin + dir * dist + Vec3::X * (mode.hit_radius + 25.0);
            assert!(!packet_hits(origin, dir, dist, radius, beside, 10.0), "outside the hit disc");
            let (class, mut hp) = mid_range_target();
            let mut rng = SimRng::new(1);
            let damage = apply_wave_damage(&class, &mut hp, mode, 1.0, 0.0, &mut rng);
            let hull_lost: Vec<f32> = hp.sections[..2].iter().map(|h| 200.0 - h).collect();
            let sail_lost = 100.0 - hp.sections[2];
            assert_eq!(hull_lost.iter().filter(|d| **d > 0.0).count(), 1, "one hull section takes the roll");
            assert!((damage - (hull_lost.iter().sum::<f32>() + sail_lost)).abs() < 0.5, "the logged damage is what the ship lost");
            let hull_hit = hull_lost.iter().copied().sum::<f32>();
            assert!(hull_hit + 0.5 >= mode.hull[0] && hull_hit <= mode.hull[1] + 0.5, "hull loss is one roll");
            assert!(sail_lost + 0.5 >= mode.cloth[0] && sail_lost <= mode.cloth[1] + 0.5, "sail loss is one roll");
            if high {
                assert!(mode.hull[1] < fog.low.hull[0], "high hull is the lighter table");
                assert!(mode.cloth[0] > fog.low.cloth[1], "high frequency hurts cloth");
            }
        }
    }

    #[test]
    fn the_turret_balances_on_its_turntable_and_opens_a_bell_forward() {
        use bevy::mesh::VertexAttributeValues;
        let horn = HornShape::default();
        assert!((horn.barrel_length - 4.05 * 0.7).abs() < 0.02, "the barrel is about 0.7 of the previous horn");
        assert!((horn.riser_height - 0.9).abs() < 0.02, "the riser clears the bulwarks");
        assert!(horn.tank_height > horn.barrel_height(), "the tank stands above the elbow");
        let bell_d = horn.bell_radius * 2.0;
        let narrow_d = horn.barrel_radius * 2.0;
        assert!((bell_d / narrow_d - 2.0).abs() < 0.15, "the bell is about twice the narrow barrel");
        assert!((horn.flange_count >= 2) && horn.flange_count <= 3);
        assert!(horn.tank_aft() + horn.tank_radius <= horn.base_radius() + 1e-3, "the tank stays inside the turntable");
        assert!((horn.colour - brass()).length() < 1e-3 && (horn.trim_colour - iron()).length() < 1e-3);
        let (brass_mesh, iron_mesh) = horn_parts(&horn);
        let positions = |mesh: &Mesh| {
            let Some(VertexAttributeValues::Float32x3(pos)) = mesh.attribute(Mesh::ATTRIBUTE_POSITION) else { panic!("positions") };
            let Some(VertexAttributeValues::Float32x3(nor)) = mesh.attribute(Mesh::ATTRIBUTE_NORMAL) else { panic!("normals") };
            assert!(pos.len() > 40 && pos.len() == nor.len());
            for n in nor {
                let len = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
                assert!((len - 1.0).abs() < 1e-3, "unit normal {n:?}");
            }
            let Some(Indices::U32(idx)) = mesh.indices() else { panic!("indices") };
            let n = pos.len() as u32;
            assert!(idx.len() >= 3 && idx.len() % 3 == 0 && idx.iter().all(|i| *i < n));
            pos.clone()
        };
        let brass_pos = positions(&brass_mesh);
        let iron_pos = positions(&iron_mesh);
        let mouth = horn.mouth_local();
        let min_z = brass_pos.iter().map(|p| p[2]).fold(f32::MAX, f32::min);
        assert!((min_z - mouth.z).abs() < 0.08, "the bell is the forward end ({min_z} vs {})", mouth.z);
        let max_z = iron_pos.iter().chain(brass_pos.iter()).map(|p| p[2]).fold(f32::MIN, f32::max);
        assert!(max_z <= horn.base_radius() + 0.05, "nothing sticks past the turntable ({max_z} vs {})", horn.base_radius());
        let mut mouth_r = 0.0_f32;
        let mut narrow_r = 0.0_f32;
        let z_narrow = -(horn.elbow() + horn.barrel_length * 0.12);
        for p in &brass_pos {
            let dy = p[1] - horn.barrel_height();
            let barrel_r = (p[0] * p[0] + dy * dy).sqrt();
            if (p[2] - mouth.z).abs() < 0.1 {
                mouth_r = mouth_r.max(barrel_r);
            }
            if (p[2] - z_narrow).abs() < 0.35 && (p[1] - horn.barrel_height()).abs() < horn.barrel_radius * 1.6 {
                narrow_r = narrow_r.max(barrel_r);
            }
            assert!(p[1] > 0.2 || p[2] > -horn.base_radius() - 0.05, "no saddle under the barrel");
        }
        assert!(mouth_r > horn.bell_radius * 0.95, "the mouth is the bell ({mouth_r})");
        assert!(narrow_r > 0.0 && mouth_r > narrow_r * 1.7, "the bell is about twice the narrow end ({mouth_r} vs {narrow_r})");
        let (mut riser, mut base, mut tank) = (false, false, false);
        for p in &iron_pos {
            if (0.16..horn.riser_height * 0.9).contains(&p[1]) {
                let rr = (p[0] * p[0] + p[2] * p[2]).sqrt();
                if (rr - horn.riser_radius).abs() < 0.08 {
                    riser = true;
                }
            }
            if p[1].abs() < 0.08 && (p[0] * p[0] + p[2] * p[2]).sqrt() > horn.riser_radius * 2.0 {
                base = true;
            }
            if p[2] > horn.riser_radius && p[1] > horn.barrel_height() && p[2] < horn.base_radius() {
                tank = true;
            }
            assert!(p[1] > 0.15 || p[2] > -horn.base_radius() - 0.2, "no bracket from the barrel down to the deck");
        }
        assert!(riser, "a short riser leaves the turntable");
        assert!(base, "a round turntable sits on the deck");
        assert!(tank, "an upright tank stands behind the elbow");
    }

    #[test]
    fn low_knock_coasts_farther_than_a_frigate_and_the_mounts_are_on_the_deck() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../mods/foghorn/data/foghorn.json");
        let raw = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        let fog = Foghorn::parse(&serde_json::from_str::<serde_json::Value>(&raw).unwrap());
        assert!((fog.low.knock - 70.0).abs() < 0.5, "Low knock is about 70");
        assert!((fog.high.knock - 8.0).abs() < 0.01);
        // Drift damps at 2/s, so the coast is knock/2. A frigate's hull is 18 long (docs/re/effects.md). Mass is not applied.
        let mut drift = Vec3::ZERO;
        apply_knock(&mut drift, Vec3::NEG_Z, fog.low.knock);
        assert!(drift.length() / 2.0 > 18.0, "a Low hit shoves a frigate farther than its own length");
        let mut light = Vec3::ZERO;
        apply_knock(&mut light, Vec3::NEG_Z, fog.high.knock);
        assert!(light.length() < drift.length() * 0.2);
        let heavy = Vec3::ZERO;
        let mut same = heavy;
        apply_knock(&mut same, Vec3::NEG_Z, fog.low.knock);
        assert!((same.length() - drift.length()).abs() < 1e-4, "the shove is not divided by mass");
        let mouth = crate::data::conv(0.0, fog.horn.mouth_forward(), fog.horn.barrel_height());
        assert!((fog.muzzles[0] - mouth).length() < 0.05, "the wave leaves the bell mouth");
        for (name, spec) in [
            ("Ship_Navy_ManOWar_Foghorn", vec!["@mortar".to_string()]),
            ("Ship_Procyon_ManOWar_Foghorn", vec!["@mortar".to_string()]),
            ("Ship_Navy_Frigate_Foghorn", vec!["Port_Medmount1".to_string(), "Starboard_Medmount1".to_string()]),
            ("Ship_Procyon_Frigate_Foghorn", vec!["Forward_Heavymount".to_string()]),
            ("Ship_Pirate_Barque_Foghorn", vec!["Forward_Medmount".to_string()]),
        ] {
            let fit = &fog.ships[name];
            assert_eq!(fit.replaces, spec, "{name}");
            assert!(fit.pos.is_none(), "{name} takes the hardpoint, not an offset");
            assert!(fit.mount_pos.is_none(), "{name} sits on the gun");
            assert!(fit.scale < 1.0, "{name} is scaled down onto a gun mount");
        }
        assert_eq!(fog.ships.len(), 5);
        assert!(!fog.ships.contains_key("Ship_Pirate_Galleon_Foghorn"));
        assert!((fog.low.speed - 85.0).abs() < 0.1 && (fog.high.speed - 135.0).abs() < 0.1);
        assert!((fog.low.range - 200.0).abs() < 0.1 && (fog.high.range - 280.0).abs() < 0.1);
        assert!((fog.low.hull[0] - 32.0).abs() < 0.1 && (fog.high.cloth[0] - 36.0).abs() < 0.1);
        assert!((fog.horn.riser_height - 0.9).abs() < 0.02);
        assert!((fog.low.peak_radius - 7.0).abs() < 0.05 && (fog.high.peak_radius - 3.5).abs() < 0.05);
        assert!((fog.low.hit_radius - 14.0).abs() < 0.05 && (fog.high.hit_radius - 8.0).abs() < 0.05);
        assert!(fog.low.speed * fog.low.ring_gap < 3.0, "Low rings are a couple of units apart");
        assert!((fog.horn.barrel_length - 2.835).abs() < 0.02);
        assert!(fog.horn.tank_aft() + fog.horn.tank_radius <= fog.horn.base_radius() + 1e-3);
        assert!((fog.horn.colour - brass()).length() < 1e-3);
        assert!((fog.horn.trim_colour - iron()).length() < 1e-3);
    }

    fn placed(label: &str, gun: &str, x: f32, forward: f32, up: f32) -> HardpointSeat {
        let mut seat = seat(label, gun, forward, 0.8, 1);
        seat.pos = crate::data::conv(x, forward, up);
        seat
    }

    #[test]
    fn a_forward_pair_skips_the_lower_deck_and_a_tied_centreline_gun() {
        let lower_port = placed("Port_Gattling2Deck", "Gun_Gattling_Light", -1.2, 12.0, 1.0);
        let lower_star = placed("Star_Gattling2Deck", "Gun_Gattling_Light", 1.2, 12.0, 1.0);
        let top_port = placed("Port_Heavy", "Gun_CannonBall_Heavy", -1.4, 9.5, 3.6);
        let top_star = placed("Star_Heavy", "Gun_CannonBall_Heavy", 1.4, 9.5, 3.6);
        let seats = [lower_port, lower_star, top_port.clone(), top_star.clone()];
        let low = derive_mount(&seats, &["@forward_pair".into()], &[], Vec3::ZERO, 50.0).unwrap();
        assert_eq!(low.removed, vec!["Star_Gattling2Deck".to_string(), "Port_Gattling2Deck".to_string()]);
        let top = derive_mount(&seats, &["@forward_pair".into()], &["2Deck".into()], Vec3::ZERO, 50.0).unwrap();
        assert_eq!(top.removed, vec!["Star_Heavy".to_string(), "Port_Heavy".to_string()]);
        let mid = (top_port.pos + top_star.pos) * 0.5;
        assert!((top.pos - mid).length() < 1e-4);
        // Same forward station: the centreline gun must not steal one side of the pair.
        let centre = placed("Forward_Medmount", "Gun_CannonBall_Med", 0.0, 8.0, 3.0);
        let port = placed("Port_Medmount1", "Gun_CannonBall_Med", -1.3, 8.0, 3.0);
        let star = placed("Starboard_Medmount1", "Gun_CannonBall_Med", 1.3, 8.0, 3.0);
        let barque = [centre, port.clone(), star.clone()];
        let sided = derive_mount(&barque, &["@forward".into(), "@forward".into()], &[], Vec3::ZERO, 50.0).unwrap();
        assert_eq!(sided.removed[0], "Forward_Medmount");
        let pair = derive_mount(&barque, &["@forward_pair".into()], &[], Vec3::ZERO, 50.0).unwrap();
        assert_eq!(pair.removed, vec!["Starboard_Medmount1".to_string(), "Port_Medmount1".to_string()]);
        let named = derive_mount(&barque, &["Port_Medmount1".into(), "Starboard_Medmount1".into()], &[], Vec3::ZERO, 50.0).unwrap();
        assert_eq!(named.removed, vec!["Port_Medmount1".to_string(), "Starboard_Medmount1".to_string()]);
        assert!((named.pos - (port.pos + star.pos) * 0.5).length() < 1e-4);
    }

    fn fit_of(replaces: Vec<String>, else_replaces: Vec<String>, mount_pos: Option<Vec3>) -> Fit {
        Fit { pos: None, bank: None, arc_deg: 50.0, layer: None, replaces, else_replaces, exclude: vec![], mount_pos, scale: 0.6 }
    }

    #[test]
    fn a_centreline_gun_and_a_mount_override_place_one_horn_on_the_bow() {
        let centre = placed("Forward_Medmount", "Gun_CannonBall_Med", 0.0, 8.0, 3.2);
        let further = placed("Forward_Heavymount", "Gun_CannonBall_Heavy", 0.1, 11.0, 3.4);
        let port = placed("Port_Heavymount1", "Gun_CannonBall_Heavy", -1.4, 12.0, 3.6);
        let star = placed("Starboard_Heavymount1", "Gun_CannonBall_Heavy", 1.4, 12.0, 3.6);
        let seats = [port.clone(), centre.clone(), star.clone(), further.clone()];
        let chase = derive_mount(&seats, &["@forward_center".into()], &[], Vec3::ZERO, 50.0).unwrap();
        assert_eq!(chase.removed, vec!["Forward_Heavymount".to_string()], "the forward centreline gun, not the side pair ahead of it");
        assert_eq!(chase.pos, further.pos);
        assert_eq!(chase.rot, further.rot, "one hardpoint keeps that gun's traverse");
        let none = derive_mount(&[port.clone(), star.clone()], &["@forward_center".into()], &[], Vec3::ZERO, 50.0);
        assert!(none.is_none(), "a broadside pair is not a centreline gun");
        let to_mount = |s: &HardpointSeat| Mount { pos: s.pos, rot: s.rot, arc: s.arc, gun: s.gun.clone(), bank: s.bank, parent: s.parent, label: s.label.clone() };
        let bow = crate::data::conv(0.0, 9.0, 4.0);
        let mut hull = crate::fixed_tests::synthetic_class();
        let bow_port = placed("Bow_Port", "Gun_CannonBall_Light", -1.2, 9.0, 3.0);
        let bow_star = placed("Bow_Star", "Gun_CannonBall_Light", 1.2, 9.0, 3.0);
        let parent = [bow_port, bow_star];
        hull.mounts = parent.iter().map(to_mount).collect();
        let heavy = fit_of(vec!["Bow_Port".into(), "Bow_Star".into()], vec![], Some(bow));
        assert!(take_hardpoints(&mut hull, &parent, &heavy));
        assert!(hull.mounts.iter().all(|m| m.label != "Bow_Port" && m.label != "Bow_Star"));
        let horn = hull.mounts.iter().find(|m| m.gun == GUN).unwrap();
        assert_eq!(horn.pos, bow);
        assert_eq!(horn.rot, Quat::IDENTITY, "the new bow mount faces forward");
        assert!((horn.arc - 50.0_f32.to_radians()).abs() < 1e-4);
        let med_port = placed("Port_Medmount1", "Gun_CannonBall_Med", -1.3, 12.0, 3.0);
        let med_star = placed("Starboard_Medmount1", "Gun_CannonBall_Med", 1.3, 12.0, 3.0);
        let meds = [med_port.clone(), med_star.clone()];
        let mut frigate = crate::fixed_tests::synthetic_class();
        frigate.mounts = meds.iter().map(to_mount).collect();
        let fallback = fit_of(vec!["@forward_center".into()], vec!["Port_Medmount1".into(), "Starboard_Medmount1".into()], None);
        assert!(take_hardpoints(&mut frigate, &meds, &fallback));
        let horn = frigate.mounts.iter().find(|m| m.gun == GUN).unwrap();
        let mid = (med_port.pos + med_star.pos) * 0.5;
        assert!((horn.pos - mid).length() < 1e-4, "with no centreline gun the bow pair is the mount");
    }

    fn seat(label: &str, gun: &str, y: f32, arc: f32, bank: usize) -> HardpointSeat {
        HardpointSeat { label: label.into(), gun: gun.into(), pos: crate::data::conv(0.0, y, 2.0), rot: Quat::from_rotation_y(0.4), arc, bank, parent: Some(1) }
    }

    #[test]
    fn a_mortar_hardpoint_becomes_the_horn_and_two_bow_guns_meet_in_the_middle() {
        let mortar = seat("Nova_Mortar", "Gun_NovaMortar", 6.0, 1.2, 4);
        let mut port = seat("Bow_Port", "Gun_CannonBall_Light", 9.0, 0.8, 2);
        port.pos.x = -1.5;
        let mut star = seat("Bow_Star", "Gun_CannonBall_Light", 9.2, 0.9, 3);
        star.pos.x = 1.5;
        let aft = seat("Stern", "Gun_CannonBall_Med", -4.0, 1.0, 8);
        let seats = [mortar.clone(), port.clone(), star.clone(), aft];
        let one = derive_mount(&seats, &["@mortar".into()], &[], Vec3::ZERO, 50.0).unwrap();
        assert_eq!(one.removed, vec!["Nova_Mortar".to_string()]);
        assert_eq!(one.pos, mortar.pos);
        assert_eq!(one.rot, mortar.rot);
        assert_eq!(one.arc, mortar.arc);
        assert_eq!(one.bank, 4);
        let named = derive_mount(&seats, &["Nova_Mortar".into()], &[], Vec3::Y, 50.0).unwrap();
        assert_eq!(named.pos, mortar.pos + Vec3::Y);
        let pair = derive_mount(&seats, &["@forward".into(), "@forward".into()], &[], Vec3::ZERO, 50.0).unwrap();
        assert_eq!(pair.removed, vec!["Bow_Star".to_string(), "Bow_Port".to_string()]);
        assert!(pair.rot == Quat::IDENTITY, "a pair faces forward");
        assert!((pair.arc - 50.0_f32.to_radians()).abs() < 1e-4);
        assert_eq!(pair.bank, 2);
        let mid = (port.pos + star.pos) * 0.5;
        assert!((pair.pos - mid).length() < 1e-4, "{:?} vs {mid:?}", pair.pos);
        assert!(derive_mount(&seats[1..], &["@mortar".into()], &[], Vec3::ZERO, 50.0).is_none(), "no mortar, no mount");
        let guns_left: Vec<&str> = seats.iter().filter(|s| !pair.removed.iter().any(|r| r == &s.label)).map(|s| s.label.as_str()).collect();
        assert_eq!(guns_left, vec!["Nova_Mortar", "Stern"]);
        let to_mount = |s: &HardpointSeat| Mount { pos: s.pos, rot: s.rot, arc: s.arc, gun: s.gun.clone(), bank: s.bank, parent: s.parent, label: s.label.clone() };
        let parent_seats = seats.clone();
        let mut manowar = crate::fixed_tests::synthetic_class();
        manowar.name = "Ship_Navy_ManOWar_Foghorn".into();
        manowar.mounts = parent_seats.iter().map(to_mount).collect();
        let mortar_fit =
            Fit { pos: None, bank: None, arc_deg: 50.0, layer: None, replaces: vec!["@mortar".into()], else_replaces: vec![], exclude: vec![], mount_pos: None, scale: 0.75 };
        assert!(take_hardpoints(&mut manowar, &parent_seats, &mortar_fit));
        assert!(manowar.mounts.iter().all(|m| m.label != "Nova_Mortar"));
        let horn = manowar.mounts.iter().find(|m| m.gun == GUN).unwrap();
        assert_eq!(horn.pos, seats[0].pos);
        assert_eq!(horn.rot, seats[0].rot);
        let mut frigate = crate::fixed_tests::synthetic_class();
        frigate.mounts = parent_seats.iter().map(to_mount).collect();
        let pair_fit = Fit {
            pos: None,
            bank: None,
            arc_deg: 50.0,
            layer: None,
            replaces: vec!["@forward".into(), "@forward".into()],
            else_replaces: vec![],
            exclude: vec![],
            mount_pos: None,
            scale: 0.55,
        };
        assert!(take_hardpoints(&mut frigate, &parent_seats, &pair_fit));
        let labels: Vec<&str> = frigate.mounts.iter().map(|m| m.label.as_str()).collect();
        assert!(!labels.contains(&"Bow_Port") && !labels.contains(&"Bow_Star"));
        assert!(labels.contains(&"Nova_Mortar") && labels.contains(&"Foghorn"));
        let horn = frigate.mounts.iter().find(|m| m.gun == GUN).unwrap();
        assert!((horn.pos - mid).length() < 1e-4);
    }
}
