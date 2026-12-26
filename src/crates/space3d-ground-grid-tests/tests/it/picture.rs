//! What it looks like, drawn by a GPU (skipped without one).

use space3d_core::glam::{Vec3, Vec4};
use space3d_core::hecs::Entity;
use space3d_core::{App, ImageData, MeshData, Transform};
use space3d_ground_grid::GroundGrid;
use space3d_render::{Camera3d, Material, Mesh3d, Projection, RenderAssets, RenderPlugin, Renderer, render_to_image};

const SIZE: u32 = 256;

struct Scene {
    app: App,
    grid: GroundGrid,
    camera: Entity,
}

impl Scene {
    fn new() -> Option<Self> {
        let mut app = App::new();
        app.add_plugin(RenderPlugin::default());
        match pollster::block_on(Renderer::new_headless(SIZE, SIZE)) {
            Ok(renderer) => app.insert_resource(renderer),
            Err(err) => {
                eprintln!("skipping GPU test: no adapter available ({err})");
                return None;
            }
        };
        let camera = Camera3d::default().with_clear_color(Vec4::new(0.0, 0.0, 0.0, 1.0));
        let camera = app.world.spawn((camera,));
        Some(Self {
            app,
            grid: GroundGrid::default(),
            camera,
        })
    }

    /// The picture from `eye`, looking at `target`, with the grid or without.
    fn picture(&mut self, eye: Vec3, target: Vec3, grid: bool) -> ImageData {
        let up = if (target - eye).normalize().y.abs() > 0.99 {
            Vec3::NEG_Z
        } else {
            Vec3::Y
        };
        let place = Transform::from_xyz(eye.x, eye.y, eye.z).looking_at(target, up);
        self.app.world.insert_one(self.camera, place).unwrap();
        let assets = self.app.resources.expect_mut::<RenderAssets>();
        let e = self.grid.show(&mut self.app.world, assets, grid.then_some(eye));
        let image = render_to_image(&mut self.app).expect("a picture");
        let renderer = self.app.resources.expect::<Renderer>();
        if let Some(shader) = e.and_then(|e| self.app.world.get::<&Material>(e).ok().and_then(|m| m.shader)) {
            assert_eq!(renderer.shader_error(shader), None);
            assert_eq!(renderer.shader_warning(shader), None, "it runs on WebGL2 too");
        }
        assert_eq!(renderer.gpu_error_count(), 0);
        image
    }
}

fn pixels(image: &ImageData) -> impl Iterator<Item = (u32, u32, [i32; 3])> {
    (0..image.width * image.height).map(|i| {
        let (x, y) = (i % image.width, i / image.width);
        let [r, g, b, _] = image.get(x, y).map(i32::from);
        (x, y, [r, g, b])
    })
}

fn is_red([r, g, b]: [i32; 3]) -> bool {
    r > 90 && r > 2 * g && r > 2 * b
}

fn is_blue([r, g, b]: [i32; 3]) -> bool {
    b > 90 && b > 2 * r && b > g + 40
}

fn is_grey([r, g, b]: [i32; 3]) -> bool {
    r > 20 && (r - g).abs() < 16 && (g - b).abs() < 16
}

#[test]
fn from_above_the_axes_cross_in_the_middle_of_a_grid() {
    let Some(mut scene) = Scene::new() else { return };
    let image = scene.picture(Vec3::new(0.0, 10.0, 0.0), Vec3::ZERO, true);
    let middle = SIZE as i32 / 2;
    let (mut red, mut blue, mut grey) = (0, 0, 0);
    for (x, y, color) in pixels(&image) {
        if is_red(color) {
            red += 1;
            assert!((y as i32 - middle).abs() <= 2, "x goes from left to right: {x} {y}");
        } else if is_blue(color) {
            blue += 1;
            assert!(
                (x as i32 - middle).abs() <= 2,
                "z goes from the top to the bottom: {x} {y}"
            );
        } else if is_grey(color) {
            grey += 1;
        }
    }
    let side = SIZE as i32;
    assert!(red > side * 9 / 10 && blue > side * 9 / 10, "{red} {blue}");
    // About 11 lines each way are in view, a pixel or two wide.
    assert!(
        (side * 11..side * 60).contains(&grey),
        "lines, and not a carpet: {grey}"
    );
    let without = scene.picture(Vec3::new(0.0, 10.0, 0.0), Vec3::ZERO, false);
    assert!(pixels(&without).all(|(_, _, color)| color == [0, 0, 0]));
}

