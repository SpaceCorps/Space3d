//! Packed, custom and quantized instance formats and their buffer bindings.

use super::*;
use space3d_render::wgpu;

/// sRGB byte of a linear value (what an sRGB render target stores).
fn srgb_byte(linear: f32) -> u8 {
    (linear_to_srgb(linear) * 255.0).round() as u8
}

/// Packed instances: per-instance texture layer and a unorm8 tint multiplied into the texel.
/// Non-white tints on non-white layers, so a dropped, swapped or misplaced color attribute
/// changes the pixels.
#[test]
fn custom_packed_instances_with_color_and_layers() {
    let Some(mut app) = headless_app(64, 64) else { return };
    let (mesh, tex) = {
        let a = app.resources.expect_mut::<RenderAssets>();
        let layers = [
            ImageData::filled(4, 4, [255, 255, 255, 255]),
            ImageData::filled(4, 4, [0, 255, 255, 255]),
        ];
        (
            a.add_mesh(MeshData::cube(1.0)),
            a.add_texture(TextureSource::from_layers(&layers).unwrap()),
        )
    };
    let mut buf = InstanceBuffer::new(BufferUsage::Stream);
    buf.push(InstancePacked::new(
        Vec3::new(-0.8, 0.0, 0.0),
        Quat::IDENTITY,
        1.0,
        Vec4::new(1.0, 0.5, 0.0, 1.0),
        0,
    ));
    buf.push(InstancePacked::new(
        Vec3::new(0.8, 0.0, 0.0),
        Quat::IDENTITY,
        1.0,
        Vec4::new(1.0, 0.25, 1.0, 1.0),
        1,
    ));
    let instances = app.resources.expect_mut::<InstanceBuffers>().insert(buf);
    app.world.spawn((InstancedMesh {
        mesh,
        material: Material::unlit(Vec4::ONE).with_texture(tex),
        instances,
    },));
    spawn_camera(&mut app, 4.0);
    for path in paths_up_to(best_path(&app)) {
        set_path(&mut app, path);
        let img = render_to_image(&mut app).expect("capture");
        // Tints are quantized to unorm8: 0.5 → 128/255, 0.25 → 64/255.
        let expect = [
            (20, [255, srgb_byte(128.0 / 255.0), 0]),
            (44, [0, srgb_byte(64.0 / 255.0), 255]),
        ];
        for (x, rgb) in expect {
            let px = img.get(x, 32);
            assert!(
                px[..3].iter().zip(rgb).all(|(a, b)| a.abs_diff(b) <= 1),
                "{path:?}: x={x}: {px:?}, expected {rgb:?} (layer color × instance tint)"
            );
        }
        assert_eq!(
            stats(&app).instance_bytes_uploaded,
            64,
            "stream buffers upload fully every frame"
        );
    }
}

/// `InstanceTransformColor`: each instance's tint (linear, × material color) at byte 64.
#[test]
fn transform_color_instances_are_tinted_per_instance() {
    let Some(mut app) = headless_app(64, 64) else { return };
    let mesh = app.resources.expect_mut::<RenderAssets>().add_mesh(MeshData::cube(1.0));
    let buf = InstanceBuffer::from_vec(
        vec![
            InstanceTransformColor::new(
                Mat4::from_translation(Vec3::new(-0.8, 0.0, 0.0)),
                Vec4::new(1.0, 0.0, 0.0, 1.0),
            ),
            InstanceTransformColor::new(
                Mat4::from_scale_rotation_translation(
                    Vec3::splat(1.0),
                    Quat::from_rotation_z(0.3),
                    Vec3::new(0.8, 0.0, 0.0),
                ),
                Vec4::new(0.0, 1.0, 0.0, 1.0),
            ),
        ],
        BufferUsage::Static,
    );
    let instances = app.resources.expect_mut::<InstanceBuffers>().insert(buf);
    app.world.spawn((InstancedMesh {
        mesh,
        material: Material::unlit(Vec4::new(1.0, 1.0, 0.5, 1.0)),
        instances,
    },));
    spawn_camera(&mut app, 4.0);
    for path in paths_up_to(best_path(&app)) {
        set_path(&mut app, path);
        let img = render_to_image(&mut app).expect("capture");
        assert_eq!(img.get(20, 32), [255, 0, 0, 255], "{path:?}: red tint × material");
        assert_eq!(img.get(44, 32), [0, 255, 0, 255], "{path:?}: green tint × material");
        assert_eq!(count_rgb(&img, [255, 255, 128]), 0, "{path:?}: no untinted pixels");
    }
}

