//! Not retail: material tweaks of the render profile (part of render/mod.rs's look): additive effects and shells pushed
//! past 1 so the bloom catches them (`fx_gain`, `shell_gain`), blended particles lit by the scene (`lit_smoke`), and the
//! rule that effects, wakes and other unlit or see-through meshes cast no shadow.

use bevy::gltf::GltfMaterialName;
use bevy::light::NotShadowCaster;
use bevy::prelude::*;

use super::Look;
use crate::fx::{EffectMaterial, ParticleGroup};

pub fn plugin(app: &mut App) {
    app.init_resource::<SmokeLit>().add_systems(Update, (fx_gain, shell_glow, no_effect_shadows, lit_smoke, smoke_gate));
}

/// Materials `lit_smoke` decided to light, so a compare key can put them back to unlit.
#[derive(Resource, Default)]
struct SmokeLit(Vec<AssetId<StandardMaterial>>);

fn fx_gain(look: Res<Look>, compare: Option<Res<super::compare::Compare>>, mut materials: ResMut<Assets<EffectMaterial>>) {
    // Not retail: the fx group uses 1 (classic) while it is off. No compare object, and this is `look.fx_gain`.
    let gain = if super::compare::shown(compare.as_deref(), "fx") { look.fx_gain } else { 1.0 };
    let want = Color::linear_rgb(gain, gain, gain);
    let stale: Vec<_> = materials.iter().filter(|(_, m)| m.base.base_color != want).map(|(id, _)| id).collect();
    for id in stale {
        materials.get_mut(id).unwrap().base.base_color = want;
    }
}

/// The shells' spheres are unlit: past 1 they glow through the bloom like hot shot.
fn shell_glow(
    look: Res<Look>,
    shells: Option<Res<crate::combat::Look>>,
    compare: Option<Res<super::compare::Compare>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut applied: Local<Option<f32>>,
) {
    let Some(shells) = shells else { return };
    // Not retail: the fx group scales back to 1. The first write, with no compare object, is still `shell_gain` once.
    let gain = if super::compare::shown(compare.as_deref(), "fx") { look.shell_gain } else { 1.0 };
    let prev = applied.unwrap_or(1.0);
    if applied.is_some() && (gain - prev).abs() < 1e-4 {
        return;
    }
    let scale = if applied.is_none() { gain } else { gain / prev.max(1e-6) };
    *applied = Some(gain);
    if (scale - 1.0).abs() < 1e-4 {
        return;
    }
    for h in [&shells.shell, &shells.enemy_shell] {
        if let Some(mut m) = materials.get_mut(h) {
            m.base_color = Color::from(m.base_color.to_linear() * scale);
        }
    }
}

/// Effects, wakes and other unlit or see-through meshes cast no shadow: several are built empty and filled each frame,
/// which the shadow pass cannot draw, and a flash or a smoke puff would not shade a hull anyway. Sails the profile makes
/// solid are left to `sails`, which keeps their shadow.
fn no_effect_shadows(
    mut commands: Commands,
    standard: Res<Assets<StandardMaterial>>,
    look: Res<Look>,
    plain: Query<(Entity, &MeshMaterial3d<StandardMaterial>, Option<&GltfMaterialName>), (Added<MeshMaterial3d<StandardMaterial>>, Without<NotShadowCaster>)>,
    additive: Query<Entity, (Added<MeshMaterial3d<EffectMaterial>>, Without<NotShadowCaster>)>,
) {
    for (e, m, name) in &plain {
        if look.sails.as_ref().is_some_and(|s| s.opaque && name.is_some_and(|n| s.matches(n))) {
            continue;
        }
        if standard.get(&m.0).is_some_and(|m| m.unlit || !matches!(m.alpha_mode, AlphaMode::Opaque | AlphaMode::Mask(_))) {
            commands.entity(e).try_insert(NotShadowCaster);
        }
    }
    for e in &additive {
        commands.entity(e).try_insert(NotShadowCaster);
    }
}

/// Smoke, dust and debris particles take the scene's light (sun, sky, flashes), so an explosion lights its own smoke.
fn lit_smoke(
    look: Res<Look>,
    compare: Option<Res<super::compare::Compare>>,
    mut lit: ResMut<SmokeLit>,
    groups: Query<(&ParticleGroup, &MeshMaterial3d<StandardMaterial>), Added<ParticleGroup>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
) {
    if !look.lit_smoke {
        return;
    }
    let on = super::compare::shown(compare.as_deref(), "fx");
    for (g, m) in &groups {
        if g.additive {
            continue;
        }
        if materials.get(&m.0).is_some_and(|mat| mat.alpha_mode == AlphaMode::Blend) {
            let id = m.0.id();
            if !lit.0.contains(&id) {
                lit.0.push(id);
            }
            if on && let Some(mut mat) = materials.get_mut(&m.0) {
                mat.unlit = false;
                mat.perceptual_roughness = 1.0;
                mat.reflectance = 0.0;
            }
        }
    }
}

/// Not retail: smoke `lit_smoke` lit goes back to unlit while the fx group is off. No compare object, and this returns.
fn smoke_gate(look: Res<Look>, compare: Option<Res<super::compare::Compare>>, lit: Res<SmokeLit>, mut materials: ResMut<Assets<StandardMaterial>>) {
    let Some(compare) = compare else { return };
    let on = compare.allows("fx") && look.lit_smoke;
    for id in &lit.0 {
        let want_unlit = !on;
        if materials.get(*id).is_some_and(|m| m.unlit != want_unlit)
            && let Some(mut m) = materials.get_mut(*id)
        {
            m.unlit = want_unlit;
            if on {
                m.perceptual_roughness = 1.0;
                m.reflectance = 0.0;
            }
        }
    }
}
