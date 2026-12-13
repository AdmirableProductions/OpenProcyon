//! Not retail: draw-only spaghettification of a wreck or a sinking hull near a black hole (`spaghetti` in the `black_holes`
//! block). The mesh is elongated along the line from the hull to the hole and thinned across it. How far that goes follows how
//! deep the hull is inside `reach` and how close it is to the drawn horizon.
//!
//! Drawing only. The hull's `Transform` is never written, nor is its velocity, the pull, or the kill. What changes is the mesh's
//! `GlobalTransform` after propagation, and only for that frame's picture: the next tick rebuilds it from the local transforms
//! before gameplay reads it. Guns and effect entities are left on the pose propagation gave them.

use bevy::math::{Affine3A, Mat3A, Vec3A};
use bevy::prelude::*;
use serde_json::Value;

use super::super::{Look, num};
use crate::blackhole::Pull;
use crate::combat::{Asteroid, GunPart, Shell, Sinking};
use crate::data::crew_nodes::SceneryType;
use crate::fx::Fx;
use crate::{Ship, rules::refs::is_wrecked_hull};

/// Smallest scale written into a matrix. Exact zero cannot be inverted (the renderer's normal matrix), so a vanished hull is
/// collapsed to this instead of 0. It is far below a pixel at any battle distance.
const DRAW_FLOOR: f32 = 1.0e-4;

/// Not retail: `spaghetti` in the `black_holes` block. Defaults draw nothing (`stretch` 1, `thin` 1, `vanish` 0).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Spaghetti {
    /// Length along the line to the hole, at the drawn horizon. 1 leaves the mesh as it is.
    pub stretch: f32,
    /// Scale on the two axes across that line, at the drawn horizon. 1 leaves the mesh as it is.
    pub thin: f32,
    /// Where the stretch begins, a share of the pull radius. 1 is the rim of the pull.
    pub reach: f32,
    /// A share of the pull radius, inside the horizon, at which the mesh has shrunk away. 0 never shrinks it.
    pub vanish: f32,
}

impl Default for Spaghetti {
    fn default() -> Self {
        Self { stretch: 1.0, thin: 1.0, reach: 1.0, vanish: 0.0 }
    }
}

impl Spaghetti {
    /// True when every hull is drawn exactly as propagation left it.
    pub fn is_neutral(self) -> bool {
        self.stretch == 1.0 && self.thin == 1.0 && self.vanish == 0.0
    }
}

/// The pose the picture uses: world rotation mapping local +X onto `toward`, and `(along, across, across)`.
#[cfg(test)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Visual {
    pub rotation: Quat,
    pub scale: Vec3,
}

/// Absent, `false`, or a non-object other than `true`: off. `true` and `{}` are the neutral defaults.
pub fn parse(v: &Value) -> Option<Spaghetti> {
    if v.is_null() || v.as_bool() == Some(false) {
        return None;
    }
    if v.as_bool() == Some(true) {
        return Some(Spaghetti::default());
    }
    v.is_object().then(|| Spaghetti {
        stretch: num(&v["stretch"], 1.0).clamp(1.0, 24.0),
        thin: num(&v["thin"], 1.0).clamp(0.0, 1.0),
        reach: num(&v["reach"], 1.0).clamp(0.0, 1.0),
        vanish: num(&v["vanish"], 0.0).clamp(0.0, 1.0),
    })
}

