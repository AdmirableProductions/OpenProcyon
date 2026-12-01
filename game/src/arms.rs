//! Not retail: arms that grab and saws that cut, for ships whose models carry them (the `pirate_grapple` mod's pirates). Present only
//! when the overlay has `data/arms.json`; without it nothing here runs.
//!
//! An arm is a grip point on the hull (ship-model frame, `data/arms.json`). When a hostile, boardable ship's hull comes within the
//! arm's `reach` of that point, slow enough, the arm takes hold: a grapple (`boarding::Grapple::arm_grip`) whose short flight is
//! the arm closing, which then holds, pulls, snaps and lets go by the same rules as a harpoon's, so boarding follows exactly as after
//! a harpoon (the Board order, the computer's own boarding roll). An arm holds one ship at a time, lets go after `hold` seconds when
//! no boarding started on the pair, and waits `cooldown` seconds before it grabs again (also after a cancelled or snapped grip).
//! A saw is a point and a reach: every `bite` seconds that a hostile hull is inside the reach it takes `dps * bite` contact damage
//! (`collision::Ram`, so the damage lands on the section nearest the saw, scaled by difficulty, credited to the sawing ship).
//! A bitten arm docks its target (`boarding::Dock`): the target rides rigidly with the grabbing ship and is reeled in slowly,
//! turned parallel, to lie alongside it a little off its hull, instead of a rope's pull.
//! A person can stow their command ship's saws (`SawsOff`, the Saws icon or its key, a `Kind::Saws` order): stowed saws cut nothing.
//! An arm or saw works while the ship's section nearest it stands. `Cue` tells the drawing (the `rigs` render block) what they do.
//! PROVISIONAL: every number is a mod's choice; the original's arms and saws are decoration only.
use std::collections::HashMap;

use bevy::prelude::*;
use serde_json::Value;

use crate::Ship;
use crate::boarding::{Boardable, Boarding, Grapple};
use crate::combat::{Health, Library};
use crate::data::Class;

/// When an arm takes hold and lets go.
#[derive(Clone, Debug, PartialEq)]
pub struct Grab {
    /// Gap from the grip point to the other hull's nearest section box, in units.
    pub reach: f32,
    /// Seconds from the grab to the hold (the claw closing); the hold is a grapple's bite.
    pub time: f32,
    /// Seconds a grip lasts when no boarding starts on the pair (0 = until it snaps or is cancelled).
    pub hold: f32,
    /// Seconds after a grip ends before the arm grabs again.
    pub cooldown: f32,
    /// Largest relative speed (units/s) at which an arm can take hold.
    pub max_speed: f32,
    /// Whether ships a person commands grab on their own too; off, they grab when the player clicks the Grab icon (or presses its
    /// key, or the menu's Grapple slot) while an arm can take hold. Boarding still waits for their Board order.
    pub player_auto: bool,
    /// Units/s at which a held ship is reeled in toward lying alongside.
    pub pull_speed: f32,
    /// Degrees/s at which a held ship is turned parallel.
    pub turn: f32,
    /// Units left between the two hulls (section boxes) once alongside.
    pub standoff: f32,
    /// Once the held ship lies alongside, the grabbing ship boards it (a Board order, as the menu's Board gives).
    pub auto_board: bool,
}
impl Default for Grab {
    fn default() -> Self {
        Grab { reach: 5.0, time: 0.5, hold: 25.0, cooldown: 10.0, max_speed: 8.0, player_auto: true, pull_speed: 1.0, turn: 8.0, standoff: 2.0, auto_board: true }
    }
}
impl Grab {
    pub fn dock(&self) -> crate::boarding::Dock {
        crate::boarding::Dock::new(self.pull_speed, self.turn, self.standoff)
    }
}
/// What a saw does in contact.
#[derive(Clone, Debug, PartialEq)]
pub struct Saw {
    /// Damage per second per saw (dealt in bites; damage counts in whole points).
    pub dps: f32,
    /// Seconds between bites.
    pub bite: f32,
    /// Gap from the saw's point to the other hull's nearest section box that counts as contact.
    pub reach: f32,
    /// The retail effect a bite throws per hull material (`combat::MATERIALS` key; none = nothing): the effects shells throw.
    pub fx: Vec<(String, String)>,
    /// Per hull material: the size the bite's effect is drawn at (1 = as a shell's hit throws it).
    pub fx_scale: Vec<(String, f32)>,
}
/// Wood splinters as a shell's hit on wood does (`Splintering_Wood`), stone chunks (`Rock_Chunks`), iron sparks (`Metal_Sparks`).
fn default_fx() -> Vec<(String, String)> {
    [("Wood", "Splintering_Wood"), ("Reinforced", "Splintering_Wood"), ("Stone", "Rock_Chunks"), ("Iron", "Metal_Sparks")].map(|(m, f)| (m.into(), f.into())).to_vec()
}
/// Wood splinters a little smaller than a shell's, the rest as thrown.
fn default_fx_scale() -> Vec<(String, f32)> {
    vec![("Wood".into(), 0.8), ("Reinforced".into(), 0.8)]
}
impl Saw {
    /// The size the bite's effect is drawn at on a section of `material`.
    pub fn fx_scale_for(&self, material: &str) -> f32 {
        let key = crate::combat::material_key(material);
        self.fx_scale.iter().find(|f| f.0 == key).map_or(1.0, |f| f.1)
    }
    /// The effect a bite throws on a section of `material` (its material string).
    pub fn fx_for(&self, material: &str) -> Option<&str> {
        let key = crate::combat::material_key(material);
        self.fx.iter().find(|f| f.0 == key).map(|f| f.1.as_str()).filter(|f| !f.is_empty())
    }
}
impl Default for Saw {
    fn default() -> Self {
        Saw { dps: 8.0, bite: 0.5, reach: 2.0, fx: default_fx(), fx_scale: default_fx_scale() }
    }
}
/// One ship's arms and saws (Bevy ship frame, both sides) with its own numbers.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Kit {
    pub arms: Vec<Vec3>,
    pub saws: Vec<Vec3>,
    pub grab: Grab,
    pub saw: Saw,
}
/// `data/arms.json`.
#[derive(Resource, Clone, Debug, Default, PartialEq)]
pub struct Arms {
    pub ships: HashMap<String, Kit>,
}

