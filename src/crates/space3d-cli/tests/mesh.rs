//! Exercise the full import, edit and export path with no GPU or network.
use space3d_assets::edit::{mesh::to_obj, texture::decode_image};
use space3d_core::MeshData;
use std::{fs, process::Command};

#[test]
fn offline_tools_round_trip_and_protect_existing_files() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let run = |args: &[&str], ok: bool| {
        let out = Command::new(env!("CARGO_BIN_EXE_space3d"))
            .arg("-C")
            .arg(root)
            .arg("mesh")
            .args(args)
            .output()
            .unwrap();
        assert_eq!(
            out.status.success(),
            ok,
            "{args:?} {}",
            String::from_utf8_lossy(&out.stderr)
        );
    };
    fs::write(root.join("panel.obj"), to_obj(&MeshData::plane(2.))).unwrap();
    fs::write(root.join("box.obj"), to_obj(&MeshData::cube(1.))).unwrap();
    fs::write(
        root.join("body.json"),
        r#"[{"start":[[0,-1,0],[0,-1,1]],"end":[[0,-0.5,0],[0,-0.5,1]],"radius":0.2}]"#,
    )
    .unwrap();
    run(
        &[
            "cloth-bake",
            "panel.obj",
            "drape.gltf",
            "--ticks",
            "4",
            "--pin",
            "0,1",
            "--body",
            "body.json",
            "--surface",
            "box.obj",
            "--move-by",
            "0",
            "0.1",
            "0",
        ],
        true,
    );
    run(
        &["card", "drape.gltf", "card.png", "--size", "64", "--eye", "0", "1", "0"],
        true,
    );
    run(&["remesh", "box.obj", "new.obj", "--resolution", "10"], true);
    run(
        &[
            "bake",
            "panel.obj",
            "panel.obj",
            "normal.png",
            "occlusion.png",
            "--size",
            "16",
        ],
        true,
    );
    let read = |name| fs::read(root.join(name)).unwrap();
    let image = |name| decode_image(&read(name)).unwrap();
    assert_eq!(image("card.png").get(0, 0), [0; 4]);
    assert_eq!(image("card.png").get(32, 32)[3], 255);
    assert_eq!(image("normal.png").get(8, 8), [128, 128, 255, 255]);
    assert_eq!(image("occlusion.png").get(8, 8), [255; 4]);
    for second in ["missing/ao.png", "occlusion.png", "./first.png"] {
        run(
            &["bake", "panel.obj", "panel.obj", "first.png", second, "--size", "16"],
            false,
        );
        assert!(!root.join("first.png").exists());
    }
    let original = read("new.obj");
    run(&["remesh", "box.obj", "new.obj", "--resolution", "6"], false);
    assert_eq!(read("new.obj"), original);
    run(&["card", "box.obj", "skip.png", "--dry-run"], true);
    assert!(!root.join("skip.png").exists());
}

#[test]
fn gltf_leaf_card_preserves_srgb_and_cuts_out_transparent_texels() {
    use serde_json::json;
    use space3d_assets::edit::{mesh::to_gltf, texture::encode_png};
    use space3d_core::ImageData;
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let mut image = ImageData::filled(4, 4, [20, 165, 42, 255]);
    for y in 1..3 {
        for x in 1..3 {
            image.set(x, y, [200, 50, 20, 90]);
        }
    }
    fs::write(root.join("leaf.png"), encode_png(&image).unwrap()).unwrap();
    let mut scene: serde_json::Value = serde_json::from_str(&to_gltf(&MeshData::plane(2.))).unwrap();
    scene["images"] = json!([{"uri":"leaf.png"}]);
    scene["textures"] = json!([{"source":0}]);
    scene["materials"] = json!([{
        "alphaMode":"MASK", "alphaCutoff":0.5,
        "pbrMetallicRoughness":{"baseColorTexture":{"index":0}}
    }]);
    scene["meshes"][0]["primitives"][0]["material"] = json!(0);
    fs::write(root.join("leaf.gltf"), scene.to_string()).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_space3d"))
        .current_dir(root)
        .args([
            "mesh",
            "card",
            "leaf.gltf",
            "leaf-card.png",
            "--size",
            "64",
            "--eye",
            "0",
            "1",
            "0",
        ])
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let image = decode_image(&fs::read(root.join("leaf-card.png")).unwrap()).unwrap();
    assert_eq!(image.get(32, 32), [0; 4]);
    assert_eq!(image.get(8, 32), [20, 165, 42, 255]);
}
