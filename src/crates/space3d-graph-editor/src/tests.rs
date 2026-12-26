use super::*;
use space3d_core::App;
use space3d_graph::demo;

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

#[test]
fn canvas_reports_only_changes_written_back_to_the_script() {
    let mut app = App::new();
    app.insert_resource(NodeRegistry::with_builtins());
    let mut graph = Graph::new("test");
    let node = graph.add_node("math.add", [0.0, 0.0]);
    let entity = app.world.spawn((Script::new(graph.clone()),));
    let mut editor = GraphEditor::for_entity(entity);
    editor.selected.insert(node);

    let ctx = egui::Context::default();
    let mut draw = |key: Option<(Key, Modifiers)>| {
        let mut events = vec![egui::Event::PointerMoved(egui::pos2(1050.0, 620.0))];
        if let Some((key, modifiers)) = key {
            events.push(egui::Event::Key {
                key,
                physical_key: Some(key),
                pressed: true,
                repeat: false,
                modifiers,
            });
        }
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(1280.0, 720.0))),
            events,
            ..Default::default()
        };
        let mut changed = false;
        ctx.run_ui(input, |ui| {
            changed |= editor.edit(ui, &mut app.world, &app.resources, None);
        })
        .drop_without_applying_deltas();
        let script = app.world.get::<&Script>(entity).unwrap();
        (changed, script.graph.clone())
    };

    // The canvas needs a layout pass before it can receive pointer input.
    assert_eq!(draw(None), (false, graph.clone()));
    let (deleted, empty) = draw(Some((Key::Delete, Modifiers::NONE)));
    assert!(deleted && empty.nodes.is_empty());
    assert_eq!(draw(None), (false, empty));
    assert_eq!(draw(Some((Key::Z, Modifiers::COMMAND))), (true, graph));
}