fn num(v: &Value, default: f32) -> f32 {
    v.as_f64().map_or(default, |x| x as f32)
}
fn grab_of(v: &Value, d: &Grab) -> Grab {
    Grab {
        reach: num(&v["reach"], d.reach).max(0.0),
        time: num(&v["time"], d.time).max(0.0),
        hold: num(&v["hold"], d.hold).max(0.0),
        cooldown: num(&v["cooldown"], d.cooldown).max(0.0),
        max_speed: num(&v["max_speed"], d.max_speed).max(0.0),
        player_auto: v["player_auto"].as_bool().or_else(|| v["player"].as_bool()).unwrap_or(d.player_auto),
        pull_speed: num(&v["pull_speed"], d.pull_speed).max(0.0),
        turn: num(&v["turn"], d.turn).max(0.0),
        standoff: num(&v["standoff"], d.standoff).max(0.0),
        auto_board: v["auto_board"].as_bool().unwrap_or(d.auto_board),
    }
}
fn saw_of(v: &Value, d: &Saw) -> Saw {
    let mut fx = d.fx.clone();
    for (m, f) in v["fx"].as_object().into_iter().flatten() {
        let f = f.as_str().unwrap_or_default().to_string();
        match fx.iter_mut().find(|e| e.0 == *m) {
            Some(e) => e.1 = f,
            None => fx.push((m.clone(), f)),
        }
    }
    let mut fx_scale = d.fx_scale.clone();
    for (m, f) in v["fx_scale"].as_object().into_iter().flatten() {
        let f = num(f, 1.0).max(0.0);
        match fx_scale.iter_mut().find(|e| e.0 == *m) {
            Some(e) => e.1 = f,
            None => fx_scale.push((m.clone(), f)),
        }
    }
    Saw { dps: num(&v["dps"], d.dps).max(0.0), bite: num(&v["bite"], d.bite).max(0.05), reach: num(&v["reach"], d.reach).max(0.0), fx, fx_scale }
}
/// Points `[x, y, z]` in the ship-model frame (x starboard, y bow, z up), each with its copy across the keel unless `mirror` is false.
fn points(v: &Value, mirror: bool) -> Vec<Vec3> {
    let mut out = vec![];
    for p in v.as_array().into_iter().flatten() {
        let Some([x, y, z]) = p.as_array().filter(|a| a.len() == 3).map(|a| [num(&a[0], 0.0), num(&a[1], 0.0), num(&a[2], 0.0)]) else {
            warn!("arms: {p} is not a point [x, y, z]; left out");
            continue;
        };
        out.push(crate::data::conv(x, y, z));
        if mirror && x != 0.0 {
            out.push(crate::data::conv(-x, y, z));
        }
    }
    out
}

impl Arms {
    /// `{"grab": {...}, "saw": {...}, "ships": {"<class or model scene>": {"arms": [[x, y, z]], "saws": [...], "mirror": true,
    /// "grab": {...}, "saw": {...}}}}`: the top-level `grab` and `saw` are every ship's defaults, a ship's own override them key by key.
    pub fn parse(v: &Value) -> Arms {
        let (grab, saw) = (grab_of(&v["grab"], &Grab::default()), saw_of(&v["saw"], &Saw::default()));
        let mut ships = HashMap::new();
        for (name, s) in v["ships"].as_object().into_iter().flatten() {
            let mirror = s["mirror"].as_bool().unwrap_or(true);
            let kit = Kit { arms: points(&s["arms"], mirror), saws: points(&s["saws"], mirror), grab: grab_of(&s["grab"], &grab), saw: saw_of(&s["saw"], &saw) };
            ships.insert(name.clone(), kit);
        }
        Arms { ships }
    }
    pub fn load(root: &std::path::Path) -> Option<Arms> {
        let v = crate::data::try_json(&root.join("data/arms.json"))?;
        let arms = Arms::parse(&v);
        info!("arms: {} ships with arms or saws (data/arms.json)", arms.ships.len());
        Some(arms)
    }
    /// The kit of a class, by its name, else its model scene.
    pub fn of(&self, class: &Class) -> Option<&Kit> {
        self.ships.get(&class.name).or_else(|| class.scene.as_ref().and_then(|s| self.ships.get(s)))
    }
}

