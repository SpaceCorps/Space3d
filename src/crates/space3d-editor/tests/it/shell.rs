//! The editor shell: dock layout (saved and restored), the panel API, multi-selection, rename,
//! play / stop with state restore and project settings. Most tests need no GPU (egui runs
//! without a renderer); the screenshot test skips without an adapter.

use space3d_core::prelude::*;
use space3d_editor::*;
use space3d_platform::{Input, InputPlugin, KeyCode};
use space3d_render::*;
use space3d_ui::{EguiContext, UiTheme, egui};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

const COMMAND: KeyCode = if cfg!(any(target_os = "macos", target_os = "ios")) {
    KeyCode::SuperLeft
} else {
    KeyCode::ControlLeft
};

fn ui_editor(plugin: EditorPlugin, setup: impl FnOnce(&mut App)) -> App {
    let mut app = App::new();
    app.add_plugin(InputPlugin);
    app.add_plugin(space3d_ui::UiPlugin {
        install_tracing: false,
        fallback_size: (1280, 720),
        ..space3d_ui::UiPlugin::deterministic()
    });
    app.insert_resource(UiTheme::compact());
    setup(&mut app);
    app.add_plugin(plugin);
    app
}

fn tap(app: &mut App, modifiers: &[KeyCode], key: KeyCode) {
    let input = app.resources.expect_mut::<Input>();
    for &m in modifiers {
        input.inject_key_down(m);
    }
    input.inject_key_tap(key);
    app.step_ticks(1);
    let input = app.resources.expect_mut::<Input>();
    for &m in modifiers {
        input.inject_key_up(m);
    }
    app.step_ticks(1);
}

fn pump_until(app: &mut App, what: &str, mut done: impl FnMut(&mut App) -> bool) {
    // A time limit, not a count of frames: a file job can take seconds on a loaded machine.
    let deadline = std::time::Instant::now() + Duration::from_secs(60);
    while std::time::Instant::now() < deadline {
        if done(app) {
            return;
        }
        app.update(Duration::from_millis(16));
        std::thread::sleep(Duration::from_millis(2));
    }
    panic!("timed out waiting for {what}");
}

fn named(app: &App, name: &str) -> Option<Entity> {
    app.world
        .query::<(Entity, &Name)>()
        .iter()
        .find(|(_, n)| n.0 == name)
        .map(|(e, _)| e)
}

fn state(app: &mut App) -> &mut EditorState {
    app.resources.expect_mut::<EditorState>()
}

