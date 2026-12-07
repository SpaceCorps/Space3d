//! Storybook stories of the graph editor panel (`Editor/Graph/*`), also its golden screenshots
//! (`tests/graph_editor.rs`).

use crate::graph_editor::GraphEditor;
use space3d_core::prelude::*;
use space3d_graph::{GraphCollision, GraphEvents, GraphPlugin, Script, Value, demo};
use space3d_render::{Camera3d, Renderer};
use space3d_stories::{Story, Storybook};
use space3d_ui::{UiAppExt, UiPlugin, egui};
use std::collections::BTreeSet;

fn ui_plugin(app: &App) -> UiPlugin {
    UiPlugin {
        install_tracing: false,
        fallback_size: app.resources.get::<Renderer>().map_or((1280, 720), Renderer::size),
        ..UiPlugin::deterministic()
    }
}

/// Full-screen editor showing `target`'s script.
fn host(app: &mut App, mut editor: GraphEditor) {
    app.add_plugin(ui_plugin(app));
    app.world.spawn((
        Transform::IDENTITY,
        Camera3d::default().with_clear_color(Vec4::new(0.02, 0.02, 0.025, 1.0)),
    ));
    editor.follow_selection = false;
    app.insert_resource(editor);
    app.add_root_ui_system(|ui, sys| {
        let Some(mut ed) = sys.resources.remove::<GraphEditor>() else {
            return;
        };
        egui::Frame::central_panel(ui.style()).show(ui, |ui| {
            ui.set_min_size(ui.available_size());
            ed.ui(ui, sys.world, sys.resources, None);
        });
        sys.resources.insert(ed);
    });
}

/// The graph editor stories.
pub fn graph_stories() -> Storybook {
    let mut book = Storybook::new();
    book.add(
        Story::new("Editor/Graph/Door", |app, k| {
            app.add_plugin(GraphPlugin::default());
            let door = app
                .world
                .spawn((Name("Door".into()), Transform::from_xyz(0.0, 0.0, -3.0)));
            let _ = door;
            let trigger = app.world.spawn((
                Name("Door trigger".into()),
                Transform::IDENTITY,
                Script::new(demo::door_graph("Door", 2.5, 90)),
            ));
            let enter_at = k.i64("enter at tick") as u64;
            app.add_system(Stage::FixedUpdate, move |sys| {
                if sys.time().tick == enter_at {
                    let player = sys.world.spawn((Name("Player".into()),));
                    sys.send(GraphCollision {
                        a: player,
                        b: trigger,
                        sensor: true,
                        started: true,
                    });
                }
            });
            let mut ed = GraphEditor::for_entity(trigger);
            ed.view.zoom = k.f32("zoom");
            ed.view.offset = egui::vec2(16.0, -10.0);
            host(app, ed);
        })
        .description(
            "The door script of examples/graph_demo while it runs: the player entered the trigger, \
             so the open chain glows, the tick chain moves the door and pins show live values.",
        )
        .knob_f32("zoom", 0.72, 0.3..=1.5)
        .knob_i64("enter at tick", 20, 0..=100)
        .size(1280, 720)
        .ticks(30)
        .tolerance(0.004)
        .tag("ui"),
    );
    book.add(
        Story::new("Editor/Graph/Score with errors", |app, _| {
            app.add_plugin(GraphPlugin::default());
            let mut g = demo::score_graph();
            // A wire of the wrong type and an unknown node: both shown on their nodes.
            let bad = g.add_node("game.missing_node", [500.0, 20.0]);
            let _ = bad;
            let gt = g.add_node("logic.greater", [500.0, 560.0]);
            let find = g.add_node("entity.find", [260.0, 560.0]);
            g.link(find, "entity", gt, "a");
            let manager = app.world.spawn((Name("Game manager".into()), Script::new(g)));
            app.add_system(Stage::FixedUpdate, |sys| {
                if sys.time().tick % 6 == 3 {
                    sys.resources.init::<GraphEvents>().send("coin", Value::Int(5));
                }
            });
            let mut ed = GraphEditor::for_entity(manager);
            ed.view.zoom = 0.85;
            ed.selected = BTreeSet::from([space3d_graph::NodeId(4)]);
            host(app, ed);
        })
        .description(
            "Score counter with live variable values, the selected node's details, a type-mismatch \
             wire and an unknown node kind reported on the nodes.",
        )
        .size(1280, 720)
        .ticks(24)
        .tolerance(0.004)
        .tag("ui"),
    );
    book
}
