# Editor

`space3d-editor` is the in-app editor (egui). Run it on the demo scene:

```sh
cargo run -p space3d-editor --example editor
cargo run -p space3d-editor --example editor -- --scene path/to/level.ron   # open a scene file
```

In a game project, `space3d editor` runs the project's `src/bin/editor.rs`
(`run_editor(EditorConfig::new(..).with_setup(..))`; `space3d new` creates it).

## Levels

A level is `assets/scene.ron`, a `space3d::scene::Scene`. The game compiles it in with
`include_str!`, spawns it with `space3d::level::load_level` and gives entities their behaviour by
their `Tags` (`space3d::level::changed_tags`), so what the editor adds behaves too. The `basic` and
`3d` templates do this. The editor never saves entities marked `space3d::level::RuntimeOnly` (mark
what code spawns), nor anything below them.

## Host mode: the editor inside a web page

A web build of a game's editor (`space3d build --target web --bin editor`) that is framed by
another page starts in host mode (`space3d_editor::connect_host`): the page hands it the scene and
takes the saves. Messages are JSON over `postMessage` (protocol 1, `space3d-editor-protocol`); the
editor posts to `window.parent` with `"*"` and acts only on messages whose `source` is
`window.parent`.

| Editor to page | |
| --- | --- |
| `{type:"space3d:ready", protocol:1}` | running; also the answer to `studio:hello` |
| `{type:"space3d:loaded", path, entities}` | a scene was loaded |
| `{type:"space3d:saved", path, text}` | saved (menu, Ctrl+S or command): the whole file |
| `{type:"space3d:state", playing, paused, dirty, canUndo, canRedo, tool, space}` | when any of them changes |
| `{type:"space3d:selection", ids, name, position}` | on selection change (and as it moves, while the game is not running) |
| `{type:"space3d:error", message}` | a bad scene file or a failed command |

| Page to editor | |
| --- | --- |
| `{type:"studio:hello"}` | ask for `space3d:ready` again |
| `{type:"studio:load", path, text}` | replace the scene, clear history and the dirty flag |
| `{type:"studio:command", command}` | `save`, `undo`, `redo`, `play`, `pause`, `stop`, `step`, `translate`, `rotate`, `scale`, `toggle-space`, `focus`, `delete`, `duplicate`; `add` with `kind` (`empty`, `cube`, `sphere`, `plane`, `directional-light`, `point-light`, `camera`); `select` with `id` |

In host mode the editor camera is on, the canvas (`canvas#space3d` when the page has one) fills the
frame, and file menu entries about local files are hidden. Play shows the game through its own
camera, and while it runs Space, Escape and the other plain keys go to the game only. A game that
quits (`AppExit`) stops playing; the editor stays. Saving while playing stops first. A file that cannot be loaded is not overwritten: saving is refused until a
good load. The page should frame it with `sandbox="allow-scripts allow-pointer-lock"` and give
the frame keyboard focus after sending `play` (the editor passes it on to its canvas).

Serve the framed editor with `Access-Control-Allow-Origin`: a sandboxed frame has an opaque
origin, so its script and `.wasm` are cross-origin requests. Give it an `index.html` of its own:
the web build copies the game's `web/`, whose page loads the game's script, not `editor.js`.

## Audit: Space3d editor vs the basics of Godot / Unity

Baseline: what a person who knows Godot 4 or Unity 6 expects on day one. "Before" is
origin/main `afe5d72` (2026-12-07); "After" is this branch (see the PR).

