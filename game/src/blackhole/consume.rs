//! Not retail: destroyed hulls inside a hole's pull radius are drawn into it and stretched toward the centre.
//! Off unless the active look sets `black_holes.consume_wrecks` and the compare master (and the `black_holes` group) are on.
//! Presentation only: it never runs on a live ship, and a wreck is already counted destroyed.
use bevy::math::ops;
use bevy::prelude::*;

use super::{BlackHole, Pull};
use crate::combat::Debris;
use crate::look_flags::LookExtras;
use crate::{Health, Ship};

/// Not retail: tunables for the wreck-infall look (`black_holes.consume_wrecks`). Shares of the pull radius unless noted.
#[derive(Resource, Clone, Copy, Debug, PartialEq)]
pub struct ConsumeWrecks {
    /// Acceleration at the rim, a share of the pull radius per second squared.
    pub accel: f32,
    /// Acceleration at and inside the core, a share of the pull radius per second squared.
    pub accel_core: f32,
    /// Clockwise sideways / inward, the same convention as the live-ship pull (`DRIFT_SWIRL`).
    pub swirl: f32,
    /// Scale along the line to the centre at the vanish radius.
    pub stretch: f32,
    /// Scale on the two axes across the line to the centre at the vanish radius.
    pub thin: f32,
    /// The wreck vanishes at this share of the pull radius (inside the horizon).
    pub vanish: f32,
}

impl ConsumeWrecks {
    pub const ACCEL: f32 = 0.08;
    pub const ACCEL_CORE: f32 = 0.55;
    pub const SWIRL: f32 = 0.45;
    pub const STRETCH: f32 = 4.0;
    pub const THIN: f32 = 0.12;
    pub const VANISH: f32 = 0.08;

    pub fn defaults() -> Self {
        Self { accel: Self::ACCEL, accel_core: Self::ACCEL_CORE, swirl: Self::SWIRL, stretch: Self::STRETCH, thin: Self::THIN, vanish: Self::VANISH }
    }
}

impl Default for ConsumeWrecks {
    fn default() -> Self {
        Self::defaults()
    }
}

/// Not retail: a destroyed hull being drawn into a hole. Absent unless the look option is on.
#[derive(Component, Debug, Clone, Copy)]
pub struct WreckInfall {
    pub velocity: Vec3,
    pub hole: Vec3,
    pub radius: f32,
    pub vanished: bool,
}

/// Not retail: added the frame a consumed wreck vanishes, so the hole can flash the way a swallowed ship does.
#[derive(Component)]
pub struct WreckGulp;

/// Horizontal vector from the wreck to the hole's centre.
pub fn inward(hole: Vec3, ship: Vec3) -> Vec3 {
    Vec3::new(hole.x - ship.x, 0.0, hole.z - ship.z)
}

/// Unit direction of the visual fall: toward the centre, turned `swirl` clockwise seen from above.
pub fn infall_dir(hole: Vec3, ship: Vec3, swirl: f32) -> Vec3 {
    let Some(inward) = inward(hole, ship).try_normalize() else { return Vec3::ZERO };
    Quat::from_rotation_y(-ops::atan(swirl)) * inward
}

/// Visual acceleration (units/s²) at `distance`: zero outside the radius; at the rim `accel * radius`; at and inside the core
/// `accel_core * radius`. It does not stop in the core the way the live-ship pull does.
pub fn infall_accel(distance: f32, radius: f32, core: f32, accel: f32, accel_core: f32) -> f32 {
    if distance > radius {
        return 0.0;
    }
    let span = (radius - core).max(1e-4);
    let depth = ((radius - distance) / span).clamp(0.0, 1.0);
    (accel + (accel_core - accel) * depth * depth) * radius
}

/// Clockwise tangent (seen from above) for a unit inward `n`.
fn clockwise_tangent(n: Vec3) -> Vec3 {
    Vec3::new(-n.z, 0.0, n.x)
}

