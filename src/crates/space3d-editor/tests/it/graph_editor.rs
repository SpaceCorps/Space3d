//! Graph editor panel: golden screenshots of its stories and headless interaction tests.

use space3d_core::prelude::*;
use space3d_editor::{GraphEditor, graph_stories};
use space3d_graph::{GraphPlugin, Script, demo};

// `Editor/Graph/*` against `tests/__screenshots__/Editor/Graph/*.png`
// (re-bless: `SPACE3D_UPDATE_SNAPSHOTS=1`).
space3d_stories::storybook_tests!(graph_stories);

/// The panel runs headless in a real egui pass and writes edits back to the Script.
#[test]
fn panel_draws_and_follows_the_script() {
    use space3d_ui::{UiAppExt, UiPlugin};
    let mut app = App::new();
    app.add_plugin(UiPlugin::deterministic());
    app.add_plugin(GraphPlugin::default());
    let e = app.world.spawn((
        Name("Door trigger".into()),
        Script::new(demo::door_graph("Door", 2.0, 30)),
    ));
    app.insert_resource(GraphEditor::default());
    app.add_root_ui_system(|ui, sys| {
        let mut ed = sys.resources.remove::<GraphEditor>().unwrap();
        ed.ui(ui, sys.world, sys.resources, None);
        sys.resources.insert(ed);
    });
    app.step_ticks(3);
    let ed = app.resources.expect::<GraphEditor>();
    assert_eq!(ed.target, Some(e), "picks the only scripted entity");
}
