//! Not retail: shells inside a hole's pull radius are drawn toward it and destroyed at the horizon.
//! Off unless the active look sets `black_holes.consume_shots` and the compare master (and the `black_holes` group) are on.
//! A shell that reaches or would cross the horizon this tick is removed with no hit and no damage beyond the pit.
use bevy::prelude::*;

use super::consume::{infall_accel, infall_dir, inward};
use super::{BlackHole, Pull};
use crate::Ship;
use crate::combat::Shell;
use crate::look_flags::LookExtras;

/// Not retail: tunables for pulling shells into a hole (`black_holes.consume_shots`). Acceleration is a share of the pull
/// radius per second squared, the same units as `consume_wrecks`.
#[derive(Resource, Clone, Copy, Debug, PartialEq)]
pub struct ConsumeShots {
    pub accel: f32,
    pub accel_core: f32,
    pub swirl: f32,
}

impl ConsumeShots {
    pub const ACCEL: f32 = 0.4;
    pub const ACCEL_CORE: f32 = 2.0;
    pub const SWIRL: f32 = 0.45;

    pub fn defaults() -> Self {
        Self { accel: Self::ACCEL, accel_core: Self::ACCEL_CORE, swirl: Self::SWIRL }
    }
}

impl Default for ConsumeShots {
    fn default() -> Self {
        Self::defaults()
    }
}

/// Not retail: added the frame a shell is swallowed, so the hole can flash.
#[derive(Component)]
pub struct ShotGulp;

/// Closest point on the horizontal segment `a`..`b` to the hole's centre, if that point is inside `radius`.
pub fn segment_enters_circle(a: Vec3, b: Vec3, hole: Vec3, radius: f32) -> Option<Vec3> {
    let pa = Vec2::new(a.x - hole.x, a.z - hole.z);
    let pb = Vec2::new(b.x - hole.x, b.z - hole.z);
    let d = pb - pa;
    let t = if d.length_squared() < 1e-12 { 0.0 } else { (-pa.dot(d) / d.length_squared()).clamp(0.0, 1.0) };
    let p = pa + d * t;
    if p.length() > radius {
        return None;
    }
    Some(Vec3::new(hole.x + p.x, a.y + (b.y - a.y) * t, hole.z + p.y))
}

/// Not retail: bend shells toward a hole and destroy those that enter the horizon, before they can hit anything beyond it.
pub fn consume_shots(
    mut commands: Commands,
    time: Res<Time>,
    extras: Option<Res<LookExtras>>,
    settings: Option<Res<ConsumeShots>>,
    holes: Query<(&Transform, &Pull), (With<BlackHole>, Without<Shell>)>,
    mut shells: Query<(Entity, &mut Shell, &mut Transform), (Without<Ship>, Without<BlackHole>, Without<crate::Joining>)>,
) {
    if !extras.as_deref().is_some_and(|e| e.use_consume_shots()) {
        return;
    }
    let settings = settings.as_deref().copied().unwrap_or_default();
    let dt = time.delta_secs();
    if dt <= 0.0 {
        return;
    }
    let kill_share = extras.as_deref().and_then(|e| e.kill_share());
    for (e, mut shell, mut tf) in &mut shells {
        let start = tf.translation;
        let mut vel = shell.velocity();
        let mut swallowed_at = None;
        for (hole_tf, pull) in &holes {
            let hole = hole_tf.translation;
            let core = kill_share.map(|s| s * pull.radius).unwrap_or_else(|| pull.core());
            let distance = inward(hole, start).length();
            if distance <= pull.radius {
                let a = infall_accel(distance, pull.radius, core, settings.accel, settings.accel_core);
                vel += infall_dir(hole, start, settings.swirl) * a * dt;
            }
            let end = start + vel * dt;
            if let Some(at) = segment_enters_circle(start, end, hole, core.max(1e-4))
                && swallowed_at.is_none_or(|(prev, _)| start.distance(at) < start.distance(prev))
            {
                swallowed_at = Some((at, hole));
            }
        }
        let current = shell.velocity();
        shell.add_velocity(vel - current);
        if let Some((at, _)) = swallowed_at {
            tf.translation = at;
            commands.entity(e).insert(ShotGulp);
            crate::queue_removal(&mut commands, e);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_segment_through_the_horizon_is_caught_and_one_that_misses_is_not() {
        let hole = Vec3::ZERO;
        let hit = segment_enters_circle(Vec3::new(-20.0, 2.0, 0.0), Vec3::new(20.0, 2.0, 0.0), hole, 5.0).unwrap();
        assert!(hit.x.abs() < 1e-4 && hit.z.abs() < 1e-4, "{hit:?}");
        assert!((hit.y - 2.0).abs() < 1e-4);
        assert!(segment_enters_circle(Vec3::new(-20.0, 0.0, 20.0), Vec3::new(20.0, 0.0, 20.0), hole, 5.0).is_none());
        let inside = segment_enters_circle(Vec3::new(1.0, 0.0, 0.0), Vec3::new(2.0, 0.0, 0.0), hole, 5.0).unwrap();
        assert!((inside - Vec3::new(1.0, 0.0, 0.0)).length() < 1e-4, "already inside, got {inside:?}");
    }
}
