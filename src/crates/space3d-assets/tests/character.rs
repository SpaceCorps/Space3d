//! Original tiny articulated mesh authored in glTF for deterministic importer/pose tests.
//! No external model, copyrighted likeness, game asset or renderer dependency.
use glam::{Mat4, Vec3};
use serde_json::{Value, json};
use space3d_assets::{
    AssetLoader, CharacterGltfLoader, CharacterModelData, LoadContext, PlayMode, character::load_character_gltf,
    loaders::load_gltf,
};

#[derive(Default)]
struct Fixture {
    bin: Vec<u8>,
    views: Vec<Value>,
    accessors: Vec<Value>,
}
impl Fixture {
    fn accessor(&mut self, data: &[u8], ty: &str, component: u32, count: usize, normalized: bool) -> usize {
        while !self.bin.len().is_multiple_of(4) {
            self.bin.push(0);
        }
        let offset = self.bin.len();
        self.bin.extend_from_slice(data);
        let view = self.views.len();
        self.views
            .push(json!({"buffer":0,"byteOffset":offset,"byteLength":data.len()}));
        let i = self.accessors.len();
        let mut a = json!({"bufferView":view,"componentType":component,"count":count,"type":ty});
        if normalized {
            a["normalized"] = json!(true);
        }
        self.accessors.push(a);
        i
    }
    fn floats<const N: usize>(&mut self, values: &[[f32; N]], ty: &str, bounds: bool) -> usize {
        let data: Vec<_> = values.iter().flatten().flat_map(|x| x.to_le_bytes()).collect();
        let a = self.accessor(&data, ty, 5126, values.len(), false);
        if bounds {
            self.accessors[a]["min"] = json!(
                (0..N)
                    .map(|i| values.iter().map(|v| v[i]).fold(f32::INFINITY, f32::min))
                    .collect::<Vec<_>>()
            );
            self.accessors[a]["max"] = json!(
                (0..N)
                    .map(|i| values.iter().map(|v| v[i]).fold(f32::NEG_INFINITY, f32::max))
                    .collect::<Vec<_>>()
            );
        }
        a
    }
    fn u8<const N: usize>(&mut self, values: &[[u8; N]], ty: &str, normalized: bool) -> usize {
        self.accessor(
            &values.iter().flatten().copied().collect::<Vec<_>>(),
            ty,
            5121,
            values.len(),
            normalized,
        )
    }
}

