# Assets of `jungle_shooter`

The surface scans are [CC0 1.0 from Poly Haven](https://polyhaven.com/license).
The tower concrete is shared with `city_demo`.

| asset | URL | author | files used |
|---|---|---|---|
| Brushed Concrete 04 (`brushed_concrete_04`) | https://polyhaven.com/a/brushed_concrete_04 | Amal Kumar | `../city_demo/assets/tex/brushed_concrete_04_{Diffuse,nor_gl,arm}.jpg` (1k) |

The forest scans below are by Rob Tuytel. Each set in `assets/` contains
`{id}_{Diffuse,nor_gl,arm}.jpg` for colour, OpenGL normals and packed occlusion, roughness and metallic.

- [Bark Brown 02](https://polyhaven.com/a/bark_brown_02) on trunks
- [Brown Mud Leaves 01](https://polyhaven.com/a/brown_mud_leaves_01) on the forest floor
- [Mossy Rock](https://polyhaven.com/a/mossy_rock) on boulders

The forest maps are recompressed from the 1k JPGs with FFmpeg
(`-vf scale=WIDTH:-1:flags=lanczos -q:v 5 -pix_fmt yuvj444p`).
WIDTH is 512 for rock and all packed maps, 1024 otherwise. All sets are embedded with
`include_bytes!`.

## Botanical meshes

These derivatives are also [CC0 from Poly Haven](https://polyhaven.com/license).
The 1k glTF files and their separately supplied alpha masks were verified
against the source manifests. Blender 5.2 baked node rotation and scale into
the geometry and exported the variants as local-space meshes in one GLB per
species. Collapsing edges on the larger plants keeps their UV coordinates.
Ground placement, randomized yaw, size and tint come from the game.

| Plant | Source artists | In-game geometry |
| --- | --- | --- |
| [Calathea orbifolia](https://polyhaven.com/a/calathea_orbifolia_01) | Rob Tuytel and Rico Cilliers | `calathea.glb`, three broadleaf plants at 529–610 triangles |
| [Fern 02](https://polyhaven.com/a/fern_02) | Rob Tuytel and Rico Cilliers | `ferns.glb`, three ferns at 230–269 triangles |
| [Shrub 02](https://polyhaven.com/a/shrub_02) | Rico Cilliers | `shrubs.glb`, three shrubs at 680 triangles |
| [Bermuda grass](https://polyhaven.com/a/grass_bermuda_01) | Rico Cilliers | `bermuda.glb`, five grass shapes at 14–30 triangles and a 256 px Cycles seed-head bake in `bermuda_seed.png` |
| [Searsia lucida](https://polyhaven.com/a/searsia_lucida) | James Ray Cock and Jenelle van Heerden | `searsia.png`, transparent Cycles bake of grouped branches for the upper canopy |

The meshes use the original Poly Haven diffuse, OpenGL normal, ARM and
alpha maps. Colour and normals use 1024 px for calathea, ferns and shrubs
and 512 px for grass, with JPEG qualities 2 and 5 respectively. ARM maps
use 512 px at quality 6. The matching grayscale PNGs preserve fine silhouettes. In memory they share the existing coverage-preserving mip
generator. Palms, hanging vines, large tree skeletons, ruins and audio remain
procedural.