/// Axial and cross-section scale at `distance` from the hole. `None` is the unstretched mesh.
///
/// `reach` is the outer edge (a share of `radius`) and `horizon` the drawn pit. The fraction from that edge to the pit is how
/// deep the hull is in the reach and how close it is to the horizon; it is squared, so the outer part barely shows and the
/// horizon wears the authored `stretch` and `thin`. Inside the horizon a `vanish` above 0 shrinks the mesh to nothing.
pub fn scales(distance: f32, radius: f32, horizon: f32, sp: Spaghetti) -> Option<(f32, f32)> {
    if sp.is_neutral() || radius <= 0.0 {
        return None;
    }
    let outer = sp.reach.clamp(0.0, 1.0) * radius;
    let pit = horizon.clamp(0.0, 0.95) * radius;
    if distance > outer {
        return None;
    }
    // Inside the drawn horizon (or inside a reach that already sits in it): the authored scales, then the vanish shrink.
    let (along, across) = if distance <= pit {
        if sp.vanish <= 0.0 {
            (sp.stretch, sp.thin)
        } else {
            let vanish_r = (sp.vanish * radius).min(pit);
            let fade = ((distance - vanish_r) / (pit - vanish_r).max(1.0e-4)).clamp(0.0, 1.0);
            (sp.stretch * fade, sp.thin * fade)
        }
    } else {
        let u = ((outer - distance) / (outer - pit).max(1.0e-4)).clamp(0.0, 1.0);
        let t = u * u;
        (1.0 + (sp.stretch - 1.0) * t, 1.0 + (sp.thin - 1.0) * t)
    };
    if (along - 1.0).abs() <= 1.0e-5 && (across - 1.0).abs() <= 1.0e-5 { None } else { Some((along, across)) }
}

/// World rotation whose +X lies along `toward` (the hull toward the hole), with `along` on that axis and `across` on the other two.
#[cfg(test)]
pub fn visual(toward: Vec3, along: f32, across: f32) -> Visual {
    let rotation = toward.try_normalize().map(|axis| Quat::from_rotation_arc(Vec3::X, axis)).unwrap_or(Quat::IDENTITY);
    Visual { rotation, scale: Vec3::new(along, across, across) }
}

/// `base` with positions measured from `origin` scaled by `along` along `toward` and by `across` on the plane across it.
pub fn stretch_global(origin: Vec3, toward: Vec3, along: f32, across: f32, base: GlobalTransform) -> GlobalTransform {
    let (along, across) = if along.abs() <= 1.0e-6 && across.abs() <= 1.0e-6 { (DRAW_FLOOR, DRAW_FLOOR) } else { (along, across) };
    let Some(axis) = toward.try_normalize() else {
        return if along <= DRAW_FLOOR * 2.0 { GlobalTransform::from_translation(origin) } else { base };
    };
    let map = |v: Vec3| {
        let parallel = axis * v.dot(axis);
        (v - parallel) * across + parallel * along
    };
    let affine = base.affine();
    let col = |c: Vec3A| Vec3A::from(map(Vec3::from(c)));
    let linear = Mat3A::from_cols(col(affine.matrix3.x_axis), col(affine.matrix3.y_axis), col(affine.matrix3.z_axis));
    let translation = Vec3A::from(origin + map(Vec3::from(affine.translation) - origin));
    // `GlobalTransform` is built from a `Mat4`; the affine has no perspective, so the round trip keeps the stretch.
    GlobalTransform::from(Mat4::from(Affine3A { matrix3: linear, translation }))
}

/// The world pose propagation would give `entity`, folded from local `Transform`s. Ignores whatever `GlobalTransform` holds.
fn composed(entity: Entity, locals: &Query<&Transform>, parents: &Query<&ChildOf>) -> GlobalTransform {
    let mut chain = [Transform::IDENTITY; 24];
    let mut n = 0;
    let mut e = entity;
    loop {
        if n == chain.len() {
            break;
        }
        let Ok(tf) = locals.get(e) else { break };
        chain[n] = *tf;
        n += 1;
        match parents.get(e) {
            Ok(p) => e = p.parent(),
            Err(_) => break,
        }
    }
    chain[..n].iter().rev().fold(GlobalTransform::IDENTITY, |acc, tf| acc.mul_transform(*tf))
}

fn under_skipped(e: Entity, skip: &Query<(), Or<(With<GunPart>, With<Fx>)>>, parents: &Query<&ChildOf>) -> bool {
    skip.contains(e) || parents.iter_ancestors(e).any(|a| skip.contains(a))
}

fn qualifies(kind: Option<&SceneryType>, sinking: bool) -> bool {
    sinking || kind.is_some_and(|t| is_wrecked_hull(&t.0))
}

/// Set on a mesh whose drawn `GlobalTransform` was replaced. The tick clears it back to the local-transform pose before gameplay.
#[derive(Component)]
pub(super) struct Drawn;