/// Creates a four-vertex original strip with two bones in a translated mesh instance.
/// Child rotates around its local bind pivot and moves only at the next STEP timestamp.
/// A mixed vertex uses explicitly normalized integer weights; other vertices exercise rigid
/// influences. Optional malformed variants still form valid glTF containers.
fn fixture(variant: &str) -> (Value, Vec<u8>) {
    let mut f = Fixture::default();
    let pos = f.floats(&[[0., 0., 0.], [1., 0., 0.], [1., 1., 0.], [2., 1., 0.]], "VEC3", true);
    let norm = f.floats(&[[0., 0., 1.]; 4], "VEC3", false);
    let tangent = f.floats(&[[1., 0., 0., 1.]; 4], "VEC4", false);
    let uv = f.floats(&[[0., 0.], [0.5, 0.], [0.5, 1.], [1., 1.]], "VEC2", false);
    let indices = f.u8(&[[0], [1], [2], [1], [3], [2]], "SCALAR", false);
    let j = if variant == "eight_weights" {
        f.u8(&[[0, 0, 0, 0]; 4], "VEC4", false)
    } else {
        f.u8(
            &[
                [0, 0, 0, 0],
                [1, 0, 0, 0],
                [0, 1, 0, 0],
                [if variant == "bad_joint" { 2 } else { 1 }, 0, 0, 0],
            ],
            "VEC4",
            false,
        )
    };
    let w = if variant == "eight_weights" {
        f.u8(&[[128, 0, 0, 0]; 4], "VEC4", true)
    } else {
        f.u8(
            &[
                [255, 0, 0, 0],
                [255, 0, 0, 0],
                [128, 127, 0, 0],
                [
                    if variant == "zero_weight" {
                        0
                    } else if variant == "bad_sum" {
                        100
                    } else {
                        255
                    },
                    0,
                    0,
                    0,
                ],
            ],
            "VEC4",
            variant != "unnormalized_weight",
        )
    };
    let mut attrs = json!({"POSITION":pos,"NORMAL":norm,"TANGENT":tangent,"TEXCOORD_0":uv,"TEXCOORD_1":uv,"JOINTS_0":j,"WEIGHTS_0":w});
    if variant == "missing_normal" {
        attrs.as_object_mut().unwrap().remove("NORMAL");
    }
    if variant == "unpaired" {
        attrs.as_object_mut().unwrap().remove("WEIGHTS_0");
    }
    if variant == "eight_weights" {
        let j1 = f.u8(&[[1, 0, 0, 0]; 4], "VEC4", false);
        let w1 = f.u8(&[[127, 0, 0, 0]; 4], "VEC4", true);
        attrs["JOINTS_1"] = json!(j1);
        attrs["WEIGHTS_1"] = json!(w1);
    }
    let bind = f.floats(
        &[
            Mat4::IDENTITY.to_cols_array(),
            Mat4::from_translation(Vec3::NEG_X).to_cols_array(),
        ],
        "MAT4",
        false,
    );
    let times = f.floats(&[[0.], [1.]], "SCALAR", true);
    let translation = f.floats(&[[1., 0., 0.], [2., 0., 0.]], "VEC3", false);
    let half = std::f32::consts::FRAC_1_SQRT_2;
    let rotation = if variant == "cubic" {
        f.floats(
            &[
                [0.; 4],
                [0., 0., 0., 1.],
                [0.; 4],
                [0.; 4],
                [0., 0., half, half],
                [0.; 4],
            ],
            "VEC4",
            false,
        )
    } else {
        // Intentionally opposite quaternion hemisphere: must still rotate +90°, not via -270°.
        f.floats(&[[0., 0., 0., 1.], [0., 0., -half, -half]], "VEC4", false)
    };
    let mut primitive = json!({"attributes":attrs,"indices":indices,"material":0});
    if variant == "morph" {
        primitive["targets"] = json!([{"POSITION":pos}]);
    }
    let d = json!({
        "asset":{"version":"2.0","generator":"Space3d original reference test rig"},
        "scene":0, "scenes":[{"nodes":[0,1]}],
        "nodes":[
            {"name":"body","mesh":0,"skin":0,"translation":[3,0,0]},
            {"name":"pelvis","translation":[3,0,0],"children":[2]},
            {"name":if variant=="renamed_joint"{"other"}else{"leg"},"translation":[1,0,0]},
        ],
        "meshes":[{"name":"reference body","primitives":[primitive]}],
        "skins":[{"skeleton":1,"joints":[1,2],"inverseBindMatrices":bind}],
        "animations":[{"name":"stride","samplers":[
            {"input":times,"output":rotation,"interpolation":if variant=="cubic"{"CUBICSPLINE"}else{"LINEAR"}},
            {"input":times,"output":translation,"interpolation":"STEP"}],
            "channels":[{"sampler":0,"target":{"node":2,"path":"rotation"}},{"sampler":1,"target":{"node":2,"path":"translation"}}]}],
        "materials":[{"name":"skin reference swatch","pbrMetallicRoughness":{"baseColorFactor":[0.7,0.4,0.25,1.0],"metallicFactor":0.0,"roughnessFactor":0.55}}],
        "buffers":[{"byteLength":f.bin.len()}],"bufferViews":f.views,"accessors":f.accessors
    });
    (d, f.bin)
}
fn glb(doc: &Value, bin: &[u8]) -> Vec<u8> {
    let mut json = serde_json::to_vec(doc).unwrap();
    while !json.len().is_multiple_of(4) {
        json.push(b' ');
    }
    let mut bin = bin.to_vec();
    while !bin.len().is_multiple_of(4) {
        bin.push(0);
    }
    let mut out = Vec::new();
    out.extend(b"glTF");
    out.extend(2u32.to_le_bytes());
    out.extend(((12 + 8 + json.len() + 8 + bin.len()) as u32).to_le_bytes());
    out.extend((json.len() as u32).to_le_bytes());
    out.extend(b"JSON");
    out.extend(json);
    out.extend((bin.len() as u32).to_le_bytes());
    out.extend(b"BIN\0");
    out.extend(bin);
    out
}
fn read(variant: &str) -> CharacterModelData {
    let (doc, bin) = fixture(variant);
    load_character_gltf(&glb(&doc, &bin), &LoadContext::new("reference.glb"), false).unwrap()
}
fn near(a: [f32; 3], b: Vec3) {
    assert!((Vec3::from_array(a) - b).length() < 1e-4, "{a:?} != {b:?}");
}

