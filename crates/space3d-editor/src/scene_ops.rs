//! Scene-level editor operations: add/delete/duplicate entities, new/save/load scenes and the
//! [`MeshSource`] → `Mesh3d` resolver (from `space3d-level`).
//!
//! GPU handles (`Mesh3d`, a material's `base_color_texture`) are session-local and never
//! written to scene files; entities rebuild their mesh from a [`MeshSource`]. Entities whose
//! mesh has no `MeshSource` (meshes a game created with `RenderAssets::add_mesh`) and material
//! textures keep their handles across a [`load_scene`] in the same session — matched by
//! [`StableId`] — but a scene file opened in a new session cannot restore them
//! ([`session_only_render_state`] counts such entities).

use crate::components::{EditorInternal, MeshSource, TextureSource, ensure_stable_id, names_of, short_name, shortened};
use crate::history::{EditCommand, EditorHistory, EntitySnapshot};
use space3d_core::glam::Vec3;
use space3d_core::hecs::{Entity, World};
use space3d_core::{Name, Parent, SystemCtx, Transform};
pub use space3d_level::resolve_mesh_sources;
use space3d_level::{RuntimeOnly, shorten_floats};
use space3d_level_assets::ModelPart;
use space3d_render::{
    Camera3d, DirectionalLight, Material, Mesh3d, MeshHandle, PointLight, RenderAssets, TextureHandle,
};
use space3d_scene::{ComponentRegistry, PARENT, Scene, SceneError, StableId, save_entities, saved_entities};
use space3d_scene_ids::Renewed;
use std::collections::{HashMap, HashSet};

/// Things the "Add" menu can create.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum AddKind {
    /// Entity with only a name + transform.
    Empty,
    /// Unit cube.
    Cube,
    /// Sphere.
    Sphere,
    /// Plane.
    Plane,
    /// Sun light.
    DirectionalLight,
    /// Point light.
    PointLight,
    /// Camera.
    Camera,
}

impl AddKind {
    /// All kinds, in menu order.
    pub const ALL: [AddKind; 7] = [
        AddKind::Empty,
        AddKind::Cube,
        AddKind::Sphere,
        AddKind::Plane,
        AddKind::DirectionalLight,
        AddKind::PointLight,
        AddKind::Camera,
    ];

    /// Menu label.
    pub fn label(self) -> &'static str {
        match self {
            AddKind::Empty => "Empty",
            AddKind::Cube => "Cube",
            AddKind::Sphere => "Sphere",
            AddKind::Plane => "Plane",
            AddKind::DirectionalLight => "Directional light",
            AddKind::PointLight => "Point light",
            AddKind::Camera => "Camera",
        }
    }

    /// The mesh of one of them.
    pub(crate) fn mesh(self) -> Option<MeshSource> {
        match self {
            AddKind::Cube => Some(MeshSource::Cube { size: 1.0 }),
            AddKind::Sphere => Some(MeshSource::Sphere {
                radius: 0.5,
                sectors: 32,
                stacks: 16,
            }),
            AddKind::Plane => Some(MeshSource::Plane { size: 4.0 }),
            _ => None,
        }
    }

    /// Where one goes when nobody says: the middle of the world, and what shines or looks at it a
    /// little off.
    pub(crate) fn starting_place(self) -> Transform {
        match self {
            AddKind::DirectionalLight => {
                Transform::from_xyz(0.0, 4.0, 0.0).looking_at(Vec3::new(-0.4, -1.0, -0.6), Vec3::Y)
            }
            AddKind::PointLight => Transform::from_xyz(0.0, 2.0, 0.0),
            AddKind::Camera => Transform::from_xyz(0.0, 2.0, 6.0).looking_at(Vec3::ZERO, Vec3::Y),
            _ => Transform::IDENTITY,
        }
    }

    /// Spawn one at `at` (not undoable).
    pub(crate) fn spawn(self, world: &mut World, name: &str, at: Transform) -> Entity {
        let e = world.spawn((Name(name.to_owned()), at));
        if let Some(mesh) = self.mesh() {
            let _ = world.insert(e, (mesh, new_material()));
        }
        let _ = match self {
            AddKind::DirectionalLight => world.insert_one(e, DirectionalLight::default()),
            AddKind::PointLight => world.insert_one(e, PointLight::default()),
            AddKind::Camera => world.insert_one(e, Camera3d::default()),
            _ => Ok(()),
        };
        e
    }
}

