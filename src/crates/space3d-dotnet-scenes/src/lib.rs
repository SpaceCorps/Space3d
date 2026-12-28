//! Scene files for games whose rules are in C#.
//!
//! A scene file holds components by name. The engine knows some of them; `Body` is ours (the
//! engine cannot keep physics in a file yet) and every other name is a class in C#. A [`SceneFile`]
//! is read once and spawned as often as wanted. Entities with an equal `MeshSource` share one mesh:
//! the engine's own loader makes a new one for each entity and never removes it.
//!
//! The engine draws a model where its file has it, but gives a body only a shape around the middle of
//! the entity. So a model with a `Body` becomes two entities: the thing itself, in the middle of the box
//! around the model, and a child that shows the model ([`Looks`]).

use serde_json::Value;
use space3d::core::hecs::{Entity, World};
use space3d::core::{Name, Parent, Transform};
use space3d::glam::{Vec3, Vec4};
use space3d::level::{MeshSource, TextureSource, register_level_components};
use space3d::physics::{Collider, Friction, GravityScale, Restitution, RigidBody, Sensor, Velocity};
use space3d::render::{Material, Mesh3d, MeshHandle, RenderAssets, Visibility};
use space3d::scene::{ComponentRegistry, Scene, StableId};
use space3d_dotnet_files::{GameFiles, named};
use std::collections::HashMap;

/// The physics of an entity, written as `"Body": {...}`.
#[derive(Clone, Debug, PartialEq)]
struct Body {
    kind: RigidBody,
    friction: f32,
    bounce: f32,
    gravity: f32,
    trigger: bool,
}

/// The box around a model.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Bounds {
    middle: Vec3,
    size: Vec3,
}

/// On a thing whose model is shown by an entity of its own.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Looks(pub Entity);

/// One entity of a scene file, as C# has to know it.
#[derive(Clone, Debug)]
pub struct Described {
    /// Its `Name`, or nothing.
    pub name: String,
    /// It has a dynamic body.
    pub body: bool,
    /// Where it is: where the file puts it, or the middle of its model when it has a body.
    pub transform: Transform,
    /// Class name, and the fields that the file sets.
    pub components: Vec<(String, Vec<(String, Value)>)>,
}

/// A scene file, ready to spawn.
#[derive(Debug)]
pub struct SceneFile {
    engine: Scene,
    bodies: Vec<Option<(Body, Option<Bounds>)>>,
    files: Vec<String>,
    described: Vec<Described>,
}

/// A registry that knows what a scene file of the engine can hold.
pub fn registry() -> ComponentRegistry {
    let mut registry = ComponentRegistry::default();
    register_level_components(&mut registry);
    registry
}

