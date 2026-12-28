//! Render a moving scene at two resolutions and toggle Super Resolution.
use space3d::core::prelude::*;
use space3d::render::*;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut app = App::new();
    app.insert_resource(DlssRequest(0x71d44e38_2ed3_4d07_a759_a5c7d083acda));
    app.add_plugin(RenderPlugin::headless(1280, 720));
    let mesh = app.resources.expect_mut::<RenderAssets>().add_mesh(MeshData::cube(1.));
    let cube = app
        .world
        .spawn((Transform::default(), Mesh3d(mesh), Material::srgb(1., 0.1, 0.1)));
    let camera = app.world.spawn((
        Transform::from_xyz(0., 0., 3.),
        Camera3d::default().with_clear_color(Vec4::new(0.1, 0.3, 0.7, 1.)),
        PostProcess::cinematic(),
    ));
    let mut renderer = app.resources.remove::<Renderer>().expect("renderer");
    for (i, (width, height, enabled)) in [
        (1280, 720, true),
        (1280, 720, true),
        (1280, 720, false),
        (1280, 720, true),
        (1600, 900, true),
    ]
    .into_iter()
    .enumerate()
    {
        if enabled {
            app.insert_resource(DlssView(camera));
        } else {
            app.resources.remove::<DlssView>();
        }
        if renderer.size() != (width, height) {
            renderer.resize(width, height);
        }
        app.world.get::<&mut Transform>(cube).unwrap().translation.x = i as f32 * 0.06;
        app.world.get::<&mut Transform>(camera).unwrap().translation.y = i as f32 * 0.02;
        space3d::core::transform::propagate_transforms(&mut app.world);
        renderer.render_frame(&app.world, &mut app.resources);
        let image = renderer.capture_blocking()?;
        assert_eq!(renderer.gpu_error_count(), 0);
        assert_eq!(renderer.dlss_input().is_some(), enabled);
        let offset = ((height / 2 * width + width / 2) * 4) as usize;
        assert_ne!(image.pixels[..3], image.pixels[offset..offset + 3]);
        println!("Integrated frame {i}: {:?} -> {width}x{height}", renderer.dlss_input());
    }
    Ok(())
}