/// Wide, thin quad along X facing +Z (asymmetric: a rotation about Z is visible).
fn wide_quad() -> MeshData {
    MeshData {
        positions: vec![
            [-1.0, -0.15, 0.0],
            [1.0, -0.15, 0.0],
            [1.0, 0.15, 0.0],
            [-1.0, 0.15, 0.0],
        ],
        normals: vec![[0.0, 0.0, 1.0]; 4],
        uvs: vec![[0.0, 1.0], [1.0, 1.0], [1.0, 0.0], [0.0, 0.0]],
        colors: vec![],
        indices: vec![0, 1, 2, 0, 2, 3],
    }
}

/// Render one instance of `wide_quad` with a rotation in the given instance format.
fn render_rotated<T: InstanceData>(app: &mut App, instance: T) -> ImageData {
    let mesh = app.resources.expect_mut::<RenderAssets>().add_mesh(wide_quad());
    let instances = app
        .resources
        .expect_mut::<InstanceBuffers>()
        .insert(InstanceBuffer::from_vec(vec![instance], BufferUsage::Static));
    let e = app.world.spawn((InstancedMesh {
        mesh,
        material: Material {
            double_sided: true,
            ..Material::unlit(Vec4::ONE)
        },
        instances,
    },));
    let img = render_to_image(app).expect("capture");
    app.world.despawn(e).unwrap();
    app.resources.expect_mut::<InstanceBuffers>().remove(instances);
    img
}

/// Quantized rotations (snorm16 in `InstancePacked`/`InstanceHalf`) and f16 positions decode to
/// the same pose as the f32 quaternion of `InstanceCompact`: a 90° turn about Z makes the wide
/// quad tall, and an oblique rotation matches the f32 image.
#[test]
fn quantized_rotations_match_the_f32_format() {
    let Some(mut app) = headless_app(64, 64) else { return };
    spawn_camera(&mut app, 4.0);
    let white = [255, 255, 255, 255];
    for path in paths_up_to(best_path(&app)) {
        set_path(&mut app, path);
        let quarter = Quat::from_rotation_z(std::f32::consts::FRAC_PI_2);
        let t = Vec3::new(0.25, -0.5, 0.0);
        let f32_img = render_rotated(&mut app, InstanceCompact::new(t, quarter, 1.0));
        // 13.9 px per unit (64 px / (2 · 4 · tan 30°)): the instance is centered at (35.5, 38.9)
        // and, turned, spans ±13.9 px vertically and ±2 px horizontally.
        let (cx, cy) = (35, 39);
        assert_eq!(f32_img.get(cx, cy), white, "{path:?}");
        assert_eq!(f32_img.get(cx, cy - 10), white, "{path:?}: tall after 90° about Z");
        assert_eq!(f32_img.get(cx, cy + 10), white, "{path:?}: tall after 90° about Z");
        assert_eq!(f32_img.get(cx + 10, cy), CLEAR, "{path:?}: not wide");
        assert_eq!(f32_img.get(cx - 10, cy), CLEAR, "{path:?}: not wide");
        for (name, img) in [
            (
                "packed",
                render_rotated(&mut app, InstancePacked::new(t, quarter, 1.0, Vec4::ONE, 0)),
            ),
            ("half", render_rotated(&mut app, InstanceHalf::new(t, quarter, 1.0))),
        ] {
            assert!(diff_fraction(&f32_img, &img, 0) < 0.002, "{path:?} {name}: 90° about Z");
        }
        let oblique = Quat::from_euler(space3d_render::glam::EulerRot::XYZ, 0.4, -0.7, 1.1);
        let f32_img = render_rotated(&mut app, InstanceCompact::new(t, oblique, 1.3));
        assert!(count_rgb(&f32_img, [255, 255, 255]) > 100);
        for (name, img) in [
            (
                "packed",
                render_rotated(&mut app, InstancePacked::new(t, oblique, 1.3, Vec4::ONE, 0)),
            ),
            ("half", render_rotated(&mut app, InstanceHalf::new(t, oblique, 1.3))),
        ] {
            assert!(
                diff_fraction(&f32_img, &img, 0) < 0.004,
                "{path:?} {name}: oblique rotation"
            );
        }
    }
}

/// A user-defined `InstanceData` struct: atlas rect at byte 16 and a custom attribute at byte 32
/// that the built-in shader must skip without shifting the other attributes.
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Sprite {
    translation: [f32; 3],
    scale: f32,
    uv_rect: [f32; 4],
    extra: [f32; 4],
}

