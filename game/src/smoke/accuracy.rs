//! PROCYON_ACCURACY=<file.csv> (Not retail, off by default): log each shell's closest approach to its
//! target, so a played skirmish yields a hit rate and a miss distance instead of a visual impression.
//! - `<file.csv>`: one row when the shell ends (hit, lifetime, or other removal).
//! - `<file>.summary.txt`: rewritten after each row, so quitting mid-battle still leaves totals.
//!
//! A value of `1` writes `local/accuracy.csv`. `gt` restarts at 0 when a battle starts. Ships and
//! shells are creation numbers (`SpawnIndex`). miss is the closest approach to the target's
//! collision-sphere centre; miss_hull is that minus the sphere radius, floored at 0. along / across /
//! vertical decompose that miss in the target's frame (along its velocity, or its heading if it is
//! still): positive along is ahead of the target (over-lead), negative is behind (under-lead).
use bevy::prelude::*;
use std::collections::HashMap;
use std::fs::File;
use std::io::Write;
use std::path::PathBuf;

use crate::Ship;
use crate::combat::{AccuracyOn, AccuracyShot, Health, Library, Shell};
use crate::scenario::SpawnIndex;

const HEADER: &str = "gt,id,bullet,shooter,target,range,factor,deviation,muzzle_off,hit,miss,miss_hull,along,across,vertical,flight,end";

#[derive(Resource)]
struct Log {
    csv: File,
    summary: PathBuf,
    time: f32,
    tracks: HashMap<Entity, Track>,
    done: Vec<Row>,
}

struct Track {
    id: u32,
    sample: AccuracyShot,
    bullet: String,
    shooter: String,
    target: String,
    last_pos: Vec3,
    has_last: bool,
    seen: bool,
    best: f32,
    best_hull: f32,
    best_at: Vec3,
    best_target: Vec3,
    best_vel: Vec3,
    radius: f32,
}

struct Row {
    gt: f32,
    id: u32,
    bullet: String,
    shooter: String,
    target: String,
    range: f32,
    factor: f32,
    deviation: f32,
    muzzle_off: f32,
    hit: bool,
    miss: f32,
    miss_hull: f32,
    along: f32,
    across: f32,
    vertical: f32,
    flight: f32,
    end: &'static str,
}

pub fn plugin(app: &mut App) {
    let Ok(raw) = std::env::var("PROCYON_ACCURACY") else {
        return;
    };
    let path = if raw == "1" { PathBuf::from("local/accuracy.csv") } else { PathBuf::from(&raw) };
    if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
        std::fs::create_dir_all(dir).unwrap_or_else(|e| panic!("PROCYON_ACCURACY: cannot create {}: {e}", dir.display()));
    }
    let mut csv = File::create(&path).unwrap_or_else(|e| panic!("PROCYON_ACCURACY: cannot write {}: {e}", path.display()));
    writeln!(csv, "{HEADER}").unwrap();
    let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("accuracy");
    let summary = path.with_file_name(format!("{stem}.summary.txt"));
    info!("PROCYON_ACCURACY: writing {} (summary {})", path.display(), summary.display());
    app.insert_resource(AccuracyOn)
        .insert_resource(Log { csv, summary, time: 0.0, tracks: HashMap::new(), done: Vec::new() })
        .add_systems(FixedUpdate, write.in_set(crate::battle::Step::Report).run_if(in_state(crate::menu::Screen::Battle)));
}

/// Closest point on segment `p0`..`p1` to `target`, and the distance.
pub(crate) fn closest_on_segment(p0: Vec3, p1: Vec3, target: Vec3) -> (Vec3, f32) {
    let d = p1 - p0;
    let len2 = d.length_squared();
    let t = if len2 < 1e-12 { 0.0 } else { ((target - p0).dot(d) / len2).clamp(0.0, 1.0) };
    let p = p0 + d * t;
    (p, p.distance(target))
}

/// Miss vector (`shell - target`) in the target's horizontal frame: along its motion (or `fallback`),
/// across to starboard of that, and vertical.
pub(crate) fn miss_axes(miss: Vec3, velocity: Vec3, fallback: Vec3) -> (f32, f32, f32) {
    let forward = velocity.with_y(0.0);
    let forward = if forward.length_squared() > 1e-6 { forward.normalize() } else { fallback.with_y(0.0).normalize_or(Vec3::NEG_Z) };
    let right = forward.cross(Vec3::Y).normalize_or(Vec3::X);
    (miss.dot(forward), miss.dot(right), miss.y)
}

fn label(id: Option<&SpawnIndex>, e: Entity) -> String {
    id.map(|i| i.0.to_string()).unwrap_or_else(|| format!("e{}", e.to_bits()))
}

