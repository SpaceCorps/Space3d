//! Explicitly supplied glTF/GLB character preview; actual renderer, no bundled third-party art.
//! SPACE3D_CHARACTER_REFERENCE_GLB=/authorized/base.glb cargo run -p space3d --example character_preview
use space3d::{
    assets::{
        CharacterError, CharacterModelData, LoadContext, PlayMode,
        character::{CharacterFrame, CharacterFrameBudget, load_character_gltf},
        render::{CharacterRenderInstance, ModelUploadOptions},
    },
    prelude::*,
};
use std::sync::Arc;

struct Preview {
    model: Arc<CharacterModelData>,
    visual: CharacterRenderInstance,
    pending: Option<Task<Result<CharacterFrame, CharacterError>>>,
    requested: u64,
    submitted: u64,
}

fn build(app: &mut App) {
    app.add_plugin(
        DefaultPlugins::new()
            .title("Space3D: Character reference preview")
            .tick_rate(20.),
    );
    app.add_system(Stage::Startup, setup);
    app.add_system(Stage::Update, animate);
}

fn setup(ctx: &mut SystemCtx) {
    let path = std::env::var("SPACE3D_CHARACTER_REFERENCE_GLB")
        .expect("set SPACE3D_CHARACTER_REFERENCE_GLB to an authorized GLB");
    let bytes = std::fs::read(path).expect("read authorized GLB");
    let model =
        Arc::new(load_character_gltf(&bytes, &LoadContext::new("preview.glb"), true).expect("valid rigged GLB"));
    assert!(!model.clips().is_empty(), "animation required");
    let frame = model
        .prepare_frame(
            &model.sample_fixed(0, 0, 20, 0., PlayMode::Loop).unwrap(),
            CharacterFrameBudget::default(),
        )
        .unwrap();
    let (lo, hi) = frame.parts().iter().flat_map(|p| &p.posed.mesh.positions).fold(
        (Vec3::splat(f32::INFINITY), Vec3::splat(f32::NEG_INFINITY)),
        |(lo, hi), p| (lo.min(Vec3::from_array(*p)), hi.max(Vec3::from_array(*p))),
    );
    let center = (lo + hi) * 0.5;
    let span = (hi - lo).max_element().max(0.5);
    let assets = ctx.resources.expect_mut::<RenderAssets>();
    let visual = CharacterRenderInstance::spawn(
        ctx.world,
        assets,
        &model,
        frame,
        Transform::IDENTITY,
        &ModelUploadOptions::default(),
    )
    .expect("spawn character");
    let ground = assets.add_mesh(MeshData::plane(span * 8.));
    ctx.world.spawn((
        Transform::from_xyz(center.x, lo.y - 0.01, center.z),
        Mesh3d(ground),
        Material::srgb(0.21, 0.24, 0.28).with_metallic_roughness(0., 0.88),
    ));
    ctx.world.spawn((
        Transform::from_xyz(center.x + 3. * span, center.y + 4. * span, center.z + 2. * span)
            .looking_at(center, Vec3::Y),
        DirectionalLight {
            color: Vec3::new(1.0, 0.95, 0.87),
            intensity: 3.0,
        },
    ));
    ctx.world.spawn((
        Transform::from_xyz(center.x - 1.6 * span, center.y + 0.8 * span, center.z + 1.4 * span),
        PointLight {
            color: Vec3::new(0.65, 0.78, 1.),
            intensity: 10.,
            range: 5. * span,
        },
    ));
    ctx.resources.insert(AmbientLight {
        color: Vec3::new(0.8, 0.85, 1.),
        intensity: 0.22,
    });
    ctx.world.spawn((
        Transform::from_xyz(center.x + span * 1.35, center.y + span * 0.23, center.z + span * 1.9)
            .looking_at(center, Vec3::Y),
        Camera3d::default().with_clear_color(Vec4::new(0.08, 0.1, 0.14, 1.)),
    ));
    eprintln!(
        "character preview: {} mesh parts, {} joints, clip {:?}",
        visual.meshes().len(),
        model.skins().iter().map(|s| s.joints.len()).sum::<usize>(),
        model.clips()[0].name()
    );
    ctx.resources.insert(Preview {
        model,
        visual,
        pending: None,
        requested: 0,
        submitted: 0,
    });
}

fn animate(ctx: &mut SystemCtx) {
    let tick = ctx.time().tick;
    ctx.resources.scope::<Preview, _>(|resources, preview| {
        if !preview
            .visual
            .show_when_ready(ctx.world, resources.expect::<RenderAssets>())
            .expect("complete initial character assets")
        {
            return;
        }
        if let Some(task) = preview.pending.as_mut()
            && let Some(result) = task.poll()
        {
            preview.pending = None;
            let frame = result.expect("valid posed frame");
            preview
                .visual
                .submit(ctx.world, resources.expect_mut::<RenderAssets>(), frame)
                .expect("submit complete frame");
            preview.submitted += 1;
            if preview.submitted == 1 {
                eprintln!(
                    "character preview: actual animated frame submitted at tick {}",
                    preview.requested
                );
            }
        }
        if preview.pending.is_none() && tick > preview.requested {
            let model = preview.model.clone();
            preview.requested = tick;
            preview.pending = Some(spawn_compute(move || {
                let pose = model.sample_fixed(0, tick, 20, 0., PlayMode::Loop)?;
                model.prepare_frame(&pose, CharacterFrameBudget::default())
            }));
        }
    });
}

space3d::main!(build);