/// One frame of the visual fall, in the hole's plane: radial and clockwise speed are integrated separately so a wreck
/// spirals in instead of slingshotting through the centre. A step that reaches the vanish radius snaps onto it and stops.
pub fn infall_step(pos: Vec3, vel: Vec3, hole: Vec3, radius: f32, core: f32, dt: f32, accel: f32, accel_core: f32, swirl: f32, vanish: f32) -> (Vec3, Vec3) {
    let to_hole = inward(hole, pos);
    let r = to_hole.length();
    let vanish_r = vanish.max(0.0) * radius;
    let Some(n) = to_hole.try_normalize() else {
        return (pos, Vec3::ZERO);
    };
    let tangent = clockwise_tangent(n);
    let a = infall_accel(r, radius, core, accel, accel_core);
    let dir = infall_dir(hole, pos, swirl);
    let v_in = (vel.dot(n) + dir.dot(n) * a * dt).max(0.0);
    let v_t = vel.dot(tangent) + dir.dot(tangent) * a * dt;
    let r_new = (r - v_in * dt).max(vanish_r);
    let arrived = r - v_in * dt <= vanish_r;
    let offset = Vec3::new(pos.x - hole.x, 0.0, pos.z - hole.z);
    let rotated = Quat::from_rotation_y(v_t * dt / r.max(vanish_r.max(1e-3))) * offset;
    let scaled = if r > 1e-6 { rotated * (r_new / r) } else { Vec3::ZERO };
    let pos = Vec3::new(hole.x + scaled.x, pos.y, hole.z + scaled.z);
    if arrived {
        return (pos, Vec3::ZERO);
    }
    let Some(n2) = inward(hole, pos).try_normalize() else {
        return (pos, Vec3::ZERO);
    };
    (pos, n2 * v_in + clockwise_tangent(n2) * v_t)
}

/// Axial and perpendicular scale: 1 at the rim, `stretch` / `thin` just outside the vanish radius, 0 at and inside it.
/// The ease is squared so the stretch shows as the wreck nears the horizon.
pub fn spaghetti_scale(distance: f32, radius: f32, vanish: f32, stretch: f32, thin: f32) -> (f32, f32) {
    let vanish_r = vanish.max(0.0) * radius;
    if distance <= vanish_r {
        return (0.0, 0.0);
    }
    let span = (radius - vanish_r).max(1e-4);
    let t = ((radius - distance) / span).clamp(0.0, 1.0);
    let t = t * t;
    (1.0 + (stretch - 1.0) * t, 1.0 + (thin - 1.0) * t)
}

pub fn vanished(distance: f32, radius: f32, vanish: f32) -> bool {
    distance <= vanish.max(0.0) * radius
}

/// Rotation and scale that stretch local +X toward the hole.
pub fn spaghetti_pose(hole: Vec3, pos: Vec3, along: f32, thin: f32) -> (Quat, Vec3) {
    let Some(axis) = inward(hole, pos).try_normalize() else {
        return (Quat::IDENTITY, Vec3::splat(thin));
    };
    // `from_rotation_y(yaw) * +X` is (cos yaw, 0, -sin yaw); set that equal to `axis`.
    let yaw = ops::atan2(-axis.z, axis.x);
    (Quat::from_rotation_y(yaw), Vec3::new(along, thin, thin))
}