impl SceneFile {
    /// Read RON text. The error is one sentence for the person who wrote the file.
    pub fn read(text: &str, registry: &ComponentRegistry, game: &GameFiles) -> Result<Self, String> {
        let mut engine = Scene::from_ron(text).map_err(|err| err.to_string())?;
        let mut bodies = Vec::new();
        let mut files = Vec::new();
        let mut described = Vec::new();
        for entity in &mut engine.entities {
            let name = entity
                .components
                .get("Name")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned();
            let who = if name.is_empty() {
                entity.id.to_string()
            } else {
                format!("`{name}`")
            };
            if entity.has_parent() {
                return Err(format!("{who} has a Parent, which C# games cannot use yet"));
            }
            let body = entity.components.remove("Body").map(|v| body(&v)).transpose();
            let body = body.map_err(|err| format!("Body of {who}: {err}"))?;
            let transform = entity.components.get("Transform").cloned();
            let transform = transform.map(serde_json::from_value).transpose();
            let mut transform: Transform = transform
                .map_err(|err| format!("Transform of {who}: {err}"))?
                .unwrap_or_default();
            // Said here, with the thing that wants it: later the engine only leaves the place empty.
            let mut model = None;
            for path in [
                &entity.components.get("MeshSource").unwrap_or_default()["File"]["path"],
                &entity.components.get("TextureSource").unwrap_or_default()["path"],
            ] {
                let Some(path) = path.as_str().map(named) else { continue };
                let bytes = game
                    .get(&path)
                    .ok_or(format!("{who} shows {path}, and there is no such file"))?;
                files.push(path.clone());
                model.get_or_insert((path, bytes));
            }
            let is_model = entity.components.get("MeshSource").unwrap_or_default()["File"].is_object();
            let bounds = match model {
                Some((path, bytes)) if is_model && body.is_some() => {
                    let (min, max) = space3d_dotnet_bounds::of_model(&path, &bytes)
                        .map_err(|err| format!("{who} has a Body and shows {path}: {err}"))?;
                    let bounds = Bounds {
                        middle: (min + max) / 2.0,
                        size: (max - min).max(Vec3::splat(0.01)),
                    };
                    transform.translation += transform.rotation * (transform.scale * bounds.middle);
                    let value = serde_json::to_value(transform).map_err(|err| err.to_string())?;
                    entity.components.insert("Transform".into(), value);
                    Some(bounds)
                }
                _ => None,
            };
            let theirs: Vec<String> = entity
                .components
                .keys()
                .filter(|name| !registry.is_serializable(name))
                .cloned()
                .collect();
            let mut components = Vec::new();
            for class in theirs {
                match entity.components.remove(&class) {
                    Some(Value::Object(fields)) => components.push((class, fields.into_iter().collect())),
                    _ => {
                        return Err(format!(
                            "{class} of {who} must be a list of fields, like {{\"Speed\": 6.0}}"
                        ));
                    }
                }
            }
            described.push(Described {
                name,
                body: body.as_ref().is_some_and(|b| b.kind == RigidBody::Dynamic),
                transform,
                components,
            });
            bodies.push(body.map(|body| (body, bounds)));
        }
        Ok(Self {
            engine,
            bodies,
            files,
            described,
        })
    }

    /// What C# has to know, in the order of the file.
    pub fn entities(&self) -> &[Described] {
        &self.described
    }

    /// The models and pictures that it names, by their path from the folder of the game.
    pub fn files(&self) -> &[String] {
        &self.files
    }
}

fn body(value: &Value) -> Result<Body, String> {
    let fields = value
        .as_object()
        .ok_or("must be a list of fields, like {\"kind\": \"dynamic\"}")?;
    let mut body = Body {
        kind: RigidBody::Dynamic,
        friction: Friction::default().0,
        bounce: 0.0,
        gravity: 1.0,
        trigger: false,
    };
    for (name, value) in fields {
        let number = || {
            value
                .as_f64()
                .map(|v| v as f32)
                .ok_or(format!("{name} must be a number"))
        };
        match name.as_str() {
            "kind" => {
                body.kind = match value.as_str() {
                    Some("dynamic") => RigidBody::Dynamic,
                    Some("fixed") => RigidBody::Fixed,
                    Some("moved") => RigidBody::KinematicPosition,
                    _ => return Err("kind must be \"dynamic\", \"fixed\" or \"moved\"".into()),
                }
            }
            "friction" => body.friction = number()?,
            "bounce" => body.bounce = number()?,
            "gravity" => body.gravity = number()?,
            "trigger" => body.trigger = value.as_bool().ok_or("trigger must be true or false")?,
            _ => return Err(format!("there is no field {name}")),
        }
    }
    Ok(body)
}

/// Meshes by what they are made of.
#[derive(Debug, Default)]
pub struct Meshes(HashMap<String, MeshHandle>);

impl Meshes {
    fn get(&mut self, assets: &mut RenderAssets, source: &MeshSource) -> MeshHandle {
        *self
            .0
            .entry(format!("{source:?}"))
            .or_insert_with(|| assets.add_mesh(source.mesh()))
    }
}

