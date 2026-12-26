//! Editor-side component support: the level components a game loads too (`space3d-level`,
//! re-exported here), [`EditorInternal`] and generic JSON access to registered components.

use space3d_core::hecs::{Entity, World};
use space3d_core::{Name, Parent, Transform};
pub use space3d_level::{MeshSource, TextureSource, names};
use space3d_level::{PrefabInstance, RuntimeOnly, Tags, register_level_components};
use space3d_render::{
    Camera3d, CameraFrame, DirectionalLight, DirectionalShadow, EnvironmentLight, Material, Mesh3d, PointLight,
    PostProcess, Skybox, Visibility,
};
use space3d_scene::{ComponentRegistry, ComponentValue, Scene, SceneEntity, StableId, save_entities};
use std::collections::{HashMap, HashSet};

/// Marker for entities owned by the editor itself (model preview camera, ...): hidden from
/// the hierarchy and never saved.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct EditorInternal;

/// Register the level components (render components, [`MeshSource`], [`TextureSource`],
/// prefab tags, [`Tags`]) in a scene registry so the editor can save, load, snapshot and
/// JSON-edit them. Types that are already registered are left alone.
pub fn register_editor_components(r: &mut ComponentRegistry) {
    register_level_components(r);
}

/// The entity's [`StableId`], inserting a fresh one if it has none.
pub fn ensure_stable_id(world: &mut World, e: Entity) -> Option<StableId> {
    if let Ok(id) = world.get::<&StableId>(e) {
        return Some(*id);
    }
    let id = StableId::new();
    world.insert_one(e, id).ok()?;
    Some(id)
}

/// Entity carrying `id`.
pub fn find_by_id(world: &World, id: StableId) -> Option<Entity> {
    world
        .query::<(Entity, &StableId)>()
        .iter()
        .find(|(_, s)| **s == id)
        .map(|(e, _)| e)
}

/// The entities carrying one of `ids`, by id (in one go: [`find_by_id`] looks through the world for
/// each).
pub(crate) fn find_all_by_id(world: &World, ids: impl IntoIterator<Item = StableId>) -> HashMap<StableId, Entity> {
    let wanted: HashSet<StableId> = ids.into_iter().collect();
    let mut found = HashMap::with_capacity(wanted.len());
    if wanted.is_empty() {
        return found;
    }
    for (e, id) in world.query::<(Entity, &StableId)>().iter() {
        if wanted.contains(id) {
            found.entry(*id).or_insert(e);
        }
    }
    found
}

/// Serializable registered components of `e` as JSON values (name → value).
///
/// Makes sure `e` and its parent have stable ids first so references can be expressed.
pub fn component_values(
    world: &mut World,
    registry: &ComponentRegistry,
    e: Entity,
) -> Option<std::collections::BTreeMap<String, ComponentValue>> {
    ensure_stable_id(world, e)?;
    if let Ok(p) = world.get::<&Parent>(e).map(|p| p.0)
        && world.contains(p)
    {
        ensure_stable_id(world, p);
    }
    let scene = save_entities(world, registry, &[e]).ok()?;
    scene.entities.into_iter().next().map(|se| se.components)
}

/// Deserialize `value` as the registered component `name` and insert it into `e`
/// (replacing any previous value).
///
/// Entity references are resolved against entities of `world` carrying [`StableId`]s.
pub fn set_component_value(
    world: &mut World,
    registry: &ComponentRegistry,
    e: Entity,
    name: &str,
    value: ComponentValue,
) -> Result<(), String> {
    if !world.contains(e) {
        return Err("entity no longer exists".into());
    }
    if name == space3d_scene::PARENT {
        // References must resolve in the real world; handled without a scratch world.
        let id: StableId = serde_json::from_value(value).map_err(|err| err.to_string())?;
        let parent = find_by_id(world, id).ok_or("parent not found")?;
        if parent == e {
            return Err("an entity cannot be its own parent".into());
        }
        world.insert_one(e, Parent(parent)).map_err(|err| err.to_string())?;
        return Ok(());
    }
    insert_values(world, registry, name, vec![(e, value)])
}