fn select(app: &mut App, entities: &[Entity]) {
    let s = state(app);
    s.selection.set(entities.iter().copied());
    s.selected = s.selection.primary();
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
struct Mover;

#[test]
fn stop_restores_the_scene_from_before_play() {
    let mut app = ui_editor(EditorPlugin::default(), |_| {});
    app.resources
        .expect_mut::<space3d_scene::ComponentRegistry>()
        .register::<Mover>("Mover");
    let cube = app.world.spawn((Name("Cube".into()), Transform::IDENTITY, Mover));
    let doomed = app
        .world
        .spawn((Name("Doomed".into()), Transform::from_xyz(5.0, 0.0, 0.0)));
    app.add_system(Stage::FixedUpdate, |sys| {
        for (t, _) in sys.world.query_mut::<(&mut Transform, &Mover)>() {
            t.translation.x += 1.0;
        }
        let tick = sys.time().tick;
        if tick == 3 {
            sys.world.spawn((Name("Spawned".into()), Transform::IDENTITY));
            let doomed = sys
                .world
                .query::<(Entity, &Name)>()
                .iter()
                .find(|(_, n)| n.0 == "Doomed")
                .map(|(e, _)| e);
            if let Some(d) = doomed {
                sys.world.despawn(d).unwrap();
            }
        }
    });
    app.step_ticks(3);
    assert!(!state(&mut app).is_playing());
    assert_eq!(
        app.world.get::<&Transform>(cube).unwrap().translation.x,
        0.0,
        "paused in edit mode"
    );

    tap(&mut app, &[], KeyCode::Space);
    assert!(state(&mut app).is_playing());
    app.step_ticks(10);
    assert!(app.world.get::<&Transform>(cube).unwrap().translation.x > 5.0);
    assert!(named(&app, "Spawned").is_some());
    assert!(!app.world.contains(doomed));

    // Shift+Space: stop.
    tap(&mut app, &[KeyCode::ShiftLeft], KeyCode::Space);
    assert!(!state(&mut app).is_playing());
    assert_eq!(app.world.get::<&Transform>(cube).unwrap().translation.x, 0.0);
    assert!(
        named(&app, "Spawned").is_none(),
        "entities spawned while playing are gone"
    );
    assert!(
        app.world.contains(doomed),
        "despawned entities come back with their handle"
    );
    assert_eq!(app.world.get::<&Name>(doomed).unwrap().0, "Doomed");
    app.step_ticks(5);
    assert_eq!(
        app.world.get::<&Transform>(cube).unwrap().translation.x,
        0.0,
        "paused after stop"
    );
}

#[test]
fn delete_and_duplicate_act_on_the_whole_selection_in_one_undo_step() {
    let mut app = ui_editor(EditorPlugin::default(), |_| {});
    let a = app.world.spawn((Name("A".into()), Transform::IDENTITY));
    let b = app.world.spawn((Name("B".into()), Transform::IDENTITY));
    let _c = app.world.spawn((Name("C".into()), Transform::IDENTITY, Parent(a)));
    let keep = app.world.spawn((Name("Keep".into()), Transform::IDENTITY));
    app.step_ticks(2);
    select(&mut app, &[a, b]);
    app.step_ticks(1);
    assert_eq!(state(&mut app).selection.len(), 2, "selection survives the frame");

    tap(&mut app, &[], KeyCode::Delete);
    for n in ["A", "B", "C"] {
        assert!(named(&app, n).is_none(), "{n} deleted");
    }
    assert!(app.world.contains(keep));
    assert!(state(&mut app).selection.is_empty());
    assert_eq!(app.resources.expect::<EditorHistory>().undo_len(), 1, "one undo step");

    tap(&mut app, &[COMMAND], KeyCode::KeyZ);
    for n in ["A", "B", "C"] {
        assert!(named(&app, n).is_some(), "{n} restored");
    }
    let (a, b) = (named(&app, "A").unwrap(), named(&app, "B").unwrap());
    let c = named(&app, "C").unwrap();
    assert_eq!(app.world.get::<&Parent>(c).unwrap().0, a, "hierarchy restored");

    select(&mut app, &[a, b]);
    app.step_ticks(1);
    tap(&mut app, &[COMMAND], KeyCode::KeyD);
    assert!(named(&app, "A copy").is_some() && named(&app, "B copy").is_some());
    let s = state(&mut app);
    assert_eq!(s.selection.len(), 2, "the copies are selected");
    assert_eq!(
        app.resources.expect::<EditorHistory>().undo_label(),
        Some("Duplicate 2 entities")
    );
}

#[test]
fn f2_renames_the_selection_in_the_hierarchy_and_undo_restores_the_name() {
    let mut app = ui_editor(EditorPlugin::default(), |_| {});
    let cube = app.world.spawn((Name("Cube".into()), Transform::IDENTITY));
    app.step_ticks(2);
    select(&mut app, &[cube]);
    app.step_ticks(1);
    tap(&mut app, &[], KeyCode::F2);
    app.step_ticks(2);
    // The text field has focus: select all, type the new name, Enter.
    tap(&mut app, &[COMMAND], KeyCode::KeyA);
    app.resources.expect_mut::<Input>().inject_text("Crate");
    app.step_ticks(2);
    tap(&mut app, &[], KeyCode::Enter);
    app.step_ticks(1);
    assert_eq!(app.world.get::<&Name>(cube).unwrap().0, "Crate");
    tap(&mut app, &[COMMAND], KeyCode::KeyZ);
    assert_eq!(app.world.get::<&Name>(cube).unwrap().0, "Cube");
}

#[test]
fn the_dock_layout_is_saved_and_restored() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("editor_layout.json").to_string_lossy().into_owned();
    let plugin = EditorPlugin {
        layout_path: Some(path.clone()),
        project_path: dir.path().join("project.ron").to_string_lossy().into_owned(),
        ..Default::default()
    };
    let mut app = ui_editor(plugin.clone(), |_| {});
    app.step_ticks(3);
    {
        let layout = &state(&mut app).layout;
        assert_eq!(layout.find(panels::builtin::HIERARCHY), Some(DockArea::Left));
        assert_eq!(layout.find(panels::builtin::INSPECTOR), Some(DockArea::Right));
        assert_eq!(layout.find(panels::builtin::CONSOLE), Some(DockArea::Bottom));
    }
    let layout = &mut state(&mut app).layout;
    layout.move_tab(panels::builtin::CONSOLE, DockArea::Left, None);
    layout.close(panels::builtin::HISTORY);
    pump_until(&mut app, "the layout file", |app| {
        std::fs::read_to_string(&path).is_ok_and(|t| t.contains("editor.console"))
            && !app.resources.expect::<EditorState>().layout_io_pending()
    });
    let saved = state(&mut app).layout.clone();
    drop(app);

    let mut again = ui_editor(plugin, |_| {});
    pump_until(&mut again, "the layout to load", |app| {
        app.resources
            .expect::<EditorState>()
            .layout
            .find(panels::builtin::CONSOLE)
            == Some(DockArea::Left)
    });
    let layout = &state(&mut again).layout;
    assert_eq!(layout, &saved);
    assert!(!layout.is_open(panels::builtin::HISTORY), "closed tabs stay closed");
    // The left area shows the console now (it was moved there and made active).
    assert_eq!(
        layout.active_tab(DockArea::Left, |_| true),
        Some(panels::builtin::CONSOLE)
    );
}