/// Spawn a new entity of `kind` (undoable). Returns it.
pub fn add_entity(sys: &mut SystemCtx, history: &mut EditorHistory, kind: AddKind, parent: Option<Entity>) -> Entity {
    let at = kind.starting_place();
    let e = kind.spawn(sys.world, kind.label(), at);
    if let Some(p) = parent.filter(|p| sys.world.contains(*p)) {
        ensure_stable_id(sys.world, p);
        let _ = sys.world.insert_one(e, Parent(p));
    }
    resolve_mesh_sources(sys.world, sys.resources.get_mut::<RenderAssets>());
    record_spawn(sys, history, &format!("Add {}", kind.label()), &[e]);
    e
}

/// The colour of new things: a gray that shows their shape in the light of a lamp nearby too, where a
/// bright one would be white all over.
pub(crate) fn new_material() -> Material {
    Material::srgb(0.55, 0.55, 0.55)
}

/// Record already spawned entities as one undoable "spawn" step.
pub fn record_spawn(sys: &mut SystemCtx, history: &mut EditorHistory, label: &str, entities: &[Entity]) {
    let Some(registry) = sys.resources.get::<ComponentRegistry>() else {
        return;
    };
    let snaps: Vec<EntitySnapshot> = entities
        .iter()
        .filter_map(|&e| EntitySnapshot::capture(sys.world, registry, e))
        .collect();
    history.push(EditCommand::spawned(label, snaps));
}

/// `e` and all its descendants (parents first).
pub fn subtree(world: &World, e: Entity) -> Vec<Entity> {
    subtrees(world, &[e])
}

/// `roots` and all their descendants, each once (parents first). Not what draws a model from a file:
/// that comes and goes with the model by itself.
pub(crate) fn subtrees(world: &World, roots: &[Entity]) -> Vec<Entity> {
    if roots.is_empty() {
        return Vec::new();
    }
    let mut below: HashMap<Entity, Vec<Entity>> = HashMap::new();
    for (child, parent) in world.query::<(Entity, &Parent)>().without::<&ModelPart>().iter() {
        below.entry(parent.0).or_default().push(child);
    }
    let mut seen = HashSet::new();
    let mut out: Vec<Entity> = roots.iter().copied().filter(|&e| seen.insert(e)).collect();
    let mut i = 0;
    while i < out.len() {
        let children = below.get(&out[i]).into_iter().flatten();
        out.extend(children.copied().filter(|&c| seen.insert(c)));
        i += 1;
    }
    out
}

/// Delete `e` and its descendants (undoable).
pub fn delete_entity(sys: &mut SystemCtx, history: &mut EditorHistory, e: Entity) {
    delete_entities(sys, history, &[e]);
}

/// Delete entities and everything below them, as one undo step. Those that are gone are passed over.
pub(crate) fn delete_entities(sys: &mut SystemCtx, history: &mut EditorHistory, entities: &[Entity]) {
    let roots: Vec<Entity> = entities.iter().copied().filter(|&e| sys.world.contains(e)).collect();
    let Some(registry) = sys.resources.get::<ComponentRegistry>() else {
        return;
    };
    if roots.is_empty() {
        return;
    }
    let snaps: Vec<EntitySnapshot> = subtrees(sys.world, &roots)
        .into_iter()
        .filter_map(|x| EntitySnapshot::capture(sys.world, registry, x))
        .collect();
    let label = format!("Delete {}", names_of(sys.world, &roots));
    history.execute(EditCommand::despawned(label, snaps), sys.world, registry);
}