/// What the ship's arms and saws are doing, for the drawing: `grip` per side (starboard, port), `saw` while a saw is in contact.
#[derive(Component, Clone, Copy, Debug, Default, PartialEq)]
pub struct Cue {
    pub grip: [bool; 2],
    pub saw: bool,
    /// The ship's saws are stowed (`SawsOff`).
    pub saws_off: bool,
    /// Per side (starboard, port): the ship held and the claw's point on its hull (its ship frame), and whether the claw has closed
    /// (false while the arm is still reaching).
    pub hold: [Option<(Entity, Vec3, bool)>; 2],
}

/// A ship whose saws are stowed: they cut nothing and the drawing lifts them clear. Set by a `commands::Kind::Saws` order.
#[derive(Component, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SawsOff;

/// Gap from world point `at` to the nearest section box of `class` placed by `tf` (0 inside one); without sections, to its sphere.
pub fn hull_gap(class: &Class, tf: &Transform, at: Vec3) -> f32 {
    nearest_hull(class, tf, at).0
}
/// `hull_gap` and the nearest hull point itself (in the ship's own frame): where a claw closes.
pub fn nearest_hull(class: &Class, tf: &Transform, at: Vec3) -> (f32, Vec3) {
    let local = tf.compute_affine().inverse().transform_point3(at);
    if class.sections.is_empty() {
        let d = local - class.sphere.0;
        return ((d.length() - class.sphere.1).max(0.0), class.sphere.0 + d.normalize_or_zero() * class.sphere.1.min(d.length()));
    }
    class
        .sections
        .iter()
        .map(|s| {
            let p = local.clamp(s.min.min(s.max), s.max.max(s.min));
            ((p - local).length(), p)
        })
        .fold((f32::INFINITY, local), |a, b| if b.0 < a.0 { b } else { a })
}
/// Whether the part at `local` (ship frame) still works: the ship's section nearest it stands.
fn works(class: &Class, health: &Health, local: Vec3) -> bool {
    crate::collision::nearest_section(class, &Transform::IDENTITY, local).is_none_or(|k| health.sections.get(k).is_none_or(|hp| *hp > 0.0))
}
/// The ship to grab among `(ship, gap)` within `reach`: the captain's `preferred` target when it is one of them, else the nearest
/// (the first in the given order on a tie).
pub fn pick(cands: impl IntoIterator<Item = (Entity, f32)>, reach: f32, preferred: Option<Entity>) -> Option<Entity> {
    rank(cands, reach, preferred).first().copied()
}
/// Every ship of `cands` within `reach`, in grab order: `preferred` first, then by gap (the given order on a tie).
pub fn rank(cands: impl IntoIterator<Item = (Entity, f32)>, reach: f32, preferred: Option<Entity>) -> Vec<Entity> {
    let mut near: Vec<(Entity, f32)> = cands.into_iter().filter(|c| c.1 <= reach).collect();
    near.sort_by(|a, b| (Some(b.0) == preferred).cmp(&(Some(a.0) == preferred)).then(a.1.total_cmp(&b.1)));
    near.into_iter().map(|c| c.0).collect()
}

/// The (ship, target) pairs whose arm could take hold this tick, in grab order per ship: what the Grab icon, its key and the menu's
/// Grapple slot offer, and the targets a Grapple order leaves to the arm instead of a harpoon.
#[derive(Resource, Clone, Debug, Default, PartialEq)]
pub struct Ready(pub Vec<(Entity, Entity)>);
impl Ready {
    pub fn can(&self, ship: Entity, target: Entity) -> bool {
        self.0.contains(&(ship, target))
    }
    /// The first ship `ship`'s arms would take.
    pub fn first(&self, ship: Entity) -> Option<Entity> {
        self.0.iter().find(|p| p.0 == ship).map(|p| p.1)
    }
}
/// A saw's clock after `dt` more seconds in contact: (the clock, bites due). Out of contact the clock is 0, so the first bite
/// comes `bite` seconds after contact.
pub fn bites(clock: f32, dt: f32, bite: f32, contact: bool) -> (f32, u32) {
    if !contact {
        return (0.0, 0);
    }
    let t = clock + dt;
    let n = (t / bite).floor();
    (t - n * bite, n as u32)
}

/// Per ship: seconds left before its arms may grab again, how long its grip has held, whether it held last tick, each saw's clock.
#[derive(Default)]
struct State {
    cooldown: f32,
    held: f32,
    had: bool,
    /// The grip's Board order went out (`grab.auto_board`).
    boarded: bool,
    clocks: Vec<f32>,
}

type Captain<'a> = (
    Entity,
    &'a Ship,
    &'a Transform,
    &'a Health,
    Option<&'a crate::campaign::MissionShip>,
    Option<&'a crate::ship::FleetPilot>,
    Has<crate::commands::Commander>,
    Option<&'a crate::ship::TargetSlot>,
    Option<&'a crate::collision::Drift>,
    Has<SawsOff>,
);
fn velocity(tf: &Transform, ship: &Ship, drift: Option<&crate::collision::Drift>) -> Vec3 {
    tf.rotation * Vec3::NEG_Z * ship.speed + drift.map_or(Vec3::ZERO, |d| d.0)
}
fn holds_fire(ms: Option<&crate::campaign::MissionShip>, pilot: Option<&crate::ship::FleetPilot>) -> bool {
    ms.is_some_and(|m| m.stance == crate::rules::Stance::Dummy || m.hold_fire) || pilot.is_some_and(|p| p.hold_fire)
}

