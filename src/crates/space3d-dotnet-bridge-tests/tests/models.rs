//! Models in scene files: they have to be there, and one with a body is as large as its file says.

use space3d::core::hecs::World;
use space3d::core::{Name, Parent, Transform};
use space3d::glam::Vec3;
use space3d::level::MeshSource;
use space3d::physics::Collider;
use space3d_dotnet_bounds::of_model;
use space3d_dotnet_files::GameFiles;
use space3d_dotnet_scenes::{Looks, Meshes, SceneFile, despawn, registry, spawn};

/// Two boxes: one 2 x 4 x 2 on the ground, and in it, twice as small and 3 to the right, the same again.
const MODEL: &str = r#"{"asset": {"version": "2.0"}, "scene": 0, "scenes": [{"nodes": [0]}],
    "nodes": [{"mesh": 0, "children": [1]}, {"mesh": 0, "translation": [3, 0, 0], "scale": [0.5, 0.5, 0.5]}],
    "meshes": [{"primitives": [{"attributes": {"POSITION": 0}}]}],
    "accessors": [{"componentType": 5126, "count": 8, "type": "VEC3", "min": [-1, 0, -1], "max": [1, 4, 1]}]}"#;

fn glb(json: &str) -> Vec<u8> {
    let mut bytes = b"glTF\x02\0\0\0".to_vec();
    bytes.extend((json.len() as u32 + 20).to_le_bytes());
    bytes.extend((json.len() as u32).to_le_bytes());
    bytes.extend(b"JSON");
    bytes.extend(json.as_bytes());
    bytes
}

fn scene(components: &str) -> String {
    format!(
        r#"(entities: [(id: "00000000-0000-0000-0000-000000000001", components: {{"Name": "tower", {components}
        "Transform": {{"translation": [10.0, 0.0, 0.0], "rotation": [0.0, 0.0, 0.0, 1.0], "scale": [2.0, 2.0, 2.0]}}}})])"#
    )
}

const SHOWN: &str = r#""MeshSource": {"File": {"path": "assets/tower.glb"}},"#;

#[test]
fn the_box_around_a_model_has_all_its_nodes_in_it() {
    let all = Ok((Vec3::new(-1.0, 0.0, -1.0), Vec3::new(3.5, 4.0, 1.0)));
    assert_eq!(of_model("a.gltf", MODEL.as_bytes()), all);
    assert_eq!(of_model("a.GLB", &glb(MODEL)), all);
    let obj = b"# a triangle\nv 0 0 0\nv 1 2.5 0\nvn 9 9 9\nv 0 0 -3\nf 1 2 3\n";
    assert_eq!(
        of_model("a.obj", obj),
        Ok((Vec3::new(0.0, 0.0, -3.0), Vec3::new(1.0, 2.5, 0.0)))
    );
}

#[test]
fn a_damaged_model_is_an_error_and_no_panic() {
    let whole = glb(MODEL);
    for length in 0..whole.len() {
        assert!(of_model("a.glb", &whole[..length]).is_err(), "{length} bytes");
    }
    let circle = MODEL.replace(r#""translation": [3, 0, 0]"#, r#""children": [0]"#);
    assert!(of_model("a.gltf", circle.as_bytes()).is_err());
    for (from, to) in [
        (r#""mesh": 0"#, r#""mesh": 7"#),
        (r#""POSITION": 0"#, r#""POSITION": 99999999999"#),
        ("[-1, 0, -1]", "[1]"),
    ] {
        assert!(of_model("a.gltf", MODEL.replace(from, to).as_bytes()).is_err(), "{to}");
    }
}

#[test]
fn a_model_that_is_not_there_is_an_error_with_words() {
    let error = SceneFile::read(&scene(SHOWN), &registry(), &GameFiles::default()).unwrap_err();
    assert_eq!(error, "`tower` shows assets/tower.glb, and there is no such file");
    let picture = r#""MeshSource": {"Cube": {"size": 1.0}}, "TextureSource": {"path": "wood.png"},"#;
    let error = SceneFile::read(&scene(picture), &registry(), &GameFiles::default()).unwrap_err();
    assert_eq!(error, "`tower` shows assets/wood.png, and there is no such file");
}

#[test]
fn a_model_with_a_body_is_in_the_middle_of_its_box() {
    let (registry, files, mut world) = (registry(), GameFiles::default(), World::new());
    files.insert("assets/tower.glb", glb(MODEL));
    let text = scene(&format!(r#"{SHOWN} "Body": {{"kind": "dynamic"}},"#));
    let file = SceneFile::read(&text, &registry, &files).unwrap();
    // The box is 4.5 x 4 x 2 and its middle 1.25, 2, 0; the thing is twice as large and 10 to the right.
    let middle = Vec3::new(12.5, 4.0, 0.0);
    assert_eq!(file.entities()[0].transform.translation, middle);
    assert_eq!(file.files(), ["assets/tower.glb"]);

    let made = spawn(&file, Vec3::Y, &mut world, &registry, None, &mut Meshes::default()).unwrap();
    assert_eq!(world.get::<&Transform>(made[0]).unwrap().translation, middle + Vec3::Y);
    assert_eq!(world.get::<&Name>(made[0]).unwrap().0, "tower");
    assert_eq!(
        *world.get::<&Collider>(made[0]).unwrap(),
        Collider::cuboid(Vec3::new(4.5, 4.0, 2.0))
    );
    // The child shows the model, where the file has it.
    let child = world.get::<&Looks>(made[0]).unwrap().0;
    assert_eq!(world.get::<&Parent>(child).unwrap().0, made[0]);
    assert!(world.satisfies::<&MeshSource>(child) && !world.satisfies::<&MeshSource>(made[0]));
    let place = *world.get::<&Transform>(child).unwrap();
    assert_eq!(middle + 2.0 * place.translation, Vec3::new(10.0, 0.0, 0.0));

    despawn(&mut world, made[0]);
    assert_eq!(world.len(), 0);
}

#[test]
fn a_model_without_a_body_stays_as_it_is() {
    let (registry, files, mut world) = (registry(), GameFiles::default(), World::new());
    files.insert("./assets\\tower.glb", b"not looked at".to_vec());
    let file = SceneFile::read(&scene(SHOWN), &registry, &files).unwrap();
    assert_eq!(file.entities()[0].transform.translation, Vec3::new(10.0, 0.0, 0.0));
    let made = spawn(&file, Vec3::ZERO, &mut world, &registry, None, &mut Meshes::default()).unwrap();
    assert!(world.satisfies::<&MeshSource>(made[0]) && world.len() == 1);
}