/// Duplicate `e` (with descendants, fresh ids, render components shared). Returns the copy.
pub fn duplicate_entity(sys: &mut SystemCtx, history: &mut EditorHistory, e: Entity) -> Option<Entity> {
    duplicate_entities(sys, history, &[e]).pop()
}

/// [`duplicate_entity`] for several entities, as one undo step. Returns the copies of those given.
pub(crate) fn duplicate_entities(sys: &mut SystemCtx, history: &mut EditorHistory, entities: &[Entity]) -> Vec<Entity> {
    let label = format!("Duplicate {}", names_of(sys.world, entities));
    let copies: Vec<Vec<Entity>> = entities.iter().filter_map(|&e| copy_with_children(sys, e)).collect();
    if !copies.is_empty() {
        record_spawn(sys, history, &label, &copies.concat());
    }
    copies.iter().map(|copy| copy[0]).collect()
}

/// Spawn a copy of `e` and its descendants. Returns them, the copy of `e` first.
fn copy_with_children(sys: &mut SystemCtx, e: Entity) -> Option<Vec<Entity>> {
    if !sys.world.contains(e) {
        return None;
    }
    let registry = sys.resources.get::<ComponentRegistry>()?;
    let entities = subtree(sys.world, e);
    for &x in &entities {
        ensure_stable_id(sys.world, x);
    }
    let scene = save_entities(sys.world, registry, &entities).ok()?;
    let spawned = scene
        .spawn_with(
            sys.world,
            registry,
            &space3d_scene::SpawnOptions {
                fresh_ids: true,
                root_transform: None,
            },
        )
        .ok()?;
    // Copy session-local render components. Copies with a `MeshSource` get a mesh of their
    // own (below): the editor rebuilds that mesh in place when the source is edited.
    for (&src, &dst) in entities.iter().zip(&spawned) {
        if !sys.world.satisfies::<&MeshSource>(src)
            && let Ok(m) = sys.world.get::<&Mesh3d>(src).map(|m| *m)
        {
            let _ = sys.world.insert_one(dst, m);
        }
        if let Ok(m) = sys.world.get::<&Material>(src).map(|m| (*m).clone()) {
            let _ = sys.world.insert_one(dst, m);
        }
    }
    resolve_mesh_sources(sys.world, sys.resources.get_mut::<RenderAssets>());
    // The duplicated root keeps the original's parent (it was outside the saved set).
    if let Ok(p) = sys.world.get::<&Parent>(e).map(|p| p.0) {
        let _ = sys.world.insert_one(spawned[0], Parent(p));
    }
    if let Ok(mut n) = sys.world.get::<&mut Name>(spawned[0]) {
        n.0.push_str(" copy");
    }
    Some(spawned)
}

/// Entities that belong to the edited scene: have at least one serializable registered
/// component and are not [`EditorInternal`] or [`RuntimeOnly`] (nor below a [`RuntimeOnly`]
/// entity). Assigns [`space3d_scene::StableId`]s to entities that have none (so references
/// between them can be saved).
pub fn scene_entities(world: &mut World, registry: &ComponentRegistry) -> Vec<Entity> {
    let runtime = runtime_only(world);
    let mut out = saved_entities(world, registry);
    out.retain(|e| !runtime.contains(e) && !world.satisfies::<&EditorInternal>(*e));
    for &e in &out {
        ensure_stable_id(world, e);
        let parent = world.get::<&Parent>(e).ok().map(|p| p.0);
        if let Some(parent) = parent {
            ensure_stable_id(world, parent);
        }
    }
    out
}

/// The scene's entity that a click on `e` means: `e` itself, or the nearest one above what only
/// exists while the game runs. `None` when nothing above it is of the scene.
pub(crate) fn scene_ancestor(world: &World, e: Entity) -> Option<Entity> {
    let mut found = Some(e);
    let mut seen = HashSet::new();
    let mut at = Some(e);
    while let Some(cur) = at.filter(|&cur| seen.insert(cur)) {
        at = world
            .get::<&Parent>(cur)
            .ok()
            .map(|p| p.0)
            .filter(|&p| world.contains(p));
        if world.satisfies::<&RuntimeOnly>(cur) || world.satisfies::<&EditorInternal>(cur) {
            found = at;
        }
    }
    found
}