/// The arms and saws of every kitted ship, one simulation tick, in spawn order (lockstep safe: no randomness).
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
fn tick(
    time: Res<Time>,
    arms: Res<Arms>,
    lib: Res<Library>,
    table: crate::alliance::Hostility,
    mut commands: Commands,
    (order, mut start): (Query<&crate::scenario::SpawnIndex>, crate::scenario::BattleStart),
    ships: Query<Captain>,
    boardable: Query<&Boardable>,
    hooks: Query<(Entity, &Grapple)>,
    fights: Query<(Entity, &Boarding)>,
    mut cues: Query<&mut Cue>,
    mut rams: MessageWriter<crate::collision::Ram>,
    (mut state, mut ready, mut asks, fxl): (Local<HashMap<Entity, State>>, ResMut<Ready>, MessageReader<crate::boarding::BoardMsg>, Option<Res<crate::fx::FxLib>>),
) {
    if start.is_new() {
        state.clear();
    }
    // Grapple orders (the Grab icon, its key, the menu's Grapple slot) for ships whose arm could take the target.
    let asked: Vec<(Entity, Entity)> = asks
        .read()
        .filter_map(|m| match *m {
            crate::boarding::BoardMsg::Grapple { grappler, target } => Some((grappler, target)),
            _ => None,
        })
        .collect();
    ready.0.clear();
    let dt = time.delta_secs();
    let all = crate::scenario::in_spawn_order(&order, ships.iter(), |s| s.0);
    for &(e, ship, tf, health, ms, pilot, human, slot, drift, stowed) in &all {
        let Some(class) = lib.classes.get(ship.class) else { continue };
        let Some(kit) = arms.of(class) else { continue };
        let mut cue = Cue { saws_off: stowed && !kit.saws.is_empty(), ..Cue::default() };
        let st = state.entry(e).or_default();
        let idle = health.destroyed || holds_fire(ms, pilot);
        // Arms.
        let grip =
            hooks.iter().find(|(_, g)| g.grappler() == e && g.arm().is_some()).map(|(h, g)| (h, g.target(), g.arm().unwrap_or_default(), g.contact(), g.bitten(), g.docked()));
        let tips: Vec<Vec3> = kit.arms.iter().copied().filter(|p| !idle && works(class, health, *p)).collect();
        st.cooldown = (st.cooldown - dt).max(0.0);
        match grip {
            Some((hook, target, at, contact, bitten, docked)) => {
                let boarding = fights.iter().any(|(f, b)| (f == e && b.target() == target) || (f == target && b.target() == e));
                if bitten && !boarding {
                    st.held += dt;
                }
                if tips.is_empty() || (kit.grab.hold > 0.0 && st.held > kit.grab.hold) {
                    info!("arms: {e} lets go of {target}");
                    commands.entity(hook).despawn();
                    st.cooldown = kit.grab.cooldown;
                    st.had = false;
                } else {
                    let side = usize::from(at.x < 0.0);
                    cue.grip[side] = true;
                    cue.hold[side] = contact.map(|c| (target, c, bitten));
                    st.had = true;
                    // Locked alongside: board it, once per grip, by the game's own Board order (it waits for nothing more).
                    if docked && kit.grab.auto_board && !boarding && !st.boarded {
                        info!("arms: {e} boards {target}, locked alongside");
                        st.boarded = true;
                        let order = crate::boarding::BoardMsg::Order { boarder: e, target };
                        commands.queue(move |w: &mut World| {
                            w.write_message(order);
                        });
                    }
                }
            }
            None => {
                if st.had {
                    st.cooldown = kit.grab.cooldown;
                    st.had = false;
                }
                st.held = 0.0;
                st.boarded = false;
                if st.cooldown <= 0.0 && !tips.is_empty() {
                    let v = velocity(tf, ship, drift);
                    let preferred = slot.and_then(crate::ship::TargetSlot::target);
                    // Per hostile, boardable, slow enough ship: its gap to the nearest working grip point, and that point.
                    let mut cands: Vec<(Entity, f32, Vec3)> = vec![];
                    for &(t, tship, ttf, thealth, _, _, _, _, tdrift, _) in &all {
                        let Some(tclass) = lib.classes.get(tship.class) else { continue };
                        if t == e
                            || thealth.destroyed
                            || !table.hostile(ship.side, tship.side)
                            || !boardable.get(t).is_ok_and(|b| b.on)
                            || hooks.iter().any(|(_, g)| g.grappler() == e && g.target() == t)
                            || (v - velocity(ttf, tship, tdrift)).length() > kit.grab.max_speed
                        {
                            continue;
                        }
                        let near = tips.iter().map(|p| (hull_gap(tclass, ttf, tf.transform_point(*p)), *p)).min_by(|x, y| x.0.total_cmp(&y.0));
                        if let Some((gap, tip)) = near {
                            cands.push((t, gap, tip));
                        }
                    }
                    let ranked = rank(cands.iter().map(|c| (c.0, c.1)), kit.grab.reach, preferred);
                    // A computer captain grabs on its own; a person's command ship when they ask (or with `player_auto`).
                    let auto = !human || kit.grab.player_auto;
                    let chosen = if auto { ranked.first().copied() } else { ranked.iter().copied().find(|t| asked.contains(&(e, *t))) };
                    if chosen.is_none() {
                        ready.0.extend(ranked.iter().map(|t| (e, *t)));
                    }
                    if let Some(t) = chosen {
                        let tip = cands.iter().find(|c| c.0 == t).map_or(Vec3::ZERO, |c| c.2);
                        info!("arms: {e} grabs {t}");
                        let contact =
                            all.iter().find(|o| o.0 == t).and_then(|o| lib.classes.get(o.1.class).map(|c| nearest_hull(c, o.2, tf.transform_point(tip)).1)).unwrap_or_default();
                        commands.spawn(Grapple::arm_grip(e, t, kit.grab.time.max(0.05), tip, contact, kit.grab.dock()));
                        cue.grip[usize::from(tip.x < 0.0)] = true;
                        cue.hold[usize::from(tip.x < 0.0)] = Some((t, contact, false));
                        st.had = true;
                    }
                }
            }
        }
        // Saws.
        st.clocks.resize(kit.saws.len(), 0.0);
        for (i, saw) in kit.saws.iter().enumerate() {
            let on = !idle && !stowed && works(class, health, *saw);
            let at = tf.transform_point(*saw);
            let victims: Vec<Entity> = if on {
                all.iter()
                    .filter(|o| o.0 != e && !o.3.destroyed && table.hostile(ship.side, o.1.side))
                    .filter(|o| lib.classes.get(o.1.class).is_some_and(|c| hull_gap(c, o.2, at) <= kit.saw.reach))
                    .map(|o| o.0)
                    .collect()
            } else {
                vec![]
            };
            let (clock, n) = bites(st.clocks[i], dt, kit.saw.bite, !victims.is_empty());
            st.clocks[i] = clock;
            cue.saw |= !victims.is_empty();
            for _ in 0..n {
                for v in &victims {
                    rams.write(crate::collision::Ram { a: *v, b: e, damage: kit.saw.dps * kit.saw.bite, at });
                }
            }
            // Each bite throws its material's effect where the blade meets the hull: splinters off wood, sparks off iron.
            if n > 0
                && let Some(fxl) = fxl.as_deref()
            {
                for o in all.iter().filter(|o| victims.contains(&o.0)) {
                    let Some(vclass) = lib.classes.get(o.1.class) else { continue };
                    let Some(k) = crate::collision::nearest_section(vclass, o.2, at) else { continue };
                    let material = &vclass.sections[k].material;
                    if let Some(name) = kit.saw.fx_for(material) {
                        let hit = Transform::from_translation(o.2.transform_point(nearest_hull(vclass, o.2, at).1));
                        let size = kit.saw.fx_scale_for(material);
                        if let Some(fx) = crate::fx::spawn(&mut commands, fxl, name, None, hit, hit, true)
                            && size != 1.0
                        {
                            commands.entity(fx).entry::<crate::fx::Fx>().and_modify(move |mut f| f.size_scale = size);
                        }
                    }
                }
            }
        }
        match cues.get_mut(e) {
            Ok(mut c) => {
                if *c != cue {
                    *c = cue;
                }
            }
            Err(_) => {
                commands.entity(e).insert(cue);
            }
        }
    }
}

