//! Not retail: live keys that compare a render profile with the base drawing. Absent from `look.json`, this module is never
//! installed and nothing here runs. `compare.master` forces every group off (the base drawing) or lets each group follow its own
//! key. Sail energy, billow and furl are three groups that all name `sails` but only change that part of the sail. The keys are
//! read during a battle, not while the console or a cinematic has the keyboard, and they are not on the retail control screen.
//! A key the player has bound to an action is left to that action.

use bevy::core_pipeline::prepass::DepthPrepass;
use bevy::core_pipeline::tonemapping::{DebandDither, Tonemapping};
use bevy::pbr::{ContactShadows, ScreenSpaceAmbientOcclusion};
use bevy::post_process::bloom::{Bloom, BloomCompositeMode, BloomPrefilter};
use bevy::post_process::effect_stack::{ChromaticAberration, Vignette};
use bevy::prelude::*;
use bevy::render::view::{ColorGrading, ColorGradingGlobal, ColorGradingSection};

use super::surfaces::Restyled;
use super::{Look, Styled};

/// Not retail: which part of the sail a group turns, when its id says so. Other groups leave the sail material alone.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum SailPart {
    Energy,
    Billow,
    Furl,
}

struct Group {
    key: KeyCode,
    on: bool,
    blocks: Vec<String>,
    part: Option<SailPart>,
}

/// Not retail: the parsed `compare` object. Inserted only when `look.json` has one with a real master key.
#[derive(Resource)]
pub(super) struct Compare {
    generation: u64,
    master_key: KeyCode,
    master: bool,
    groups: Vec<Group>,
}

impl Compare {
    /// The profile block is drawing. Master off forces every block off. A sail knob (energy, billow, furl) does not.
    pub(super) fn allows(&self, block: &str) -> bool {
        if !self.master {
            return false;
        }
        !self.groups.iter().any(|g| g.part.is_none() && !g.on && g.blocks.iter().any(|b| b == block))
    }
    /// That sail knob is drawing. No such group, and the master on, leaves it on.
    pub(super) fn sail(&self, part: SailPart) -> bool {
        if !self.master {
            return false;
        }
        self.groups.iter().find(|g| g.part == Some(part)).is_none_or(|g| g.on)
    }
    pub(super) fn generation(&self) -> u64 {
        self.generation
    }
    pub(super) fn master_on(&self) -> bool {
        self.master
    }
    #[cfg(test)]
    fn keys(&self) -> impl Iterator<Item = KeyCode> + '_ {
        std::iter::once(self.master_key).chain(self.groups.iter().map(|g| g.key))
    }
}

/// Not retail: `true` when there is no compare object, so a profile without one is unchanged.
pub(super) fn shown(compare: Option<&Compare>, block: &str) -> bool {
    compare.is_none_or(|c| c.allows(block))
}

/// Not retail: `true` when there is no compare object.
pub(super) fn sail_on(compare: Option<&Compare>, part: SailPart) -> bool {
    compare.is_none_or(|c| c.sail(part))
}

/// Not retail: an extra mesh the profile spawned. Hidden while its block is off. `when_on` is what to put back; `None` leaves
/// the owner's own visibility (a plume, a wake, a batch) so this does not force it shown.
#[derive(Component, Clone, Copy)]
pub(super) struct FrameGated {
    pub block: &'static str,
    pub when_on: Option<Visibility>,
}

