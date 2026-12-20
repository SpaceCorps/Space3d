# Assets of `city_demo`

The external assets below are [CC0 1.0](https://polyhaven.com/license).
Native builds embed the files. Browser builds fetch the active tier's assets from
the demo directory. Geometry and texture processing are described below.

| asset | URL | author | files used | used for |
|---|---|---|---|---|
| Joburg Central Sunset (`sunset_jhbcentral`) | https://polyhaven.com/a/sunset_jhbcentral | Greg Zaal (HDRI), Dimitrios Savva (photography) | `assets/hdri/sunset_jhbcentral_2k.hdr` (Medium and up), `..._1k.hdr` (Low / web) | skybox and image-based light; its sun sets the sun's elevation |
| Asphalt 02 (`asphalt_02`) | https://polyhaven.com/a/asphalt_02 | Rob Tuytel | `assets/tex/asphalt_02_{Diffuse,arm,nor_gl}.jpg` (1k) | roads (darkened and made smoother in code: wet) |
| Concrete Pavement (`concrete_pavement`) | https://polyhaven.com/a/concrete_pavement | Charlotte Baglioni | `assets/tex/concrete_pavement_{Diffuse,arm,nor_gl}.jpg` (1k) | pavements |
| Brick Wall 10 (`brick_wall_10`) | https://polyhaven.com/a/brick_wall_10 | Dimitrios Savva | `assets/tex/brick_wall_10_{Diffuse,arm,nor_gl}.jpg` (1k) | brick facades, tiled at 1.6 m |
| Beige Wall 002 (`beige_wall_002`) | https://polyhaven.com/a/beige_wall_002 | Dimitrios Savva, Rico Cilliers | `assets/tex/beige_wall_002_{Diffuse,arm,nor_gl}.jpg` (1k) | stone facades, tiled at 2.5 m |
| Brushed Concrete 04 (`brushed_concrete_04`) | https://polyhaven.com/a/brushed_concrete_04 | Amal Kumar | `assets/tex/brushed_concrete_04_{Diffuse,arm,nor_gl}.jpg` (1k) | concrete facades, tiled at 3 m |
| Bitumen (`bitumen`) | https://polyhaven.com/a/bitumen | Rob Tuytel | `assets/tex/bitumen_{Diffuse,arm,nor_gl}.jpg` (1k) | roofs |

| Jacaranda | https://polyhaven.com/a/jacaranda_tree | Rico Cilliers, guidance by Rob Tuytel | `assets/models/jacaranda.glb`, `assets/tex/jacaranda.png` | Instanced street trees |
| Fire Hydrant (`fire_hydrant`) | https://polyhaven.com/a/fire_hydrant | Gonçalo Felicio | `assets/models/polyhaven_fire_hydrant.glb` (1k textures, packed from the glTF) | hydrants near the flythrough |
| Metal Trash Can (`metal_trash_can`) | https://polyhaven.com/a/metal_trash_can | GurJas Studios | `assets/models/polyhaven_metal_trash_can.glb` | bins near the flythrough |
| Painted Wooden Bench (`painted_wooden_bench`) | https://polyhaven.com/a/painted_wooden_bench | Kirill Sannikov | `assets/models/polyhaven_painted_wooden_bench.glb` | benches near the flythrough |

| Animated Human (Quaternius) | https://opengameart.org/content/animated-human-low-poly (`Animated Human by @Quaternius_0.zip`; its License.txt: CC0 1.0 Universal) | Quaternius | `assets/models/quaternius_human_walk.bin`: the zip's `Blend/Animated Human.blend`, its `Walk` action (one 24.8-frame loop) skinned by Blender 5.2 into 24 frames, plus one standing frame (the Idle pose with the legs of the rest pose); the model is barefoot, so skin weighted to the foot and toe bones is coloured as shoes; `quaternius_human_umbrella.bin` is the same walk with the right forearm raised to hold an umbrella (`hold`); positions as i16, normals as i8, a colour zone per vertex (read from the palette texture rows), the ground distance of one cycle in the header. Made by `tools/bake_human_blender.py` (run with `blender -b --disable-autoexec --factory-startup`) | pedestrians: each walker swaps between the 24 frames by distance walked; recoloured per outfit in code |

## Street trees

The 1k jacaranda glTF has a 208 MB geometry buffer. Blender 5.2 merged coincident
vertices and reduced the trunk to 499 triangles with the collapse decimator.
The trunk is scaled to street size. The canopy uses a transparent 512 × 512
Cycles render of a terminal branch from the same model with its original
diffuse and alpha textures. The engine places the sprays in angled whorls
and shares the two meshes across blocks. A small generated tree is available
if either file fails to load.

## Vehicles

The fleet is original geometry generated in `src/vehicles.rs` with the shared
material palette. Fourteen finishes and body combinations cover coupes, sedans,
hatchbacks, estates and SUVs. Both resolutions are built off the frame.
The close version adds wheel spokes, mirrors, handles, grille slats and
registration plates. Detail enters within 48 metres (24 on Low) and leaves
six metres farther away. Moving cars use the emissive palette for lamps.
The bus uses a separate lofted mesh in `src/props.rs`.

## Surface sizes

The 1k JPEG maps use FFmpeg quality 3. Low and Medium fetch the 512 px
variants and 1k sky. High uses 1k surface maps, the 2k sky and the three
street-prop GLBs with textures reduced to 512 px by `tools/shrink_glb.py`.