/// Not retail: move and stretch destroyed hulls inside a hole's radius. Live ships are left alone.
pub fn consume_wrecks(
    mut commands: Commands,
    time: Res<Time>,
    extras: Option<Res<LookExtras>>,
    settings: Option<Res<ConsumeWrecks>>,
    holes: Query<(&Transform, &Pull), (With<BlackHole>, Without<Ship>, Without<Debris>)>,
    mut wrecks: Query<(Entity, &mut Transform, &Ship, &Health, Option<&mut WreckInfall>, Has<crate::combat::Sinking>)>,
    mut pieces: Query<(Entity, &mut Transform, &Debris, Option<&mut WreckInfall>), (Without<Ship>, Without<BlackHole>)>,
) {
    let on = extras.is_some_and(|e| e.use_consume_wrecks());
    let settings = settings.as_deref().copied().unwrap_or_default();
    let dt = time.delta_secs();
    if !on {
        for (e, mut tf, _, _, infall, _) in &mut wrecks {
            if infall.is_some() {
                commands.entity(e).remove::<WreckInfall>().remove::<WreckGulp>();
                tf.scale = Vec3::ONE;
            }
        }
        for (e, mut tf, _, infall) in &mut pieces {
            if infall.is_some() {
                commands.entity(e).remove::<WreckInfall>().remove::<WreckGulp>();
                tf.scale = Vec3::ONE;
            }
        }
        return;
    }
    for (e, mut tf, ship, health, mut infall, sinking) in &mut wrecks {
        if !health.destroyed || !sinking {
            continue;
        }
        if infall.as_deref().is_some_and(|w| w.vanished) {
            continue;
        }
        let (hole, radius, vel) = if let Some(w) = infall.as_deref() {
            (w.hole, w.radius, w.velocity)
        } else if let Some(found) = nearest_hole(&holes, tf.translation) {
            let seed = (tf.rotation * Vec3::NEG_Z * ship.speed).with_y(0.0);
            (found.0, found.1, seed)
        } else {
            continue;
        };
        let core = radius / 4.0;
        let (pos, vel) = infall_step(tf.translation, vel, hole, radius, core, dt, settings.accel, settings.accel_core, settings.swirl, settings.vanish);
        tf.translation = pos;
        let distance = inward(hole, pos).length();
        let (along, thin) = spaghetti_scale(distance, radius, settings.vanish, settings.stretch, settings.thin);
        let (rot, scale) = spaghetti_pose(hole, pos, along, thin);
        tf.rotation = rot;
        tf.scale = scale;
        let gone = vanished(distance, radius, settings.vanish);
        if let Some(w) = infall.as_deref_mut() {
            w.velocity = vel;
            w.vanished = gone;
        } else {
            commands.entity(e).insert(WreckInfall { velocity: vel, hole, radius, vanished: gone });
        }
        if gone {
            commands.entity(e).insert(WreckGulp);
        }
    }
    for (e, mut tf, debris, mut infall) in &mut pieces {
        if infall.as_deref().is_some_and(|w| w.vanished) {
            commands.entity(e).despawn();
            continue;
        }
        let (hole, radius, vel) = if let Some(w) = infall.as_deref() {
            (w.hole, w.radius, w.velocity)
        } else if let Some(found) = nearest_hole(&holes, tf.translation) {
            (found.0, found.1, debris.vel.with_y(0.0))
        } else {
            continue;
        };
        let core = radius / 4.0;
        let (pos, vel) = infall_step(tf.translation, vel, hole, radius, core, dt, settings.accel, settings.accel_core, settings.swirl, settings.vanish);
        tf.translation = pos;
        let distance = inward(hole, pos).length();
        let (along, thin) = spaghetti_scale(distance, radius, settings.vanish, settings.stretch, settings.thin);
        let (rot, scale) = spaghetti_pose(hole, pos, along, thin);
        tf.rotation = rot;
        tf.scale = scale;
        let gone = vanished(distance, radius, settings.vanish);
        if let Some(w) = infall.as_deref_mut() {
            w.velocity = vel;
            w.vanished = gone;
        } else {
            commands.entity(e).insert(WreckInfall { velocity: vel, hole, radius, vanished: gone });
        }
        if gone {
            commands.entity(e).insert(WreckGulp);
        }
    }
}

fn nearest_hole(holes: &Query<(&Transform, &Pull), (With<BlackHole>, Without<Ship>, Without<Debris>)>, at: Vec3) -> Option<(Vec3, f32)> {
    holes
        .iter()
        .filter_map(|(tf, pull)| {
            let d = inward(tf.translation, at).length();
            (d <= pull.radius).then_some((d, tf.translation, pull.radius))
        })
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .map(|(_, hole, radius)| (hole, radius))
}

#[cfg(test)]
mod tests {
    use super::*;

    const R: f32 = 145.0;
    const CORE: f32 = 145.0 / 4.0;

    #[test]
    fn accel_is_zero_outside_the_radius_and_rises_toward_the_core() {
        let (a, ac) = (ConsumeWrecks::ACCEL, ConsumeWrecks::ACCEL_CORE);
        assert_eq!(infall_accel(R + 1.0, R, CORE, a, ac), 0.0);
        assert!((infall_accel(R, R, CORE, a, ac) - a * R).abs() < 1e-5);
        assert!((infall_accel(CORE, R, CORE, a, ac) - ac * R).abs() < 1e-5);
        assert!((infall_accel(0.0, R, CORE, a, ac) - ac * R).abs() < 1e-5, "inside the core the fall keeps going");
        let mid = infall_accel((R + CORE) * 0.5, R, CORE, a, ac);
        assert!(mid > a * R && mid < ac * R, "{mid}");
    }

