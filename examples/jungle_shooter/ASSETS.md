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
`include_bytes!`. Geometry, foliage cutouts, temple blocks, sky, effects and sounds are procedural.
