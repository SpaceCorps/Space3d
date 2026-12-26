//! WARP crashes the program in compute shaders such as the engine's culling and particle shaders (see
//! `compute_barriers_crash` in `space3d-render-resources`). A crash here fails the whole test binary.

use space3d_core::glam::{Vec3, Vec4};
use space3d_core::{App, ImageData, MeshData, Transform};
use space3d_particles::prelude::*;
use space3d_render::{
    Camera3d, Material, Mesh3d, RenderAssets, RenderPlugin, Renderer, RendererConfig, render_to_image, wgpu,
};

/// An app that draws on WARP, or `None` (the test should skip). The camera looks at the origin from `eye`.
fn app(eye: Vec3) -> Option<App> {
    let config = RendererConfig {
        width: 160,
        height: 90,
        backends: Some(wgpu::Backends::DX12),
        force_fallback_adapter: true,
        ..Default::default()
    };
    let renderer = match pollster::block_on(Renderer::new_headless_with(config)) {
        Ok(renderer) => renderer,
        Err(err) => {
            eprintln!("skipping WARP test: {err}");
            return None;
        }
    };
    let mut app = App::new();
    app.add_plugin(RenderPlugin::default());
    app.add_plugin(ParticlesPlugin::default());
    app.insert_resource(renderer);
    app.world.spawn((
        Transform::from_xyz(eye.x, eye.y, eye.z).looking_at(Vec3::ZERO, Vec3::Y),
        Camera3d::default().with_clear_color(Vec4::new(0.0, 0.0, 0.0, 1.0)),
    ));
    Some(app)
}

/// Draw a frame and count the pixels that are not the black behind the scene.
fn lit_pixels(app: &mut App) -> usize {
    let ImageData { pixels, .. } = render_to_image(app).expect("a picture");
    assert_eq!(app.resources.expect::<Renderer>().gpu_error_count(), 0);
    pixels.chunks(4).filter(|p| p[..3].iter().any(|&v| v > 8)).count()
}

#[test]
fn many_instances_draw() {
    let Some(mut app) = app(Vec3::new(0.0, 0.0, 12.0)) else {
        return;
    };
    let mesh = app.resources.expect_mut::<RenderAssets>().add_mesh(MeshData::cube(0.3));
    for i in 0..200 {
        let (x, y) = ((i % 20) as f32 * 0.5 - 5.0, (i / 20) as f32 * 0.5 - 2.5);
        let material = Material::unlit(Vec4::new(1.0, 0.5, 0.1, 1.0));
        app.world
            .spawn((Transform::from_xyz(x, y, 0.0), Mesh3d(mesh), material));
    }
    for _ in 0..2 {
        let lit = lit_pixels(&mut app);
        assert!(lit > 1000, "200 cubes light {lit} of 14400 pixels");
    }
}

#[test]
fn particles_draw() {
    let Some(mut app) = app(Vec3::new(0.0, 160.0, 220.0)) else {
        return;
    };
    app.spawn_effect(builtin::EXPLOSION, EffectSpawn::at(Vec3::ZERO).seed(7));
    app.step_ticks(12);
    let lit = lit_pixels(&mut app);
    assert!(lit > 500, "an explosion lights {lit} of 14400 pixels");
}