/// Set (`Some`) or remove (`None`) the registered component `name` of several entities. Nothing is
/// changed when one of the values cannot be read. Ids that no entity carries are passed over.
/// (`Parent` refers to other entities: that is for [`set_component_value`].)
pub(crate) fn set_component_values(
    world: &mut World,
    registry: &ComponentRegistry,
    name: &str,
    values: &[(StableId, Option<ComponentValue>)],
) -> Result<(), String> {
    let entities = find_all_by_id(world, values.iter().map(|(id, _)| *id));
    let found = |id: &StableId| entities.get(id).copied();
    let set = values
        .iter()
        .filter_map(|(id, value)| Some((found(id)?, value.clone()?)));
    insert_values(world, registry, name, set.collect())?;
    for e in values
        .iter()
        .filter(|(_, value)| value.is_none())
        .filter_map(|(id, _)| found(id))
    {
        registry.remove(world, e, name);
    }
    Ok(())
}

/// Read all of `values` as component `name`, then insert them.
fn insert_values(
    world: &mut World,
    registry: &ComponentRegistry,
    name: &str,
    values: Vec<(Entity, ComponentValue)>,
) -> Result<(), String> {
    let (entities, values): (Vec<Entity>, Vec<ComponentValue>) = values.into_iter().unzip();
    let scene = Scene {
        entities: values
            .into_iter()
            .map(|value| {
                let mut entity = SceneEntity::new(StableId::new());
                entity.components.insert(name.to_owned(), value);
                entity
            })
            .collect(),
    };
    let mut scratch = World::new();
    let read = scene
        .spawn_into(&mut scratch, registry)
        .map_err(|err| err.to_string())?;
    for (e, from) in entities.into_iter().zip(read) {
        let _ = scratch.remove_one::<StableId>(from);
        if let Ok(new) = scratch.query_one_mut::<&mut Material>(from)
            && let Ok(old) = world.get::<&Material>(e)
        {
            keep_handles(new, &old);
        }
        let taken = scratch.take(from).map_err(|err| err.to_string())?;
        world.insert(e, taken).map_err(|err| err.to_string())?;
    }
    Ok(())
}

/// What scenes do not hold of a material (its textures and its shader are of this session) stays as
/// it is when the rest is set by value.
fn keep_handles(new: &mut Material, old: &Material) {
    *new = Material {
        base_color: new.base_color,
        metallic: new.metallic,
        roughness: new.roughness,
        emissive: new.emissive,
        unlit: new.unlit,
        double_sided: new.double_sided,
        alpha_blend: new.alpha_blend,
        blend: new.blend,
        alpha_cutoff: new.alpha_cutoff,
        normal_scale: new.normal_scale,
        occlusion_strength: new.occlusion_strength,
        shadows: new.shadows,
        render_order: new.render_order,
        ..old.clone()
    };
}

/// Remove a component by registration name — supported for the core and render types the
/// editor knows (`Name`, `Transform`, `Parent`, `Material`, lights, `Camera3d`,
/// `Visibility`, `MeshSource`, `TextureSource`, `PrefabInstance`, `Tags`, `RuntimeOnly`, `Mesh3d`, and the
/// graphics components `CameraFrame`, `PostProcess`, `DirectionalShadow`, `Skybox`, `EnvironmentLight`).
pub fn remove_component(world: &mut World, e: Entity, name: &str) -> bool {
    fn rm<T: space3d_core::hecs::Component>(w: &mut World, e: Entity) -> bool {
        w.remove_one::<T>(e).is_ok()
    }
    match name {
        "Name" => rm::<Name>(world, e),
        space3d_scene::TRANSFORM => rm::<Transform>(world, e),
        space3d_scene::PARENT => rm::<Parent>(world, e),
        names::MATERIAL => rm::<Material>(world, e),
        names::DIRECTIONAL_LIGHT => rm::<DirectionalLight>(world, e),
        names::POINT_LIGHT => rm::<PointLight>(world, e),
        names::CAMERA => rm::<Camera3d>(world, e),
        names::VISIBILITY => rm::<Visibility>(world, e),
        names::MESH_SOURCE => rm::<MeshSource>(world, e),
        names::TEXTURE_SOURCE => rm::<TextureSource>(world, e),
        names::PREFAB_INSTANCE => rm::<PrefabInstance>(world, e),
        names::TAGS => rm::<Tags>(world, e),
        names::RUNTIME_ONLY => rm::<RuntimeOnly>(world, e),
        names::CAMERA_FRAME => rm::<CameraFrame>(world, e),
        names::POST_PROCESS => rm::<PostProcess>(world, e),
        names::DIRECTIONAL_SHADOW => rm::<DirectionalShadow>(world, e),
        names::SKYBOX => rm::<Skybox>(world, e),
        names::ENVIRONMENT_LIGHT => rm::<EnvironmentLight>(world, e),
        "Mesh3d" => rm::<Mesh3d>(world, e),
        _ => false,
    }
}