/// The Grab icon (a view draws it with this marker; `GrabPlate` on what it shows and hides).
#[derive(Component)]
pub struct GrabButton;
#[derive(Component)]
pub struct GrabPlate;

/// The Grab icon shows while the command ship's arm can take hold of a ship (`Ready`); a click on it or the Arm Grab key orders the
/// grab, a Grapple order on that ship (`commands`, so it reaches every machine in a network game).
#[allow(deprecated)] // Interaction, see pointer.rs
fn grab_button(
    mouse: Res<ButtonInput<MouseButton>>,
    keys: Res<ButtonInput<KeyCode>>,
    binds: Option<Res<crate::bindings::Bindings>>,
    ready: Res<Ready>,
    me: Query<Entity, With<crate::ship::PlayerShip>>,
    buttons: Query<&Interaction, With<GrabButton>>,
    mut plates: Query<&mut Visibility, With<GrabPlate>>,
    mut orders: crate::commands::Orders,
) {
    let offer = me.single().ok().and_then(|m| ready.first(m).map(|t| (m, t)));
    for mut v in &mut plates {
        v.set_if_neq(if offer.is_some() { Visibility::Inherited } else { Visibility::Hidden });
    }
    let Some((ship, target)) = offer else { return };
    let clicked = mouse.just_pressed(MouseButton::Left) && buttons.iter().any(crate::pointer::over);
    let key = binds.is_some_and(|b| b.just_pressed(&keys, crate::bindings::Act::ArmGrab));
    if clicked || key {
        orders.send(crate::commands::Kind::Grapple { ship, target: Some(target) });
    }
}

/// The Retract icon (`RetractButton`; `RetractPlate` on what shows and hides).
#[derive(Component)]
pub struct RetractButton;
#[derive(Component)]
pub struct RetractPlate;

/// The Retract icon shows while the command ship's arm holds a ship (in the Grab icon's place, which is hidden then); a click on it or
/// the Arm Retract key lets go: the menu's Grapple Stop order (`commands`, so it reaches every machine in a network game), which also
/// ends a boarding fight that needs the grapple (`BoardMsg::Ungrapple`).
#[allow(deprecated)] // Interaction, see pointer.rs
fn retract_button(
    mouse: Res<ButtonInput<MouseButton>>,
    keys: Res<ButtonInput<KeyCode>>,
    binds: Option<Res<crate::bindings::Bindings>>,
    me: Query<Entity, With<crate::ship::PlayerShip>>,
    hooks: Query<&Grapple>,
    buttons: Query<&Interaction, With<RetractButton>>,
    mut plates: Query<&mut Visibility, With<RetractPlate>>,
    mut orders: crate::commands::Orders,
) {
    let holding = me.single().ok().filter(|m| hooks.iter().any(|g| g.grappler() == *m && g.arm().is_some()));
    for mut v in &mut plates {
        v.set_if_neq(if holding.is_some() { Visibility::Inherited } else { Visibility::Hidden });
    }
    let Some(ship) = holding else { return };
    let clicked = mouse.just_pressed(MouseButton::Left) && buttons.iter().any(crate::pointer::over);
    let key = binds.is_some_and(|b| b.just_pressed(&keys, crate::bindings::Act::ArmRetract));
    if clicked || key {
        orders.send(crate::commands::Kind::Grapple { ship, target: None });
    }
}

