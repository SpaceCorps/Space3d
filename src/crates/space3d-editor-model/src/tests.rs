use super::*;

#[test]
fn ops_undo_and_selection() {
    let mut e = ModelEditor::default();
    assert_eq!(e.mesh().triangle_count(), 12);
    e.run_op("subdivide").unwrap();
    assert_eq!(e.mesh().triangle_count(), 48);
    let top = faces_facing(e.mesh(), Vec3::Y).len();
    assert_eq!(top, 8);
    e.run_op("extrude").unwrap();
    assert!(e.mesh().triangle_count() > 48);
    e.params.scale = Vec3::splat(2.0);
    e.run_op("transform").unwrap();
    e.run_op("weld").unwrap();
    e.run_op("uv_box").unwrap();
    e.run_op("decimate").unwrap();
    e.run_op("smooth_normals").unwrap();
    assert!(e.run_op("nope").is_err());
    for _ in 0..7 {
        assert!(e.undo());
    }
    assert_eq!(e.mesh().triangle_count(), 12);
    assert!(e.redo());
    assert_eq!(e.mesh().triangle_count(), 48);
}

#[test]
fn paint_stroke_is_one_step() {
    let mut e = ModelEditor::default();
    let hit = raycast_mesh(e.mesh(), Vec3::new(0.0, 0.0, 5.0), Vec3::NEG_Z).expect("hits the cube");
    assert!((hit - 4.5).abs() < 1e-4);
    assert!(raycast_mesh(e.mesh(), Vec3::new(5.0, 5.0, 5.0), Vec3::Z).is_none());
    e.params.paint_color = [1.0, 0.0, 0.0, 1.0];
    e.params.paint_strength = 1.0;
    e.params.paint_radius = 0.8;
    assert!(e.paint_at(Vec3::new(0.5, 0.5, 0.5)) > 0);
    e.paint_at(Vec3::new(-0.5, 0.5, 0.5));
    e.end_paint();
    assert_eq!(e.mesh().colors.len(), e.mesh().positions.len());
    e.undo();
    assert!(e.mesh().colors.is_empty(), "stroke undone in one step");
}

#[test]
fn face_selection_drives_extrude() {
    let mut e = ModelEditor::default();
    let (_, front) = raycast_mesh_face(e.mesh(), Vec3::new(0.2, 0.1, 5.0), Vec3::NEG_Z).unwrap();
    assert!(faces_facing(e.mesh(), Vec3::Z).contains(&front));
    assert!(e.toggle_face(front));
    assert!(!e.toggle_face(front), "second click deselects");
    assert!(!e.toggle_face(999), "out of range");
    e.toggle_face(front);
    // One triangle: 3 boundary edges → 6 side triangles; the cap keeps its index.
    e.run_op("extrude").unwrap();
    assert_eq!(e.mesh().triangle_count(), 12 + 6);
    assert_eq!(e.selected_faces().iter().copied().collect::<Vec<_>>(), vec![front]);
    // Topology changes clear the selection; undo past a triangle-count change too.
    e.run_op("subdivide").unwrap();
    assert!(e.selected_faces().is_empty());
    e.select_facing(Axis::PosY);
    let up = faces_facing(e.mesh(), Vec3::Y).len();
    assert!(up >= 8);
    assert_eq!(e.selected_faces().len(), up);
    assert!(e.undo());
    assert!(e.selected_faces().is_empty());
    // Picking through the preview camera hits the model.
    assert!(e.pick_face([0.5, 0.5]).is_some());
    assert_eq!(e.pick_face([0.0, 0.0]), None);
}

fn settle(e: &mut ModelEditor) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
    while std::time::Instant::now() < deadline {
        e.poll_io();
        if !e.is_busy() && !e.io_pending() {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    panic!("background work did not finish: {}", e.status());
}

#[test]
fn background_ops_commit_one_undo_step() {
    let mut e = ModelEditor::default();
    e.run_op_async("subdivide");
    assert!(e.is_busy());
    assert!(e.run_op("weld").is_err(), "one operation at a time");
    assert!(!e.undo());
    settle(&mut e);
    assert_eq!(e.mesh().triangle_count(), 48);
    assert_eq!(e.status(), "subdivided");
    e.run_op_async("nope");
    settle(&mut e);
    assert!(e.status().contains("unknown operation"));
    assert!(e.undo());
    assert_eq!(e.mesh().triangle_count(), 12);
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn export_and_reopen_in_background() {
    let dir = tempfile::tempdir().unwrap();
    let mut e = ModelEditor::default();
    e.set_mesh(MeshData::sphere(1.0, 8, 6));
    let tris = e.mesh().triangle_count();
    for ext in ["obj", "gltf"] {
        e.export_path = dir.path().join(format!("m.{ext}")).to_string_lossy().into_owned();
        e.export();
        settle(&mut e);
        assert!(e.status().starts_with("saved"), "{}", e.status());
    }
    let gltf = std::fs::read_to_string(dir.path().join("m.gltf")).unwrap();
    assert!(gltf.contains("\"asset\""));
    e.set_mesh(MeshData::cube(1.0));
    e.path = dir.path().join("m.obj").to_string_lossy().into_owned();
    e.open();
    settle(&mut e);
    assert!(e.status().starts_with("opened"), "{}", e.status());
    assert_eq!(e.mesh().triangle_count(), tris);
    e.path = dir.path().join("missing.obj").to_string_lossy().into_owned();
    e.open();
    settle(&mut e);
    assert!(e.status().contains("missing.obj"));
}

#[test]
fn opens_exported_obj() {
    let mut e = ModelEditor::default();
    let obj = ops::to_obj(&MeshData::sphere(1.0, 8, 6));
    e.open_file("x.obj", obj.as_bytes()).unwrap();
    assert!(e.mesh().triangle_count() > 12);
    assert!(e.open_file("x.fbx", b"").is_err());
}

#[test]
fn preview_resources_follow_the_window_lifetime() {
    let mut model = ModelEditor::default();
    let mut world = World::new();
    let mut resources = Resources::default();
    let ctx = egui::Context::default();
    resources.init::<RenderAssets>();

    // Opening again recreates the preview. Repeated frames must not duplicate it.
    for _ in 0..2 {
        model.open = true;
        model.sync_preview(&mut world, &mut resources, &ctx);
        let image = model.preview_texture().unwrap();
        model.sync_preview(&mut world, &mut resources, &ctx);
        assert_eq!(model.preview_texture(), Some(image));
        assert_eq!(world.len(), 3);
        assert_eq!(resources.expect::<UiTextures>().len(), 1);
        assert_eq!(resources.expect::<RenderAssets>().mesh_count(), 1);
        assert_eq!(resources.expect::<RenderAssets>().texture_count(), 1);

        model.open = false;
        model.sync_preview(&mut world, &mut resources, &ctx);
        assert!(model.preview_texture().is_none());
        assert!(world.is_empty());
        assert!(resources.expect::<UiTextures>().is_empty());
        assert_eq!(resources.expect::<RenderAssets>().mesh_count(), 0);
        assert_eq!(resources.expect::<RenderAssets>().texture_count(), 0);
    }
}
