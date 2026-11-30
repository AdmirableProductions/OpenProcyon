//! Not retail: shells inside a hole's reach are drawn toward it and destroyed at the horizon.
//! Off unless the active look sets `black_holes.consume_shots` and the compare master (and the `black_holes` group) are on.
//! Bending starts at `reach` (a share of the pull radius). A shell that reaches or would cross the horizon this tick is
//! removed with no hit and no damage beyond the pit, even if it started outside `reach`.
use bevy::prelude::*;

use super::consume::{infall_accel, infall_dir, inward};
use super::{BlackHole, Pull};
use crate::Ship;
use crate::combat::Shell;
use crate::look_flags::LookExtras;

/// Not retail: tunables for pulling shells into a hole (`black_holes.consume_shots`). Acceleration is a share of the pull
/// radius per second squared, the same units as `consume_wrecks`. `reach` is the share of the pull radius where bending starts.
#[derive(Resource, Clone, Copy, Debug, PartialEq)]
pub struct ConsumeShots {
    pub reach: f32,
    pub accel: f32,
    pub accel_core: f32,
    pub swirl: f32,
    /// Extra vertical half-height of the swallow volume, a share of the pull radius. Zero (the default) is a sphere
    /// the size of the kill horizon, so a shot passing over the pit is not swallowed in mid-air.
    pub band: f32,
}

impl ConsumeShots {
    pub const REACH: f32 = 0.35;
    pub const ACCEL: f32 = 0.15;
    pub const ACCEL_CORE: f32 = 0.8;
    pub const SWIRL: f32 = 0.45;
    pub const BAND: f32 = 0.0;

    pub fn defaults() -> Self {
        Self { reach: Self::REACH, accel: Self::ACCEL, accel_core: Self::ACCEL_CORE, swirl: Self::SWIRL, band: Self::BAND }
    }

    /// World radius inside which a shot starts to curve. Zero means no bend (shots can still be swallowed at the kill horizon).
    pub fn reach_radius(&self, pull: &Pull) -> f32 {
        self.reach.max(0.0) * pull.radius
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

/// Closest point on the segment `a`..`b` to the swallow volume: a sphere of `radius` at `hole`, stretched vertically
/// by `band` world units of extra half-height (`0` is a sphere, so a shot over the pit is not caught).
pub fn segment_enters_horizon(a: Vec3, b: Vec3, hole: Vec3, radius: f32, band: f32) -> Option<Vec3> {
    let d = b - a;
    let t = if d.length_squared() < 1e-12 { 0.0 } else { ((hole - a).dot(d) / d.length_squared()).clamp(0.0, 1.0) };
    let p = a + d * t;
    let half = band.max(0.0);
    let axis_y = p.y.clamp(hole.y - half, hole.y + half);
    if p.distance(Vec3::new(hole.x, axis_y, hole.z)) > radius {
        return None;
    }
    Some(p)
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
            let drop = extras.as_deref().map(|e| e.drop).unwrap_or(0.0) * pull.radius;
            let hole = hole_tf.translation - Vec3::Y * drop;
            let core = kill_share.map(|s| s * pull.radius).unwrap_or_else(|| pull.core());
            let distance = inward(hole, start).length();
            let reach = settings.reach_radius(pull);
            if reach > 0.0 && distance <= reach {
                let a = infall_accel(distance, reach, core, settings.accel, settings.accel_core);
                vel += infall_dir(hole, start, settings.swirl) * a * dt;
            }
            let end = start + vel * dt;
            let band = settings.band.max(0.0) * pull.radius;
            if let Some(at) = segment_enters_horizon(start, end, hole, core.max(1e-4), band)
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
        let hit = segment_enters_horizon(Vec3::new(-20.0, 2.0, 0.0), Vec3::new(20.0, 2.0, 0.0), hole, 5.0, 0.0).unwrap();
        assert!(hit.x.abs() < 1e-4 && hit.z.abs() < 1e-4, "{hit:?}");
        assert!((hit.y - 2.0).abs() < 1e-4);
        assert!(segment_enters_horizon(Vec3::new(-20.0, 0.0, 20.0), Vec3::new(20.0, 0.0, 20.0), hole, 5.0, 0.0).is_none());
        let inside = segment_enters_horizon(Vec3::new(1.0, 0.0, 0.0), Vec3::new(2.0, 0.0, 0.0), hole, 5.0, 0.0).unwrap();
        assert!((inside - Vec3::new(1.0, 0.0, 0.0)).length() < 1e-4, "already inside, got {inside:?}");
        assert!(segment_enters_horizon(Vec3::new(-20.0, 20.0, 0.0), Vec3::new(20.0, 20.0, 0.0), hole, 5.0, 0.0).is_none(), "a shot over the pit must not be swallowed in mid-air");
        assert!(segment_enters_horizon(Vec3::new(-20.0, 20.0, 0.0), Vec3::new(20.0, 20.0, 0.0), hole, 5.0, 16.0).is_some());
    }

    #[test]
    fn reach_is_a_share_of_the_pull_radius_and_zero_means_no_bend() {
        let pull = Pull { magnitude: 9000.0, radius: 145.0 };
        let shots = ConsumeShots::defaults();
        assert!((shots.reach_radius(&pull) - 50.75).abs() < 1e-4);
        assert_eq!(ConsumeShots { reach: 0.0, ..ConsumeShots::defaults() }.reach_radius(&pull), 0.0);
    }
}