/// On a hull whose meshes are being drawn stretched. The logical entity keeps its own `Transform`.
#[derive(Component)]
pub struct SpaghettiVisual;

type Holes<'w, 's> = Query<'w, 's, (&'static Transform, &'static Pull), (Without<Ship>, Without<Asteroid>, Without<Shell>)>;

/// Before the tick: meshes this drew last frame go back to the pose their local transforms describe, so gameplay reads that.
pub(super) fn restore(mut globals: Query<&mut GlobalTransform>, drawn: Query<Entity, With<Drawn>>, locals: Query<&Transform>, parents: Query<&ChildOf>) {
    for e in &drawn {
        let pose = composed(e, &locals, &parents);
        if let Ok(mut gt) = globals.get_mut(e) {
            gt.set_if_neq(pose);
        }
    }
}

/// After propagation: stretch wreck and sinking-hull meshes toward the nearest hole. Guns and effects are not touched.
#[expect(clippy::too_many_arguments, reason = "a Bevy system: one parameter per query it uses")]
pub(super) fn draw(
    mut commands: Commands,
    look: Res<Look>,
    holes: Holes,
    subjects: Query<(Entity, &Transform, Option<&SceneryType>, Has<Sinking>), Or<(With<Sinking>, With<SceneryType>)>>,
    marked: Query<Entity, With<SpaghettiVisual>>,
    children: Query<&Children>,
    parents: Query<&ChildOf>,
    locals: Query<&Transform>,
    meshes: Query<(), With<Mesh3d>>,
    skip: Query<(), Or<(With<GunPart>, With<Fx>)>>,
    drawn: Query<(), With<Drawn>>,
    mut globals: Query<&mut GlobalTransform>,
) {
    let Some(sp) = look.black_holes.as_ref().and_then(|b| b.spaghetti) else {
        return;
    };
    let horizon = look.black_holes.as_ref().map(|b| b.horizon).unwrap_or(0.25);
    if sp.is_neutral() {
        for e in &marked {
            release(&mut commands, e, &children, &parents, &locals, &meshes, &skip, &drawn, &mut globals);
        }
        return;
    }
    let holes: Vec<(Vec3, Pull)> = holes.iter().map(|(tf, pull)| (tf.translation, *pull)).collect();
    let mut active = Vec::new();
    for (e, tf, kind, sinking) in &subjects {
        if !qualifies(kind, sinking) {
            continue;
        }
        let Some((centre, pull)) = nearest(&holes, tf.translation, sp.reach) else {
            continue;
        };
        let distance = centre.distance(tf.translation);
        let Some((along, across)) = scales(distance, pull.radius, horizon, sp) else {
            continue;
        };
        let toward = centre - tf.translation;
        commands.entity(e).insert(SpaghettiVisual);
        active.push(e);
        for d in children.iter_descendants(e) {
            if !meshes.contains(d) || under_skipped(d, &skip, &parents) {
                continue;
            }
            let posed = stretch_global(tf.translation, toward, along, across, composed(d, &locals, &parents));
            if let Ok(mut gt) = globals.get_mut(d) {
                gt.set_if_neq(posed);
            }
            if !drawn.contains(d) {
                commands.entity(d).insert(Drawn);
            }
        }
    }
    for e in marked.iter().filter(|e| !active.contains(e)) {
        release(&mut commands, e, &children, &parents, &locals, &meshes, &skip, &drawn, &mut globals);
    }
}

fn nearest(holes: &[(Vec3, Pull)], at: Vec3, reach: f32) -> Option<(Vec3, Pull)> {
    holes
        .iter()
        .filter_map(|(centre, pull)| {
            let d = centre.distance(at);
            (d <= reach * pull.radius).then_some((d, *centre, *pull))
        })
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .map(|(_, centre, pull)| (centre, pull))
}

