---
title: Editor Panels, Prefabs and Gizmos in a Rust Game Engine
description: How the Space3d editor docks its panels, selects several entities, snaps gizmos and restores play mode, and how to add your own EditorPanel in a few lines of Rust.
date: 2026-12-10
slug: editor-panels-in-space3d
tags: [daily, editor, tools, examples]
image: /img/blog/2026-12-10-editor-panels.webp
image_width: 1600
image_height: 900
alt: The Space3d editor on its demo scene: a hierarchy list on the left, three coloured cubes and a gold sphere on a grey ground in the viewport, an empty inspector on the right and the Assets tab at the bottom
---

Editor panels are what turn a Rust game engine into something a team can work in, and Space3d's editor is built from them: every part of the window is a tab in a dock area, and your own crate can add one with a small trait. The picture above is the `editor` example of the `space3d-editor` crate, rendered headless at 1600 by 900: the hierarchy on the left, the viewport in the middle, the inspector on the right and the Assets, Console, History and Script graph tabs at the bottom.

This post covers how the dock shell works, what selection, gizmos, prefabs and play mode do, how to write an `EditorPanel`, and how to reproduce the pictures. The browser build of the editor already has [its own post](/blog/the-space3d-editor-in-your-browser/), so this one stays on the native shell and its extension points.

## How is the editor window organised?

As tabbed dock areas on the left, right and bottom. The built-in panels are Hierarchy, Inspector, Assets, Console, History and Project settings; the [script graph editor](/blog/visual-scripting-rust-game-engine-node-graphs/) is a panel too. You can drag a tab to another area, and the example saves the layout to `editor_layout.json` in the working directory. `--no-layout` skips that, which is why the captures here show the defaults.

