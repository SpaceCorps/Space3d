# Assets of `city_demo`

Everything below is **CC0 1.0** (public domain), from [Poly Haven](https://polyhaven.com). The
licence was checked on https://polyhaven.com/license ("Our assets are all licensed as CC0")
and each asset's entry at `https://api.polyhaven.com/info/<id>` (authors below). Downloaded
with the public API (`https://api.polyhaven.com/files/<id>`), no account. The files were
copied unchanged into `assets/`; the demo embeds them with `include_bytes!` and decodes them
at start-up (`src/real.rs`). Anything that fails to decode falls back to the procedural
version in `src/procgen.rs`.

| asset | URL | author | files used | used for |
|---|---|---|---|---|
| Joburg Central Sunset (`sunset_jhbcentral`) | https://polyhaven.com/a/sunset_jhbcentral | Greg Zaal (HDRI), Dimitrios Savva (photography) | `assets/hdri/sunset_jhbcentral_2k.hdr` (Medium and up), `..._1k.hdr` (Low / web) | skybox and image-based light; its sun sets the sun's elevation |
| Asphalt 02 (`asphalt_02`) | https://polyhaven.com/a/asphalt_02 | Rob Tuytel | `assets/tex/asphalt_02_{Diffuse,arm,nor_gl}.jpg` (1k) | roads (darkened and made smoother in code: wet) |
| Concrete Pavement (`concrete_pavement`) | https://polyhaven.com/a/concrete_pavement | Charlotte Baglioni | `assets/tex/concrete_pavement_{Diffuse,arm,nor_gl}.jpg` (1k) | pavements |
| Brick Wall 10 (`brick_wall_10`) | https://polyhaven.com/a/brick_wall_10 | Dimitrios Savva | `assets/tex/brick_wall_10_{Diffuse,arm,nor_gl}.jpg` (1k) | brick facades, tiled at 1.6 m |
| Beige Wall 002 (`beige_wall_002`) | https://polyhaven.com/a/beige_wall_002 | Dimitrios Savva, Rico Cilliers | `assets/tex/beige_wall_002_{Diffuse,arm,nor_gl}.jpg` (1k) | stone facades, tiled at 2.5 m |
| Brushed Concrete 04 (`brushed_concrete_04`) | https://polyhaven.com/a/brushed_concrete_04 | Amal Kumar | `assets/tex/brushed_concrete_04_{Diffuse,arm,nor_gl}.jpg` (1k) | concrete facades, tiled at 3 m |
| Bitumen (`bitumen`) | https://polyhaven.com/a/bitumen | Rob Tuytel | `assets/tex/bitumen_{Diffuse,arm,nor_gl}.jpg` (1k) | roofs |

| Car Kit 3.1 (Kenney) | https://kenney.nl/assets/car-kit, downloaded from https://opengameart.org/content/car-kit (page states CC0, uploader Kenney) | Kenney | `assets/models/kenney_{sedan,sedan-sports,hatchback-sports,taxi,suv,suv-luxury,van,delivery,truck,police}.glb` (GLB repacked with its `colormap.png` embedded) | moving and parked cars; head and tail lights are my emissive overlay |
| Fire Hydrant (`fire_hydrant`) | https://polyhaven.com/a/fire_hydrant | Gonçalo Felicio | `assets/models/polyhaven_fire_hydrant.glb` (1k textures, packed from the glTF) | hydrants near the flythrough |
| Metal Trash Can (`metal_trash_can`) | https://polyhaven.com/a/metal_trash_can | GurJas Studios | `assets/models/polyhaven_metal_trash_can.glb` | bins near the flythrough |
| Painted Wooden Bench (`painted_wooden_bench`) | https://polyhaven.com/a/painted_wooden_bench | Kirill Sannikov | `assets/models/polyhaven_painted_wooden_bench.glb` | benches near the flythrough |

The Kenney kit's `License.txt` says "Creative Commons Zero, CC0". The Poly Haven glTFs were
packed into binary GLB (external `.bin` and 1k JPEG textures embedded) with a small script; the
geometry and textures are unchanged. The Low tier halves the textures in code and uses the 1k HDRI.
Procedural (no suitable CC0 source found or reachable): facades and windows, shopfronts, the
bus, lamps, signals, trees, pedestrians, steam and rain. The procedural cars are also the
fallback when a model fails to load.

The repacked Kenney GLBs have a desaturated colormap so the cars sit in the HDRI lighting. All CC0 per the Poly Haven API. Total assets: about 17 MB on disk. Web download per tier: High about 16 MB (2k sky, 1k textures, cars, props, pedestrians), Medium and Low about 5 MB (1k sky, 512 px textures, cars, pedestrians).

| Animated Human (Quaternius) | https://opengameart.org/content/animated-human-low-poly (`Animated Human by @Quaternius_0.zip`; its License.txt: CC0 1.0 Universal) | Quaternius | `assets/models/quaternius_human_walk.bin`: the zip's `Blend/Animated Human.blend`, its `Walk` action (one 24.8-frame loop) skinned by Blender 5.2 into 24 frames, plus one standing frame (the Idle pose with the legs of the rest pose); the model is barefoot, so skin weighted to the foot and toe bones is coloured as shoes; `quaternius_human_umbrella.bin` is the same walk with the right forearm raised to hold an umbrella (`hold`); positions as i16, normals as i8, a colour zone per vertex (read from the palette texture rows), the ground distance of one cycle in the header. Made by `tools/bake_human_blender.py` (run with `blender -b --disable-autoexec --factory-startup`) | pedestrians: each walker swaps between the 24 frames by distance walked; recoloured per outfit in code |

Kenney's car colour map (`assets/tex/kenney_car_colormap.png`, 512 x 512) is the palette texture that was embedded in the repacked car GLBs above (Car Kit 3.1, CC0); the demo recolours its paint swatches into 8 paint jobs and derives a packed roughness/metal map from it (glossy metallic paint, chrome trim, rubber) at start-up (`src/real.rs`).

Size work on the Poly Haven files (the sources are unchanged on polyhaven.com; the CC0 licence allows this): every `assets/tex/*.jpg` was re-encoded with ffmpeg at JPEG quality 3 (same 1k size), `assets/tex512/*.jpg` are 512 px versions of the same maps (web Low and Medium fetch these and store them under the `tex/` names), and the three prop GLBs had their embedded 1k textures reduced to 512 px by `tools/shrink_glb.py` (geometry byte for byte). `kenney_ambulance.glb` and `kenney_garbage-truck.glb` were never referenced and are removed.

Not usable: Poly Haven trees (jacaranda_tree has a 208 MB bin, polycount 312k). Trees are procedural: a branching trunk and a crown of 56 alpha-masked leaf cards with a generated leaf texture (`src/foliage.rs`); I found no CC0 low-poly tree pack that I could verify and fetch in the time (Kenney's Nature Kit is CC0 but I did not use it). Umbrellas are procedural. Wet-road streaks, puddles (with animated ripple normal maps, `src/foliage.rs`) and light pools are procedural, so is the distant skyline (dark boxes on rings, `city::far_city`).