struct CountPanel {
    draws: Arc<AtomicUsize>,
    updates: Arc<AtomicUsize>,
    pick: Option<Entity>,
}

impl EditorPanel for CountPanel {
    fn id(&self) -> &str {
        "test.count"
    }
    fn title(&self) -> String {
        "Counter".into()
    }
    fn default_area(&self) -> DockArea {
        DockArea::Bottom
    }
    fn ui(&mut self, ui: &mut egui::Ui, cx: &mut PanelCtx) {
        self.draws.fetch_add(1, Ordering::SeqCst);
        ui.label(format!("{} entities", cx.world.len()));
        if let Some(e) = self.pick.take() {
            cx.selection.set_single(e);
            cx.set_status("picked by the panel");
            // An undoable edit through the history.
            let id = components::ensure_stable_id(cx.world, e).unwrap();
            cx.execute(EditCommand::set(
                "Panel rename",
                id,
                Some(Name("Cube".into())),
                Some(Name("Panel cube".into())),
            ));
        }
    }
    fn update(&mut self, _cx: &mut PanelCtx) {
        self.updates.fetch_add(1, Ordering::SeqCst);
    }
}

#[test]
fn panels_added_through_the_api_dock_draw_and_edit() {
    let draws = Arc::new(AtomicUsize::new(0));
    let updates = Arc::new(AtomicUsize::new(0));
    let mut cube = None;
    let mut app = ui_editor(EditorPlugin::default(), |app| {
        cube = Some(app.world.spawn((Name("Cube".into()), Transform::IDENTITY)));
        app.add_editor_panel(CountPanel {
            draws: draws.clone(),
            updates: updates.clone(),
            pick: cube,
        });
    });
    let cube = cube.unwrap();
    app.step_ticks(3);
    assert_eq!(state(&mut app).layout.find("test.count"), Some(DockArea::Bottom));
    assert!(updates.load(Ordering::SeqCst) >= 3, "update runs every frame");
    assert_eq!(draws.load(Ordering::SeqCst), 0, "not the active bottom tab yet");

    state(&mut app).layout.activate("test.count");
    app.step_ticks(2);
    assert!(draws.load(Ordering::SeqCst) >= 1);
    let s = state(&mut app);
    assert_eq!(s.selected, Some(cube), "the panel's selection reaches the editor");
    assert_eq!(s.status(), "picked by the panel");
    assert_eq!(app.world.get::<&Name>(cube).unwrap().0, "Panel cube");
    tap(&mut app, &[COMMAND], KeyCode::KeyZ);
    assert_eq!(app.world.get::<&Name>(cube).unwrap().0, "Cube", "panel edits undo");

    // Floating: the panel gets its own window and still draws.
    state(&mut app).layout.move_tab("test.count", DockArea::Floating, None);
    let before = draws.load(Ordering::SeqCst);
    app.step_ticks(3);
    assert!(draws.load(Ordering::SeqCst) > before);
    let ctx = app.resources.expect::<EguiContext>().ctx().clone();
    let window = ctx.memory(|m| m.area_rect(egui::Id::unique(("space3d_dock_float", "test.count"))));
    assert!(window.is_some(), "floating window shown");
    // Close it from the layout: no more draws, updates go on.
    state(&mut app).layout.close("test.count");
    app.step_ticks(1);
    let (d, u) = (draws.load(Ordering::SeqCst), updates.load(Ordering::SeqCst));
    app.step_ticks(3);
    assert_eq!(draws.load(Ordering::SeqCst), d);
    assert!(updates.load(Ordering::SeqCst) > u);
}

#[test]
fn project_settings_load_and_set_the_tick_rate() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("project.ron");
    let settings = ProjectSettings {
        name: "Test project".into(),
        tick_hz: 30.0,
        ..Default::default()
    };
    std::fs::write(&path, settings.to_ron().unwrap()).unwrap();
    let plugin = EditorPlugin {
        project_path: path.to_string_lossy().into_owned(),
        ..Default::default()
    };
    let mut app = ui_editor(plugin, |_| {});
    pump_until(&mut app, "project settings", |app| {
        app.resources.expect::<EditorState>().project.name == "Test project"
    });
    app.step_ticks(1);
    assert_eq!(app.resources.expect::<TickRate>().hz, 30.0);
    assert_eq!(app.resources.expect::<Time>().fixed_delta, TickRate::new(30.0).step());
}

