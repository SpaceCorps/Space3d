//! The outline as a GPU draws it (skipped without one).

use space3d_core::glam::{Mat4, Vec3, Vec4};
use space3d_core::{App, ImageData, MeshData, Transform};
use space3d_render::{
    Camera3d, Material, Mesh3d, MeshHandle, Projection, RenderAssets, RenderPlugin, Renderer, render_to_image,
};
use space3d_selection_outline::{Look, Mark, Outline, Outlined};

const SIZE: u32 = 128;
const EYE: Vec3 = Vec3::new(0.0, 0.0, 10.0);
const HEIGHT: f32 = 8.0;

struct Scene {
    app: App,
    outline: Outline,
    cube: MeshHandle,
}

/// A camera that sees 8 units, so 16 pixels are one.
fn scene() -> Option<Scene> {
    let mut app = App::new();
    app.add_plugin(RenderPlugin::default());
    match pollster::block_on(Renderer::new_headless(SIZE, SIZE)) {
        Ok(renderer) => app.insert_resource(renderer),
        Err(err) => {
            eprintln!("skipping GPU test: no adapter available ({err})");
            return None;
        }
    };
    let camera = Camera3d {
        projection: lens(),
        ..Camera3d::default().with_clear_color(Vec4::new(0.0, 0.0, 0.0, 1.0))
    };
    app.world.spawn((camera, Transform::from_xyz(EYE.x, EYE.y, EYE.z)));
    let outline = Outline::add_to(&mut app);
    outline.set_look(Look {
        width: 2.0,
        selected: [1.0, 0.0, 0.0, 1.0],
        child: [0.0, 1.0, 0.0, 1.0],
        hovered: [0.0, 0.0, 1.0, 1.0],
    });
    let cube = app.resources.expect_mut::<RenderAssets>().add_mesh(MeshData::cube(2.0));
    Some(Scene { app, outline, cube })
}

fn lens() -> Projection {
    Projection::Orthographic {
        height: HEIGHT,
        near: 0.1,
        far: 100.0,
    }
}

impl Scene {
    fn at(&self, place: Vec3, mark: Mark) -> Outlined {
        let view = Mat4::from_translation(EYE).inverse();
        Outlined {
            mesh: self.cube,
            to_clip: lens().matrix(1.0) * view * Mat4::from_translation(place),
            mark,
        }
    }

    fn picture(&mut self, outlined: &[Outlined]) -> ImageData {
        // (What is not on the GPU yet is not outlined.)
        render_to_image(&mut self.app).expect("a picture");
        let assets = self.app.resources.expect::<RenderAssets>();
        self.outline.show(assets, outlined.iter().copied());
        let image = render_to_image(&mut self.app).expect("a picture");
        assert_eq!(self.app.resources.expect::<Renderer>().gpu_error_count(), 0);
        image
    }
}

fn count(image: &ImageData, is: impl Fn([u8; 4]) -> bool) -> usize {
    let all = (0..image.width * image.height).map(|i| image.get(i % image.width, i / image.width));
    all.filter(|&color| is(color)).count()
}

#[test]
fn a_line_goes_around_a_mesh_and_not_over_it() {
    let Some(mut scene) = scene() else { return };
    let white = Material::unlit(Vec4::ONE);
    scene.app.world.spawn((Transform::IDENTITY, Mesh3d(scene.cube), white));
    let image = scene.picture(&[scene.at(Vec3::ZERO, Mark::Selected)]);
    // The cube is 32 pixels wide, from 48 to 80.
    assert_eq!(image.get(64, 64), [255, 255, 255, 255], "the cube is as it was");
    assert_eq!(image.get(49, 64), [255, 255, 255, 255], "up to its edge");
    for (x, y) in [(47, 64), (46, 64), (80, 64), (64, 47), (64, 81)] {
        assert_eq!(image.get(x, y), [255, 0, 0, 255], "{x} {y}");
    }
    assert_eq!(image.get(43, 64), [0, 0, 0, 255], "two pixels wide");
    let red = count(&image, |[r, g, ..]| r > 200 && g < 60);
    assert!((230..300).contains(&red), "{red}");
}

#[test]
fn each_reason_has_its_colour_and_nothing_is_left_behind() {
    let Some(mut scene) = scene() else { return };
    let marks = [
        scene.at(Vec3::new(-2.5, 2.0, 0.0), Mark::Selected),
        scene.at(Vec3::new(2.5, 2.0, 0.0), Mark::Child),
        scene.at(Vec3::new(0.0, -2.0, 0.0), Mark::Hovered),
    ];
    let image = scene.picture(&marks);
    for channel in 0..3 {
        let lit = count(&image, |color| {
            color[channel] > 200 && color.iter().take(3).filter(|&&v| v > 60).count() == 1
        });
        assert!((230..300).contains(&lit), "{channel}: {lit}");
    }
    let image = scene.picture(&[]);
    assert!(scene.outline.is_empty());
    assert_eq!(count(&image, |[r, g, b, _]| r > 0 || g > 0 || b > 0), 0);
}

#[test]
fn the_selected_one_is_on_top_and_what_is_nowhere_is_left_out() {
    let Some(mut scene) = scene() else { return };
    let both = [
        scene.at(Vec3::ZERO, Mark::Hovered),
        scene.at(Vec3::ZERO, Mark::Selected),
        Outlined {
            to_clip: Mat4::NAN,
            ..scene.at(Vec3::ZERO, Mark::Selected)
        },
        Outlined {
            mesh: MeshHandle::NONE,
            ..scene.at(Vec3::ZERO, Mark::Selected)
        },
    ];
    let image = scene.picture(&both);
    assert_eq!(scene.outline.len(), 2);
    assert_eq!(count(&image, |[_, _, b, _]| b > 40), 0);
    assert!(count(&image, |[r, ..]| r > 200) > 200);
}