#[test]
fn actual_glb_import_preserves_static_geometry_pbr_skin_palette_and_linear_step_channels() {
    let (doc, bin) = fixture("");
    let bytes = glb(&doc, &bin);
    let context = LoadContext::new("reference.glb");
    let static_model = load_gltf(&bytes, &context, false).unwrap();
    let model = load_character_gltf(&bytes, &context, false).unwrap();
    assert_eq!(model.model(), &static_model);
    assert_eq!(model.model().materials[0].roughness, 0.55);
    assert_eq!(model.skins()[0].joints, [1, 2]);
    assert_eq!(model.skin_for_node(0), Some(0));
    assert_eq!(model.clips()[0].name(), Some("stride"));
    assert_eq!(model.clips()[0].duration(), 1.);
    let weights = model.influences(0, 0).unwrap();
    assert!((weights[2].weights[0] - 128.0 / 255.0).abs() < 1e-5);
    assert!((weights[2].weights.iter().sum::<f32>() - 1.).abs() < 1e-6);
    let rest = model.rest_pose();
    let p = model.posed_primitive(0, 0, &rest).unwrap();
    assert_eq!(p.mesh, static_model.meshes[0].primitives[0].mesh);
    assert_eq!(p.model_from_mesh, Mat4::from_translation(Vec3::new(3., 0., 0.)));
    assert_eq!(model.skin_palette(0, &rest).unwrap(), vec![Mat4::IDENTITY; 2]);
    let pose = model.sample_fixed(0, 10, 20, 0., PlayMode::Clamp).unwrap();
    near(pose.local()[2].translation.to_array(), Vec3::X);
    let p = model.posed_primitive(0, 0, &pose).unwrap();
    near(p.mesh.positions[0], Vec3::ZERO);
    near(p.mesh.positions[1], Vec3::X);
    let f = std::f32::consts::FRAC_1_SQRT_2;
    let mix = 127.0 / 255.0;
    near(p.mesh.positions[2], Vec3::new(1. - f * mix, 1. - (1. - f) * mix, 0.));
    near(p.mesh.positions[3], Vec3::new(1., std::f32::consts::SQRT_2, 0.));
    near(p.mesh.normals[1], Vec3::Z);
    near(
        [
            p.extras.tangents[1][0],
            p.extras.tangents[1][1],
            p.extras.tangents[1][2],
        ],
        Vec3::new(f, f, 0.),
    );
    assert_eq!(p.extras.tangents[1][3], 1.);
    assert_eq!(p.extras.uvs1, static_model.meshes[0].extras[0].uvs1);
    assert_eq!(p.mesh.indices, static_model.meshes[0].primitives[0].mesh.indices);
    near(
        p.model_from_mesh
            .transform_point3(Vec3::from_array(p.mesh.positions[3]))
            .to_array(),
        Vec3::new(4., std::f32::consts::SQRT_2, 0.),
    );
    let end = model.sample(0, 1., PlayMode::Clamp).unwrap();
    near(end.local()[2].translation.to_array(), Vec3::new(2., 0., 0.));
    let looped = model.sample(0, 1.5, PlayMode::Loop).unwrap();
    assert_eq!(looped.local(), pose.local());
}
#[test]
fn actual_blend_is_local_and_fixed_sample_is_clock_invariant() {
    let model = read("");
    let a = model.rest_pose();
    let b = model.sample(0, 1., PlayMode::Clamp).unwrap();
    let blend = model.blend(&a, &b, 0.5).unwrap();
    near(blend.local()[2].translation.to_array(), Vec3::new(1.5, 0., 0.));
    near(
        (blend.local()[2].rotation * Vec3::X).to_array(),
        Vec3::new(std::f32::consts::FRAC_1_SQRT_2, std::f32::consts::FRAC_1_SQRT_2, 0.),
    );
    let first = model.sample_fixed(0, 5, 20, 0.5, PlayMode::Clamp).unwrap();
    let second = model.sample_fixed(0, 11, 40, 0., PlayMode::Clamp).unwrap();
    assert_eq!(first.local(), second.local());
    assert!(model.sample_fixed(0, 1, 0, 0., PlayMode::Clamp).is_err());
    assert!(model.blend(&a, &b, f32::NAN).is_err());
    assert!(model.blend(&a, &read("").rest_pose(), 0.5).is_err());
    assert!(model.clone().blend(&a, &b, 0.5).is_ok());
}
#[test]
fn external_gltf_dependencies_and_eight_normalized_influences_are_actual() {
    let (mut doc, bin) = fixture("eight_weights");
    doc["buffers"][0]["uri"] = json!("rig%20data.bin");
    let bytes = serde_json::to_vec(&doc).unwrap();
    let loader = CharacterGltfLoader { load_images: false };
    let missing = LoadContext::new("characters/body.gltf");
    assert_eq!(loader.dependencies(&bytes, &missing).unwrap(), vec!["rig data.bin"]);
    assert!(loader.load(&bytes, &missing).is_err());
    let ctx = missing.with_dependency("rig data.bin", bin);
    let asset = loader.load(&bytes, &ctx).unwrap();
    let row = asset.influences(0, 0).unwrap()[0];
    assert_eq!(row.joints[4], 1);
    assert!((row.weights[0] - 128.0 / 255.0).abs() < 1e-6);
    assert!((row.weights[4] - 127.0 / 255.0).abs() < 1e-6);
}
#[test]
fn malformed_or_unsupported_art_rejected_with_diagnostics_not_static_fallback() {
    for (variant, expected) in [
        ("bad_joint", "palette"),
        ("zero_weight", "zero"),
        ("bad_sum", "sum"),
        ("unnormalized_weight", ""),
        ("missing_normal", "NORMAL"),
        ("unpaired", ""),
        ("cubic", "CUBICSPLINE"),
        ("morph", "morph"),
    ] {
        let (doc, bin) = fixture(variant);
        let err = load_character_gltf(&glb(&doc, &bin), &LoadContext::new("invalid.glb"), false).unwrap_err();
        assert!(err.to_string().contains(expected), "{variant}: {err}");
    }
}
#[test]
fn declared_unreadable_indices_and_lossy_rest_matrix_never_become_static_fallback() {
    let (mut doc, bin) = fixture("");
    let idx = doc["meshes"][0]["primitives"][0]["indices"].as_u64().unwrap() as usize;
    doc["accessors"][idx]["byteOffset"] = json!(4096);
    let ctx = LoadContext::new("invalid_indices.glb");
    let err = load_character_gltf(&glb(&doc, &bin), &ctx, false).unwrap_err();
    assert!(err.to_string().contains("accessor") || err.to_string().contains("span"));
    // Valid dense byte span, invalid semantic format: gltf's util reader can use
    // unreachable!() for this, so assert that the companion returns Err instead.
    for attr in ["indices", "TEXCOORD_0"] {
        let (mut doc, bin) = fixture("");
        let primitive = &doc["meshes"][0]["primitives"][0];
        let index = if attr == "indices" {
            primitive["indices"].as_u64().unwrap()
        } else {
            primitive["attributes"][attr].as_u64().unwrap()
        } as usize;
        let pos = primitive["attributes"]["POSITION"].as_u64().unwrap() as usize;
        doc["accessors"][index]["bufferView"] = doc["accessors"][pos]["bufferView"].clone();
        doc["accessors"][index]["componentType"] = json!(if attr == "indices" { 5126 } else { 5125 });
        let bytes = glb(&doc, &bin);
        let got =
            std::panic::catch_unwind(|| load_character_gltf(&bytes, &LoadContext::new("invalid_semantic.glb"), false));
        assert!(
            matches!(got, Ok(Err(_))),
            "declared {attr} format entered reader or panicked"
        );
    }
    let (mut doc, bin) = fixture("");
    doc["nodes"][2].as_object_mut().unwrap().remove("translation");
    doc["nodes"][2]["matrix"] = json!([
        1.0, 0.0, 0.0, 0.0, 0.5, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 1.0, 0.0, 0.0, 1.0
    ]);
    assert!(load_character_gltf(&glb(&doc, &bin), &LoadContext::new("shear.glb"), false).is_err());
}
#[test]
fn retarget_preflight_checks_named_mapping_not_mesh_order() {
    let a = read("");
    let b = read("eight_weights");
    let bad = read("renamed_joint");
    assert_eq!(a.validate_named_joint_map(0, &b, 0).unwrap(), vec![(1, 1), (2, 2)]);
    assert!(a.validate_named_joint_map(0, &bad, 0).is_err());
}
#[test]
fn typed_asset_server_resolves_character_without_changing_static_loader() {
    use space3d_assets::{AssetServer, Assets, AssetsPlugin, MemorySource};
    use space3d_core::App;
    use std::time::{Duration, Instant};
    let (doc, bin) = fixture("");
    let source = MemorySource::new();
    source.insert("rig.glb", glb(&doc, &bin));
    let mut app = App::new();
    app.add_plugin(AssetsPlugin {
        root: "unused".into(),
        hot_reload: false,
    });
    app.resources.expect_mut::<AssetServer>().add_source("mem", source);
    let handle = app
        .resources
        .expect_mut::<AssetServer>()
        .load::<CharacterModelData>("mem://rig.glb");
    let deadline = Instant::now() + Duration::from_secs(10);
    while !app.resources.expect::<AssetServer>().is_loaded(&handle) && Instant::now() < deadline {
        app.step_ticks(1);
        std::thread::sleep(Duration::from_millis(1));
    }
    let character = app
        .resources
        .expect::<Assets<CharacterModelData>>()
        .get(&handle)
        .expect("typed character asset");
    assert_eq!(character.skins()[0].joints, [1, 2]);
}

