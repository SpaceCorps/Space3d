//! Graph editor panel: golden screenshots of its stories and headless interaction tests.

use space3d_core::prelude::*;
use space3d_editor::{GraphEditor, graph_stories};
use space3d_graph::{Graph, GraphPlugin, NodeRegistry, PinRef, Script, demo};

// `Editor/Graph/*` against `tests/__screenshots__/Editor/Graph/*.png`
// (re-bless: `SPACE3D_UPDATE_SNAPSHOTS=1`).
space3d_stories::storybook_tests!(graph_stories);

#[test]
fn connect_checks_types_and_undo_restores() {
    let reg = NodeRegistry::with_builtins();
    let mut g = Graph::new("t");
    let find = g.add_node("entity.find", [0.0, 0.0]);
    let add = g.add_node("math.add", [200.0, 0.0]);
    let br = g.add_node("flow.branch", [200.0, 100.0]);
    let mut ed = GraphEditor::default();
    // entity → float: refused.
    assert!(!ed.connect(&mut g, &reg, PinRef::new(find, "entity"), PinRef::new(add, "a")));
    assert!(ed.status().contains("type mismatch"), "{}", ed.status());
    assert!(g.links.is_empty());
    // bool → bool: fine; a second source replaces the first.
    assert!(ed.connect(&mut g, &reg, PinRef::new(find, "found"), PinRef::new(br, "condition")));
    let gt = g.add_node("logic.greater", [0.0, 100.0]);
    assert!(ed.connect(&mut g, &reg, PinRef::new(gt, "result"), PinRef::new(br, "condition")));
    assert_eq!(g.links.len(), 1);
    assert_eq!(g.links[0].from.node, gt);
    ed.undo(&mut g);
    assert_eq!(g.links[0].from.node, find);
    ed.undo(&mut g);
    assert!(g.links.is_empty());
    ed.redo(&mut g);
    assert_eq!(g.links.len(), 1);
}

#[test]
fn delete_and_add_node_are_undoable() {
    let mut g = demo::score_graph();
    let n = g.nodes.len();
    let mut ed = GraphEditor::default();
    let id = ed.add_node(&mut g, "util.log", [0.0, 0.0].into());
    assert_eq!(g.nodes.len(), n + 1);
    ed.selected = [id, g.nodes[0].id].into();
    ed.delete_selected(&mut g);
    assert_eq!(g.nodes.len(), n - 1);
    ed.undo(&mut g);
    ed.undo(&mut g);
    assert_eq!(g, demo::score_graph());
}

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