/// The editor with the bottom dock and a two-entity selection, for review
/// (`SPACE3D_EDITOR_SNAPSHOT_DIR`): the docks cover the scene's clear color, the viewport shows it.
#[test]
fn dock_layout_screenshot() {
    let config = EditorConfig {
        headless: Some((1280, 720)),
        ..EditorConfig::new("test")
    }
    .with_setup(|app: &mut App| {
        app.world.spawn((
            Name("Main camera".into()),
            Transform::from_xyz(0.0, 0.0, 6.0).looking_at(Vec3::ZERO, Vec3::Y),
            Camera3d::default().with_clear_color(Vec4::new(0.0, 0.0, 1.0, 1.0)),
        ));
        for (i, x) in [-1.5f32, 1.5].into_iter().enumerate() {
            app.world.spawn((
                Name(format!("Cube {i}")),
                Transform::from_xyz(x, 0.0, 0.0),
                MeshSource::Cube { size: 1.0 },
                Material::unlit(Vec4::new(1.0, 1.0, 0.0, 1.0)),
            ));
        }
    });
    let mut app = editor_app(&config);
    if !app.resources.contains::<Renderer>() {
        eprintln!("skipping GPU test: no adapter available");
        return;
    }
    app.step_ticks(3);
    let (a, b) = (named(&app, "Cube 0").unwrap(), named(&app, "Cube 1").unwrap());
    select(&mut app, &[a, b]);
    app.step_ticks(4);
    let img = render_to_image(&mut app).expect("capture");
    if let Ok(dir) = std::env::var("SPACE3D_EDITOR_SNAPSHOT_DIR") {
        let png = space3d_assets::edit::texture::encode_png(&img).unwrap();
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(format!("{dir}/editor_dock.png"), png).unwrap();
    }
    let ctx = app.resources.expect::<EguiContext>().ctx().clone();
    let ppp = ctx.pixels_per_point();
    // (The id of a panel is made from that of the `Ui` it is in, the first root one.)
    let id = egui::Id::unique(("space3d_root_ui", 1_u64)).with("space3d_editor_bottom");
    let bottom = egui::containers::panel::PanelState::load(&ctx, id)
        .expect("bottom dock shown")
        .outer_rect;
    let blue = |p: [u8; 4]| p == [0, 0, 255, 255];
    let mut in_bottom = 0;
    let mut above = 0;
    for y in 0..img.height {
        for x in (0..img.width).step_by(4) {
            let p = egui::pos2(x as f32 / ppp, y as f32 / ppp);
            if blue(img.get(x, y)) {
                if bottom.contains(p) {
                    in_bottom += 1;
                } else if p.y < bottom.top() {
                    above += 1;
                }
            }
        }
    }
    assert_eq!(in_bottom, 0, "the bottom dock covers the scene");
    assert!(above > 1000, "the viewport shows the scene");
}

#[test]
fn the_script_graph_is_a_dock_tab_that_owns_keys_under_the_pointer() {
    let mut app = ui_editor(EditorPlugin::default(), |_| {});
    let a = app.world.spawn((Name("A".into()), Transform::IDENTITY));
    app.step_ticks(2);
    let id = GraphEditor::PANEL_ID;
    assert_eq!(
        state(&mut app).layout.find(id),
        Some(DockArea::Bottom),
        "docked at the bottom"
    );

    // F6 closes and reopens (and shows) the tab.
    tap(&mut app, &[], KeyCode::F6);
    assert!(!state(&mut app).layout.is_open(id), "F6 closes the tab");
    tap(&mut app, &[], KeyCode::F6);
    assert_eq!(state(&mut app).layout.active_tab(DockArea::Bottom, |_| true), Some(id));

    // Delete with the pointer over the graph: the canvas's key, the scene is untouched.
    select(&mut app, &[a]);
    app.resources
        .expect_mut::<Input>()
        .inject_mouse_move(Vec2::new(900.0, 650.0));
    app.step_ticks(2);
    tap(&mut app, &[], KeyCode::Delete);
    assert!(
        app.world.contains(a),
        "Delete over the graph does not delete the entity"
    );

    // Over the viewport it deletes the selection again.
    app.resources
        .expect_mut::<Input>()
        .inject_mouse_move(Vec2::new(640.0, 300.0));
    app.step_ticks(2);
    tap(&mut app, &[], KeyCode::Delete);
    assert!(!app.world.contains(a), "Delete over the viewport deletes the selection");
}
