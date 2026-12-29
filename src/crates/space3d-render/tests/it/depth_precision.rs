//! Surfaces close behind each other keep their order far from the origin while the camera moves.
//!
//! The forward shader used to multiply world positions by `view_proj`. Two kilometres from the
//! origin the `f32` sums of that product are off by a tenth of a millimetre or two, clip z and
//! clip w each by itself and differently for every camera position. With a near plane of 0.1
//! that is worth centimetres of depth a few metres away: a poster flickered through the wall
//! behind it whenever the camera moved. Vertices are now placed relative to the camera
//! (`s3d_clip_from_eye`), where all numbers are small.
//!
//! # Method
//!
//! A camera 2.1 km from the origin looks at a green plane through a red one 2 mm in front of it,
//! both tilted and larger than the view, and moves by a few centimetres (and turns a little)
//! before each of 200 frames. A pixel that is not red is a pixel in which the wrong plane won.
//! The planes are drawn in every way a vertex can get its place: with a transform, as instances,
//! with world positions in the mesh, and by a vertex hook that moves them itself.
//!
//! A second pair stands far from the camera, 5 mm apart at 300 units. With the near plane at depth 0
//! nothing closer than 5 cm could be told apart there: windows, signs and mouldings of a street
//! flickered through the walls they hang on.

use crate::common;
use common::*;
use space3d_core::prelude::*;
use space3d_render::*;

const FRAMES: usize = 200;
/// World units between the two planes.
const GAP: f32 = 0.002;
/// Where the planes are: no round numbers, and none of them small.
const PLACE: Vec3 = Vec3::new(1731.37, 41.83, -1203.71);
const WIDTH: u32 = 96;
const HEIGHT: u32 = 64;
const RED: [u8; 3] = [255, 0, 0];
const GREEN: [u8; 3] = [0, 255, 0];

/// Places its vertices itself, as a hook does that moves them.
const PLACED_BY_HOOK: &str = r"
fn vertex_hook(v: VertexInput, inst: InstanceInput, out: VsOut) -> VsOut {
    var o = out;
    o.clip = s3d_clip(o.world_pos);
    return o;
}
";

/// How the vertices of a plane get their place.
#[derive(Clone, Copy, Debug)]
enum Placed {
    Transform,
    Instance,
    /// The mesh holds world positions.
    Mesh,
    Hook,
}

/// The planes face the camera at an angle: their depth is another one in every pixel.
fn tilt() -> Quat {
    Quat::from_rotation_y(0.4) * Quat::from_rotation_x(std::f32::consts::FRAC_PI_2 - 0.3)
}

fn placed_at(translation: Vec3, rotation: Quat) -> Transform {
    Transform {
        translation,
        rotation,
        ..Transform::default()
    }
}

fn spawn_plane(app: &mut App, placed: Placed, at: Vec3, color: [u8; 3]) {
    let mut material = Material::unlit(Vec3::from(color.map(f32::from)).extend(255.0) / 255.0);
    let assets = app.resources.expect_mut::<RenderAssets>();
    let mut data = MeshData::plane(30.0);
    let transform = placed_at(at, tilt());
    if let Placed::Mesh = placed {
        for p in &mut data.positions {
            *p = (at + tilt() * Vec3::from(*p)).into();
        }
        let mesh = assets.add_mesh(data);
        app.world.spawn((Transform::default(), Mesh3d(mesh), material));
        return;
    }
    let mesh = assets.add_mesh(data);
    if let Placed::Hook = placed {
        material = material.with_shader(assets.add_shader(CustomShader::new("placed by hook", PLACED_BY_HOOK)));
    }
    if let Placed::Instance = placed {
        let instance = InstanceTransform::from_trs(at, tilt(), Vec3::ONE);
        let buffer = InstanceBuffer::from_vec(vec![instance], BufferUsage::Static);
        let instances = app.resources.expect_mut::<InstanceBuffers>().insert(buffer);
        app.world.spawn((InstancedMesh {
            mesh,
            material,
            instances,
        },));
    } else {
        app.world.spawn((transform, Mesh3d(mesh), material));
    }
}

/// The camera in frame `i`, `away` further from the planes: it goes sideways and closer, and turns.
fn camera(i: usize, away: f32) -> Transform {
    let t = i as f32;
    let way = Vec3::new(-1.3 + 0.0131 * t, 0.4 + 0.0017 * t, 7.0 - 0.0113 * t);
    let turn = Quat::from_rotation_y(-0.08 + 0.0007 * t) * Quat::from_rotation_x(-0.03);
    placed_at(PLACE + way + turn * Vec3::Z * away, turn)
}

/// Frames of `FRAMES` with a pixel that is not red, and how many such pixels there are in all, for
/// two planes that are `gap` apart and `away` further than the usual 7 units; `None` without a GPU.
fn wrong(front: Placed, back: Placed, projection: Projection, gap: f32, away: f32) -> Option<(usize, usize)> {
    let mut app = headless_app(WIDTH, HEIGHT)?;
    let eye = app.world.spawn((
        camera(0, away),
        Camera3d {
            projection,
            ..Camera3d::default()
        },
    ));
    let pixels = (WIDTH * HEIGHT) as usize;
    spawn_plane(&mut app, back, PLACE - tilt() * Vec3::Y * gap, GREEN);
    let alone = render_to_image(&mut app)?;
    assert_eq!(count_rgb(&alone, GREEN), pixels, "the back plane fills the view");
    spawn_plane(&mut app, front, PLACE, RED);
    let (mut frames, mut sum) = (0, 0);
    for i in 0..FRAMES {
        *app.world.get::<&mut Transform>(eye).unwrap() = camera(i, away);
        let image = render_to_image(&mut app)?;
        let bad = pixels - count_rgb(&image, RED);
        frames += usize::from(bad > 0);
        sum += bad;
    }
    Some((frames, sum))
}

const PERSPECTIVE: Projection = Projection::Perspective {
    fov_y: 0.7,
    near: 0.1,
    far: 1000.0,
};

#[test]
fn planes_two_millimetres_apart_keep_their_order_far_from_the_origin() {
    for (front, back) in [
        (Placed::Transform, Placed::Transform),
        (Placed::Transform, Placed::Mesh),
        (Placed::Mesh, Placed::Transform),
        (Placed::Instance, Placed::Hook),
        (Placed::Hook, Placed::Instance),
    ] {
        let Some((frames, pixels)) = wrong(front, back, PERSPECTIVE, GAP, 0.0) else {
            return;
        };
        assert_eq!(
            (frames, pixels),
            (0, 0),
            "{front:?} in front of {back:?}: frames of {FRAMES} with wrong pixels, wrong pixels in all"
        );
    }
}

#[test]
fn orthographic_planes_keep_their_order_far_from_the_origin() {
    let projection = Projection::Orthographic {
        height: 4.0,
        near: 0.1,
        far: 1000.0,
    };
    let Some(found) = wrong(Placed::Transform, Placed::Hook, projection, GAP, 0.0) else {
        return;
    };
    assert_eq!(found, (0, 0), "frames with wrong pixels, wrong pixels in all");
}

#[test]
fn planes_five_millimetres_apart_keep_their_order_three_hundred_units_away() {
    // The planes fill the view from there as well.
    let projection = Projection::Perspective {
        fov_y: 0.03,
        near: 0.1,
        far: 1000.0,
    };
    let Some(found) = wrong(Placed::Transform, Placed::Instance, projection, 0.005, 293.0) else {
        return;
    };
    assert_eq!(found, (0, 0), "frames with wrong pixels, wrong pixels in all");
}
