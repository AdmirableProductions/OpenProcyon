use super::*;
use bevy::math::ops;
use serde_json::json;

#[test]
fn absent_without_the_key_and_the_horizon_is_the_kill_core_by_default() {
    assert!(parse(&Value::Null).is_none());
    let b = parse(&json!({})).unwrap();
    let pull = Pull::for_terrain("Terrain_BlackHole_Med").unwrap();
    assert_eq!(b.horizon, pull.core() / pull.radius, "the black area is the kill zone");
    assert!(!b.replace && parse(&json!({"replace": true})).unwrap().replace);
    assert!(b.disc.inner > b.horizon && b.disc.outer > b.disc.inner && b.disc.outer <= 1.0);
}

#[test]
fn values_are_clamped_and_disc_edges_keep_their_order() {
    let b = parse(&json!({"horizon": 3, "lensing": 99, "ring": -1, "disc": {"inner": 0.8, "outer": 0.1, "brightness": -2}})).unwrap();
    assert_eq!((b.horizon, b.lensing, b.ring, b.disc.brightness), (0.95, 4.0, 0.0, 0.0));
    assert!(b.disc.outer > b.disc.inner);
}

#[test]
fn sizes_scale_with_the_pull_radius() {
    let b = parse(&json!({})).unwrap();
    let small = b.uniform(Vec3::ZERO, &Pull::for_terrain("Terrain_BlackHole_Small").unwrap(), 0.0);
    let big = b.uniform(Vec3::ZERO, &Pull::for_terrain("Terrain_BlackHole_Big").unwrap(), 0.0);
    assert_eq!(small.shape.x, small.shape.y, "the horizon is the core of a small hole");
    assert_eq!(big.shape.x, big.shape.y, "and of a big one");
    assert!(big.disc.y / small.disc.y > 4.0 && big.centre.w == 625.0);
}

fn app() -> App {
    let mut app = App::new();
    app.add_plugins((MinimalPlugins, AssetPlugin::default()))
        .init_asset::<Shader>()
        .init_asset::<StandardMaterial>()
        .init_asset::<Mesh>()
        .init_asset::<HoleMaterial>()
        .init_asset::<Image>()
        .add_systems(Startup, crate::render::volnoise::bake)
        .insert_resource(Look::parse(&json!({"black_holes": {}})))
        .add_systems(Update, spawn_discs);
    app
}

#[test]
fn each_hole_gets_one_disc_that_follows_it_and_none_without_the_block() {
    let mut app = app();
    let pull = Pull::for_terrain("Terrain_BlackHole_Small").unwrap();
    let hole = app.world_mut().spawn((Transform::from_xyz(50.0, 0.0, 0.0), GlobalTransform::default(), pull)).id();
    app.update();
    assert!(!app.world().entity(hole).contains::<HoleLook>(), "a hole is only a BlackHole with the retail component");
    app.world_mut().entity_mut(hole).insert(BlackHole::default());
    app.update();
    app.update();
    let discs = app.world_mut().query::<(&ChildOf, &HoleDisc)>().iter(app.world()).filter(|(p, _)| p.parent() == hole).count();
    assert_eq!(discs, 1, "once, not every frame");
    assert_eq!(app.world().resource::<Assets<HoleMaterial>>().len(), 1);
    let mut none = App::new();
    none.add_plugins(MinimalPlugins).insert_resource(Look::parse(&json!({})));
    super::plugin(&mut none, &Look::parse(&json!({})));
    assert!(none.world().get_resource::<Assets<HoleMaterial>>().is_none(), "classic never sees it");
}