/// The [`RuntimeOnly`] entities and everything below them.
pub(crate) fn runtime_only(world: &World) -> HashSet<Entity> {
    let roots: Vec<Entity> = world.query::<(Entity, &RuntimeOnly)>().iter().map(|(e, _)| e).collect();
    subtrees(world, &roots).into_iter().collect()
}

/// Serialize the edited scene (editor-internal entities excluded).
pub fn save_scene(world: &mut World, registry: &ComponentRegistry) -> Result<Scene, SceneError> {
    let entities = scene_entities(world, registry);
    for &e in &entities {
        ensure_stable_id(world, e);
    }
    let mut scene = save_entities(world, registry, &entities)?;
    shorten_floats(&mut scene);
    Ok(scene)
}

/// Render state of a scene entity that scene files cannot carry.
#[derive(Clone, Copy, Debug, Default)]
struct SessionLocal {
    /// `Mesh3d` of an entity without a [`MeshSource`].
    mesh: Option<Mesh3d>,
    /// The material's base-color texture.
    texture: Option<TextureHandle>,
}

fn session_local(world: &World, e: Entity) -> SessionLocal {
    let mesh = if world.satisfies::<&MeshSource>(e) {
        None
    } else {
        world.get::<&Mesh3d>(e).ok().map(|m| *m)
    };
    // A texture with a `TextureSource` is reloaded from its file.
    let texture = if world.satisfies::<&TextureSource>(e) {
        None
    } else {
        world.get::<&Material>(e).ok().and_then(|m| m.base_color_texture)
    };
    SessionLocal { mesh, texture }
}

/// Number of scene entities whose mesh (a `Mesh3d` without [`MeshSource`]) or material
/// texture is not stored in scene files: they survive [`load_scene`] in this session, but not
/// opening the file in a new one.
pub fn session_only_render_state(world: &mut World, registry: &ComponentRegistry) -> usize {
    scene_entities(world, registry)
        .into_iter()
        .filter(|&e| {
            let l = session_local(world, e);
            l.mesh.is_some() || l.texture.is_some()
        })
        .count()
}

/// Despawn the scene entities. Returns the session-local render state by stable id and the
/// editor-created meshes (those of [`MeshSource`] entities) that were in use.
fn despawn_scene(
    world: &mut World,
    registry: &ComponentRegistry,
) -> (HashMap<StableId, SessionLocal>, Vec<MeshHandle>) {
    let entities = scene_entities(world, registry);
    let mut local = HashMap::new();
    let mut editor_meshes = Vec::new();
    for &e in &entities {
        let l = session_local(world, e);
        if (l.mesh.is_some() || l.texture.is_some())
            && let Ok(id) = world.get::<&StableId>(e).map(|id| *id)
        {
            local.insert(id, l);
        }
        // (The mesh of a model from a file is not the editor's: all that show the file share it.)
        if world.get::<&MeshSource>(e).is_ok_and(|s| s.file_path().is_none())
            && let Ok(m) = world.get::<&Mesh3d>(e)
        {
            editor_meshes.push(m.0);
        }
    }
    // Highest id first: freed ids are reused last-in first-out, so what is loaded next gets them
    // in the file's order (the hierarchy and physics go by entity id).
    for e in entities.into_iter().rev() {
        let _ = world.despawn(e);
    }
    (local, editor_meshes)
}

/// Free the meshes in `candidates` that no entity uses any more.
fn free_unused_meshes(world: &World, assets: &mut RenderAssets, candidates: Vec<MeshHandle>) {
    if candidates.is_empty() {
        return;
    }
    let used: HashSet<MeshHandle> = world.query::<&Mesh3d>().iter().map(|m| m.0).collect();
    let mut freed = HashSet::new();
    for h in candidates {
        if !used.contains(&h) && freed.insert(h) {
            assets.remove_mesh(h);
        }
    }
}

