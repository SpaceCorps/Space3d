//! Binary-level tests. No external files or network required.
use serde_json::{Value, json};
use std::path::Path;
use std::process::Command;

fn run(root: &Path, args: &[&str], ok: bool) -> Value {
    let output = Command::new(env!("CARGO_BIN_EXE_space3d"))
        .arg("-C")
        .arg(root)
        .args(["assets", "--json"])
        .args(args)
        .output()
        .unwrap();
    assert_eq!(
        output.status.success(),
        ok,
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).unwrap()
}

#[test]
fn discovery_and_planning_work_offline() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let sources = run(root, &["sources"], true);
    for kind in ["model", "sound"] {
        assert!(
            sources["sources"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|s| s["kind"] == kind)
                .count()
                >= 2
        );
    }
    let page = run(
        root,
        &[
            "browse", "TREE", "--source", "nature", "--kind", "model", "--limit", "1", "--offset", "1",
        ],
        true,
    );
    assert_eq!(page["items"].as_array().unwrap().len(), 1);
    assert_eq!(page["items"][0]["id"], "nature-tree-palm");
    let search = run(
        root,
        &["search", "wood TinyWorlds", "--format", "ogg", "--max-bytes", "10000"],
        true,
    );
    assert_eq!(search["items"][0]["id"], "sfx-oga-footsteps-wood01");
    let plan = run(root, &["fetch", "khronos-avocado", "--dry-run"], true);
    let details = run(root, &["show", "khronos-avocado"], true);
    assert_eq!(plan["status"], "planned");
    assert_eq!(plan["asset"], details["asset"]);
    assert!(
        plan["asset"]["evidence"]
            .as_str()
            .unwrap()
            .ends_with("Models/Avocado/README.md")
    );
    assert_eq!(run(root, &["verify"], true)["checked"], 0);
    assert_eq!(run(root, &["credits"], true), json!([]));
    assert!(
        run(root, &["guide"], true)["guide"]
            .as_str()
            .unwrap()
            .contains("silhouette")
    );
    assert_eq!(std::fs::read_dir(root).unwrap().count(), 0);
}

#[test]
fn counts_indexed_and_unindexed_triangles_and_applies_budgets() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let mut doc = json!({
        "asset":{"version":"2.0"},
        "buffers":[{"byteLength":60}],
        "bufferViews":[{"buffer":0,"byteLength":48},{"buffer":0,"byteOffset":48,"byteLength":12}],
        "accessors":[
            {"bufferView":0,"componentType":5126,"count":4,"type":"VEC3","min":[0,0,0],"max":[1,1,1]},
            {"bufferView":1,"componentType":5123,"count":6,"type":"SCALAR"}
        ],
        "meshes":[{"primitives":[{"attributes":{"POSITION":0},"indices":1},{"attributes":{"POSITION":0},"mode":5}]}]
    })
    .to_string();
    while !doc.len().is_multiple_of(4) {
        doc.push(' ');
    }
    let mut data = b"glTF".to_vec();
    for n in [2, 28 + doc.len() as u32 + 60, doc.len() as u32] {
        data.extend(n.to_le_bytes());
    }
    data.extend(b"JSON");
    data.extend(doc.as_bytes());
    data.extend(60u32.to_le_bytes());
    data.extend(b"BIN\0");
    data.extend([0; 60]);
    std::fs::write(root.join("test.glb"), data).unwrap();
    let result = run(root, &["inspect", "test.glb", "--max-triangles", "4"], true);
    assert_eq!(result["model"]["triangles"], 4);
    let bad = run(
        root,
        &["inspect", "test.glb", "--max-triangles", "3", "--max-bytes", "1"],
        false,
    );
    assert_eq!(bad["exceeded"], json!(["bytes", "triangles"]));
}

#[test]
fn invalid_inputs_fail_cleanly() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("bad.glb"), b"glTF").unwrap();
    for args in [
        &["fetch", "../bad"][..],
        &["inspect", "bad.glb"],
        &["search", "--limit", "0"],
        &["browse", "--source", "missing"],
    ] {
        let output = Command::new(env!("CARGO_BIN_EXE_space3d"))
            .current_dir(dir.path())
            .arg("assets")
            .args(args)
            .output()
            .unwrap();
        assert_eq!(
            output.status.code(),
            Some(if args.contains(&"--limit") { 2 } else { 1 })
        );
        assert!(!output.stderr.is_empty());
    }
}