#[expect(clippy::too_many_arguments, reason = "the draw system's queries, passed through so a hull that has left the reach is put back")]
fn release(
    commands: &mut Commands,
    subject: Entity,
    children: &Query<&Children>,
    parents: &Query<&ChildOf>,
    locals: &Query<&Transform>,
    meshes: &Query<(), With<Mesh3d>>,
    skip: &Query<(), Or<(With<GunPart>, With<Fx>)>>,
    drawn: &Query<(), With<Drawn>>,
    globals: &mut Query<&mut GlobalTransform>,
) {
    commands.entity(subject).remove::<SpaghettiVisual>();
    for d in children.iter_descendants(subject) {
        if !drawn.contains(d) || !meshes.contains(d) || under_skipped(d, skip, parents) {
            continue;
        }
        let pose = composed(d, locals, parents);
        if let Ok(mut gt) = globals.get_mut(d) {
            gt.set_if_neq(pose);
        }
        commands.entity(d).remove::<Drawn>();
    }
}

#[cfg(test)]
mod tests {
    use super::super::Look;
    use super::{Drawn, *};
    use crate::blackhole::Pull;
    use crate::combat::{GunPart, Health, Library, Sinking};
    use crate::data::crew_nodes::SceneryType;
    use crate::field::{self, FieldVelocity};
    use crate::{Ship, Side, TICK_SECS};
    use bevy::time::TimeUpdateStrategy;
    use serde_json::{Value, json};
    use std::time::Duration;

    fn tuned() -> Spaghetti {
        Spaghetti { stretch: 12.0, thin: 0.04, reach: 0.6, vanish: 0.01 }
    }

    #[test]
    fn defaults_are_neutral_and_each_key_parses() {
        assert!(parse(&Value::Null).is_none());
        assert!(parse(&json!(false)).is_none());
        assert!(parse(&json!("no")).is_none());
        let neutral = parse(&json!({})).unwrap();
        assert!(neutral.is_neutral() && parse(&json!(true)).unwrap() == Spaghetti::default());
        assert!(scales(10.0, 260.0, 0.08, neutral).is_none(), "omitted numbers do not move a vertex");
        let stretch = parse(&json!({"stretch": 12})).unwrap();
        let thin = parse(&json!({"thin": 0.04})).unwrap();
        let reach = parse(&json!({"reach": 0.6})).unwrap();
        let vanish = parse(&json!({"vanish": 0.01})).unwrap();
        assert_eq!(stretch.stretch, 12.0);
        assert_eq!(thin.thin, 0.04);
        assert_eq!((reach.reach, reach.stretch, reach.thin), (0.6, 1.0, 1.0));
        assert_eq!(vanish.vanish, 0.01);
        assert!(stretch.thin == 1.0 && thin.stretch == 1.0 && vanish.stretch == 1.0, "an unset key keeps its default");
        let clamped = parse(&json!({"stretch": 100, "thin": -1, "reach": 4, "vanish": -2})).unwrap();
        assert_eq!((clamped.stretch, clamped.thin, clamped.reach, clamped.vanish), (24.0, 0.0, 1.0, 0.0));
        let capped = parse(&json!({"thin": 3, "reach": -1, "vanish": 8})).unwrap();
        assert_eq!((capped.thin, capped.reach, capped.vanish), (1.0, 0.0, 1.0));
    }

    #[test]
    fn the_horizon_wears_the_authored_scales_and_vanish_shrinks() {
        let pull = Pull::for_terrain("Terrain_BlackHole_Med").unwrap();
        let (r, h, sp) = (pull.radius, 0.08, tuned());
        assert!(scales(r * sp.reach, r, h, sp).is_none(), "the rim of the reach is unstretched");
        assert!(scales(r, r, h, sp).is_none());
        let (full_a, full_t) = scales(r * h, r, h, sp).unwrap();
        assert!((full_a - sp.stretch).abs() < 1.0e-3 && (full_t - sp.thin).abs() < 1.0e-3, "{full_a} {full_t}");
        let (mid_a, mid_t) = scales(r * 0.4, r, h, sp).unwrap();
        assert!(mid_a > 1.0 && mid_a < sp.stretch && mid_t < 1.0 && mid_t > sp.thin, "{mid_a} {mid_t}");
        assert_eq!(scales(r * sp.vanish, r, h, sp), Some((0.0, 0.0)));
        assert_eq!(scales(0.0, r, h, sp), Some((0.0, 0.0)));
        // No vanish key: inside the horizon the mesh stays fully drawn, it does not disappear.
        let hold = Spaghetti { vanish: 0.0, ..sp };
        assert_eq!(scales(0.0, r, h, hold), Some((sp.stretch, sp.thin)));
    }

