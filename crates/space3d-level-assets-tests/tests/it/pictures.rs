//! Pictures on the materials of entities.

use crate::files::{picture as encoded, png};
use crate::game::{Folder, game, material, picture, settle};
use image::ImageFormat;
use space3d_core::Transform;
use space3d_level::{MeshSource, TextureSource, resolve_mesh_sources};
use space3d_render::{Material, Mesh3d, RenderAssets};

#[test]
fn png_jpeg_and_webp_show_on_the_material() {
    let folder = Folder::default()
        .with("a.png", png(3))
        .with("b.jpg", encoded(4, ImageFormat::Jpeg))
        .with("c.webp", encoded(5, ImageFormat::WebP));
    let mut app = game(folder);
    let own = Material::srgb(0.2, 0.4, 0.6);
    let cube = MeshSource::Cube { size: 1.0 };
    let a = app
        .world
        .spawn((Transform::IDENTITY, cube, own.clone(), picture("assets/a.png")));
    let b = app.world.spawn((Transform::IDENTITY, picture("assets/b.jpg")));
    let c = app.world.spawn((Transform::IDENTITY, picture("c.webp")));
    resolve_mesh_sources(&mut app.world, app.resources.get_mut::<RenderAssets>());
    app.step_ticks(1);
    assert!(app.world.satisfies::<&Mesh3d>(a), "a built-in shape does not wait");
    settle(&mut app);
    let assets = app.resources.expect::<RenderAssets>();
    let size = |e| assets.texture_size(material(&app, e).base_color_texture.unwrap());
    assert_eq!([size(a), size(b), size(c)], [Some((3, 1)), Some((4, 1)), Some((5, 1))]);
    assert_eq!(material(&app, a).base_color, own.base_color, "the rest stays");
}

#[test]
fn a_changed_or_removed_picture_goes() {
    let folder = Folder::default().with("a.png", png(3)).with("b.png", png(4));
    let mut app = game(folder.clone());
    let e = app
        .world
        .spawn((Transform::IDENTITY, Material::default(), picture("assets/a.png")));
    let other = app.world.spawn((Transform::IDENTITY, picture("assets/a.png")));
    settle(&mut app);
    let first = material(&app, e).base_color_texture;
    assert!(first.is_some());
    assert_eq!(material(&app, other).base_color_texture, first, "loaded once");

    app.world.get::<&mut TextureSource>(e).unwrap().path = "assets/b.png".into();
    app.step_ticks(1);
    settle(&mut app);
    let second = material(&app, e).base_color_texture;
    assert!(second.is_some() && second != first);

    // An editor writes a `Material` as the file has it: without the picture.
    let _ = app.world.insert_one(e, Material::srgb(1.0, 0.0, 0.0));
    app.step_ticks(1);
    assert_eq!(material(&app, e).base_color_texture, second);

    let _ = app.world.remove_one::<TextureSource>(e);
    app.step_ticks(1);
    assert_eq!(material(&app, e).base_color_texture, None);
    assert_eq!(folder.reads(), ["a.png", "b.png"]);
}

#[test]
fn a_texture_of_the_games_own_stays() {
    let mut app = game(Folder::default().with("a.png", png(3)));
    let own = app
        .resources
        .expect_mut::<RenderAssets>()
        .add_image(space3d_core::ImageData::new(1, 1));
    let look = Material {
        base_color_texture: Some(own),
        ..Material::default()
    };
    let e = app.world.spawn((Transform::IDENTITY, look, picture("assets/a.png")));
    settle(&mut app);
    assert_eq!(material(&app, e).base_color_texture, Some(own));
}