The toolbar above the viewport holds Play, Stop, Step, "10 ticks", Step N, the gizmo mode (Move, Rotate, Scale), World or Local, Snap with its step (0.50 in the picture) and the Editor cam toggle. The UI is drawn with [egui](https://github.com/emilk/egui), the same toolkit as the [compact theme and dev tools post](/blog/egui-ui-rust-game-engine-compact-theme-dev-tools/) describes.

## What does the example scene contain?

Nine entities: a camera, a sun, a lamp, a ground plane, a "Carousel" pivot with three cubes parented to it, and a sphere. The scene is built in [`src/examples/editor.rs`](https://github.com/SpaceCorps/Space3d/blob/main/src/crates/space3d-editor/examples/editor.rs). A game component, `Spin`, is registered in the scene `ComponentRegistry` so the inspector can edit it as JSON:

```rust
#[derive(Clone, Debug, Serialize, Deserialize)]
struct Spin {
    /// Radians per second around Y.
    speed: f32,
}

fn setup(app: &mut App) {
    app.resources.expect_mut::<ComponentRegistry>().register::<Spin>("Spin");
    let w = &mut app.world;
    let pivot = w.spawn((
        Name("Carousel".into()),
        Transform::from_xyz(0.0, 0.75, 0.0),
        Spin { speed: 0.6 },
    ));
    // ... three cubes, each with Parent(pivot) and Spin { speed: 1.5 }
}
```

A fixed-update system rotates everything that has a `Spin`. Nothing in the editor knows about that component beyond the registry entry, which is the point: any component you register shows up in the inspector as editable JSON.

## What do multi-select and gizmos do?

Ctrl-click in the hierarchy toggles an entity, Shift-click selects a range, and delete, duplicate and the gizmo act on the whole selection. F2 or a double-click renames in place, and the rename is undoable. The gizmo has translate, rotate and scale modes on W, E and R, X switches between local and world axes, and the toolbar's Snap uses translate, rotate and scale steps, with Ctrl inverted while dragging.

In the next picture "Cube 2" is selected: the inspector shows its name, entity id, parent (Carousel), Transform, Material, Mesh source and the `Spin` component as `{"speed":1.5}` with an Edit JSON button, and the move gizmo sits on the green cube.

![The Space3d editor with Cube 2 selected: the move gizmo on the green cube and the inspector listing Transform, Material, Mesh source and the Spin component](/img/blog/2026-12-10-editor-panels-2.webp)

The editor camera is separate from the game camera. Alt plus left or middle drag orbits, Shift plus middle drag pans, the wheel zooms, holding the right button with WASD and QE flies, and F frames the selection. Scene cameras are switched off only around rendering, so the scene data does not change.

## How do undo, play and stop work?

Every edit is an `EditCommand` recorded in `EditorHistory`, defined in [`history.rs`](https://github.com/SpaceCorps/Space3d/blob/main/src/crates/space3d-editor/src/history.rs). Commands use stable ids, drags merge into one step, and `EditCommand::group` makes a multi-entity edit a single undo. It is the [command pattern](https://en.wikipedia.org/wiki/Command_pattern) with spawn and despawn snapshots, and the History tab lists the labels.

Play runs the simulation on the fixed tick. Pause and Step N control it, and Stop restores the scene as it was when Play was pressed, using a `WorldSnapshot`. The third picture is the same selection after Play, at tick 144: the carousel has turned, the cubes have moved around the sphere and the inspector shows the live rotation.

![The Space3d editor after Play at tick 144: the three cubes have moved around the sphere and Cube 2 is still selected with the gizmo](/img/blog/2026-12-10-editor-panels-3.webp)

The fixed tick is the same one the [deterministic simulation post](/blog/deterministic-simulation-and-golden-screenshot-tests/) builds on, which is why a snapshot-and-restore round trip is reliable.

## How do prefabs work?

A prefab is a saved entity tree. Right-click an entity and choose Create prefab (or use the Edit menu): the editor writes `<assets>/<name>.prefab.ron`. Dragging that file from the Assets tab into the viewport instantiates it at the pointer, and dropping it on a hierarchy entity makes it a child. An instance gets an inspector section with Apply, Revert and Select asset; Apply updates the file and every other instance as one undo step. The code is in [`prefab.rs`](https://github.com/SpaceCorps/Space3d/blob/main/src/crates/space3d-editor/src/prefab.rs). The [editor guide](/docs/editor/) lists what is still missing, including nested prefab variants.

The Assets tab at the bottom of the first picture shows the example's asset folder (the city demo's models and textures by default, overridable with `--assets <dir>`). Meshes (OBJ or glTF, saved by path), prefabs and textures can be dragged in; double-clicking a scene opens it.

## How do I add my own editor panel?

Implement `EditorPanel` and register it. This is the trait from [`panels.rs`](https://github.com/SpaceCorps/Space3d/blob/main/src/crates/space3d-editor/src/panels.rs), as the guide shows it in use:

```rust
use space3d_editor::{DockArea, EditorAppExt, EditorPanel, PanelCtx};

struct MyPanel;

impl EditorPanel for MyPanel {
    fn id(&self) -> &str { "my_crate.my_panel" }      // stable: the saved layout uses it
    fn title(&self) -> String { "My panel".into() }
    fn default_area(&self) -> DockArea { DockArea::Bottom }
    fn ui(&mut self, ui: &mut egui::Ui, cx: &mut PanelCtx) {
        ui.label(format!("{} selected", cx.selection.len()));
    }
}

app.add_editor_panel(MyPanel);
```

`PanelCtx` gives the panel the world, the resources, the selection, the undo history and `set_status`. `cx.execute(EditCommand::..)` records an undoable edit. The guide states that new fields are added to `PanelCtx` and never removed, and that `EditorPanel` only gains methods with default bodies. Optional methods are `update`, called every frame even while the tab is closed, and `shortcut`, a key that opens and closes the tab. While the pointer is over an added panel, plain-key shortcuts such as Delete and Space are left to the panel.

## Run it and capture it headless

```text
cargo run -p space3d-editor --example editor
cargo run -p space3d-editor --example editor -- --scene path/to/level.ron
SPACE3D_HEADLESS=1600x900 cargo run -p space3d-editor --release --example editor -- --no-layout --frames 60 --screenshot editor.png
```

The first command opens the editor on the demo scene. The second opens a scene file for File, Open and Save. The third writes the picture at the top: `--screenshot` captures the frame given by `--frames`, writes the PNG and quits. In a game project, `space3d editor` runs the project's `src/bin/editor.rs`.

## Watch it

The [Space3d engine reel](https://spacecorps.tech/blog/media/space3d-engine.mp4) shows the engine at work, and the [SpaceCorps blog](https://play.spacecorps.tech/blog/) follows the game built on it. The [scene graph](https://en.wikipedia.org/wiki/Scene_graph) article on Wikipedia explains the parent and child structure the hierarchy panel edits.

## Questions developers ask

### Does the editor change my scene when I press Play?

It simulates the scene, and Stop restores it as it was when Play was pressed, through a world snapshot. Edits made while editing are recorded in the undo history.

### Can I write a panel without touching the editor crate?

Yes. Implement `EditorPanel` in your own crate and call `app.add_editor_panel`. It gets the same docking, layout persistence and Window menu entry as the built-in panels.

### Is there a storybook for the editor itself?

Yes. The editor's script graph panel has golden-screenshot stories, and the engine's [storybook](/blog/storybook-stories-rust-game-engine/) and [testing guide](/docs/testing/) explain how those are produced and compared.

## Try it

Space3d is open source. Read [`editor.rs`](https://github.com/SpaceCorps/Space3d/blob/main/src/crates/space3d-editor/examples/editor.rs), the [editor guide](/docs/editor/) and its [source on GitHub](https://github.com/SpaceCorps/Space3d/blob/main/src/docs/editor.md), the [visual scripting guide](/docs/visual-scripting/) and the [storybook guide](/docs/storybook/), then star or open an issue on [GitHub](https://github.com/SpaceCorps/Space3d).