/// Spawn `scene` into a scratch world that holds what would remain of `world` (the entities a
/// scene may refer to but does not contain), so loading can fail before anything is removed.
fn check_loads(world: &mut World, registry: &ComponentRegistry, scene: &Scene) -> Result<(), SceneError> {
    let replaced: HashSet<Entity> = scene_entities(world, registry).into_iter().collect();
    let mut scratch = World::new();
    for (e, id) in world.query::<(Entity, &StableId)>().iter() {
        if !replaced.contains(&e) {
            scratch.spawn((*id,));
        }
    }
    scene.spawn_into(&mut scratch, registry).map(|_| ())
}

/// What [`mended`] says of a scene that is in `world` already, because the game loaded it. Nothing when
/// it is another one that is there. An error when the scene cannot be loaded.
pub(crate) fn mended_by_the_game(
    world: &World,
    registry: &ComponentRegistry,
    scene: &Scene,
    renewed: &[Renewed],
) -> Result<Vec<String>, SceneError> {
    let in_file: HashSet<StableId> = scene.entities.iter().map(|e| e.id).collect();
    let mut scratch = World::new();
    let mut is_there = false;
    for id in world.query::<&StableId>().iter() {
        if in_file.contains(id) {
            is_there = true;
        } else {
            scratch.spawn((*id,));
        }
    }
    let spawned = scene.spawn_into(&mut scratch, registry)?;
    Ok(if is_there {
        mended(&scratch, registry, scene, &spawned, renewed)
    } else {
        Vec::new()
    })
}

/// Give entities of the world new ids until no two have the same, as [`space3d_scene_ids`] does for a
/// file: the last one keeps it. Returns what to tell of it.
pub(crate) fn renew_repeated_in(world: &mut World) -> Vec<String> {
    let mut all: Vec<(Entity, StableId)> = world
        .query::<(Entity, &StableId)>()
        .iter()
        .map(|(e, id)| (e, *id))
        .collect();
    // A new world numbers them in the order in which they came.
    all.sort_by_key(|(e, _)| e.id());
    let last: HashMap<StableId, Entity> = all.iter().map(|&(e, id)| (id, e)).collect();
    let mut told = Vec::new();
    for (e, id) in all {
        let other = last[&id];
        if other != e {
            let _ = world.insert_one(e, StableId::new());
            told.push(had_the_same_id(&short_name(world, e), &short_name(world, other), id));
        }
    }
    told
}

fn had_the_same_id(first: &str, other: &str, id: StableId) -> String {
    format!("{first} and {other} had the same id ({id}), and the first has a new one now")
}

/// Replace the edited scene with `scene` (despawns current scene entities). A scene that
/// cannot be loaded is an error and leaves the current one as it is.
///
/// Session-local render state is carried over to loaded entities with the same
/// [`StableId`]: the `Mesh3d` of entities without a [`MeshSource`] (which the file cannot
/// describe) and material textures. [`MeshSource`] entities get fresh meshes, and the meshes
/// the editor created for the replaced entities are freed once nothing uses them — so clear
/// any [`EditorHistory`] that could re-create the old entities.
pub fn load_scene(
    world: &mut World,
    registry: &ComponentRegistry,
    mut assets: Option<&mut RenderAssets>,
    scene: &Scene,
) -> Result<Vec<Entity>, SceneError> {
    check_loads(world, registry, scene)?;
    let (local, editor_meshes) = despawn_scene(world, registry);
    let result = scene.spawn_into(world, registry);
    if let Ok(spawned) = &result {
        for &e in spawned {
            let Some(l) = world.get::<&StableId>(e).ok().and_then(|id| local.get(&*id).copied()) else {
                continue;
            };
            if let Some(m) = l.mesh
                && !world.satisfies::<&MeshSource>(e)
                && !world.satisfies::<&Mesh3d>(e)
            {
                let _ = world.insert_one(e, m);
            }
            if let Some(t) = l.texture
                && let Ok(mut mat) = world.get::<&mut Material>(e)
                && mat.base_color_texture.is_none()
            {
                mat.base_color_texture = Some(t);
            }
        }
    }
    resolve_mesh_sources(world, assets.as_deref_mut());
    if let Some(assets) = assets {
        free_unused_meshes(world, assets, editor_meshes);
    }
    result
}