/// Opt-in artist export compatibility check. The file remains outside this repository.
/// SPACE3D_CHARACTER_REFERENCE_GLB points to a locally authorized GLB, with rights/digest
/// verified by the caller. This does not claim that reference CPU pose evaluation is rendered.
#[test]
#[ignore = "requires an explicitly supplied original character GLB"]
fn external_artist_glb_samples_actual_animated_geometry() {
    let path = std::env::var("SPACE3D_CHARACTER_REFERENCE_GLB").expect("explicit artist GLB path");
    let bytes = std::fs::read(&path).unwrap();
    let model = load_character_gltf(&bytes, &LoadContext::new("artist_reference.glb"), true).unwrap();
    assert!(!model.clips().is_empty());
    for (clip_index, clip) in model.clips().iter().enumerate() {
        let duration = clip.duration();
        assert!(duration > 0.);
        let mut samples = Vec::new();
        for frame in 0..=4 {
            let t = f64::from(duration) * f64::from(frame) / 4.;
            let pose = model.sample(clip_index, t, PlayMode::Clamp).unwrap();
            let prepared = model.prepare_frame(&pose, Default::default()).unwrap();
            let mut positions = Vec::new();
            let mut triangles = 0usize;
            for part in prepared.parts() {
                let p = &part.posed;
                triangles += p.mesh.indices.len() / 3;
                assert_eq!(p.model_from_mesh, Mat4::IDENTITY);
                for (&v, &n) in p.mesh.positions.iter().zip(&p.mesh.normals) {
                    let v = Vec3::from_array(v);
                    assert!(v.is_finite() && Vec3::from_array(n).is_finite());
                    positions.push(v);
                }
                assert!(p.extras.tangents.iter().flatten().all(|v| v.is_finite()));
            }
            assert!(!positions.is_empty());
            println!(
                "artist clip {:?} sample {frame}: {t:.3}s, {} vertices, {triangles} triangles",
                clip.name(),
                positions.len()
            );
            samples.push(positions);
        }
        assert!(
            samples
                .iter()
                .skip(1)
                .any(|p| p.iter().zip(&samples[0]).any(|(a, b)| a.distance_squared(*b) > 1e-8)),
            "clip never changes actual posed geometry"
        );
        let endpoint = samples[0]
            .iter()
            .zip(samples.last().unwrap())
            .map(|(a, b)| a.distance(*b))
            .fold(0., f32::max);
        println!(
            "artist clip {:?} endpoint max vertex displacement {endpoint:.6}, duration {duration:.3}s",
            clip.name()
        );
    }
    println!(
        "artist GLB actual: {} nodes, {} meshes, {} skins, {} joints, {} clips",
        model.model().nodes.len(),
        model.model().meshes.len(),
        model.skins().len(),
        model.skins().iter().map(|s| s.joints.len()).sum::<usize>(),
        model.clips().len()
    );
}