    #[test]
    fn the_fall_turns_clockwise_of_the_line_to_the_centre() {
        let hole = Vec3::ZERO;
        let ship = Vec3::new(100.0, 0.0, 0.0);
        let dir = infall_dir(hole, ship, 0.45);
        let inward = Vec3::new(-1.0, 0.0, 0.0);
        assert!(dir.y.abs() < 1e-5, "{dir:?}");
        assert!(dir.dot(inward) > 0.0, "{dir:?}");
        assert!(dir.z < 0.0, "clockwise from above turns a pull from +X toward -Z, got {dir:?}");
        let straight = infall_dir(hole, ship, 0.0);
        assert!((straight - inward).length() < 1e-5, "{straight:?}");
    }

    #[test]
    fn a_wreck_at_the_rim_spirals_in() {
        let hole = Vec3::ZERO;
        let mut pos = Vec3::new(R, 0.0, 0.0);
        let mut vel = Vec3::ZERO;
        let dt = 1.0 / 30.0;
        let s = ConsumeWrecks::defaults();
        let start = inward(hole, pos).length();
        let mut min_d = start;
        for _ in 0..30 * 8 {
            (pos, vel) = infall_step(pos, vel, hole, R, CORE, dt, s.accel, s.accel_core, s.swirl, s.vanish);
            let d = inward(hole, pos).length();
            assert!(d <= start + 1e-3, "the wreck must not recede, got {d} from {start}");
            min_d = min_d.min(d);
        }
        let d = inward(hole, pos).length();
        assert!(d < R * 0.25, "after 8 s the wreck should be near the horizon, got {d}");
        assert!(min_d <= R * s.vanish + 1e-2, "it should reach the vanish radius, closest {min_d}");
        // The swirl should have taken it off the X axis before it vanished.
        assert!(pos.z.abs() > 0.5, "{pos:?}");
    }

    #[test]
    fn stretch_grows_and_the_wreck_thins_toward_the_horizon() {
        let (v, stretch, thin) = (ConsumeWrecks::VANISH, ConsumeWrecks::STRETCH, ConsumeWrecks::THIN);
        let (a0, t0) = spaghetti_scale(R, R, v, stretch, thin);
        assert!((a0 - 1.0).abs() < 1e-5 && (t0 - 1.0).abs() < 1e-5, "{a0} {t0}");
        let (a1, t1) = spaghetti_scale(v * R + 0.01, R, v, stretch, thin);
        assert!(a1 > 3.0 && t1 < 0.2, "{a1} {t1}");
        assert_eq!(spaghetti_scale(v * R, R, v, stretch, thin), (0.0, 0.0));
        let (am, tm) = spaghetti_scale((R + v * R) * 0.5, R, v, stretch, thin);
        assert!(am > 1.0 && am < stretch, "{am}");
        assert!(tm < 1.0 && tm > thin, "{tm}");
    }

    #[test]
    fn a_wreck_vanishes_inside_the_vanish_radius() {
        assert!(!vanished(20.0, R, ConsumeWrecks::VANISH));
        assert!(vanished(R * ConsumeWrecks::VANISH, R, ConsumeWrecks::VANISH));
        assert!(vanished(0.0, R, ConsumeWrecks::VANISH));
    }

    #[test]
    fn the_pose_points_local_x_at_the_hole() {
        let hole = Vec3::ZERO;
        let pos = Vec3::new(40.0, 0.0, 30.0);
        let (rot, scale) = spaghetti_pose(hole, pos, 3.0, 0.2);
        let x = rot * Vec3::X;
        let want = inward(hole, pos).normalize();
        assert!((x - want).length() < 1e-5, "{x:?} vs {want:?}");
        assert_eq!(scale, Vec3::new(3.0, 0.2, 0.2));
    }
}