impl InstanceData for Sprite {
    const LAYOUT: &'static InstanceLayout = &InstanceLayout {
        name: "Sprite",
        stride: 48,
        attributes: &[
            InstanceAttribute::new(InstanceSemantic::Translation, wgpu::VertexFormat::Float32x3, 0),
            InstanceAttribute::new(InstanceSemantic::UniformScale, wgpu::VertexFormat::Float32, 12),
            InstanceAttribute::new(InstanceSemantic::UvRect, wgpu::VertexFormat::Float32x4, 16),
            InstanceAttribute::new(InstanceSemantic::Custom(0), wgpu::VertexFormat::Float32x4, 32),
        ],
    };
}

#[test]
fn user_instance_data_with_uv_rects_and_custom_attributes() {
    let Some(mut app) = headless_app(128, 64) else { return };
    // 2x2 checker: red | green over blue | yellow.
    let mut atlas = ImageData::new(2, 2);
    atlas.set(0, 0, [255, 0, 0, 255]);
    atlas.set(1, 0, [0, 255, 0, 255]);
    atlas.set(0, 1, [0, 0, 255, 255]);
    atlas.set(1, 1, [255, 255, 0, 255]);
    let (mesh, tex) = {
        let a = app.resources.expect_mut::<RenderAssets>();
        let mut src = TextureSource::from_image(atlas);
        src.sampler.filter = FilterMode::Nearest;
        (a.add_mesh(MeshData::cube(1.0)), a.add_texture(src))
    };
    let quadrants = [(0.0, 0.0), (0.5, 0.0), (0.0, 0.5), (0.5, 0.5)];
    let sprites = quadrants
        .iter()
        .enumerate()
        .map(|(i, &(u, v))| Sprite {
            translation: [i as f32 * 1.5 - 2.25, 0.0, 0.0],
            scale: 1.0,
            uv_rect: [u, v, 0.5, 0.5],
            // Garbage in the custom slot: must not leak into position, scale or rect.
            extra: [1e6, -1e6, f32::NAN, 7.0],
        })
        .collect();
    let instances = app
        .resources
        .expect_mut::<InstanceBuffers>()
        .insert(InstanceBuffer::from_vec(sprites, BufferUsage::Static));
    app.world.spawn((InstancedMesh {
        mesh,
        material: Material::unlit(Vec4::ONE).with_texture(tex),
        instances,
    },));
    spawn_camera(&mut app, 6.0);
    for path in paths_up_to(best_path(&app)) {
        set_path(&mut app, path);
        let img = render_to_image(&mut app).expect("capture");
        // x = 64 + (i * 1.5 - 2.25) * 32 / (5.5 * tan 30°)
        let xs = [41, 56, 72, 87];
        let expected = [[255, 0, 0, 255], [0, 255, 0, 255], [0, 0, 255, 255], [255, 255, 0, 255]];
        for (x, want) in xs.into_iter().zip(expected) {
            assert_eq!(img.get(x, 32), want, "{path:?}: sprite at x={x}");
        }
    }
}

#[test]
fn replacing_an_instance_buffer_in_a_reused_slot_uses_the_new_data() {
    let Some(mut app) = headless_app(32, 32) else { return };
    let mesh = app.resources.expect_mut::<RenderAssets>().add_mesh(MeshData::cube(1.0));
    let far = InstanceBuffer::from_vec(
        vec![InstanceCompact::new(Vec3::X * 100.0, Quat::IDENTITY, 1.0)],
        BufferUsage::Static,
    );
    let h1 = app.resources.expect_mut::<InstanceBuffers>().insert(far);
    let e = app.world.spawn((InstancedMesh {
        mesh,
        material: Material::unlit(Vec4::ONE),
        instances: h1,
    },));
    spawn_camera(&mut app, 3.0);
    let img = render_to_image(&mut app).expect("capture");
    assert_eq!(img.get(16, 16), CLEAR);

    let bufs = app.resources.expect_mut::<InstanceBuffers>();
    assert!(bufs.remove(h1));
    let near = InstanceBuffer::from_vec(
        vec![InstanceCompact::new(Vec3::ZERO, Quat::IDENTITY, 1.0)],
        BufferUsage::Static,
    );
    let h2 = bufs.insert(near);
    assert_eq!(h1.index(), h2.index(), "slot reused");
    app.world.get::<&mut InstancedMesh>(e).unwrap().instances = h2;
    let img = render_to_image(&mut app).expect("capture");
    assert_eq!(img.get(16, 16), [255, 255, 255, 255]);
}