#[test]
fn prepared_frame_is_model_space_bounded_and_changes_without_mutating_source() {
    use space3d_assets::character::CharacterFrameBudget;
    let (doc, bin) = fixture("");
    let model = load_character_gltf(&glb(&doc, &bin), &LoadContext::new("reference.glb"), false).unwrap();
    let start = model
        .prepare_frame(&model.rest_pose(), CharacterFrameBudget::default())
        .unwrap();
    let end = model
        .prepare_frame(
            &model.sample(0, 0.6, PlayMode::Clamp).unwrap(),
            CharacterFrameBudget::default(),
        )
        .unwrap();
    assert!(start.same_rig(&end));
    assert_eq!(start.parts().len(), 1);
    let a = &start.parts()[0].posed;
    let b = &end.parts()[0].posed;
    assert_eq!(a.model_from_mesh, Mat4::IDENTITY);
    assert_eq!(b.model_from_mesh, Mat4::IDENTITY);
    near(a.mesh.positions[0], Vec3::new(3., 0., 0.));
    assert_ne!(a.mesh.positions, b.mesh.positions);
    assert_eq!(a.mesh.indices, b.mesh.indices);
    assert_eq!(a.extras.uvs1, b.extras.uvs1);
    assert_eq!(a.material, b.material);
    assert!(
        model
            .prepare_frame(
                &model.rest_pose(),
                CharacterFrameBudget {
                    vertices: 3,
                    ..Default::default()
                }
            )
            .is_err()
    );
    assert!(
        model
            .prepare_frame(
                &model.rest_pose(),
                CharacterFrameBudget {
                    indices: 5,
                    ..Default::default()
                }
            )
            .is_err()
    );
    assert!(
        model
            .prepare_frame(
                &model.rest_pose(),
                CharacterFrameBudget {
                    parts: 0,
                    ..Default::default()
                }
            )
            .is_err()
    );
    let other = load_character_gltf(&glb(&doc, &bin), &LoadContext::new("same-file.glb"), false).unwrap();
    let other_frame = other
        .prepare_frame(&other.rest_pose(), CharacterFrameBudget::default())
        .unwrap();
    assert!(!start.same_rig(&other_frame));
}