#[test]
fn the_holes_own_ribbons_get_the_fx_gain() {
    let mut app = App::new();
    app.add_plugins((MinimalPlugins, AssetPlugin::default()))
        .init_asset::<StandardMaterial>()
        .insert_resource(Look::parse(&json!({"black_holes": {}, "fx_gain": 1.6})))
        .add_systems(Update, ribbon_gain);
    let mat = app.world_mut().resource_mut::<Assets<StandardMaterial>>().add(StandardMaterial { alpha_mode: AlphaMode::Add, unlit: true, ..default() });
    let other = app.world_mut().resource_mut::<Assets<StandardMaterial>>().add(StandardMaterial::default());
    app.world_mut().spawn((BlackHole::default(), MeshMaterial3d(mat.clone())));
    app.world_mut().spawn(MeshMaterial3d(other.clone()));
    app.update();
    let mats = app.world().resource::<Assets<StandardMaterial>>();
    assert_eq!(mats.get(&mat).unwrap().base_color.to_linear().red, 1.6);
    assert_eq!(mats.get(&other).unwrap().base_color, Color::WHITE, "only the hole's ribbons");
}

#[test]
fn a_swallowed_ship_inside_the_radius_flashes_the_disc() {
    let mut app = app();
    app.add_systems(Update, (update_discs, flash_on_swallow).chain().after(spawn_discs));
    let pull = Pull::for_terrain("Terrain_BlackHole_Small").unwrap();
    let hole = app.world_mut().spawn((Transform::default(), GlobalTransform::default(), pull, BlackHole::default())).id();
    app.update();
    app.world_mut().spawn((GlobalTransform::from_xyz(pull.radius * 0.5, 0.0, 0.0), Swallowed));
    app.world_mut().spawn((GlobalTransform::from_xyz(pull.radius * 3.0, 0.0, 0.0), Swallowed));
    app.update();
    let flash = app.world_mut().query::<(&ChildOf, &HoleDisc)>().iter(app.world()).find(|(p, _)| p.parent() == hole).map(|(_, d)| d.flash).unwrap();
    assert!(flash > 0.9, "{flash}");
}

#[test]
fn the_whirlpool_is_flat_at_the_rim_and_all_the_way_down_in_the_throat() {
    assert_eq!(funnel_drop(1.0, 0.06), 0.0);
    assert_eq!(funnel_drop(0.06, 0.06), 1.0);
    assert_eq!(funnel_drop(0.01, 0.06), 1.0);
    let (outer, core) = (funnel_drop(0.6, 0.06), funnel_drop(0.25, 0.06));
    assert!(outer < 0.05 && core > 3.0 * outer && core < 0.5, "nearly flat out where ships sail, plunging only near the core: {outer} {core}");
    let m = funnel_mesh(100.0, 1.2, 0.06);
    let Some(bevy::mesh::VertexAttributeValues::Float32x3(p)) = m.attribute(Mesh::ATTRIBUTE_POSITION) else { panic!() };
    assert!(p.iter().all(|q| q[1] <= 0.0 && q[1] >= -120.0 - 1e-3), "never above the plane, never below the throat");
    assert!(p.iter().map(|q| ops::hypot(q[0], q[2])).fold(0.0, f32::max) <= 100.0 + 1e-3);
}

#[test]
fn the_sky_bends_around_the_bottom_of_the_throat_and_flat_holes_stay_in_the_plane() {
    let pull = Pull::for_terrain("Terrain_BlackHole_Med").unwrap();
    let at = Vec3::new(10.0, 0.0, 20.0);
    assert_eq!(parse(&json!({"drop": 0.0})).unwrap().singularity(at, &pull), at);
    let deep = parse(&json!({"drop": 0.0, "funnel": {"depth": 1.0}})).unwrap().singularity(at, &pull);
    assert_eq!(deep, at - Vec3::Y * pull.radius);
    assert_eq!(parse(&json!({})).unwrap().shadow_core(&pull), pull.core());
    assert!(parse(&json!({"funnel": {"depth": 1.0}})).unwrap().shadow_core(&pull) < pull.core() * 0.5);
}