/// Whether [`remove_component`] can remove `name`.
pub fn can_remove(name: &str) -> bool {
    matches!(
        name,
        "Name"
            | space3d_scene::TRANSFORM
            | space3d_scene::PARENT
            | names::MATERIAL
            | names::DIRECTIONAL_LIGHT
            | names::POINT_LIGHT
            | names::CAMERA
            | names::VISIBILITY
            | names::MESH_SOURCE
            | names::TEXTURE_SOURCE
            | names::PREFAB_INSTANCE
            | names::TAGS
            | names::RUNTIME_ONLY
            | names::CAMERA_FRAME
            | names::POST_PROCESS
            | names::DIRECTIONAL_SHADOW
            | names::SKYBOX
            | names::ENVIRONMENT_LIGHT
            | "Mesh3d"
    )
}

/// [`display_name`], short enough for the label of an undo step.
pub(crate) fn short_name(world: &World, e: Entity) -> String {
    shortened(&display_name(world, e))
}

/// `text` without its end when it is long.
pub(crate) fn shortened(text: &str) -> String {
    const MOST: usize = 40;
    match text.char_indices().nth(MOST) {
        None => text.to_owned(),
        Some((end, _)) => format!("{}…", text[..end].trim_end()),
    }
}

/// What an undo step is about: the entity's [`short_name`], or how many there are.
pub(crate) fn names_of(world: &World, entities: &[Entity]) -> String {
    match entities {
        [one] => short_name(world, *one),
        many => format!("{} entities", many.len()),
    }
}

/// Display name of an entity: its [`Name`], else a description of what it is.
pub fn display_name(world: &World, e: Entity) -> String {
    if let Ok(n) = world.get::<&Name>(e) {
        return n.0.clone();
    }
    description(world, e)
}

/// What an entity is, for those without a name.
pub(crate) fn description(world: &World, e: Entity) -> String {
    let kind = if world.satisfies::<&Camera3d>(e) {
        "Camera"
    } else if world.satisfies::<&DirectionalLight>(e) {
        "Directional light"
    } else if world.satisfies::<&PointLight>(e) {
        "Point light"
    } else if world.satisfies::<&Mesh3d>(e) {
        "Mesh"
    } else {
        "Entity"
    };
    format!("{kind} #{}", e.id())
}

#[cfg(test)]
mod tests {
    use super::*;
    use space3d_core::glam::Vec4;
    use space3d_render::AutoExposure;
    use space3d_render::{BlendMode, HdrMode, ShadowFilter, ShadowFit, ShadowMode, Tonemapper};

    fn registry() -> ComponentRegistry {
        let mut r = ComponentRegistry::default();
        register_editor_components(&mut r);
        r
    }

    #[test]
    fn json_roundtrip_of_render_components() {
        let r = registry();
        let mut w = World::new();
        let e = w.spawn((
            Name("cube".into()),
            Transform::from_xyz(1.0, 2.0, 3.0),
            Material::color(Vec4::new(0.5, 0.25, 1.0, 1.0)),
            MeshSource::Cube { size: 2.0 },
            Visibility::Hidden,
        ));
        let values = component_values(&mut w, &r, e).unwrap();
        for k in ["Name", "Transform", "Material", "MeshSource", "Visibility"] {
            assert!(values.contains_key(k), "{k} missing from {values:?}");
        }
        let mut mat = values["Material"].clone();
        mat["metallic"] = serde_json::json!(0.75);
        set_component_value(&mut w, &r, e, "Material", mat).unwrap();
        assert_eq!(w.get::<&Material>(e).unwrap().metallic, 0.75);
        assert_eq!(w.get::<&Name>(e).unwrap().0, "cube", "other components untouched");
        assert!(set_component_value(&mut w, &r, e, "Material", serde_json::json!({"bad": 1})).is_err());
        assert!(remove_component(&mut w, e, "Visibility"));
        assert!(!w.satisfies::<&Visibility>(e));
    }

