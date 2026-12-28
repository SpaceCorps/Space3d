//! What a camera sees. Without a GPU this test skips itself, as the engine's other pictures do.

use crate::files::{GREEN, obj, png};
use crate::game::{Folder, Gate, file, picture};
use space3d_assets::AssetServer;
use space3d_core::ImageData;
use space3d_core::Transform;
use space3d_core::glam::Vec3;
use space3d_level_assets::{LevelAssets, LevelAssetsPlugin};
use space3d_render::{AmbientLight, Camera3d, Material};
use space3d_test::TestApp;

/// The pixel in the middle, and one beside the model.
fn colors(picture: &ImageData) -> ([u8; 3], [u8; 3]) {
    let at = |x: u32, y: u32| {
        let at = ((y * picture.width + x) * 4) as usize;
        [picture.pixels[at], picture.pixels[at + 1], picture.pixels[at + 2]]
    };
    (at(picture.width / 2, picture.height / 2), at(4, 4))
}

fn is_mostly(color: [u8; 3], channel: usize) -> bool {
    (0..3).all(|other| other == channel || color[channel] > color[other].saturating_mul(2).max(40))
}

#[test]
fn a_camera_sees_nothing_and_then_the_model() {
    let mut app = TestApp::headless(64, 64);
    if !app.has_renderer() {
        eprintln!("skipped: no GPU");
        return;
    }
    let gate = Gate::default();
    let folder = Folder::default()
        .with("house.obj", obj(Some("house.mtl")))
        .with("house.mtl", GREEN)
        .with("wood.png", png(2))
        .held(gate.clone());
    app.app_mut().insert_resource(AssetServer::new(folder));
    app.app_mut().add_plugin(LevelAssetsPlugin::default());
    app.app_mut().insert_resource(AmbientLight {
        color: Vec3::ONE,
        intensity: 1.0,
    });
    // The model is 2 × 3 with a corner at the origin.
    let eye = Transform::from_xyz(1.0, 1.5, 6.0).looking_at(Vec3::new(1.0, 1.5, 0.0), Vec3::Y);
    app.app_mut().world.spawn((eye, Camera3d::default()));
    app.step();
    let empty = app.screenshot().unwrap();

    let e = app
        .app_mut()
        .world
        .spawn((Transform::IDENTITY, file("assets/house.obj")));
    app.step();
    assert!(app.screenshot().unwrap() == empty, "nothing until it is there");
    gate.open();
    let settle = |app: &mut TestApp| {
        while app.resource::<LevelAssets>().is_loading() {
            std::thread::sleep(std::time::Duration::from_millis(5));
            app.step();
        }
        colors(&app.screenshot().unwrap())
    };
    let background = colors(&empty).1;
    let (middle, beside) = settle(&mut app);
    assert!(is_mostly(middle, 1), "green, as its file says: {middle:?}");
    assert_eq!(beside, background);

    let red = Material::srgb(0.9, 0.02, 0.02);
    let _ = app.app_mut().world.insert_one(e, red);
    app.step();
    let (middle, beside) = settle(&mut app);
    assert!(is_mostly(middle, 0), "in the material of its entity: {middle:?}");
    assert_eq!(beside, background, "the mesh with its bounds draws nothing");

    // The picture is orange: more red than green, more green than blue.
    let _ = app
        .app_mut()
        .world
        .insert(e, (Material::default(), picture("assets/wood.png")));
    app.step();
    let ([r, g, b], _) = settle(&mut app);
    assert!(r > g && g > b, "with the picture: {:?}", [r, g, b]);
}