#[test]
fn it_fades_before_the_horizon() {
    let Some(mut scene) = Scene::new() else { return };
    // Looking along the ground, with the horizon in the middle of the picture.
    let eye = Vec3::new(0.5, 2.0, 0.5);
    let image = scene.picture(eye, eye - Vec3::Z, true);
    let bright = |from: u32, to: u32| {
        let part = pixels(&image).filter(|&(_, y, _)| (from..to).contains(&y));
        part.map(|(_, _, [r, g, b])| r.max(g).max(b)).max().unwrap()
    };
    assert_eq!(bright(0, SIZE / 2), 0, "nothing in the sky");
    assert!(
        bright(SIZE / 2, SIZE / 2 + 2) < 60,
        "{}",
        bright(SIZE / 2, SIZE / 2 + 2)
    );
    assert!(bright(SIZE * 3 / 4, SIZE) > 90);
}

#[test]
fn a_floor_at_the_same_height_does_not_hide_it_and_things_on_it_do() {
    let Some(mut scene) = Scene::new() else { return };
    let mesh = scene
        .app
        .resources
        .expect_mut::<RenderAssets>()
        .add_mesh(MeshData::cube(1.0));
    let paint = |r: f32, g: f32, b: f32| Material::unlit(Vec4::new(r, g, b, 1.0));
    // Its top is exactly the ground.
    let floor = Transform::from_xyz(0.0, -0.5, 0.0).with_scale(Vec3::new(40.0, 1.0, 40.0));
    let floor = scene.app.world.spawn((floor, Mesh3d(mesh), paint(0.01, 0.01, 0.01)));
    let views = [
        Vec3::new(3.0, 4.0, 9.0),
        Vec3::new(9.0, 1.0, 14.0),
        Vec3::new(1.0, 60.0, 5.0),
    ];
    let axes = |image: &ImageData| pixels(image).filter(|&(_, _, c)| is_red(c) || is_blue(c)).count();
    for eye in views {
        let on_floor = axes(&scene.picture(eye, Vec3::ZERO, true));
        scene
            .app
            .world
            .insert_one(floor, space3d_render::Visibility::Hidden)
            .unwrap();
        let alone = axes(&scene.picture(eye, Vec3::ZERO, true));
        scene
            .app
            .world
            .insert_one(floor, space3d_render::Visibility::Visible)
            .unwrap();
        // (What shows over the edges of the floor is little.)
        assert!(on_floor * 10 > alone * 6 && alone > 100, "{eye}: {on_floor} of {alone}");
    }
    // A box around the middle of the picture, in front of where the axes cross.
    let green = Transform::from_xyz(0.0, 1.0, 0.0).with_scale(Vec3::splat(2.0));
    scene.app.world.spawn((green, Mesh3d(mesh), paint(0.0, 1.0, 0.0)));
    let image = scene.picture(Vec3::new(0.0, 3.0, 12.0), Vec3::new(0.0, 1.0, 0.0), true);
    assert_eq!(image.get(SIZE / 2, SIZE / 2), [0, 255, 0, 255]);
}

#[test]
fn a_flat_camera_sees_it_too() {
    let Some(mut scene) = Scene::new() else { return };
    scene.app.world.get::<&mut Camera3d>(scene.camera).unwrap().projection = Projection::Orthographic {
        height: 10.0,
        near: 0.1,
        far: 100.0,
    };
    let image = scene.picture(Vec3::new(0.0, 20.0, 0.0), Vec3::ZERO, true);
    let grey = pixels(&image).filter(|&(_, _, color)| is_grey(color)).count();
    assert!(grey > SIZE as usize * 8, "{grey}");
}