fn write(
    time: Res<Time>,
    lib: Res<Library>,
    mut log: ResMut<Log>,
    battle: Res<crate::scenario::Difficulty>,
    shells: Query<(Entity, Option<&SpawnIndex>, &Shell, &AccuracyShot, &Transform, Has<crate::Removed>)>,
    ships: Query<(Entity, Option<&SpawnIndex>, &Ship, &Transform, &Health)>,
) {
    if battle.is_changed() {
        log.time = 0.0;
        log.tracks.clear();
        write_summary(&log);
    }
    log.time += time.delta_secs();
    let gt = log.time;

    for track in log.tracks.values_mut() {
        track.seen = false;
    }

    let mut finished: Vec<(Entity, f32, &'static str)> = Vec::new();
    for (e, id, shell, sample, tf, removed) in &shells {
        let target_ship = shell.target().and_then(|t| ships.get(t).ok()).filter(|s| !s.4.destroyed);
        let Some((te, tid, sh, st, _)) = target_ship else {
            if removed {
                finished.push((e, shell.age(), if shell.age() + 1e-3 >= shell.lifetime() { "lifetime" } else { "removed" }));
            }
            continue;
        };
        let class = &lib.classes[sh.class];
        let centre = st.transform_point(class.sphere.0);
        let vel = st.rotation * Vec3::NEG_Z * sh.speed;
        let p1 = tf.translation;
        let shooter = ships.get(shell.shooter()).ok().map(|s| label(s.1, s.0)).unwrap_or_else(|| label(None, shell.shooter()));
        let target = label(tid, te);
        let track = log.tracks.entry(e).or_insert_with(|| Track {
            id: id.map(|i| i.0).unwrap_or(0),
            sample: *sample,
            bullet: shell.bullet().trim_start_matches("Bullet_").to_string(),
            shooter,
            target,
            last_pos: p1,
            has_last: false,
            seen: true,
            best: f32::INFINITY,
            best_hull: f32::INFINITY,
            best_at: p1,
            best_target: centre,
            best_vel: vel,
            radius: class.sphere.1,
        });
        track.seen = true;
        track.sample = *sample;
        let p0 = if track.has_last { track.last_pos } else { p1 };
        let (point, dist) = closest_on_segment(p0, p1, centre);
        let hull = (dist - class.sphere.1).max(0.0);
        if dist < track.best {
            track.best = dist;
            track.best_hull = hull;
            track.best_at = point;
            track.best_target = centre;
            track.best_vel = vel;
            track.radius = class.sphere.1;
        }
        track.last_pos = p1;
        track.has_last = true;
        if removed {
            let end = if shell.age() + 1e-3 >= shell.lifetime() { "lifetime" } else { "removed" };
            finished.push((e, shell.age(), end));
        }
    }

    for (e, seen) in log.tracks.iter().map(|(e, t)| (*e, t.seen)).collect::<Vec<_>>() {
        if !seen && !finished.iter().any(|f| f.0 == e) {
            finished.push((e, 0.0, "gone"));
        }
    }
    for (e, flight, end) in finished {
        finish(&mut log, e, gt, flight, end);
    }
}

fn finish(log: &mut Log, e: Entity, gt: f32, flight: f32, end: &'static str) {
    let Some(track) = log.tracks.remove(&e) else {
        return;
    };
    if !track.best.is_finite() {
        return;
    }
    let (along, across, vertical) = miss_axes(track.best_at - track.best_target, track.best_vel, Vec3::NEG_Z);
    let hit = track.best_hull <= 0.05;
    let end = if hit { "hit" } else { end };
    let row = Row {
        gt,
        id: track.id,
        bullet: track.bullet,
        shooter: track.shooter,
        target: track.target,
        range: track.sample.range,
        factor: track.sample.factor,
        deviation: track.sample.deviation,
        muzzle_off: track.sample.origin.distance(track.sample.muzzle),
        hit,
        miss: track.best,
        miss_hull: track.best_hull,
        along,
        across,
        vertical,
        flight,
        end,
    };
    let _ = writeln!(
        log.csv,
        "{:.3},{},{},{},{},{:.2},{:.3},{:.4},{:.2},{},{:.2},{:.2},{:.2},{:.2},{:.2},{:.2},{}",
        row.gt,
        row.id,
        row.bullet,
        row.shooter,
        row.target,
        row.range,
        row.factor,
        row.deviation,
        row.muzzle_off,
        if row.hit { 1 } else { 0 },
        row.miss,
        row.miss_hull,
        row.along,
        row.across,
        row.vertical,
        row.flight,
        row.end
    );
    let _ = log.csv.flush();
    log.done.push(row);
    write_summary(log);
}

fn write_summary(log: &Log) {
    let mut text = String::from("# PROCYON_ACCURACY summary (Not retail)\n");
    if log.done.is_empty() {
        text.push_str("shots=0\n");
        let _ = std::fs::write(&log.summary, text);
        return;
    }
    let rows = &log.done;
    let n = rows.len() as f32;
    let hits = rows.iter().filter(|r| r.hit).count();
    let mean = |f: fn(&Row) -> f32| rows.iter().map(f).sum::<f32>() / n;
    let mut miss_vals: Vec<f32> = rows.iter().map(|r| r.miss).collect();
    miss_vals.sort_by(f32::total_cmp);
    let median = miss_vals[miss_vals.len() / 2];
    text += &format!("shots={} hits={} rate={:.1}%\n", rows.len(), hits, 100.0 * hits as f32 / n);
    text += &format!("mean_miss={:.2} median_miss={:.2} mean_hull={:.2}\n", mean(|r| r.miss), median, mean(|r| r.miss_hull));
    text += &format!("mean_along={:.2} mean_across={:.2} mean_vertical={:.2}\n", mean(|r| r.along), mean(|r| r.across), mean(|r| r.vertical));
    let misses: Vec<&Row> = rows.iter().filter(|r| !r.hit).collect();
    if !misses.is_empty() {
        let m = misses.len() as f32;
        let mean_m = |f: fn(&Row) -> f32| misses.iter().map(|r| f(r)).sum::<f32>() / m;
        text += &format!("misses_only mean_along={:.2} mean_across={:.2} mean_vertical={:.2}\n", mean_m(|r| r.along), mean_m(|r| r.across), mean_m(|r| r.vertical));
    }
    text.push_str("by_bullet:\n");
    let mut names: Vec<String> = rows.iter().map(|r| r.bullet.clone()).collect();
    names.sort();
    names.dedup();
    for name in names {
        let group: Vec<&Row> = rows.iter().filter(|r| r.bullet == name).collect();
        let g = group.len() as f32;
        let gh = group.iter().filter(|r| r.hit).count();
        let mean_g = |f: fn(&Row) -> f32| group.iter().map(|r| f(r)).sum::<f32>() / g;
        text += &format!(
            "  {name} n={} hit={} rate={:.1}% mean_miss={:.2} mean_along={:.2} mean_across={:.2} mean_vertical={:.2} mean_factor={:.3}\n",
            group.len(),
            gh,
            100.0 * gh as f32 / g,
            mean_g(|r| r.miss),
            mean_g(|r| r.along),
            mean_g(|r| r.across),
            mean_g(|r| r.vertical),
            mean_g(|r| r.factor),
        );
    }
    let _ = std::fs::write(&log.summary, text);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn closest_on_segment_is_the_start_when_the_target_is_behind() {
        let (p, d) = closest_on_segment(Vec3::ZERO, Vec3::X, Vec3::new(-2.0, 0.0, 0.0));
        assert_eq!(p, Vec3::ZERO);
        assert!((d - 2.0).abs() < 1e-6);
    }

    #[test]
    fn closest_on_segment_is_the_end_when_the_target_is_ahead() {
        let (p, d) = closest_on_segment(Vec3::ZERO, Vec3::X, Vec3::new(4.0, 0.0, 0.0));
        assert_eq!(p, Vec3::X);
        assert!((d - 3.0).abs() < 1e-6);
    }

    #[test]
    fn closest_on_segment_is_the_foot_of_the_perpendicular() {
        let (p, d) = closest_on_segment(Vec3::ZERO, Vec3::X * 4.0, Vec3::new(1.0, 3.0, 0.0));
        assert!((p - Vec3::X).length() < 1e-5);
        assert!((d - 3.0).abs() < 1e-5);
    }

    #[test]
    fn miss_axes_split_a_miss_along_and_across_the_targets_course() {
        // Bevy: a ship facing -Z has starboard along +X, so a miss of (3, 2, -4) is 4 ahead, 3 to starboard, 2 up.
        let (along, across, vertical) = miss_axes(Vec3::new(3.0, 2.0, -4.0), Vec3::NEG_Z * 8.0, Vec3::NEG_Z);
        assert!((along - 4.0).abs() < 1e-5, "{along}");
        assert!((across - 3.0).abs() < 1e-5, "{across}");
        assert!((vertical - 2.0).abs() < 1e-5, "{vertical}");
    }

    #[test]
    fn miss_axes_use_the_fallback_when_the_target_is_still() {
        let (along, across, _) = miss_axes(Vec3::new(0.0, 0.0, -5.0), Vec3::ZERO, Vec3::NEG_Z);
        assert!((along - 5.0).abs() < 1e-5, "{along}");
        assert!(across.abs() < 1e-5, "{across}");
    }
}