#[cfg(feature = "render")]
#[test]
fn render_instance_stable_handles_real_materials_update_and_destroy() {
    use space3d_assets::{
        character::CharacterFrameBudget,
        render::{CharacterRenderError, CharacterRenderInstance, ModelUploadOptions},
    };
    use space3d_core::{Transform, World};
    use space3d_render::{RenderAssets, Visibility};
    let (doc, bin) = fixture("");
    let model = load_character_gltf(&glb(&doc, &bin), &LoadContext::new("reference.glb"), false).unwrap();
    let frame = model
        .prepare_frame(&model.rest_pose(), CharacterFrameBudget::default())
        .unwrap();
    let mut world = World::new();
    let mut assets = RenderAssets::default();
    let mut instance = CharacterRenderInstance::spawn(
        &mut world,
        &mut assets,
        &model,
        frame,
        Transform::from_xyz(0., 2., 0.),
        &ModelUploadOptions::default(),
    )
    .unwrap();
    let root = instance.root();
    let handles: Vec<_> = instance.meshes().collect();
    assert_eq!(handles.len(), 1);
    assert_eq!(assets.mesh_count(), 1);
    assert!(world.query::<&Visibility>().iter().all(|v| *v == Visibility::Hidden));
    assert!(!instance.show_when_ready(&mut world, &assets).unwrap());
    let before = assets.mesh_aabb(handles[0]).unwrap();
    for tick in 1..=12 {
        let pose = model.sample_fixed(0, tick, 20, 0., PlayMode::Clamp).unwrap();
        instance
            .submit(
                &world,
                &mut assets,
                model.prepare_frame(&pose, CharacterFrameBudget::default()).unwrap(),
            )
            .unwrap();
        assert_eq!(instance.meshes().collect::<Vec<_>>(), handles);
        assert_eq!(assets.mesh_count(), 1);
    }
    let after = assets.mesh_aabb(handles[0]).unwrap();
    assert_ne!(before, after);
    assert_eq!(world.get::<&Transform>(root).unwrap().translation.y, 2.);
    let other = load_character_gltf(&glb(&doc, &bin), &LoadContext::new("different.glb"), false).unwrap();
    assert_eq!(
        instance.submit(
            &world,
            &mut assets,
            other
                .prepare_frame(&other.rest_pose(), CharacterFrameBudget::default())
                .unwrap()
        ),
        Err(CharacterRenderError::WrongRig)
    );
    instance.destroy(&mut world, &mut assets);
    assert!(!world.contains(root));
    assert_eq!(assets.mesh_count(), 0);
}

