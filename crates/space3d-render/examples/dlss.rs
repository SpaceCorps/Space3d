//! Run with --features dlss on an RTX Vulkan adapter. Static scene, zero motion.
#[cfg(not(all(target_arch = "x86_64", any(target_os = "linux", target_os = "windows"))))]
fn main() {
    eprintln!("DLSS requires x86-64 Windows or Linux with Vulkan.");
}

#[cfg(all(target_arch = "x86_64", any(target_os = "linux", target_os = "windows")))]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    use space3d_core::prelude::*;
    use space3d_render::{dlss::*, *};

    if std::env::args().any(|a| a == "--integrated") {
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
            space3d_core::transform::propagate_transforms(&mut app.world);
            renderer.render_frame(&app.world, &mut app.resources);
            let image = renderer.capture_blocking()?;
            assert_eq!(renderer.gpu_error_count(), 0);
            assert_eq!(renderer.dlss_input().is_some(), enabled);
            let offset = ((height / 2 * width + width / 2) * 4) as usize;
            assert_ne!(image.pixels[..3], image.pixels[offset..offset + 3]);
            println!("Integrated frame {i}: {:?} -> {width}x{height}", renderer.dlss_input());
        }
        return Ok(());
    }
    let (mut renderer, mut dlss) = pollster::block_on(Dlss::new(
        Uuid::from_u128(0x71d44e38_2ed3_4d07_a759_a5c7d083acda),
        [1280, 720],
        Quality::Quality,
    ))?;
    let mut app = App::new();
    app.add_plugin(RenderPlugin::default());
    let mesh = app.resources.expect_mut::<RenderAssets>().add_mesh(MeshData::cube(1.));
    app.world
        .spawn((Transform::default(), Mesh3d(mesh), Material::srgb(1., 0.1, 0.1)));
    app.world.spawn((
        Transform::from_xyz(0., 0., 3.),
        Camera3d::default().with_clear_color(Vec4::new(0.1, 0.3, 0.7, 1.)),
        PostProcess::cinematic(),
    ));
    space3d_core::transform::propagate_transforms(&mut app.world);
    let [w, h] = dlss.input_size();
    let queue = renderer.queue().clone();
    queue.write_texture(
        dlss.motion().texture().as_image_copy(),
        &vec![0; (w * h * 4) as usize],
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(w * 4),
            rows_per_image: None,
        },
        dlss.motion().texture().size(),
    );
    let device = renderer.device().clone();
    let buf = device.create_buffer(&wgpu::BufferDescriptor {
        label: None,
        size: 1280 * 720 * 8,
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    for frame in 0..2 {
        renderer.render_frame(&app.world, &mut app.resources);
        let output = dlss.resolve(&renderer, [0.; 2], false)?.texture();
        let mut enc = device.create_command_encoder(&Default::default());
        enc.copy_texture_to_buffer(
            output.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &buf,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(1280 * 8),
                    rows_per_image: None,
                },
            },
            output.size(),
        );
        queue.submit([enc.finish()]);
        buf.slice(..).map_async(wgpu::MapMode::Read, |r| r.unwrap());
        device.poll(wgpu::PollType::wait_indefinitely())?;
        let data = buf.slice(..).get_mapped_range()?;
        let rgb = |x: usize, y: usize| {
            let i = (y * 1280 + x) * 8;
            &data[i..i + 6]
        };
        assert_ne!(rgb(32, 32), rgb(640, 360));
        assert!(
            data.as_chunks::<8>()
                .0
                .iter()
                .all(|p| p[..6].as_chunks::<2>().0.iter().all(|v| v[1] & 0x7c != 0x7c))
        );
        println!(
            "DLSS {w}x{h} -> 1280x720 frame {frame}: sky {:?}, center {:?}",
            rgb(32, 32),
            rgb(640, 360)
        );
        drop(data);
        buf.unmap();
        assert!(dlss.resolve(&renderer, [0.; 2], false).is_err());
    }
    Ok(())
}