#[test]
fn the_ribbons_colour_comes_from_the_profile() {
    let pull = Pull::for_terrain("Terrain_BlackHole_Med").unwrap();
    let default = parse(&json!({})).unwrap().ribbon(Vec3::ZERO, &pull, 1.0);
    assert_eq!(default.color, Vec4::new(1.0, 0.38, 0.12, 0.0));
    let own = parse(&json!({"ribbon_color": [0.2, 0.5, 1.0]})).unwrap().ribbon(Vec3::ZERO, &pull, 1.0);
    assert_eq!(own.color, Vec4::new(0.2, 0.5, 1.0, 0.0));
}

#[test]
fn ribbons_default_to_full_brightness_and_are_clamped() {
    assert_eq!(parse(&json!({})).unwrap().ribbons, 1.0);
    assert_eq!(parse(&json!({"ribbons": 99})).unwrap().ribbons, 8.0);
}

fn ribbon_app(look: serde_json::Value) -> (App, Entity) {
    let mut app = App::new();
    app.add_plugins((MinimalPlugins, AssetPlugin::default()))
        .init_asset::<Shader>()
        .init_asset::<StandardMaterial>()
        .init_asset::<Image>()
        .init_asset::<RibbonMaterial>()
        .insert_resource(Look::parse(&look))
        .add_systems(Update, (ribbon_gain, restyle_ribbons, update_ribbons).chain());
    let mat = app.world_mut().resource_mut::<Assets<StandardMaterial>>().add(StandardMaterial { alpha_mode: AlphaMode::Add, unlit: true, ..default() });
    let pull = Pull::for_terrain("Terrain_BlackHole_Small").unwrap();
    let hole = app.world_mut().spawn((BlackHole::default(), pull, GlobalTransform::from_xyz(7.0, 0.0, 0.0), MeshMaterial3d(mat))).id();
    (app, hole)
}

#[test]
fn with_replace_the_vortex_strips_swap_to_the_thin_material_once_and_keep_their_mesh() {
    let (mut app, hole) = ribbon_app(json!({"black_holes": {"replace": true, "ribbons": 2}, "fx_gain": 1.5}));
    for _ in 0..3 {
        app.update();
    }
    let e = app.world().entity(hole);
    assert!(e.contains::<RibbonStyled>() && e.contains::<MeshMaterial3d<RibbonMaterial>>() && !e.contains::<MeshMaterial3d<StandardMaterial>>());
    assert!(e.contains::<BlackHole>(), "the hole and its trail sim are untouched");
    let mats = app.world().resource::<Assets<RibbonMaterial>>();
    assert_eq!(mats.len(), 1, "once");
    let u = mats.iter().next().unwrap().1.extension.u;
    assert_eq!((u.centre, u.shape.x, u.shape.y), (Vec4::new(7.0, 0.0, 0.0, 145.0), 145.0 / 4.0, 3.0), "the kill core and brightness times fx_gain");
}

#[test]
fn defaults_leave_the_earlier_uniform_and_the_new_keys_neutral() {
    let b = parse(&json!({})).unwrap();
    assert_eq!((b.disc.sharpness, b.disc.detail, b.disc.particles.count, b.opacity), (1.0, 1.0, 0.0, 0.0));
    assert!(b.spaghetti.is_none(), "spaghetti is off until a profile names it");
    assert!(!b.disc.annulus && b.volume.is_none());
    let pull = Pull::for_terrain("Terrain_BlackHole_Med").unwrap();
    let r = pull.radius;
    let u = b.uniform(Vec3::ZERO, &pull, 0.0);
    assert_eq!(u.shape, Vec4::new(0.25 * r, pull.core(), 0.012 * r, 1.0));
    assert_eq!(u.shape.x, u.shape.y, "the default horizon is still the kill core");
    assert_eq!(u.disc, Vec4::new(0.3 * r, 0.62 * r, 0.08, 2.0));
    assert_eq!(u.params, Vec4::new(0.0, 0.4, 0.0, 1.0));
    assert_eq!((u.motes.x, u.motes.w), (0.0, 0.0), "no motes and no annulus unless the keys are set");
    assert!((u.motes.y - 0.008 * r).abs() < 1e-3 && u.motes.z == 1.0);
    assert_eq!(u.funnel, Vec4::new(0.0, 0.06 * r, 0.02 * r, 0.0));
    let vol = parse(&json!({"volume": {}})).unwrap();
    let at = Vec3::new(3.0, 4.0, 5.0);
    let vu = vol.volume_uniform(at, &pull, 0.0);
    assert_eq!(vu.centre.truncate(), at, "an unsharpened volume stays on the hole");
    assert_eq!(vu.funnel.w, 0.0);
    assert_eq!((vu.funnel.y, vu.funnel.z), (32.0, 0.14 * r));
    assert_eq!(b.shadow_core(&pull), pull.core());
}