/// Not retail: `fx::HiddenFx` this profile added, and which block owns it, so a key can put the retail effect back.
#[derive(Component)]
pub(super) struct ProfileHide(pub &'static str);

/// Not retail: `compare` from the profile value. `None` when the object is absent or the master key is not a key name: the
/// caller then installs nothing.
pub(super) fn parse(v: &serde_json::Value) -> Option<Compare> {
    let c = v.get("compare")?;
    if !c.is_object() {
        warn!("render profile: `compare` must be an object; the keys stay off");
        return None;
    }
    let Some(master_key) = c.get("master").and_then(|k| k.as_str()).and_then(crate::bindings::parse_key) else {
        warn!("render profile: `compare.master` is missing or not a key name; the keys stay off");
        return None;
    };
    let mut groups = Vec::new();
    let mut used = vec![master_key];
    for g in c.get("groups").and_then(|g| g.as_array()).into_iter().flatten() {
        let id = g.get("id").and_then(|i| i.as_str()).unwrap_or("");
        let Some(key) = g.get("key").and_then(|k| k.as_str()).and_then(crate::bindings::parse_key) else {
            warn!("render profile: compare group `{id}` has no key; left out");
            continue;
        };
        if used.contains(&key) {
            warn!("render profile: compare key {} is already used; group `{id}` left out", crate::bindings::key_name(key));
            continue;
        }
        used.push(key);
        let blocks = g.get("blocks").and_then(|b| b.as_array()).map(|a| a.iter().filter_map(|s| s.as_str().map(str::to_string)).collect()).unwrap_or_default();
        let part = match id {
            "sail_energy" => Some(SailPart::Energy),
            "sail_billow" => Some(SailPart::Billow),
            "sail_furl" => Some(SailPart::Furl),
            _ => None,
        };
        groups.push(Group { key, on: true, blocks, part });
    }
    Some(Compare { generation: 0, master_key, master: true, groups })
}

/// Not retail: toggles during a battle. The console, a cinematic, and a key the player has bound are left alone.
pub(super) fn keys(
    mut compare: ResMut<Compare>,
    pressed: Res<ButtonInput<KeyCode>>,
    screen: Option<Res<State<crate::menu::Screen>>>,
    console: Option<Res<crate::rules::console::Console>>,
    mission: Option<Res<crate::campaign::Mission>>,
    bindings: Option<Res<crate::bindings::Bindings>>,
) {
    if screen.is_none_or(|s| *s.get() != crate::menu::Screen::Battle) || console.is_some_and(|c| c.open) || crate::panels::cinematic(mission.as_deref()) {
        return;
    }
    let bound = |k: KeyCode| bindings.as_ref().is_some_and(|b| b.rows.iter().any(|r| r.2 == k));
    let master_key = compare.master_key;
    let group_keys: Vec<KeyCode> = compare.groups.iter().map(|g| g.key).collect();
    let mut bumped = false;
    if pressed.just_pressed(master_key) && !bound(master_key) {
        compare.master = !compare.master;
        bumped = true;
    }
    for (i, key) in group_keys.into_iter().enumerate() {
        if pressed.just_pressed(key) && !bound(key) {
            compare.groups[i].on = !compare.groups[i].on;
            bumped = true;
        }
    }
    if bumped {
        compare.generation = compare.generation.wrapping_add(1);
    }
}

pub(super) fn frames(compare: Res<Compare>, mut gated: Query<(&FrameGated, &mut Visibility)>) {
    for (gate, mut vis) in &mut gated {
        if compare.allows(gate.block) {
            if let Some(on) = gate.when_on {
                vis.set_if_neq(on);
            }
        } else {
            vis.set_if_neq(Visibility::Hidden);
        }
    }
}

fn park<M: Material>(
    block: &str,
    compare: &Compare,
    cloaks: &Query<&crate::cloak::Cloak>,
    table: &crate::alliance::Hostility,
    commands: &mut Commands,
    meshes: &Query<(Entity, &Restyled<M>, Has<MeshMaterial3d<M>>)>,
) {
    for (e, parked, styled) in meshes {
        let faded = parked.ship.and_then(|s| cloaks.get(s).ok()).is_some_and(|c| c.alpha_for(crate::Side::Player, table) < 1.0);
        let want = compare.allows(block) && !faded;
        if want && !styled {
            super::kit::swap::<StandardMaterial, M>(commands, e, parked.styled.clone());
        } else if !want && styled {
            super::kit::swap::<M, StandardMaterial>(commands, e, parked.original.clone());
        }
    }
}

pub(super) fn park_sails(
    compare: Res<Compare>,
    cloaks: Query<&crate::cloak::Cloak>,
    table: crate::alliance::Hostility,
    mut commands: Commands,
    meshes: Query<(Entity, &Restyled<super::sails::SailMaterial>, Has<MeshMaterial3d<super::sails::SailMaterial>>)>,
) {
    park("sails", &compare, &cloaks, &table, &mut commands, &meshes);
}

pub(super) fn park_surfaces(
    compare: Res<Compare>,
    cloaks: Query<&crate::cloak::Cloak>,
    table: crate::alliance::Hostility,
    mut commands: Commands,
    meshes: Query<(Entity, &Restyled<super::surfaces::SurfaceMaterial>, Has<MeshMaterial3d<super::surfaces::SurfaceMaterial>>)>,
) {
    park("surfaces", &compare, &cloaks, &table, &mut commands, &meshes);
}

pub(super) fn park_rules(
    compare: Res<Compare>,
    cloaks: Query<&crate::cloak::Cloak>,
    table: crate::alliance::Hostility,
    mut commands: Commands,
    meshes: Query<(Entity, &Restyled<super::rules::RuleMaterial>, Has<MeshMaterial3d<super::rules::RuleMaterial>>)>,
) {
    park("materials", &compare, &cloaks, &table, &mut commands, &meshes);
}

/// Not retail: the sail mesh `sails` cut finer, put back while the sails block is off (the master) and the cut mesh put on again after.
pub(super) fn sail_meshes(compare: Res<Compare>, mut commands: Commands, meshes: Query<(Entity, &super::sails::CutMesh, &Mesh3d)>) {
    let fine = compare.allows("sails");
    for (e, cut, mesh) in &meshes {
        let want = if fine { &cut.fine } else { &cut.original };
        if mesh.0.id() != want.id() {
            commands.entity(e).insert(Mesh3d(want.clone()));
        }
    }
}

/// Not retail: cameras already styled. The first frame is `camera`'s; a key after that puts the profile's camera back or takes it off.
/// Image targets (the Ships screen preview) are left as they are.
pub(super) fn camera_gate(
    compare: Res<Compare>,
    look: Res<Look>,
    mut seen: Local<Option<u64>>,
    mut commands: Commands,
    cams: Query<(Entity, &bevy::camera::RenderTarget), (With<Camera3d>, With<Styled>)>,
) {
    if *seen == Some(compare.generation()) {
        return;
    }
    let first = seen.is_none();
    *seen = Some(compare.generation());
    if first {
        return;
    }
    let on = compare.allows("camera");
    let depth = compare.allows("nebulae") && look.nebulae.as_ref().is_some_and(|n| n.rules.iter().any(|r| r.replace));
    for (cam, target) in &cams {
        if matches!(target, bevy::camera::RenderTarget::Image(_)) {
            continue;
        }
        let mut e = commands.entity(cam);
        if on {
            e.insert((bevy::camera::Hdr, look.tonemapping, DebandDither::Enabled));
            if look.bloom > 0.0 {
                let mut bloom = Bloom { intensity: look.bloom, ..Bloom::NATURAL };
                if look.bloom_threshold > 0.0 {
                    bloom.prefilter = BloomPrefilter { threshold: look.bloom_threshold, threshold_softness: super::BLOOM_THRESHOLD_SOFTNESS };
                    bloom.composite_mode = BloomCompositeMode::Additive;
                }
                e.insert(bloom);
            } else {
                e.remove::<Bloom>();
            }
            let section = ColorGradingSection { saturation: look.saturation, contrast: look.contrast, ..default() };
            e.insert(ColorGrading { global: ColorGradingGlobal { exposure: look.exposure, ..default() }, shadows: section, midtones: section, highlights: section });
            if look.ssao {
                e.insert(ScreenSpaceAmbientOcclusion::default());
            } else {
                e.remove::<ScreenSpaceAmbientOcclusion>();
            }
            if look.vignette > 0.0 {
                e.insert(Vignette { intensity: look.vignette, ..default() });
            } else {
                e.remove::<Vignette>();
            }
            if look.contact_shadows {
                e.insert(ContactShadows::default());
            } else {
                e.remove::<ContactShadows>();
            }
        } else {
            e.insert(Tonemapping::default())
                .remove::<(bevy::camera::Hdr, Bloom, ScreenSpaceAmbientOcclusion, Vignette, ContactShadows, ColorGrading, DebandDither, ChromaticAberration)>();
        }
        if depth {
            e.insert(DepthPrepass);
        } else {
            e.remove::<DepthPrepass>();
        }
    }
}

/// Not retail: retail exhaust sprites use the profile's scale while engines are on, and 1 (classic) while they are off.
pub(super) fn sync_exhaust(compare: Res<Compare>, look: Res<Look>, mut particles: Option<ResMut<crate::combat::ExhaustParticles>>) {
    let (Some(particles), Some(engines)) = (particles.as_mut(), &look.engines) else { return };
    let scale = if compare.allows("engines") { engines.particles } else { 1.0 };
    if particles.bypass_change_detection().scale != scale {
        particles.scale = scale;
    }
}

/// Not retail: flags follow the profile's cloth, or classic cloth while the flags group is off.
pub(super) fn sync_cloth(compare: Res<Compare>, look: Res<Look>, mut cloth: ResMut<crate::flag::Cloth>) {
    let want = if compare.allows("flags") { look.flags } else { crate::flag::Cloth::default() };
    if *cloth.bypass_change_detection() != want {
        *cloth = want;
    }
}

/// Not retail: retail effects the profile hid come back while that block is off, and hide again when it is on.
pub(super) fn sync_hides(compare: Res<Compare>, mut commands: Commands, hidden: Query<(Entity, &ProfileHide, Has<crate::fx::HiddenFx>)>) {
    for (e, tag, has) in &hidden {
        let want = compare.allows(tag.0);
        if want && !has {
            commands.entity(e).try_insert(crate::fx::HiddenFx);
        } else if !want && has {
            commands.entity(e).try_remove::<crate::fx::HiddenFx>();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn no_object_parses_as_nothing() {
        assert!(parse(&json!({})).is_none());
        assert!(parse(&json!({"compare": "F1"})).is_none());
        assert!(parse(&json!({"compare": {"master": "NotAKey"}})).is_none());
        assert!(shown(None, "sails") && sail_on(None, SailPart::Energy));
    }

    #[test]
    fn master_off_forces_every_block_and_a_sail_knob_does_not() {
        let mut c = parse(&json!({
            "compare": {
                "master": "F1",
                "groups": [
                    {"id": "sail_energy", "key": "F2", "blocks": ["sails"]},
                    {"id": "sail_billow", "key": "F3", "blocks": ["sails"]},
                    {"id": "wakes", "key": "F6", "blocks": ["wakes"]},
                    {"id": "again", "key": "F6", "blocks": ["sky"]},
                    {"id": "nope", "key": "NoSuch", "blocks": ["beams"]}
                ]
            }
        }))
        .unwrap();
        assert!(c.allows("sails") && c.allows("wakes") && c.sail(SailPart::Energy) && c.sail(SailPart::Furl), "furl has no group, so it stays on");
        c.groups[0].on = false;
        assert!(c.allows("sails") && !c.sail(SailPart::Energy) && c.sail(SailPart::Billow));
        c.groups[2].on = false;
        assert!(!c.allows("wakes") && c.allows("sails"));
        assert_eq!(c.groups.len(), 3, "a duplicate key and an unknown key are left out");
        c.master = false;
        assert!(!c.allows("sails") && !c.allows("wakes") && !c.sail(SailPart::Billow) && !c.sail(SailPart::Furl));
    }

    #[test]
    fn a_profile_can_name_keys_the_defaults_do_not_use_and_remaster_does_not() {
        let profile = serde_json::json!({
            "compare": {
                "master": "F1",
                "groups": [
                    {"id": "sail_energy", "key": "F2", "blocks": ["sails"]},
                    {"id": "sail_billow", "key": "F3", "blocks": ["sails"]},
                    {"id": "sail_furl", "key": "F4", "blocks": ["sails"]},
                    {"id": "engines", "key": "F5", "blocks": ["engines", "wakes"]}
                ]
            }
        });
        let c = parse(&profile).expect("a profile that names keys gets them");
        let bindings = crate::bindings::Bindings::default();
        let mut seen = Vec::new();
        for k in c.keys() {
            assert!(bindings.rows.iter().all(|r| r.2 != k), "{} is a retail binding", crate::bindings::key_name(k));
            assert!(!seen.contains(&k), "{} named twice", crate::bindings::key_name(k));
            seen.push(k);
        }
        assert!(c.allows("sails") && c.sail(SailPart::Energy) && c.sail(SailPart::Billow) && c.sail(SailPart::Furl));
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../mods/remaster/data/render/look.json");
        let remaster: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
        assert!(remaster.get("compare").is_none(), "remaster is unchanged");
    }
}
