use super::*;

const OBJ: &str = "v 0 0 0\nv 1 0 0\nv 0 1 0\nv 0 0 1\nf 1 2 3\nf 1 3 4\n";

fn png(w: u32, h: u32) -> Vec<u8> {
    space3d_assets::edit::texture::encode_png(&ImageData::filled(w, h, [200, 40, 40, 255])).unwrap()
}

#[test]
fn kinds_by_extension() {
    let k = |p: &str| AssetKind::of_path(Path::new(p));
    assert_eq!(k("a/tree.OBJ"), AssetKind::Mesh);
    assert_eq!(k("x.gltf"), AssetKind::Mesh);
    assert_eq!(k("x.glb"), AssetKind::Mesh);
    assert_eq!(k("x.png"), AssetKind::Texture);
    assert_eq!(k("x.JPEG"), AssetKind::Texture);
    assert_eq!(k("x.jpg"), AssetKind::Texture);
    assert_eq!(k("tree.prefab.ron"), AssetKind::Prefab);
    assert_eq!(k("tower.PREFAB.JSON"), AssetKind::Prefab);
    assert_eq!(k("tower.prefab.ron.png"), AssetKind::Texture);
    assert_eq!(k("level.ron"), AssetKind::Scene);
    assert_eq!(k("level.json"), AssetKind::Scene);
    assert_eq!(k("notes.txt"), AssetKind::Other);
    assert_eq!(k("Makefile"), AssetKind::Other);
    assert_eq!(AssetDrag::from_path("a/b.glb").kind, AssetKind::Mesh);
}

#[test]
fn scans_folders_first_sorted_and_skips_hidden() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir(dir.path().join("models")).unwrap();
    std::fs::write(dir.path().join("b.png"), png(2, 2)).unwrap();
    std::fs::write(dir.path().join("A.obj"), OBJ).unwrap();
    std::fs::write(dir.path().join("t.prefab.ron"), "[]").unwrap();
    std::fs::write(dir.path().join(".hidden"), "").unwrap();
    let entries = scan_dir_task(dir.path().to_path_buf()).block().unwrap().unwrap();
    let names: Vec<(&str, AssetKind)> = entries.iter().map(|e| (e.name.as_str(), e.kind)).collect();
    assert_eq!(
        names,
        [
            ("models", AssetKind::Folder),
            ("A.obj", AssetKind::Mesh),
            ("b.png", AssetKind::Texture),
            ("t.prefab.ron", AssetKind::Prefab),
        ]
    );
    assert!(entries[1].modified.is_some());
    assert!(scan_dir(&dir.path().join("missing")).is_err());

    let mut b = AssetBrowser::new(dir.path());
    b.search = "PNG".into();
    b.entries = entries;
    assert_eq!(b.visible_entries().count(), 1);
    b.open_folder(dir.path().join("models"));
    assert_eq!(b.current(), dir.path().join("models"));
    b.open_folder("/elsewhere");
    assert_eq!(b.current(), dir.path(), "kept inside the root");
}

/// Run the browser in a headless egui context until `done`.
fn run_browser(ctx: &egui::Context, b: &mut AssetBrowser, mut done: impl FnMut(&AssetBrowser) -> bool) {
    // A time limit, not a count of frames: a file job can take seconds on a loaded machine.
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
    while std::time::Instant::now() < deadline {
        let raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(640.0, 400.0))),
            ..Default::default()
        };
        let mut out = ctx.run_ui(raw, |ui| {
            b.ui(ui);
        });
        out.textures_delta.clear();
        if done(b) {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    panic!("browser timed out: {b:?} error {:?}", b.error());
}

#[test]
fn headless_browser_makes_a_thumbnail_texture() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("brick.png"), png(128, 64)).unwrap();
    std::fs::write(dir.path().join("rock.obj"), OBJ).unwrap();
    let ctx = egui::Context::default();
    let mut b = AssetBrowser::new(dir.path());
    run_browser(&ctx, &mut b, |b| b.thumbnail_count() == 1);
    let tex = b.thumbnail(&dir.path().join("brick.png")).expect("thumbnail");
    let size = ctx.tex_manager().read().meta(tex).map(|m| m.resolution);
    assert_eq!(size, Some([64, 32]), "downscaled, aspect kept");
    assert_eq!(b.entries().len(), 2);
    assert!(
        b.thumbnail(&dir.path().join("rock.obj")).is_none(),
        "meshes get drawn icons"
    );

    // A new file appears after a rescan.
    std::fs::write(dir.path().join("level.ron"), "(entities: [])").unwrap();
    b.rescan();
    run_browser(&ctx, &mut b, |b| b.entries().len() == 3);
    assert_eq!(b.thumbnail_count(), 1, "cached thumbnail kept");
}
