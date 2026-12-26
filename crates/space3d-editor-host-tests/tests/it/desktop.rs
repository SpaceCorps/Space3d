//! The editor of the desktop, on a scene that the game loaded by itself: as the templates start it.

use crate::repeated_ids::{SAYS, TREES};
use crate::{COMMAND_KEY, LEVEL};
use space3d_core::hecs::Entity;
use space3d_core::{App, Name, Parent, Stage};
use space3d_editor::{EditorPlugin, EditorState};
use space3d_level::load_level;
use space3d_platform::{Input, InputPlugin, KeyCode};
use space3d_scene::StableId;
use space3d_ui::{UiPlugin, UiTheme};
use std::collections::HashSet;
use std::path::PathBuf;

struct Desktop {
    app: App,
    file: PathBuf,
    _dir: tempfile::TempDir,
}

impl Desktop {
    /// Before its first frame: the game loads `level` when it starts, and `file` is in the scene's file.
    fn new(level: &'static str, file: Option<&str>) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("scene.ron");
        if let Some(text) = file {
            std::fs::write(&path, text).unwrap();
        }
        let mut app = App::new();
        app.add_plugin(InputPlugin);
        app.add_plugin(UiPlugin {
            install_tracing: false,
            fallback_size: (1280, 720),
            ..UiPlugin::deterministic()
        });
        app.insert_resource(UiTheme::compact());
        app.add_plugin(EditorPlugin {
            scene_path: path.to_string_lossy().into_owned(),
            ..EditorPlugin::default()
        });
        app.add_system(Stage::Startup, move |ctx| {
            load_level(ctx, level).unwrap();
        });
        Self {
            app,
            file: path,
            _dir: dir,
        }
    }

    /// After its start, with a file that says the same as the game.
    fn started(level: &'static str) -> Self {
        let mut desktop = Self::new(level, Some(level));
        desktop.settle();
        desktop
    }

    /// Until no file is being read or written.
    fn settle(&mut self) {
        let since = std::time::Instant::now();
        self.app.step_ticks(1);
        while self.app.resources.expect::<EditorState>().io_pending() {
            assert!(since.elapsed().as_secs() < 30, "not done in 30 seconds");
            std::thread::sleep(std::time::Duration::from_millis(2));
            self.app.step_ticks(1);
        }
    }

    fn press(&mut self, command: bool, key: KeyCode) {
        let input = self.app.resources.expect_mut::<Input>();
        if command {
            input.inject_key_down(COMMAND_KEY);
        }
        input.inject_key_tap(key);
        self.app.step_ticks(1);
        if command {
            self.app.resources.expect_mut::<Input>().inject_key_up(COMMAND_KEY);
        }
        self.settle();
    }

    fn save(&mut self) -> String {
        self.press(true, KeyCode::KeyS);
        self.status()
    }

    fn open(&mut self) -> String {
        self.press(true, KeyCode::KeyO);
        self.status()
    }

    fn status(&self) -> String {
        self.app.resources.expect::<EditorState>().status().to_owned()
    }

    fn text(&self) -> String {
        std::fs::read_to_string(&self.file).unwrap()
    }

    fn entity(&self, name: &str) -> Entity {
        let world = &self.app.world;
        let found = world
            .query::<(Entity, &Name)>()
            .iter()
            .find(|(_, n)| n.0 == name)
            .map(|(e, _)| e);
        found.unwrap_or_else(|| panic!("no {name}"))
    }

    fn select(&mut self, name: &str) {
        let e = self.entity(name);
        self.app.resources.expect_mut::<EditorState>().select(Some(e));
    }

    fn names(&self) -> Vec<String> {
        let mut names: Vec<String> = self.app.world.query::<&Name>().iter().map(|n| n.0.clone()).collect();
        names.sort();
        names
    }

    fn ids(&self) -> HashSet<StableId> {
        self.app.world.query::<&StableId>().iter().copied().collect()
    }
}

#[test]
fn entities_with_one_id_get_ids_of_their_own_at_the_start() {
    let desktop = Desktop::started(TREES);
    assert_eq!(desktop.status(), format!("{}: {SAYS}", desktop.file.display()));
    assert_eq!(desktop.ids().len(), 3);
    let id = |name| *desktop.app.world.get::<&StableId>(desktop.entity(name)).unwrap();
    assert_eq!(id("elm"), StableId::from_u128(1));
    let nest = desktop.app.world.get::<&Parent>(desktop.entity("nest")).unwrap().0;
    assert_eq!(nest, desktop.entity("elm"));

    // Without a file it is told too.
    let mut desktop = Desktop::new(TREES, None);
    desktop.settle();
    assert_eq!(desktop.status(), SAYS);
}

#[test]
fn delete_takes_the_one_that_is_selected_and_undo_brings_it_back() {
    for (which, left) in [("oak", vec!["elm", "nest"]), ("elm", vec!["oak"])] {
        let mut desktop = Desktop::started(TREES);
        desktop.select(which);
        desktop.press(false, KeyCode::Delete);
        assert_eq!(desktop.names(), left, "without {which}");
        desktop.press(true, KeyCode::KeyZ);
        assert_eq!(desktop.names(), ["elm", "nest", "oak"], "{which} back");
    }
}