/// Spawn a scene file. `moved` is added to the place of every entity. Without render assets (a
/// headless test) the entities get no meshes. The new entities come in the order of the file.
pub fn spawn(
    file: &SceneFile,
    moved: Vec3,
    world: &mut World,
    registry: &ComponentRegistry,
    assets: Option<&mut RenderAssets>,
    meshes: &mut Meshes,
) -> Result<Vec<Entity>, String> {
    let spawned = file.engine.spawn_into(world, registry).map_err(|err| err.to_string())?;
    let mut assets = assets;
    for (&entity, body) in spawned.iter().zip(&file.bodies) {
        // The ids of the file would be there many times, and nothing here asks for them. The
        // engine compares every new entity with all ids in the world, too.
        let _ = world.remove_one::<StableId>(entity);
        if let Ok(transform) = world.query_one_mut::<&mut Transform>(entity) {
            transform.translation += moved;
        } else {
            let _ = world.insert_one(entity, Transform::from_xyz(moved.x, moved.y, moved.z));
        }
        let source = world.get::<&MeshSource>(entity).ok().map(|source| (*source).clone());
        if let (Some(source), Some(assets)) = (&source, assets.as_deref_mut())
            && source.file_path().is_none()
            && source.is_drawable()
        {
            let mesh = Mesh3d(meshes.get(assets, source));
            let _ = world.insert_one(entity, mesh);
            if !world.satisfies::<&Material>(entity) {
                let _ = world.insert_one(entity, Material::color(Vec4::new(0.8, 0.8, 0.8, 1.0)));
            }
        }
        if let Some((body, bounds)) = body {
            if let Some(bounds) = bounds {
                show_beside(world, entity, bounds.middle);
            }
            let shape = shape(source.as_ref(), *bounds);
            let _ = world.insert(entity, (body.kind, shape, Friction(body.friction)));
            if body.kind == RigidBody::Dynamic {
                let _ = world.insert(entity, (Velocity::default(), GravityScale(body.gravity)));
            }
            if body.bounce != 0.0 {
                let _ = world.insert_one(entity, Restitution(body.bounce));
            }
            if body.trigger {
                let _ = world.insert_one(entity, Sensor);
            }
        }
        if !world.satisfies::<&Name>(entity) {
            let _ = world.insert_one(entity, Name::default());
        }
    }
    Ok(spawned)
}

/// Move what is seen of an entity to a child, so that `middle` of the model is where the entity is.
fn show_beside(world: &mut World, entity: Entity, middle: Vec3) {
    let child = world.spawn((Transform::from_xyz(-middle.x, -middle.y, -middle.z), Parent(entity)));
    fn hand_on<T: Send + Sync + 'static>(world: &mut World, from: Entity, to: Entity) {
        if let Ok(component) = world.remove_one::<T>(from) {
            let _ = world.insert_one(to, component);
        }
    }
    hand_on::<MeshSource>(world, entity, child);
    hand_on::<TextureSource>(world, entity, child);
    hand_on::<Material>(world, entity, child);
    hand_on::<Visibility>(world, entity, child);
    let _ = world.insert_one(entity, Looks(child));
}

/// Remove a thing, with what shows it.
pub fn despawn(world: &mut World, entity: Entity) {
    let looks = world.get::<&Looks>(entity).ok().map(|looks| looks.0);
    for one in looks.into_iter().chain([entity]) {
        let _ = world.despawn(one);
    }
}

/// Give a thing another colour. A model without a `Material` of its own gets one, and loses the colours of its file.
pub fn paint(world: &mut World, entity: Entity, colour: [f32; 4]) {
    let seen = world.get::<&Looks>(entity).map_or(entity, |looks| looks.0);
    if let Ok(material) = world.query_one_mut::<&mut Material>(seen) {
        material.base_color = colour.into();
    } else if world.satisfies::<&MeshSource>(seen) {
        let _ = world.insert_one(seen, Material::color(colour.into()));
    }
}

/// A collider the shape of the mesh; the scale of the entity applies to it too.
fn shape(mesh: Option<&MeshSource>, bounds: Option<Bounds>) -> Collider {
    match mesh {
        _ if bounds.is_some() => Collider::cuboid(bounds.map_or(Vec3::ONE, |bounds| bounds.size)),
        Some(&MeshSource::Sphere { radius, .. }) => Collider::ball(radius),
        Some(&MeshSource::Cube { size }) => Collider::cuboid(Vec3::splat(size)),
        Some(&MeshSource::Plane { size }) => Collider::cuboid(Vec3::new(size, 0.01, size)),
        _ => Collider::cuboid(Vec3::ONE),
    }
}
