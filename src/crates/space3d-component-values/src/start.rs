//! [`starting_value`].

use crate::accept;
use space3d_core::hecs::{Component, World};
use space3d_core::{Name, Transform};
use space3d_level::{MeshSource, Tags, TextureSource, names};
use space3d_render::{
    Camera3d, CameraFrame, DirectionalLight, DirectionalShadow, Material, PointLight, PostProcess, Visibility,
};
use space3d_scene::{ComponentRegistry, ComponentValue, TRANSFORM, save_entities, serde_json::json};

/// What component `name` holds when it is new on an entity. `None` when there is no telling: a
/// component of the game's own that has no value for every field when none is given, or none at all
/// by that name.
pub fn starting_value(registry: &ComponentRegistry, name: &str) -> Option<ComponentValue> {
    if !registry.is_serializable(name) {
        return None;
    }
    let known = match name {
        "Name" => written(registry, name, Name("Entity".into())),
        TRANSFORM => written(registry, name, Transform::IDENTITY),
        names::MATERIAL => written(registry, name, Material::default()),
        names::DIRECTIONAL_LIGHT => written(registry, name, DirectionalLight::default()),
        names::POINT_LIGHT => written(registry, name, PointLight::default()),
        names::CAMERA => written(registry, name, Camera3d::default()),
        names::VISIBILITY => written(registry, name, Visibility::Visible),
        names::MESH_SOURCE => written(registry, name, MeshSource::Cube { size: 1.0 }),
        names::TEXTURE_SOURCE => written(registry, name, TextureSource { path: String::new() }),
        names::CAMERA_FRAME => written(registry, name, CameraFrame::default()),
        names::POST_PROCESS => written(registry, name, PostProcess::default()),
        names::DIRECTIONAL_SHADOW => written(registry, name, DirectionalShadow::default()),
        names::TAGS => written(registry, name, Tags::default()),
        _ => None,
    };
    known.or_else(|| {
        // The game's own: nothing in it, or something for whatever is left out.
        let blank = [json!(null), json!({}), json!([]), json!(""), json!(0), json!(false)];
        blank.iter().find_map(|value| accept(registry, name, value).ok())
    })
}

/// `component` as the registry writes it under `name`; `None` when that name is another component.
fn written<T: Component>(registry: &ComponentRegistry, name: &str, component: T) -> Option<ComponentValue> {
    let mut world = World::new();
    let e = world.spawn((component,));
    let saved = save_entities(&world, registry, &[e]).ok()?;
    saved.entities.into_iter().next()?.components.remove(name)
}
