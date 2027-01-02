use space3d_core::prelude::*;
use space3d_render::*;
use space3d_test::TestApp;

#[test]
fn strict_shaders_fail_on_render_and_capture() {
    for demand in [false, true] {
        let builder = TestApp::builder().size(32, 32).strict_shaders();
        let mut app = if demand { builder.render_on_demand() } else { builder }.build();
        if !app.has_renderer() {
            return;
        }
        let assets = app.resources.expect_mut::<RenderAssets>();
        let mesh = assets.add_mesh(MeshData::cube(1.0));
        let shader = assets.add_shader(CustomShader::new(
            "bad skin",
            "fn fragment_hook(in: VsOut, color: vec4<f32>) -> vec4<f32> { return in.missing_field; }",
        ));
        app.world.spawn((Transform::from_xyz(0., 0., 3.), Camera3d::default()));
        app.step(); // Unused hooks are not errors.
        app.world.spawn((
            Transform::default(),
            Mesh3d(mesh),
            Material::default().with_shader(shader),
        ));
        let failure = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            if demand {
                app.screenshot();
            } else {
                app.step();
            }
        }))
        .expect_err("fallback must be visible");
        let message = failure.downcast_ref::<String>().unwrap();
        assert!(
            message.contains("bad skin") && message.contains("missing_field"),
            "{message}"
        );
    }
}

#[test]
fn strict_shaders_cover_grading_hooks() {
    let mut app = TestApp::builder()
        .size(16, 16)
        .strict_shaders()
        .render_on_demand()
        .build();
    if !app.has_renderer() {
        return;
    }
    let shader = app.resources.expect_mut::<RenderAssets>().add_shader(CustomShader::new(
        "bad grading",
        "fn post_hdr_hook(c: vec3<f32>, uv: vec2<f32>) -> vec3<f32> { return missing_rgb; }",
    ));
    app.world.spawn((
        Transform::default(),
        Camera3d::default(),
        PostProcess::default().with_color_grading(ColorGrading {
            shader: Some(shader),
            ..Default::default()
        }),
    ));
    let failure = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        app.render_frame();
    }))
    .expect_err("post fallback must fail");
    let message = failure.downcast_ref::<String>().unwrap();
    assert!(
        message.contains("bad grading") && message.contains("missing_rgb"),
        "{message}"
    );
}