/// What is not as the file of `scene` says, now that it was loaded, and what the next save changes in
/// it: ids that were there twice, parents that are not there, and components that did not come along
/// because what they refer to is not there. `spawned` are its entities.
pub(crate) fn mended(
    world: &World,
    registry: &ComponentRegistry,
    scene: &Scene,
    spawned: &[Entity],
    renewed: &[Renewed],
) -> Vec<String> {
    let name = |i: usize| short_name(world, spawned[i]);
    let ids = renewed
        .iter()
        .map(|one| had_the_same_id(&name(one.entity), &name(one.other), one.id));
    let parents = scene.entities.iter().enumerate().filter_map(|(i, saved)| {
        let parent = saved.components.get(PARENT)?.as_str()?;
        (!world.satisfies::<&Parent>(spawned[i])).then(|| {
            format!(
                "{} was in something that is not in the file ({parent}), and is at the top level now",
                name(i)
            )
        })
    });
    let others = scene.entities.iter().enumerate().flat_map(|(i, saved)| {
        let gone = move |component: &&String| *component != PARENT && !registry.has(world, spawned[i], component);
        saved.components.keys().filter(gone).map(move |component| {
            format!(
                "{} has no {} any more: it refers to something that is not in the file",
                name(i),
                shortened(component)
            )
        })
    });
    ids.chain(parents).chain(others).collect()
}