#[test]
fn animator_transitions_at_fixed_ticks_without_jumps_or_restarts() {
    use space3d_assets::character::CharacterAnimator;
    let (mut doc, bin) = fixture("");
    let mut second = doc["animations"][0].clone();
    second["name"] = json!("other");
    second["channels"].as_array_mut().unwrap().remove(0);
    doc["animations"].as_array_mut().unwrap().push(second);
    let model = load_character_gltf(&glb(&doc, &bin), &LoadContext::new("reference.glb"), false).unwrap();
    let mut player = CharacterAnimator::new(&model, 0, PlayMode::Loop, 10, 20).unwrap();
    let previous = player.sample(&model, 20, 0.).unwrap();
    player.transition_to(&model, 1, PlayMode::Clamp, 20, 8).unwrap();
    assert_eq!(previous.local(), player.sample(&model, 20, 0.).unwrap().local());
    let mid = player.sample(&model, 24, 0.).unwrap();
    // Repeated same input is not a restart, arbitrary render sampling is not a clock.
    player.transition_to(&model, 1, PlayMode::Clamp, 24, 8).unwrap();
    let _ = player.sample(&model, 27, 0.73).unwrap();
    assert_eq!(mid.local(), player.sample(&model, 24, 0.).unwrap().local());
    player.transition_to(&model, 0, PlayMode::Loop, 24, 6).unwrap();
    assert_eq!(mid.local(), player.sample(&model, 24, 0.).unwrap().local());
    assert_eq!(
        player.sample(&model, 30, 0.).unwrap().local(),
        model.sample_fixed(0, 6, 20, 0., PlayMode::Loop).unwrap().local()
    );
    assert!(player.sample(&model, 23, 0.).is_err());
    assert!(player.transition_to(&model, 99, PlayMode::Loop, 30, 8).is_err());
    player.restart_at(&model, 31, 0).unwrap();
    assert_eq!(
        player.sample(&model, 31, 0.).unwrap().local(),
        model.sample_fixed(0, 0, 20, 0., PlayMode::Loop).unwrap().local()
    );
}

#[test]
fn reflected_skin_mesh_node_cancels_without_reversing_winding() {
    let (mut doc, bin) = fixture("");
    let ordinary = load_character_gltf(&glb(&doc, &bin), &LoadContext::new("ordinary.glb"), false).unwrap();
    doc["nodes"][0]["scale"] = json!([-1., 1., 1.]);
    let mirrored = load_character_gltf(&glb(&doc, &bin), &LoadContext::new("mirrored.glb"), false).unwrap();
    let a = ordinary
        .prepare_frame(&ordinary.sample(0, 0.6, PlayMode::Clamp).unwrap(), Default::default())
        .unwrap();
    let b = mirrored
        .prepare_frame(&mirrored.sample(0, 0.6, PlayMode::Clamp).unwrap(), Default::default())
        .unwrap();
    let a = &a.parts()[0].posed;
    let b = &b.parts()[0].posed;
    assert_eq!(a.mesh.indices, b.mesh.indices);
    for (x, y) in a.mesh.positions.iter().zip(&b.mesh.positions) {
        near(*x, Vec3::from_array(*y));
    }
    for (x, y) in a.mesh.normals.iter().zip(&b.mesh.normals) {
        near(*x, Vec3::from_array(*y));
    }
    assert_eq!(a.extras.tangents, b.extras.tangents);
}
