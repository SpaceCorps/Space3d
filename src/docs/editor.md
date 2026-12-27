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

On the desktop the game loads its level by itself, and the editor looks at the file right after that.
Entities that have the same id get ids of their own, since the editor goes by ids, and what the game
could not take over (a `Parent` that is not there) is told in the status line. A file with something
that the game skips, a component that is not registered or a field that nobody reads, is not saved to: a
save would take that out of it. Mend the file and open it again (Ctrl+O), or save to another one.

## The 3D view

The same on the desktop and in a page, while the editor's own camera looks (not the game's):

| | |
| --- | --- |
| Click | select what is under the pointer; Shift, Ctrl or Cmd adds it or takes it away |
| Drag an arrow of the gizmo | move, turn or scale what is selected; Escape puts it back |
| Drag from anywhere but the gizmo | select all that the box touches; Shift, Ctrl or Cmd adds, Escape gives up. A thing that is larger than the box and all around it, as a floor is, stays out |
| Right drag, with W A S D, Q and E | look around and fly; Shift is faster, the wheel changes the speed |
| Alt with left drag, or middle drag | orbit |
| Shift with middle drag | pan |
| Wheel, two fingers, pinch | zoom towards what is under the pointer |
| Click on an end of the axes in the top right corner | look along that axis |
| One finger | turn around the middle of the view; a tap selects, and on an arrow of the gizmo it moves |
| Two fingers on a touch screen | slide the view and zoom |

What is selected has an orange outline, also behind other things, what hangs under it a fainter one,
and what is under the pointer a light one. Lights, cameras and empty things have icons that can be
clicked; an empty thing that holds others has none, and neither has a hidden one that is not
selected. A selected light shows where it shines or how far, a selected camera what it sees.

Models and pictures that a scene names by path (`MeshSource::File`, `Material` textures) are loaded by
`space3d-level-assets` as in the game: from the assets folder, on the web from beside the page. A new
model needs no new build of the editor. One that cannot be read is told once and draws nothing.
"Asset folder" in the project settings says which folder the Assets tab shows; a model or a picture from
outside the game's assets folder is not taken into the scene, since the game would not find it there.

The parts are crates of their own that know nothing of the editor: `space3d-selection-outline`,
`space3d-box-select`, `space3d-axis-widget`, `space3d-view-icons`, `space3d-view-guides`.

## Host mode: the editor inside a web page

A web build of a game's editor (`space3d build --target web --bin editor`) that is framed by
another page starts in host mode (`space3d_editor::connect_host`): the page hands it the scene and
takes the saves. Messages are JSON over `postMessage` (protocol 1, `space3d-editor-protocol`); the
editor posts to `window.parent` with `"*"` and acts only on messages whose `source` is
`window.parent`. Either side ignores a `type` or a field it does not know.

| Editor to page | |
| --- | --- |
| `{type:"space3d:ready", protocol:1, touch:true}` | running, and fingers can move the view; also the answer to `studio:hello`, after which it tells everything below again |
| `{type:"space3d:loaded", path, entities}` | a scene was loaded, and how many entities it has |
| `{type:"space3d:saved", path, text}` | saved (command, Ctrl+S or menu): the whole file. With `asked:false` nobody saved: a key in the frame is about to start the game, and these are the changes until then |
| `{type:"space3d:state", playing, paused, dirty, canUndo, canRedo, undo, redo, tool, space, snap, snapStep, grid}` | when any of them changes; `undo` and `redo` say what they would do (`"Move crate"`) |
| `{type:"space3d:entities", entities:[{id, name, parent, kind, hidden}]}` | everything in the scene, in the order of the file, new things last; at most 5 a second. `kind`: `camera`, `light`, `mesh`, `model`, `empty` |
| `{type:"space3d:selection", ids, name, position}` | on selection change (and as it moves, while the game is not running); the primary one is first |
| `{type:"space3d:inspect", id, count, components:[{name, value, fixed}], addable, mixed, values}` | the components of the primary selected entity, with the values that the scene file holds; at most 20 a second. With several selected: those that all of them have, and in `mixed` JSON pointers to the values that differ. `values` has for each of these pointers the value of every selected one, in the order of `ids` in `space3d:selection`; it is left out for a single one and for more than 200, and a value that is very long is left out of it |
| `{type:"space3d:shortcut", key}` | a shortcut of the page's was pressed in the frame: `k`, `b`, `1` to `4` (with Ctrl or Cmd), `?`, `F2` (to rename what is selected) |
| `{type:"space3d:error", message}` | a bad scene file, or a command that was refused. With `fatal:true` the editor crashed and answers nothing any more: load the frame again |

