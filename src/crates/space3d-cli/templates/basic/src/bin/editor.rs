//! The Space3d editor on this game's level, `assets/scene.ron`: hierarchy, inspector, gizmos,
//! play / pause / step, save, texture and model editors.
//!
//! ```text
//! space3d editor          # = cargo run --bin editor
//! ```

use space3d::prelude::*;

fn main() {
    let config = EditorConfig {
        scene_path: "assets/scene.ron".into(),
        ..EditorConfig::new("{{title}} — editor")
    };
    run_editor(config.with_setup({{crate_name}}::editor_scene));
}
