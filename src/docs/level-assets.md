# Models and pictures in a level

A level (`assets/scene.ron`, [editor.md](editor.md#levels)) names models and pictures by path. The
crate `space3d-level-assets` loads those files and shows them; a game adds one line beside the system
that loads its scene, as the `basic` and `3d` templates do:

```rust
app.add_plugin(space3d::level_assets::LevelAssetsPlugin::default());
```

It is behind the facade's feature `level-assets`, which is on by default. A game without the line
still runs: `load_level` logs a warning that says what to add.

| In the scene | Files | What it does |
| --- | --- | --- |
| `"MeshSource": {"File": {"path": "assets/models/tree.glb"}}` | GLB, glTF (with its buffers and pictures beside it), OBJ (with its MTL) | shows the model |
| `"TextureSource": {"path": "assets/wood.png"}` | PNG, JPEG, WebP and the other formats of `space3d_assets::ImageLoader` | puts the picture on the entity's `Material` (`base_color_texture`) |

## Paths

A path leads into the assets folder, with or without `assets/` in front: the folder of the project
natively, `assets/` beside the page on the web, the app's bundle on phones. It is the root of the
app's `AssetsPlugin`. A path with `..`, an absolute path or an address is refused, and so is a file
that a model names itself outside the folder.

## What an entity looks like

| | `MeshSource::File` | `TextureSource` |
| --- | --- | --- |
| Before and during loading | no `Mesh3d`, nothing is drawn | the shape in the plain colour of its `Material` |
| Loaded | `Mesh3d` on the entity, with the bounds of the whole model and nothing to draw; one child per material that draws it | `Material::base_color_texture` is set; a `Material` is added when there was none |
| Cannot be shown | as before | as before |

* `RenderAssets::mesh_aabb` of the entity's `Mesh3d` is the box around the model, as it is for a
  built-in shape: pick and frame with it.
* The children are marked `ModelPart` and `RuntimeOnly`: no scene file ever holds them, and the
  entity itself gets no component that would be saved. All nodes of the file are merged, so a model is
  drawn with as few calls as it has materials.
* **Colours:** without a `Material` on the entity the model shows in the materials of its file (light
  gray where it has none). With one, all of the model shows in that. Add, change or remove it at any
  time; the children follow in the same frame, as they follow the entity's `Visibility`.
* A changed `path` takes the old model or picture away and loads the new one. An entity that is
  despawned takes its children with it.

## Files

* A file is loaded once, however many entities name it, and kept while the game runs. Reading and
  decoding happen in the background through the app's `AssetServer`. (A browser has one thread: there
  decoding runs between two frames, so a large model costs one long frame.)
* A file that is missing, broken, of another kind or over `LevelAssetsPlugin::max_file_bytes` (64 MiB)
  logs one warning, `level: cannot show assets/x.glb: there is no such file`, and is not tried again
  by itself.
* The resource `LevelAssets` tells and does the rest: `state(path)` (`Loading`, `Ready`,
  `Failed(why)`), `is_loading()` for a loading screen, `failures()`, and `reload(path)` after a file
  changed or appeared. What was shown stays until the new file is there.
* An editor asks for `keep_shapes()` before anything is loaded; `shape(path)` then holds the triangles of
  the whole model, to find where a ray meets it. A game that does not ask for it saves the memory.

## Limits

Models stand still (no animations or skins), Draco and meshopt compression are not read, and a
`RigidBody` does not get the shape of the model by itself: give it a `Collider`.