| Page to editor | |
| --- | --- |
| `{type:"studio:hello"}` | tell everything again |
| `{type:"studio:look", panels}` | `false`: draw only the view, no menu, toolbar or docks. Send it before the first `studio:load`: a page that does not gets the panels |
| `{type:"studio:load", path, text}` | replace the scene, clear history and the dirty flag |
| `{type:"studio:command", command, ...}` | one of these: |

| Command | Arguments | |
| --- | --- | --- |
| `save`, `undo`, `redo`, `play`, `pause`, `stop`, `step` | | |
| `translate`, `rotate`, `scale`, `toggle-space`, `toggle-snap`, `toggle-grid` | | |
| `snap-step` | `step` | of the current tool: units (0.001 to 1000), degrees (0.1 to 180) or a factor (0.001 to 100) |
| `focus`, `frame-all` | | point the camera at the selection, or at everything |
| `view` | `axis` | `front`, `back`, `left`, `right`, `top`, `bottom` |
| `add` | `kind`, `path`, `parent`, `at` | `empty`, `cube`, `sphere`, `plane`, `directional-light`, `point-light`, `camera`, or `model` with a `path` beside the page. `at`: a place in the frame, `[x, y]` from 0 to 1; without it, on what is under the middle of the view, or on the ground there |
| `delete`, `duplicate` | | the selection |
| `select` | `ids` | the first is the primary one |
| `rename` | `id`, `name` | |
| `parent` | `ids`, `parent` | they stay where they are in the world; `null` is the top level |
| `hide` | `ids`, `hidden` | sets `Visibility`, which hides the entity itself and not what is under it |
| `set` | `ids`, `component`, `path`, `value`, `final` | one value of a component; `path` leads to it (`["translation", 0]`) |
| `set-each` | `component`, `path`, `values`, `final` | as `set`, with a value for each: `values` is `[{id, value}]` |
| `add-component`, `remove-component` | `ids`, `component` | |

What a page can rely on:

- **All or nothing.** A command with an unknown id or a value that cannot be read changes nothing
  and is answered with `space3d:error`. (`select` selects those that are there.)
- **One undo step** for each command, and for a drag: every `set` or `set-each` of the
  same value of the same entities up to the one with `final: true`. `add-component` with a `set` of the whole value right
  after it is one step, and so is `remove-component` with `add-component` of the same (a reset).
- **`dirty` is true from the first move of a drag** in the view, and false again when Escape gives it up.
- **A `save` in the middle of a drag waits** for its end; for a `final` that never comes, 3 seconds.
- **While the game runs or is paused** nothing in the scene can be changed, since Stop puts it back:
  such commands, undo and redo too, are answered with `space3d:error`. Saving stops the game first.
- **A file that cannot be loaded is not overwritten.** The error starts with its path, and saving is
  refused until a good load. So is a file with a component or a field that this editor does not know,
  which a save would drop; the error names it, and mending the file (or an editor built from the game's
  code as it is now) opens it again. The game itself goes on without what it does not know. A file whose parents form a ring loads without the ring, with an error
  after `space3d:loaded`. So does a file in which entities have the same id: the last of them keeps it, and
  what refers to it goes on meaning that one, as in the game. The others get new ids, and the error names both.
  And so does a file in which a `Parent` is not there: the error names the entity, which is at the top level now.
  A component of the game's own that refers to something that is not there is gone, and the error names it too.