    #[test]
    fn the_stretch_is_radial_and_leaves_the_origin_put() {
        let origin = Vec3::new(40.0, 2.0, 30.0);
        let hole = Vec3::new(0.0, 2.0, 0.0);
        let toward = hole - origin;
        let radial = toward.normalize();
        let (along, across) = (12.0, 0.04);
        let vis = visual(toward, along, across);
        let axis = vis.rotation * Vec3::X;
        assert!(axis.dot(radial) > 1.0 - 1.0e-5, "local +X lies on the line to the hole, got {axis:?} vs {radial:?}");
        assert_eq!(vis.scale, Vec3::new(along, across, across));
        let base = GlobalTransform::from(Transform::from_translation(origin).with_rotation(Quat::from_rotation_y(0.4)));
        let drawn = stretch_global(origin, toward, along, across, base);
        assert!(drawn.transform_point(Vec3::ZERO).distance(base.transform_point(Vec3::ZERO)) < 1.0e-3, "the mesh origin stays");
        let side = radial.cross(Vec3::Y).normalize();
        let on_axis = drawn.transform_point(base.affine().inverse().transform_point3(origin + radial));
        let off_axis = drawn.transform_point(base.affine().inverse().transform_point3(origin + side));
        assert!(on_axis.distance(origin + radial * along) < 1.0e-3, "elongated along the radial, got {on_axis:?}");
        assert!(off_axis.distance(origin + side * across) < 1.0e-3, "thinned across it, got {off_axis:?}");
        let collapsed = stretch_global(origin, toward, 0.0, 0.0, base);
        assert!(collapsed.transform_point(Vec3::X).distance(origin) < 1.0e-2, "a vanished hull shrinks onto its origin");
    }

    fn class() -> crate::data::Class {
        crate::data::Class {
            bow: 6.5,
            phys: crate::data::Physics { mass: 4000.0, thrust: 1862.0 * 4.0, max_speed: 1.0, rot_friction: 1.0, max_ang_acc: 0.2 },
            ..crate::fixed_tests::synthetic_class()
        }
    }