/// Despawn all scene entities (see [`scene_entities`]) and free the meshes the editor created
/// for them (from [`MeshSource`]s) once unused.
pub fn clear_scene(world: &mut World, registry: &ComponentRegistry, assets: Option<&mut RenderAssets>) {
    let (_, editor_meshes) = despawn_scene(world, registry);
    if let Some(assets) = assets {
        free_unused_meshes(world, assets, editor_meshes);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use space3d_core::App;

    fn app() -> App {
        let mut app = App::new();
        app.init_resource::<RenderAssets>();
        let mut r = ComponentRegistry::default();
        crate::components::register_editor_components(&mut r);
        app.insert_resource(r);
        app
    }

    fn with_ctx<R>(app: &mut App, f: impl FnOnce(&mut SystemCtx) -> R) -> R {
        let mut ctx = SystemCtx {
            world: &mut app.world,
            resources: &mut app.resources,
        };
        f(&mut ctx)
    }

    #[test]
    fn add_delete_duplicate_with_undo() {
        let mut app = app();
        let mut h = EditorHistory::default();
        let cube = with_ctx(&mut app, |c| add_entity(c, &mut h, AddKind::Cube, None));
        assert!(app.world.satisfies::<&Mesh3d>(cube), "mesh resolved from MeshSource");
        let child = with_ctx(&mut app, |c| add_entity(c, &mut h, AddKind::PointLight, Some(cube)));
        assert_eq!(app.world.get::<&Parent>(child).unwrap().0, cube);
        let copy = with_ctx(&mut app, |c| duplicate_entity(c, &mut h, cube)).unwrap();
        assert_eq!(app.world.get::<&Name>(copy).unwrap().0, "Cube copy");
        assert_ne!(
            app.world.get::<&Mesh3d>(copy).unwrap().0,
            app.world.get::<&Mesh3d>(cube).unwrap().0,
            "MeshSource copies own their mesh (edited independently)"
        );
        assert_eq!(app.world.len(), 4, "cube + light + copies of both");
        with_ctx(&mut app, |c| delete_entity(c, &mut h, cube));
        assert_eq!(app.world.len(), 2);
        let reg = app.resources.remove::<ComponentRegistry>().unwrap();
        h.undo(&mut app.world, &reg);
        assert_eq!(app.world.len(), 4);
        h.undo(&mut app.world, &reg);
        assert_eq!(app.world.len(), 2, "duplicate undone");
    }

    #[test]
    fn save_load_roundtrip_excludes_internal_entities() {
        let mut app = app();
        let mut h = EditorHistory::default();
        with_ctx(&mut app, |c| add_entity(c, &mut h, AddKind::Sphere, None));
        with_ctx(&mut app, |c| add_entity(c, &mut h, AddKind::Camera, None));
        app.world
            .spawn((EditorInternal, Name("preview".into()), Transform::IDENTITY));
        let reg = app.resources.remove::<ComponentRegistry>().unwrap();
        let scene = save_scene(&mut app.world, &reg).unwrap();
        assert_eq!(scene.len(), 2);
        let ron = scene.to_ron().unwrap();
        assert!(ron.contains("MeshSource") && ron.contains("Camera3d"));
        let parsed = Scene::from_ron(&ron).unwrap();
        let mut assets = app.resources.remove::<RenderAssets>().unwrap();
        let spawned = load_scene(&mut app.world, &reg, Some(&mut assets), &parsed).unwrap();
        assert_eq!(spawned.len(), 2);
        assert_eq!(app.world.len(), 3, "internal entity kept, scene replaced");
        assert!(spawned.iter().any(|&e| app.world.satisfies::<&Mesh3d>(e)));
    }

    #[test]
    fn load_keeps_session_meshes_and_textures_and_frees_editor_meshes() {
        let mut app = app();
        let mut h = EditorHistory::default();
        let sphere = with_ctx(&mut app, |c| add_entity(c, &mut h, AddKind::Sphere, None));
        let old_sphere_mesh = app.world.get::<&Mesh3d>(sphere).unwrap().0;
        // A game mesh without MeshSource, with a textured material.
        let mut assets = app.resources.remove::<RenderAssets>().unwrap();
        let game_mesh = assets.add_mesh(space3d_core::MeshData::cube(2.0));
        let texture = assets.add_image(space3d_core::ImageData::filled(2, 2, [255, 0, 0, 255]));
        let mut mat = Material::srgb(1.0, 1.0, 1.0);
        mat.base_color_texture = Some(texture);
        app.world
            .spawn((Name("Game mesh".into()), Transform::IDENTITY, Mesh3d(game_mesh), mat));
        let reg = app.resources.remove::<ComponentRegistry>().unwrap();
        assert_eq!(session_only_render_state(&mut app.world, &reg), 1);

        let scene = Scene::from_ron(&save_scene(&mut app.world, &reg).unwrap().to_ron().unwrap()).unwrap();
        let spawned = load_scene(&mut app.world, &reg, Some(&mut assets), &scene).unwrap();
        let loaded_game = spawned
            .iter()
            .copied()
            .find(|&e| app.world.get::<&Name>(e).is_ok_and(|n| n.0 == "Game mesh"))
            .unwrap();
        assert_eq!(app.world.get::<&Mesh3d>(loaded_game).unwrap().0, game_mesh, "mesh kept");
        let kept = app.world.get::<&Material>(loaded_game).unwrap().base_color_texture;
        assert_eq!(kept, Some(texture), "texture kept");
        assert!(assets.mesh_aabb(game_mesh).is_some(), "game mesh never freed");

        let loaded_sphere = spawned
            .iter()
            .copied()
            .find(|&e| app.world.satisfies::<&MeshSource>(e))
            .unwrap();
        let new_sphere_mesh = app.world.get::<&Mesh3d>(loaded_sphere).unwrap().0;
        assert_ne!(new_sphere_mesh, old_sphere_mesh);
        assert!(
            assets.mesh_aabb(old_sphere_mesh).is_none(),
            "replaced editor mesh freed"
        );
        assert!(assets.mesh_aabb(new_sphere_mesh).is_some());

        // New scene: editor meshes freed, game meshes left to the game.
        clear_scene(&mut app.world, &reg, Some(&mut assets));
        assert_eq!(app.world.len(), 0);
        assert!(assets.mesh_aabb(new_sphere_mesh).is_none());
        assert!(assets.mesh_aabb(game_mesh).is_some());
    }
}