#[test]
fn each_new_key_parses_clamps_and_reaches_the_uniform() {
    let b = parse(&json!({
        "horizon": 0.08,
        "lensing": 0.2,
        "disc": {
            "inner": 0.01, "outer": 15.0, "spin": 0.5, "sharpness": 1.7, "detail": 1.8,
            "particles": {"count": 56, "size": 0.003, "brightness": 0.05}
        },
        "drop": 0.05,
        "volume": {"thickness": 0.01, "steps": 40, "opacity": 0.4},
        "kill": true, "consume_shots": {"reach": 1.0}, "consume_wrecks": true
    }))
    .unwrap();
    assert!((b.horizon - 0.08).abs() < 1e-6 && (b.lensing - 0.2).abs() < 1e-6);
    assert!(b.disc.annulus);
    assert!((b.disc.outer - 1.0).abs() < 1e-6, "a share above 1 stays the pull radius");
    assert!((b.disc.sharpness - 1.7).abs() < 1e-4 && (b.disc.detail - 1.8).abs() < 1e-4);
    assert_eq!(b.disc.particles.count, 56.0);
    assert!((b.disc.particles.size - 0.003).abs() < 1e-6 && (b.disc.particles.brightness - 0.05).abs() < 1e-6);
    assert_eq!(b.volume, Some((0.01, 40.0)));
    assert!((b.opacity - 0.4).abs() < 1e-6);
    let pull = Pull::for_terrain("Terrain_BlackHole_Med").unwrap();
    let r = pull.radius;
    let u = b.volume_uniform(Vec3::ZERO, &pull, 0.0);
    assert!((u.shape.x - 0.08 * r).abs() < 1e-3 && u.shape.y == pull.core(), "the drawn pit shrinks; the kill core does not");
    assert!((u.shape.w - 1.7).abs() < 1e-4 && (u.params.w - 1.8).abs() < 1e-4 && (u.params.z - 0.4).abs() < 1e-4);
    assert!((u.motes.x - 56.0).abs() < 1e-3 && (u.motes.y - 0.003 * r).abs() < 1e-3 && (u.motes.z - 0.05).abs() < 1e-4);
    assert_eq!(u.motes.w, 1.0);
    assert!((u.funnel.w - 0.05 * r).abs() < 1e-3 && (u.centre.y + 0.05 * r).abs() < 1e-3, "a sharpened volume is lowered by drop");
    assert!((b.shadow_core(&pull) - 0.08 * r).abs() < 1e-3);
    let whirl = parse(&json!({"horizon": 0.08, "funnel": {"depth": 1.0}})).unwrap();
    assert!((whirl.shadow_core(&pull) - whirl.throat * r).abs() < 1e-3, "a whirlpool's shadow stays its throat");
    let clamped = parse(&json!({
        "disc": {"sharpness": 99, "detail": 0, "particles": {"count": 200, "size": 0, "brightness": -1}},
        "volume": {"opacity": 3, "thickness": 0.001}
    }))
    .unwrap();
    assert_eq!(clamped.disc.sharpness, 4.0);
    assert_eq!(clamped.disc.detail, 0.25);
    assert_eq!((clamped.disc.particles.count, clamped.disc.particles.size, clamped.disc.particles.brightness), (64.0, 0.001, 0.0));
    assert_eq!(clamped.opacity, 1.0);
    assert_eq!(clamped.volume.unwrap().0, 0.005);
}