/// The Saws icon (`SawButton`; `SawPlate` on what shows and hides, `SawLabel` its text).
#[derive(Component)]
pub struct SawButton;
#[derive(Component)]
pub struct SawPlate;
#[derive(Component)]
pub struct SawLabel;

/// The Saws icon shows while the command ship has saws; a click on it or the Saws key stows them or puts them back to work (a
/// `Kind::Saws` order, so it reaches every machine in a network game). The label says what they are doing.
#[allow(deprecated, clippy::too_many_arguments)] // Interaction, see pointer.rs
fn saw_button(
    mouse: Res<ButtonInput<MouseButton>>,
    keys: Res<ButtonInput<KeyCode>>,
    binds: Option<Res<crate::bindings::Bindings>>,
    arms: Res<Arms>,
    lib: Option<Res<Library>>,
    me: Query<(Entity, &Ship, Has<SawsOff>), With<crate::ship::PlayerShip>>,
    buttons: Query<&Interaction, With<SawButton>>,
    mut plates: Query<&mut Visibility, With<SawPlate>>,
    mut labels: Query<&mut Text, With<SawLabel>>,
    mut orders: crate::commands::Orders,
) {
    let mine = me.single().ok().filter(|(_, ship, _)| lib.as_deref().and_then(|l| l.classes.get(ship.class)).and_then(|c| arms.of(c)).is_some_and(|k| !k.saws.is_empty()));
    for mut v in &mut plates {
        v.set_if_neq(if mine.is_some() { Visibility::Inherited } else { Visibility::Hidden });
    }
    let Some((ship, _, off)) = mine else { return };
    for mut t in &mut labels {
        let want = if off { "Saws off" } else { "Saws on" };
        if t.0 != want {
            t.0 = want.into();
        }
    }
    let clicked = mouse.just_pressed(MouseButton::Left) && buttons.iter().any(crate::pointer::over);
    let key = binds.is_some_and(|b| b.just_pressed(&keys, crate::bindings::Act::SawToggle));
    if clicked || key {
        orders.send(crate::commands::Kind::Saws { ship, on: off });
    }
}