    fn battle(spaghetti: bool) -> App {
        let mut app = App::new();
        let block = if spaghetti { json!({"horizon": 0.08, "spaghetti": {"stretch": 12, "thin": 0.04, "reach": 0.6, "vanish": 0.01}}) } else { json!({}) };
        app.add_plugins((MinimalPlugins, bevy::transform::TransformPlugin))
            .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_secs_f32(TICK_SECS)))
            .add_message::<crate::combat::Destroyed>()
            .insert_resource(Library { classes: vec![class()], guns: default(), bullets: default(), names: default(), clips: default() })
            .insert_resource(Look::parse(&json!({"black_holes": block})))
            .add_systems(Update, (field::forces, field::integrate).chain());
        if spaghetti {
            app.add_systems(FixedPreUpdate, restore).add_systems(PostUpdate, draw.after(bevy::transform::TransformSystems::Propagate));
        }
        app
    }

    fn hull(app: &mut App, at: Vec3, sinking: bool) -> (Entity, Entity, Entity) {
        let health = Health::new(&app.world().resource::<Library>().classes[0]);
        let mut e = app.world_mut().spawn((Ship { heading: 0.4, speed: 1.5, ..Ship::new(0, Side::Player) }, health, Transform::from_translation(at)));
        if sinking {
            e.insert(Sinking::new());
        }
        let ship = e.id();
        let mesh = app.world_mut().spawn((Mesh3d(Handle::<Mesh>::default()), Transform::IDENTITY, GlobalTransform::IDENTITY, ChildOf(ship))).id();
        let gun = app.world_mut().spawn((GunPart, Mesh3d(Handle::<Mesh>::default()), Transform::from_xyz(1.0, 0.5, -2.0), GlobalTransform::IDENTITY, ChildOf(ship))).id();
        (ship, mesh, gun)
    }

    fn wreck(app: &mut App, at: Vec3) -> (Entity, Entity) {
        let ship = app.world_mut().spawn((SceneryType("Ship_Navy_Frigate_Wrecked".into()), Transform::from_translation(at).with_rotation(Quat::from_rotation_y(0.3)))).id();
        let mesh = app.world_mut().spawn((Mesh3d(Handle::<Mesh>::default()), Transform::from_xyz(0.0, 1.0, 0.0), GlobalTransform::IDENTITY, ChildOf(ship))).id();
        (ship, mesh)
    }

    fn pose(app: &App, e: Entity) -> (Transform, FieldVelocity, f32) {
        let tf = *app.world().get::<Transform>(e).unwrap();
        let field = *app.world().get::<FieldVelocity>(e).unwrap();
        let speed = app.world().get::<Ship>(e).unwrap().speed;
        (tf, field, speed)
    }

    #[test]
    fn after_n_frames_only_the_visual_changes_and_it_points_at_the_hole() {
        const N: i32 = 30;
        let pull = Pull::for_terrain("Terrain_BlackHole_Med").unwrap();
        let mut with = battle(true);
        let mut without = battle(false);
        for app in [&mut with, &mut without] {
            app.world_mut().spawn((Transform::default(), pull));
        }
        let (sink, sink_mesh, sink_gun) = hull(&mut with, Vec3::new(pull.radius * 0.5, 0.0, 0.0), true);
        let (live, live_mesh, live_gun) = hull(&mut with, Vec3::new(pull.radius * 0.45, 0.0, 8.0), false);
        let (hulk, hulk_mesh) = wreck(&mut with, Vec3::new(40.0, 0.0, 30.0));
        let (sink_b, sink_mesh_b, sink_gun_b) = hull(&mut without, Vec3::new(pull.radius * 0.5, 0.0, 0.0), true);
        let (live_b, live_mesh_b, live_gun_b) = hull(&mut without, Vec3::new(pull.radius * 0.45, 0.0, 8.0), false);
        let (hulk_b, hulk_mesh_b) = wreck(&mut without, Vec3::new(40.0, 0.0, 30.0));
        let sink_local = *with.world().get::<Transform>(sink_mesh).unwrap();
        let gun_local = *with.world().get::<Transform>(sink_gun).unwrap();
        let hulk_start = *with.world().get::<Transform>(hulk).unwrap();
        for _ in 0..N {
            with.update();
            without.update();
        }
        let (a, fa, sa) = pose(&with, sink);
        let (b, fb, sb) = pose(&without, sink_b);
        assert_eq!((a, fa, sa), (b, fb, sb), "the sinking hull's transform, field velocity and speed match the run without spaghetti");
        assert!(a.translation.x < pull.radius * 0.5, "the existing pull did move it, so the comparison is not an idle ship");
        let (la, lfa, lsa) = pose(&with, live);
        let (lb, lfb, lsb) = pose(&without, live_b);
        assert_eq!((la, lfa, lsa), (lb, lfb, lsb), "a live hull is not a spaghetti subject, and it is not moved either");
        assert_eq!(*with.world().get::<Transform>(hulk).unwrap(), hulk_start);
        assert_eq!(*with.world().get::<Transform>(hulk).unwrap(), *without.world().get::<Transform>(hulk_b).unwrap());
        assert_eq!(*with.world().get::<Transform>(sink_mesh).unwrap(), sink_local, "the mesh's own transform is the model's, not the stretch");
        assert_eq!(*with.world().get::<Transform>(sink_gun).unwrap(), gun_local);
        assert_eq!(with.world().get::<ChildOf>(sink_gun).unwrap().parent(), sink);
        assert_eq!(without.world().get::<ChildOf>(sink_gun_b).unwrap().parent(), sink_b);
        let gun_at = |app: &App, gun: Entity| app.world().get::<GlobalTransform>(gun).unwrap().translation();
        assert!(gun_at(&with, sink_gun).distance(gun_at(&without, sink_gun_b)) < 1.0e-3, "the gun is drawn where the unstretched hull puts it");
        assert!(gun_at(&with, live_gun).distance(gun_at(&without, live_gun_b)) < 1.0e-3);
        assert!(with.world().get::<SpaghettiVisual>(live).is_none(), "a live ship is not stretched");
        assert!(with.world().get::<SpaghettiVisual>(sink).is_some());
        let drawn = with.world().get::<GlobalTransform>(sink_mesh).unwrap();
        let plain = without.world().get::<GlobalTransform>(sink_mesh_b).unwrap();
        let origin = a.translation;
        let radial = (Vec3::ZERO - origin).normalize();
        assert!(drawn.transform_point(Vec3::ZERO).distance(origin) < 1.0e-3, "the stretch is about the hull, so its origin stays");
        let (along, across) = scales(origin.length(), pull.radius, 0.08, tuned()).unwrap();
        let vis = visual(-origin, along, across);
        assert!(vis.rotation.mul_vec3(Vec3::X).dot(radial) > 1.0 - 1.0e-4, "the drawn axis points at the hole");
        assert!(vis.scale.x > vis.scale.y && (vis.scale.y - vis.scale.z).abs() < 1.0e-5, "long along the radius, thin across it");
        let side = radial.cross(Vec3::Y).normalize();
        let long = drawn.transform_point(radial);
        let flat = drawn.transform_point(side);
        assert!(long.distance(origin + radial * vis.scale.x) < 1.0e-2, "the mesh vertex on the radial is the elongated one");
        assert!(flat.distance(origin + side * vis.scale.y) < 1.0e-2, "the mesh vertex across it is the thinned one");
        assert!(plain.transform_point(radial).distance(origin + radial) < 1.0e-2, "without the key that vertex is not elongated");
        let hulk_tf = *with.world().get::<Transform>(hulk).unwrap();
        let hulk_drawn = with.world().get::<GlobalTransform>(hulk_mesh).unwrap();
        let hulk_plain = without.world().get::<GlobalTransform>(hulk_mesh_b).unwrap();
        let hulk_radial = (Vec3::ZERO - hulk_tf.translation).normalize();
        let (hulk_along, hulk_across) = scales(hulk_tf.translation.length(), pull.radius, 0.08, tuned()).unwrap();
        let hulk_vis = visual(-hulk_tf.translation, hulk_along, hulk_across);
        assert!(hulk_vis.rotation.mul_vec3(Vec3::X).dot(hulk_radial) > 1.0 - 1.0e-4);
        assert!(hulk_drawn.transform_point(Vec3::ZERO).distance(hulk_plain.transform_point(Vec3::ZERO)) > 0.1, "the wreck mesh is drawn off its rest pose");
        assert_eq!(with.world().get::<Transform>(hulk_mesh).unwrap().translation, without.world().get::<Transform>(hulk_mesh_b).unwrap().translation);
        let live_drawn = with.world().get::<GlobalTransform>(live_mesh).unwrap().translation();
        let live_plain = without.world().get::<GlobalTransform>(live_mesh_b).unwrap().translation();
        assert!(live_drawn.distance(live_plain) < 1.0e-3, "a live hull's mesh is not stretched");
    }

    #[test]
    fn neutral_defaults_do_not_touch_a_mesh() {
        let mut app = battle(true);
        app.insert_resource(Look::parse(&json!({"black_holes": {"spaghetti": {}}})));
        app.world_mut().spawn((Transform::default(), Pull::for_terrain("Terrain_BlackHole_Small").unwrap()));
        let (ship, mesh, _) = hull(&mut app, Vec3::new(40.0, 0.0, 0.0), true);
        app.update();
        assert!(app.world().get::<SpaghettiVisual>(ship).is_none());
        assert!(!app.world().get_entity(mesh).unwrap().contains::<Drawn>());
        let gt = *app.world().get::<GlobalTransform>(mesh).unwrap();
        let tf = *app.world().get::<Transform>(ship).unwrap();
        assert!(gt.translation().distance(tf.translation) < 1.0e-4);
    }
}
