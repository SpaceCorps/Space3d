# Choosing what to rebuild

Run the smallest test that exercises the change, then run its consumer. For
example, after editing a mesh operation, run `cargo test -p space3d-mesh-edit`
and then `cargo test -p space3d-assets`. Keep using the public game imports.
A shorter test cycle can come with a slower host rebuild. See
[the measurements](build-speed.md) for both.

## How to repeat the survey

From the repository root, use Python 3.11 or later and a checkout with history.
With a shallow clone the change counts reflect only the available history.

```bash
python src/scripts/audit-crates.py 4a69d987 --commits 200
python src/scripts/audit-crates.py HEAD
cargo tree --locked -p space3d-editor -e normal,build
cargo tree --locked -p space3d-editor -i space3d-editor-tools
```

The CSV covers the two workspace globs, `src/crates/*` and `src/examples/*`.
It counts Rust source lines under each package's `src` (including inline tests)
and `tests` separately. It lists direct workspace dependencies across targets,
with separate columns for optional and test edges. Use `cargo tree` for the
actual feature and target combination. A manifest edge alone does not tell
you which code Cargo will rebuild.

At `4a69d987`, the inventory contained 117 engine, tool and test packages and
24 example packages. Of the 117, 25 were dedicated `-tests` packages. For
example, `space3d-scene-tests` can exercise scene loading without adding its
fixtures to the library target.

We looked at the last 200 non-merge commits affecting
those directories, including their paths before the move into `src/`. A commit
counts once per package with changes under its Rust source directory. The move
occupies one slot in the 200 commits but adds no changes to any package.
Counts include refactors and do not follow code from one package to another.

| Package | Source lines | Commits touching Rust source |
|---|---:|---:|
| `space3d-editor` | 12,588 | 35 |
| `space3d-render-backend` | 12,727 | 20 |
| `space3d-replication` | 12,103 | 17 |
| `space3d-server` | 16,098 | 15 |
| `city_demo` | 8,702 | 15 |
| `space3d-platform` | 6,692 | 14 |
| `space3d-ui` | 8,158 | 11 |
| `jungle_shooter` | 8,882 | 9 |
| `space3d-render` | 60 | 9 |
| `space3d-particles` | 12,624 | 8 |

## Where to keep code together

### Rendering, assets and particles

The `space3d-render` facade has 17,662 lines under `tests`. Those tests already
build separately from the facade. Select the integration test by name, for example
`cargo test -p space3d-render --test alloc_frame`. Splitting its 60 source lines again
would leave the cost of the scene and GPU fixtures in place.

Keep frame orchestration in `space3d-render-backend`. Preparation, passes and
draw submission use the same renderer, instance buffers and assets. Test
camera plans, mesh selection, overlays and capture separately in
`space3d-render-targets`, `space3d-render-lod`, `space3d-render-presentation` and
`space3d-render-readback`. Geometry, lighting, extraction, shader pipelines,
resources, settings, math, instance layout, IBL, GPU access, ray tracing and
simulator support already have their own packages. Post effects share the
composite pass, texture pool, output encoding and exposure history. Keep
those interfaces private until an effect can be tested independently of
the pass that owns them.

Edit mesh topology, texture operations and mesh simplification in
`space3d-mesh-edit`, `space3d-texture-edit` and `space3d-mesh-lod`. File formats
still report the asset server's errors and resolve external files through
its load context. Uploading models remains behind the assets `render` feature.
Particle data and CPU simulation have separate targets. Live emitter
instances still link ECS entities, transforms, visibility, camera state,
GPU allocation and presentation in `space3d-particles`.

### Editor, UI and input

Test scene operations, the visual graph, the model editor, texture tools
and theme in their existing packages. The editor host still coordinates
selection, persistence, viewports, play mode and command handling. Moving
the host's command handlers into the protocol would make protocol users
depend on those resources. Keep scene IDs, outlines, placement, view
helpers, component values, editor reports and selection drawing independent.

The console, profiler and debug overlay share docking rules, egui window state
and tracing setup. Console commands also update the profiler and overlay.
Keep window placement with those panels. The window runner owns native
handles, focus, IME placement and platform-specific title bar hit testing.
Input state, key layouts, action maps and touch gestures can be tested with
`cargo test -p space3d-input` without starting that runner.

### Runtime and tools

The facade's features select plugins and define the imports used by games.
Keep the defaults stable. Core scheduling, tasks, audio, physics, scenes,
level data and level asset resolution already have separate targets.
The test harness assembles headless apps and renderer state. Image comparison
lives separately in `space3d-test-image`. Keep built-in stories with the
plugins they exercise. A story definition only needs the data that describes
its controls and the scene builder.

Keep channel sends with the WebSocket connection and error type used by
`space3d-net`. Database rows share decoding, parameter conversion and backend
errors with SQLite and the web store. Both packages have few recent edits.
The CLI's starter projects are inputs to its build script, documentation
links and scene fixtures. Keep them at their current paths.

### Multiplayer and managed games

Protocol bytes, component schemas and transport tests can run without the
live room driver. Keep authoritative slots and prediction with their owning
driver. The server already has separate packages for operations, load
generation and security policy. The room manager and player service still
coordinate actual persistence, room lifetimes and network connections.

The .NET wire format, generator, files, rows, scene conversion, schema,
client, server, online services and platform entry points have distinct
consumers. The host applies managed requests at a particular point in the
engine schedule. Keep the order and types shared with the managed SDK.
The bridge tests and benchmarks already run as separate Cargo targets.
A wire change requires regenerating the bindings and testing both languages.

### Example games

The small one-topic games each have a separate target. The arena client,
shared rules and server already demonstrate how to separate multiplayer
logic. The mobile cube reuses the desktop game's library. The shield example
shares state between impacts, hull geometry, particle effects and the custom
render node. Keep that state local.

In `city_demo`, the traffic simulation uses the same street layout, signal
timing and road heights as the meshes. It also checks for pedestrians.
Its fleet test builds real vehicle models. Moving the simulation alone
would require a second model of the city or a new interface for all those
inputs. Keep the shared rules with the game. If the street layout becomes
independent, measure both route tests and a playable build with the same
random seed and quality settings.
