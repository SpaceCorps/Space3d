//! Scene files of games.

use space3d_dotnet_files::GameFiles;
use space3d_dotnet_scenes::{SceneFile, registry};

fn sample(path: &str) -> String {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../dotnet/samples");
    std::fs::read_to_string(root.join(path)).expect(path)
}

#[test]
fn the_samples_can_be_read() {
    let registry = registry();
    let scene = SceneFile::read(
        &sample("roll-and-collect/assets/scene.ron"),
        &registry,
        &GameFiles::default(),
    )
    .unwrap();
    let names: Vec<&str> = scene.entities().iter().map(|thing| thing.name.as_str()).collect();
    assert_eq!(names, ["floor", "ball", "sun", "camera"]);
    for file in [
        "roll-and-collect/assets/cube.ron",
        "bench/assets/scene.ron",
        "bench/assets/mover.ron",
    ] {
        SceneFile::read(&sample(file), &registry, &GameFiles::default()).expect(file);
    }
}

#[test]
fn a_wrong_file_is_an_error_with_words() {
    let registry = registry();
    assert!(SceneFile::read("(entities: [", &registry, &GameFiles::default()).is_err());
    let scene = sample("roll-and-collect/assets/cube.ron").replace("\"dynamic\"", "\"flying\"");
    let error = SceneFile::read(&scene, &registry, &GameFiles::default()).expect_err("an unknown kind of body");
    assert!(error.contains("Body of `cube`: kind must be"), "{error}");
}