- **A save writes the file anew**, from what is in the scene: comments in it are gone after the first save,
  and so is its layout. The order of the entities stays.
- **The same path again** keeps the camera and the selection; another path shows everything, from a little
  above, and again when the frame changes its size before the person moved the camera.
- **What is added can be seen.** The camera goes to where all of it is in view, once a model has loaded
  too, unless it is well in view already, was dropped where only a part of it shows, or the person moved
  the camera in the meantime.
- **Errors** are at most 300 characters and 16 a frame, then how many more there were. 256 messages
  are acted on in a frame, the others in the next ones.

The canvas (`canvas#space3d` when the page has one) fills the frame, and file menu entries about
local files are hidden. Play shows the game through its own camera. In a frame neither the editor nor a
game takes the keyboard by itself: a press on the canvas gives it to them, and so does the page when it
focuses the frame. The keys are the page's too, so it does not matter which of the two has the focus:

| Key | |
| --- | --- |
| W, E, R, X, F | move, rotate, scale, local or world, look at the selection |
| H | hide what is selected and all that is under it, or show it when the first selected one is hidden |
| Delete or Backspace, Escape | delete, select nothing |
| Space | play, or go on after a pause |
| Shift+Space, `.` | stop, one tick (while the game is paused) |
| Ctrl or Cmd with Z, Shift+Z or Y, D, S | undo, redo, duplicate, save |

While the game runs all of them but Ctrl+S and the page's own shortcuts with Ctrl are the game's. A
game that quits (`AppExit`) stops playing; the editor stays. The page should frame it with
`sandbox="allow-scripts allow-pointer-lock"` and give the frame keyboard focus after sending `play`
(the editor passes it on to its canvas).

Serve the framed editor with `Access-Control-Allow-Origin`: a sandboxed frame has an opaque
origin, so its script, its `.wasm` and the models of the scene are cross-origin requests. Give it an
`index.html` of its own: the web build copies the game's `web/`, whose page loads the game's script,
not `editor.js`.

The code is `src/crates/space3d-editor/src/host/`; `space3d-editor-host-tests` drives it as a page does.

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
| Editor camera: fly / orbit / focus | yes | **no** (the editor looked through the game's camera) | editor camera (`EditorCamera`): orbit (Alt + left / middle drag), pan (Shift + middle), zoom to the pointer (wheel, pinch), fly (hold right button + WASD / QE), F frames the selection; toolbar toggle back to the game camera. Scene cameras are switched off only around rendering, so scene data never changes |
| Prefabs: create / instance / apply | yes | `Prefab` type in `space3d-scene`, **no editor UI** | create (Edit menu / hierarchy context menu, writes `<assets>/<name>.prefab.ron`), instance (drag or double-click in Assets), inspector section with Apply (updates the file and every other instance, one undo step) / Revert / Select asset |
| Console / log panel | yes | engine console overlay (`` ` ``), tracing log | console is also a dock tab (log + commands) |
| Project settings | yes | **no** | Project settings panel: name, tick rate, startup scene, asset dir; saved to `project.ron` |
| Extension API for panels | EditorPlugin / EditorWindow | **no** | `EditorPanel` trait + `App::add_editor_panel` (see below) |

What the editor still does not have (compared with Godot / Unity): multiple scenes open in
tabs, nested prefab variants, an animation editor, a material graph, a terrain tool, a
build/export dialog, handles that change light ranges and camera views (they are only shown).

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
The canvas and undo history live in `space3d-graph-editor`. Use
`cargo test -p space3d-graph-editor` for canvas edits. To include the dock, shortcuts and
golden screenshots, run
`cargo test -p space3d-editor --test it -- graph_editor:: shell::the_script_graph`.