    /// The graphics components round-trip through their JSON reprs (and the inspector can
    /// edit them); components with session-local handles are snapshot-only or skipped.
    #[test]
    fn graphics_components_roundtrip() {
        let r = registry();
        let mut w = World::new();
        let post = PostProcess::cinematic()
            .with_tonemapper(Tonemapper::AgXPunchy)
            .with_exposure(0.5)
            .with_auto_exposure(AutoExposure::on());
        let frame = CameraFrame {
            hdr: HdrMode::Compact,
            render_scale: Some(0.75),
        };
        let shadow = DirectionalShadow::new()
            .with_fit(ShadowFit::top_down(0.0, 40.0, 500.0))
            .with_filter(ShadowFilter::Pcf16)
            .with_map_size(4096);
        let material = Material {
            blend: BlendMode::Additive,
            alpha_cutoff: 0.3,
            normal_scale: 0.5,
            occlusion_strength: 0.8,
            shadows: ShadowMode::CastOnly,
            render_order: 3,
            ..Material::srgb(0.2, 0.4, 0.6)
        };
        let e = w.spawn((post, frame, shadow, material.clone()));
        let values = component_values(&mut w, &r, e).unwrap();
        for k in ["PostProcess", "CameraFrame", "DirectionalShadow", "Material"] {
            assert!(values.contains_key(k), "{k} missing from {values:?}");
        }
        assert_eq!(values["PostProcess"]["tonemapper"], "AgXPunchy");
        assert_eq!(values["DirectionalShadow"]["filter"], "Pcf16");
        let mut w2 = World::new();
        let e2 = w2.spawn(());
        for (k, v) in &values {
            if k != "StableId" {
                set_component_value(&mut w2, &r, e2, k, v.clone()).unwrap();
            }
        }
        assert_eq!(*w2.get::<&PostProcess>(e2).unwrap(), post);
        assert_eq!(*w2.get::<&CameraFrame>(e2).unwrap(), frame);
        assert_eq!(*w2.get::<&DirectionalShadow>(e2).unwrap(), shadow);
        assert_eq!(*w2.get::<&Material>(e2).unwrap(), material);
        // Edits through JSON.
        let mut p = values["PostProcess"].clone();
        p["bloom"]["enabled"] = serde_json::json!(false);
        set_component_value(&mut w, &r, e, "PostProcess", p).unwrap();
        assert!(!w.get::<&PostProcess>(e).unwrap().bloom.enabled);
        assert!(remove_component(&mut w, e, "CameraFrame"));
        assert!(can_remove("Skybox") && can_remove("EnvironmentLight"));
        // An explicit camera in the fit cannot be saved: the component is skipped, not mangled.
        let cam = w.spawn(());
        let pinned = DirectionalShadow::new().with_fit(ShadowFit::Camera {
            camera: Some(cam),
            max_distance: 100.0,
            receivers: None,
        });
        let e3 = w.spawn((pinned,));
        assert!(
            !component_values(&mut w, &r, e3)
                .unwrap()
                .contains_key("DirectionalShadow")
        );
    }

    #[test]
    fn parent_references_resolve_in_the_real_world() {
        let r = registry();
        let mut w = World::new();
        let a = w.spawn((Name("a".into()),));
        let b = w.spawn((Name("b".into()),));
        let id = ensure_stable_id(&mut w, a).unwrap();
        set_component_value(&mut w, &r, b, "Parent", serde_json::to_value(id).unwrap()).unwrap();
        assert_eq!(w.get::<&Parent>(b).unwrap().0, a);
        let values = component_values(&mut w, &r, b).unwrap();
        assert_eq!(values["Parent"], serde_json::to_value(id).unwrap());
        assert!(set_component_value(&mut w, &r, a, "Parent", serde_json::to_value(id).unwrap()).is_err());
    }
}