#[test]
fn open_does_the_same() {
    let mut desktop = Desktop::new(LEVEL, Some(TREES));
    desktop.settle();
    let status = desktop.open();
    assert!(status.ends_with(&format!("(3 entities) · {SAYS}")), "{status}");
    assert_eq!((desktop.names().len(), desktop.ids().len()), (3, 3));
}

/// The camera is in something that is not there.
fn adrift() -> String {
    LEVEL.replace(
        r#""Name": "camera","#,
        r#""Name": "camera", "Parent": "00000000-0000-0000-0000-000000000009","#,
    )
}

#[test]
fn a_parent_that_is_not_there_is_told_at_the_start() {
    let level: &'static str = adrift().leak();
    let mut desktop = Desktop::started(level);
    let says = "camera was in something that is not in the file (00000000-0000-0000-0000-000000000009), \
                and is at the top level now";
    assert_eq!(desktop.status(), format!("{}: {says}", desktop.file.display()));
    let status = desktop.save();
    assert!(status.starts_with("saved "), "{status}");
}

#[test]
fn the_status_says_when_there_is_more() {
    let level = TREES.replace(
        r#""Name": "oak","#,
        r#""Name": "oak", "Parent": "00000000-0000-0000-0000-000000000009","#,
    );
    let desktop = Desktop::started(level.leak());
    let says = format!("{}: {SAYS} · and 1 more, see the console", desktop.file.display());
    assert_eq!(desktop.status(), says);
}

#[test]
fn a_file_of_another_scene_says_nothing_of_this_one() {
    let mut desktop = Desktop::new(TREES_APART, Some(&adrift()));
    desktop.settle();
    assert_eq!(desktop.status(), "");
}

/// A scene with none of the ids of [`LEVEL`].
const TREES_APART: &str = r#"(entities: [
    (id: "00000000-0000-0000-0000-000000000021", components: {"Name": "oak"}),
])"#;

#[test]
fn a_file_with_something_unknown_is_not_saved_over() {
    for (newer, says) in [
        (
            LEVEL.replace(r#""Tags": ["mover"],"#, r#""Tags": ["mover"], "Enemy": {"health": 3},"#),
            "unknown component `Enemy`",
        ),
        (
            LEVEL.replace(r#""intensity": 2.0"#, r#""intensity": 2.0, "angle": 0"#),
            "DirectionalLight: this editor does not know `angle`",
        ),
    ] {
        // The game does without it.
        let newer: &'static str = newer.leak();
        let mut desktop = Desktop::started(newer);
        assert_eq!(desktop.names(), ["camera", "player", "sun"]);
        let path = desktop.file.display().to_string();
        let status = desktop.status();
        assert!(
            status.starts_with(&format!("{path} cannot be saved: {says}")),
            "{status}"
        );
        for opened in [false, true] {
            if opened {
                let status = desktop.open();
                assert!(status.starts_with(&format!("load failed: {path}: {says}")), "{status}");
            }
            let status = desktop.save();
            assert!(status.starts_with(&format!("not saved: {path}: {says}")), "{status}");
            assert_eq!(desktop.text(), newer);
        }
        assert_eq!(desktop.names(), ["camera", "player", "sun"], "the scene stays");

        // To another file it can go.
        let other = desktop.file.with_file_name("other.ron");
        let state = desktop.app.resources.expect_mut::<EditorState>();
        state.scene_path = other.to_string_lossy().into_owned();
        let status = desktop.save();
        assert!(status.starts_with("saved ") && other.exists(), "{status}");
        assert_eq!(desktop.text(), newer);

        // And to this one when it is mended.
        let state = desktop.app.resources.expect_mut::<EditorState>();
        state.scene_path = path.clone();
        std::fs::write(&desktop.file, LEVEL).unwrap();
        let status = desktop.open();
        assert!(status.starts_with("loaded "), "{status}");
        let status = desktop.save();
        assert!(status.starts_with("saved "), "{status}");
    }
}

#[test]
fn a_file_that_makes_no_sense_is_not_saved_over() {
    let mut desktop = Desktop::new(LEVEL, Some("(entities: ["));
    desktop.settle();
    let status = desktop.save();
    assert!(status.starts_with("not saved: "), "{status}");
    assert_eq!(desktop.text(), "(entities: [");
}

#[test]
fn a_save_in_the_first_moment_waits_for_the_file() {
    let newer: &'static str = LEVEL
        .replace(r#""intensity": 2.0"#, r#""intensity": 2.0, "angle": 0"#)
        .leak();
    let mut desktop = Desktop::new(newer, Some(newer));
    let status = desktop.save();
    assert!(status.starts_with("not saved: "), "{status}");
    assert_eq!(desktop.text(), newer);

    let mut desktop = Desktop::new(LEVEL, Some(LEVEL));
    let status = desktop.save();
    assert!(status.starts_with("saved "), "{status}");
    assert!(desktop.text().contains("player"));
}

#[test]
fn the_first_save_makes_the_file() {
    let mut desktop = Desktop::new(LEVEL, None);
    desktop.settle();
    assert_eq!(desktop.status(), "");
    let status = desktop.save();
    assert!(status.starts_with("saved "), "{status}");
    assert!(desktop.text().contains("player"));
}