| Feature | Godot / Unity | Before (afe5d72) | After |
|---|---|---|---|
| Hierarchy: tree, reparent by drag | yes | yes (drag onto a node, drop zone to unparent) | yes |
| Hierarchy: multi-select | Ctrl/Shift-click | **no** (one entity) | Ctrl-click toggles, Shift-click selects a range; delete / duplicate / gizmo act on all |
| Hierarchy: rename | F2 / double-click | only in the inspector's Name field | F2 or double-click renames in place (undoable) |
| Hierarchy: duplicate / delete | yes | yes (one entity, with children) | yes, for the whole selection, one undo step |
| Inspector for any component | reflection | yes: typed editors for engine components, JSON editor for anything in the scene `ComponentRegistry`, add / remove component | unchanged |
| Gizmos: translate | yes | translate only, world axes | translate / rotate / scale (W / E / R) |
| Gizmos: local / world | yes | **no** | toggle (X) |
| Gizmos: snapping | yes | **no** | translate / rotate / scale steps (toolbar "Snap", hold Ctrl to invert while dragging) |
| Undo / redo for every edit | yes | yes (`EditorHistory`, stable-id commands, merged drags) | yes, plus grouped multi-entity commands |
| Scene new / open / save | yes | yes (RON or JSON, background I/O) | yes; scenes also open from the asset browser (double-click or drop) |
| Asset browser | yes, thumbnails, drag into scene | **no** | Assets tab: grid of the project's asset folder (breadcrumb, search), image thumbnails decoded off the frame; drag a mesh (OBJ / glTF, saved by path) / prefab into the viewport (placed at the pointer) or onto a hierarchy entity (as a child), a texture onto an entity (saved by path), double-click a scene to open it |
| Play / pause / stop with state restore | yes | play / pause / step-N, **no stop / restore** | Stop restores the scene as it was when Play was pressed (`WorldSnapshot`) |
| Docking layout, saved | yes | fixed side panels, nothing saved | tabbed dock areas (left / right / bottom), drag a tab to another area, layout saved to `editor_layout.json` |
| Editor camera: fly / orbit / focus | yes | **no** (the editor looked through the game's camera) | editor camera (`EditorCamera`): orbit (Alt + left / middle drag), pan (Shift + middle), zoom (wheel), fly (hold right button + WASD / QE), F frames the selection; toolbar toggle back to the game camera. Scene cameras are switched off only around rendering, so scene data never changes |
| Prefabs: create / instance / apply | yes | `Prefab` type in `space3d-scene`, **no editor UI** | create (Edit menu / hierarchy context menu, writes `<assets>/<name>.prefab.ron`), instance (drag or double-click in Assets), inspector section with Apply (updates the file and every other instance, one undo step) / Revert / Select asset |
| Console / log panel | yes | engine console overlay (`` ` ``), tracing log | console is also a dock tab (log + commands) |
| Project settings | yes | **no** | Project settings panel: name, tick rate, startup scene, asset dir; saved to `project.ron` |
| Extension API for panels | EditorPlugin / EditorWindow | **no** | `EditorPanel` trait + `App::add_editor_panel` (see below) |

What the editor still does not have (compared with Godot / Unity): multiple scenes open in
tabs, nested prefab variants, an animation editor, a material graph, a terrain tool, a
build/export dialog, gizmos for light ranges and camera frusta, box selection in the viewport.

## Panel / tab API

Every panel of the editor shell is a tab in a dock area. Built-in panels (Hierarchy,
Inspector, Assets, Console, History, Project settings) and panels added by other crates use the
same docking, persistence and Window menu.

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

app.add_editor_panel(MyPanel);   // after EditorPlugin (or before: it is picked up either way)
```

`PanelCtx` gives the panel the world, the resources, the selection, the undo history
(`cx.history.execute(EditCommand::..)` for undoable edits) and `cx.set_status(..)`. The API is
stable: new fields are added to `PanelCtx`, never removed; `EditorPanel` gets new methods only
with default bodies. Optional methods: `update` (every frame, also while the tab is closed) and
`shortcut` (a key that opens / closes the tab, shown in the Window menu).

While the pointer is over an added panel, the editor leaves its plain-key shortcuts (Delete,
Space, Escape, period, Ctrl+Z / Y / D) to the panel; Ctrl+S, Ctrl+O, F1 and F2 work everywhere.

The script graph editor (`GraphEditorPlugin`, added by `EditorPlugin`) is such a panel: id
`visual_script.graph`, bottom dock, F6.