pub fn plugin(app: &mut App) {
    if let Some(arms) = Arms::load(crate::assets_dir()) {
        app.insert_resource(arms).init_resource::<Ready>();
        app.add_systems(FixedUpdate, tick.in_set(crate::battle::Step::AlwaysOn).in_set(crate::battle::BattleActive));
        app.add_systems(Update, (grab_button, retract_button, saw_button).in_set(crate::battle::BattleActive));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_file_parses_with_mirrored_points_and_per_ship_numbers() {
        let arms = Arms::parse(&serde_json::json!({
            "grab": {"reach": 4, "player_auto": false},
            "saw": {"dps": 10},
            "ships": {
                "Ship_A": {"arms": [[5, 1, 2]], "saws": [[3, 0, 0], "bad"], "saw": {"bite": 1}},
                "Ship_B": {"arms": [[0, 4, 1]], "mirror": false, "grab": {"cooldown": 2}}
            }
        }));
        let a = &arms.ships["Ship_A"];
        assert_eq!(a.arms, vec![Vec3::new(5.0, 2.0, -1.0), Vec3::new(-5.0, 2.0, -1.0)], "model (x, y, z) is Bevy (x, z, -y), and its port copy");
        assert_eq!(a.saws.len(), 2, "the bad point is left out");
        assert_eq!((a.grab.reach, a.grab.player_auto, a.grab.time), (4.0, false, Grab::default().time));
        assert_eq!((a.grab.pull_speed, a.grab.standoff), (Grab::default().pull_speed, Grab::default().standoff));
        assert_eq!((a.saw.dps, a.saw.bite, a.saw.reach), (10.0, 1.0, Saw::default().reach));
        let b = &arms.ships["Ship_B"];
        assert_eq!(b.arms.len(), 1, "a point on the keel has no copy");
        assert_eq!((b.grab.cooldown, b.grab.reach), (2.0, 4.0));
        assert_eq!(Arms::parse(&serde_json::json!({})), Arms::default());
    }

    #[test]
    fn the_gap_is_to_the_nearest_section_box_and_a_part_dies_with_its_section() {
        use crate::data::Section;
        let boxed = |min: Vec3, max: Vec3| Section { min, max, ..default() };
        let class = Class {
            sections: vec![boxed(Vec3::new(-2.0, 0.0, -6.0), Vec3::new(2.0, 2.0, 0.0)), boxed(Vec3::new(-2.0, 0.0, 0.0), Vec3::new(2.0, 2.0, 6.0))],
            ..crate::fixed_tests::synthetic_class()
        };
        let tf = Transform::from_xyz(100.0, 0.0, 0.0).with_rotation(Quat::from_rotation_y(std::f32::consts::FRAC_PI_2));
        assert_eq!(hull_gap(&class, &tf, tf.transform_point(Vec3::new(0.0, 1.0, 3.0))), 0.0, "inside");
        let gap = hull_gap(&class, &tf, tf.transform_point(Vec3::new(5.0, 1.0, -3.0)));
        assert!((gap - 3.0).abs() < 1e-4, "3 units off the beam, in the ship's own frame: {gap}");
        let mut health = Health { sections: vec![10.0, 10.0], core: 10.0, destroyed: false };
        let (bow, stern) = (Vec3::new(3.0, 1.0, -5.0), Vec3::new(3.0, 1.0, 5.0));
        assert!(works(&class, &health, bow) && works(&class, &health, stern));
        health.sections[0] = 0.0;
        assert!(!works(&class, &health, bow) && works(&class, &health, stern), "the bow's part stops with the bow");
    }

    #[test]
    fn an_arm_takes_the_captains_target_else_the_nearest_in_reach() {
        let (a, b, c) = (Entity::from_raw_u32(1).unwrap(), Entity::from_raw_u32(2).unwrap(), Entity::from_raw_u32(3).unwrap());
        let cands = [(a, 4.0), (b, 1.0), (c, 9.0)];
        assert_eq!(pick(cands, 5.0, None), Some(b));
        assert_eq!(pick(cands, 5.0, Some(a)), Some(a));
        assert_eq!(pick(cands, 5.0, Some(c)), Some(b), "a target out of reach is not grabbed");
        assert_eq!(pick(cands, 0.5, None), None);
        assert_eq!(pick([(a, 1.0), (b, 1.0)], 5.0, None), Some(a), "a tie goes to the first");
    }

    #[test]
    fn a_bite_splinters_wood_and_sparks_off_iron() {
        let saw = Saw::default();
        assert_eq!(saw.fx_for("Hull Wood"), Some("Splintering_Wood"));
        assert_eq!(saw.fx_for("Iron Plating"), Some("Metal_Sparks"));
        assert_eq!(saw.fx_for("Sail Cloth"), None);
        assert_eq!((saw.fx_scale_for("Hull Wood"), saw.fx_scale_for("Iron Plating")), (0.8, 1.0), "saw splinters a fifth smaller");
        let tuned = saw_of(&serde_json::json!({"fx": {"Iron": "", "Cloth": "Sparks_Light"}}), &saw);
        assert_eq!((tuned.fx_for("Iron Plating"), tuned.fx_for("Sail Cloth")), (None, Some("Sparks_Light")));
    }

    #[test]
    fn a_saw_bites_every_bite_seconds_of_contact() {
        assert_eq!(bites(0.0, 0.3, 0.5, true), (0.3, 0));
        let (clock, n) = bites(0.3, 0.3, 0.5, true);
        assert_eq!(n, 1);
        assert!((clock - 0.1).abs() < 1e-5);
        assert_eq!(bites(0.0, 1.2, 0.5, true).1, 2);
        assert_eq!(bites(0.4, 0.3, 0.5, false), (0.0, 0), "contact lost: the clock starts over");
    }

    #[test]
    fn the_bundled_mod_kits_the_pirates() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../mods/pirate_grapple/data/arms.json");
        let arms = Arms::parse(&serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap());
        let with = |f: fn(&Kit) -> usize| {
            let mut v: Vec<&str> = arms.ships.iter().filter(|(_, k)| f(k) > 0).map(|(n, _)| n.as_str()).collect();
            v.sort_unstable();
            v
        };
        assert_eq!(with(|k| k.arms.len()), ["Ship_Pirate_Assault_Cutter", "Ship_Pirate_Barque", "Ship_Pirate_FastAttack", "Ship_Pirate_Galleon", "Ship_Pirate_Gunboat"]);
        assert_eq!(with(|k| k.saws.len()), ["Ship_Pirate_Carrack", "Ship_Pirate_FastAttack", "Ship_Pirate_Schooner"]);
        assert!(arms.ships.values().all(|k| k.arms.len() % 2 == 0 && k.saws.len() % 2 == 0), "every arm and saw has its port twin");
        assert_eq!(arms.ships["Ship_Pirate_Carrack"].saw, Saw::default(), "the file's defaults are the engine's");
        assert_eq!(arms.ships["Ship_Pirate_Galleon"].grab, Grab::default());
    }

    #[derive(Resource, Default)]
    struct Cuts(Vec<(Entity, Entity, f32)>);
    fn cuts(mut rams: MessageReader<crate::collision::Ram>, mut got: ResMut<Cuts>) {
        got.0.extend(rams.read().map(|r| (r.a, r.b, r.damage)));
    }

    #[test]
    fn an_arm_grabs_a_close_enemy_once_and_a_saw_bites_it() {
        use crate::data::Section;
        let hull = || Section { min: Vec3::new(-2.0, 0.0, -2.0), max: Vec3::new(2.0, 2.0, 2.0), ..default() };
        let class = Class { name: "Ship_Arms".into(), sections: vec![hull()], ..crate::fixed_tests::synthetic_class() };
        let mut app = App::new();
        app.init_resource::<Time>()
            .init_resource::<Cuts>()
            .add_message::<crate::collision::Ram>()
            .add_message::<crate::boarding::BoardMsg>()
            .init_resource::<Ready>()
            .insert_resource(Library {
                classes: vec![class, Class { name: "Ship_Plain".into(), sections: vec![hull()], ..crate::fixed_tests::synthetic_class() }],
                guns: default(),
                bullets: default(),
                names: default(),
                clips: default(),
            })
            .insert_resource(Arms::parse(&serde_json::json!({"saw": {"bite": 0.5, "dps": 8}, "ships": {"Ship_Arms": {"arms": [[3, 0, 1]], "saws": [[3, 0, 1]]}}})))
            .add_systems(Update, (tick, cuts).chain());
        let body = |class, side, x: f32| (Ship::new(class, side), Transform::from_xyz(x, 0.0, 0.0), Health { sections: vec![50.0], core: 50.0, destroyed: false });
        let me = app.world_mut().spawn(body(0, crate::Side::Enemy, 0.0)).id();
        let foe = app.world_mut().spawn((body(1, crate::Side::Player, 6.0), Boardable::ship("Ship_Arms", crate::boarding::Skill::Average, true))).id();
        let step = |app: &mut App, dt: f32| {
            app.world_mut().resource_mut::<Time>().advance_by(std::time::Duration::from_secs_f32(dt));
            app.update();
        };
        step(&mut app, 0.3);
        step(&mut app, 0.3);
        let grips: Vec<(Entity, Entity, Option<Vec3>)> = app.world_mut().query::<&Grapple>().iter(app.world()).map(|g| (g.grappler(), g.target(), g.arm())).collect();
        assert_eq!(grips, vec![(me, foe, Some(Vec3::new(3.0, 1.0, 0.0)))], "one grip, from the starboard arm, 1 unit off the hull");
        let cue = *app.world().get::<Cue>(me).unwrap();
        assert_eq!((cue.grip, cue.saw), ([true, false], true));
        assert_eq!(cue.hold[0], Some((foe, Vec3::new(-2.0, 1.0, 0.0), false)), "the claw holds the foe's near face, in its frame (still in flight: nothing reels it here)");
        assert_eq!(app.world().resource::<Cuts>().0, vec![(foe, me, 4.0)], "0.6 s of contact: one bite of 8 x 0.5");
        app.world_mut().entity_mut(me).insert(SawsOff);
        step(&mut app, 0.6);
        assert_eq!(app.world().get::<Cue>(me).map(|c| (c.saw, c.saws_off)), Some((false, true)), "stowed, the saw cuts nothing");
        assert_eq!(app.world().resource::<Cuts>().0.len(), 1);
        app.world_mut().entity_mut(me).remove::<SawsOff>();
        app.world_mut().entity_mut(foe).get_mut::<Transform>().unwrap().translation.x = 30.0;
        step(&mut app, 0.3);
        assert_eq!(app.world().get::<Cue>(me).map(|c| c.saw), Some(false), "out of reach, the saw idles");
        assert_eq!(app.world().resource::<Cuts>().0.len(), 1);
    }

    #[test]
    fn a_players_command_ship_grabs_only_when_asked_and_offers_the_grab_meanwhile() {
        use crate::data::Section;
        let hull = || Section { min: Vec3::new(-2.0, 0.0, -2.0), max: Vec3::new(2.0, 2.0, 2.0), ..default() };
        let mut app = App::new();
        app.init_resource::<Time>()
            .add_message::<crate::collision::Ram>()
            .add_message::<crate::boarding::BoardMsg>()
            .init_resource::<Ready>()
            .insert_resource(Library {
                classes: vec![
                    Class { name: "Ship_Arms".into(), sections: vec![hull()], ..crate::fixed_tests::synthetic_class() },
                    Class { name: "Ship_Plain".into(), sections: vec![hull()], ..crate::fixed_tests::synthetic_class() },
                ],
                guns: default(),
                bullets: default(),
                names: default(),
                clips: default(),
            })
            .insert_resource(Arms::parse(&serde_json::json!({"grab": {"player_auto": false}, "ships": {"Ship_Arms": {"arms": [[3, 0, 1]]}}})))
            .add_systems(Update, tick);
        let body = |class, side, x: f32| (Ship::new(class, side), Transform::from_xyz(x, 0.0, 0.0), Health { sections: vec![50.0], core: 50.0, destroyed: false });
        let me = app.world_mut().spawn((body(0, crate::Side::Player, 0.0), crate::commands::Commander(crate::commands::PlayerId(0)))).id();
        let foe = app.world_mut().spawn((body(1, crate::Side::Enemy, 6.0), Boardable::ship("Ship_Plain", crate::boarding::Skill::Average, true))).id();
        let step = |app: &mut App| {
            app.world_mut().resource_mut::<Time>().advance_by(std::time::Duration::from_secs_f32(0.1));
            app.update();
        };
        let grips = |app: &mut App| app.world_mut().query::<&Grapple>().iter(app.world()).count();
        step(&mut app);
        step(&mut app);
        assert_eq!(grips(&mut app), 0, "a person's ship does not grab on its own");
        assert_eq!(app.world().resource::<Ready>().first(me), Some(foe), "the Grab icon offers the foe");
        app.world_mut().write_message(crate::boarding::BoardMsg::Grapple { grappler: me, target: foe });
        step(&mut app);
        assert_eq!(grips(&mut app), 1, "asked, the arm takes hold");
        assert_eq!(app.world().resource::<Ready>().first(me), None, "holding, nothing more to offer");
    }
}