#[test]
fn positive_spin_is_clockwise_from_above() {
    let later = disc_feature_angle(0.0, 0.5, 0.2);
    assert!(later > 0.0, "the feature's atan2(-z, x) increases");
    let mote = disc_mote_xz(0.0, 0.5, 0.2, 1.0);
    assert!(mote.x > 0.0 && mote.y < 0.0, "from +X toward -Z: {mote}");
    let theta = ops::atan2(-mote.y, mote.x);
    assert!(theta > 0.0 && (theta - later).abs() < 1e-4, "the mote and the flat disc share that clockwise step");
    assert!(disc_arm_angle(-1.6) > disc_arm_angle(-0.2), "closer in leads, so the outer arm trails");
    let flat = include_str!("../../../../mods/remaster/shaders/blackhole.wesl");
    let volume = include_str!("../../../../mods/remaster/shaders/blackhole_volume.wesl");
    assert!(flat.contains("atan2(-rel.z, rel.x) - turn") && !flat.contains("atan2(-rel.z, rel.x) + turn"));
    assert!(flat.contains("theta + 1.9 * lr") && volume.contains("theta + 1.9 * lr"));
    assert!(volume.contains("(pa - 0.5) * rate") && !volume.contains("-(pa - 0.5) * rate"));
    assert!(volume.contains("h2 * TAU - hole.disc.z * TAU"));
    assert!(volume.contains("let core = max(hole.shape.x"));
}

#[test]
fn a_nearer_surface_hides_the_horizon_ring() {
    assert!(nearer_hides_the_ring(12.0, 4.0), "a sail in front of the ring hides it");
    assert!(!nearer_hides_the_ring(4.0, 12.0), "a ship behind the ring leaves it");
    assert!(!nearer_hides_the_ring(8.0, 1.0e9), "no surface: the ring stays");
    let volume = include_str!("../../../../mods/remaster/shaders/blackhole_volume.wesl");
    assert!(volume.contains("t_ring < scene_t"), "the ring and its glow are depth-tested against the prepass");
    assert!(volume.contains("scene_t = t_scene") && volume.contains("ball = false"), "the ball ends at the same surface");
    assert!(volume.contains("abs(world.y - water_y) <= 0.35"), "only the water sheet is skipped, not a hull above it");
}

#[test]
fn the_remaster_profile_opts_into_the_tuned_look() {
    let v: Value = serde_json::from_str(include_str!("../../../../mods/remaster/data/render/look.json")).unwrap();
    let b = parse(&v["black_holes"]).unwrap();
    assert!(b.horizon < 0.25 && b.lensing > 0.04 && b.disc.spin > 0.0);
    assert!(b.disc.sharpness > 1.0 && b.disc.detail > 1.0 && b.disc.particles.count > 0.0);
    assert!(b.disc.annulus && b.volume.unwrap().0 < 0.02 && b.opacity == 0.0);
    let s = b.spaghetti.expect("the remaster draws wrecks and sinking hulls out toward the hole");
    assert!((s.stretch - 12.0).abs() < 1.0e-4 && (s.thin - 0.04).abs() < 1.0e-4 && (s.vanish - 0.01).abs() < 1.0e-4);
    assert!(s.reach > b.horizon && s.reach < 1.0 && s.vanish < b.horizon, "full stretch sits on the small horizon, not at the rim");
}

#[test]
fn without_replace_the_strips_keep_the_retail_material_with_only_the_gain() {
    let (mut app, hole) = ribbon_app(json!({"black_holes": {}, "fx_gain": 1.5}));
    for _ in 0..3 {
        app.update();
    }
    let e = app.world().entity(hole);
    assert!(!e.contains::<RibbonStyled>() && e.contains::<MeshMaterial3d<StandardMaterial>>());
    let mat = e.get::<MeshMaterial3d<StandardMaterial>>().unwrap();
    assert_eq!(app.world().resource::<Assets<StandardMaterial>>().get(&mat.0).unwrap().base_color.to_linear().red, 1.5);
}
