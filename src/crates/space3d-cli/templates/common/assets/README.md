# assets/

Files here are loaded with the asset server, e.g.

```rust
let texture: Handle<ImageData> = ctx.resources.expect_mut::<AssetServer>().load("textures/crate.png");
```

* Desktop reads them from this directory (hot reload is on in debug builds: edit a file and it
  updates in the running game).
* `space3d build --target web` copies them to `dist/web/assets/` (fetched over HTTP).
* Android/iOS: bundle them with the app (see `android/README.md`, `ios/README.md`).

Supported: PNG/JPEG/WebP/… images, glTF/GLB and OBJ models.

`scene.ron`, in the basic and 3D games, is the level: its entities, lights and camera. `space3d
editor` opens and saves it. The game compiles it in (`include_str!` in `src/lib.rs`), so rebuild
after changing it, and give an entity behaviour in code by its `Tags`. It names models and pictures
by path, and the game shows them once they are loaded (`LevelAssetsPlugin` in `src/lib.rs`):

```ron
"MeshSource": {"File": {"path": "assets/models/tree.glb"}},   // GLB, glTF or OBJ
"TextureSource": {"path": "assets/wood.png"},                 // PNG, JPEG or WebP
```

A model shows in its own materials; give its entity a `Material` to show all of it in that one.
