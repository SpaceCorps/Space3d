//! Entities with a [`TextureSource`]: the picture on their `Material`.

use crate::files::{File, Files};
use crate::load::PictureFile;
use space3d_core::ImageData;
use space3d_core::hecs::{Entity, World};
use space3d_level::TextureSource;
use space3d_render::{Material, RenderAssets, TextureHandle};

type Pictures = Files<TextureHandle, PictureFile>;

/// On an entity whose [`TextureSource`] is taken care of.
struct Picture {
    /// The path, as the component has it.
    path: String,
    /// The file, in [`Files`].
    file: String,
}

/// Note the files of new and changed components, and take off the pictures of before.
pub(crate) fn name(world: &mut World, pictures: &mut Pictures) {
    let changed: Vec<Entity> = world
        .query::<(Entity, &Picture, Option<&TextureSource>)>()
        .iter()
        .filter(|(_, picture, source)| source.map(|source| &source.path) != Some(&picture.path))
        .map(|(e, ..)| e)
        .collect();
    for e in changed {
        if let Ok(picture) = world.remove_one::<Picture>(e)
            && let Some(&texture) = pictures.ready(&picture.file)
            && let Ok(mut material) = world.get::<&mut Material>(e)
            && material.base_color_texture == Some(texture)
        {
            material.base_color_texture = None;
        }
    }
    let new: Vec<(Entity, String)> = world
        .query::<(Entity, &TextureSource)>()
        .without::<&Picture>()
        .iter()
        .map(|(e, source)| (e, source.path.clone()))
        .collect();
    for (e, path) in new {
        let file = pictures.name(&path);
        let _ = world.insert_one(e, Picture { path, file });
    }
}

/// Hand a loaded picture to the renderer. A newer version of a file takes the place of the older
/// one everywhere.
pub(crate) fn upload(file: &mut File<TextureHandle, PictureFile>, image: ImageData, assets: &mut RenderAssets) {
    let image = space3d_render::TextureSource::from_image(image);
    match file.ready {
        Some(texture) => {
            assets.update_texture(texture, image);
        }
        None => file.ready = Some(assets.add_texture(image)),
    }
}

/// Put the pictures that are there on their entities. A texture that code chose itself stays.
pub(crate) fn show(world: &mut World, pictures: &Pictures) {
    let mut bare: Vec<(Entity, TextureHandle)> = Vec::new();
    for (e, picture, material) in world.query_mut::<(Entity, &Picture, Option<&mut Material>)>() {
        let Some(&texture) = pictures.ready(&picture.file) else {
            continue;
        };
        match material {
            Some(material) => {
                let of_a_level = |now| pictures.all_ready().any(|&texture| texture == now);
                if material.base_color_texture != Some(texture) && material.base_color_texture.is_none_or(of_a_level) {
                    material.base_color_texture = Some(texture);
                }
            }
            None => bare.push((e, texture)),
        }
    }
    for (e, texture) in bare {
        let material = Material {
            base_color_texture: Some(texture),
            ..Material::default()
        };
        let _ = world.insert_one(e, material);
    }
}
