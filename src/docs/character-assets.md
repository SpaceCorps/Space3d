# Character assets and transparent model cards

Build the CLI from this checkout with `cargo build --locked -p space3d-cli`.
Use `target/debug/space3d` for the commands below. Each command runs offline on
the CPU and creates new files. Existing destinations are protected. Use `-C`
to change the working directory or `--dry-run` to print the operation.

Inputs can be OBJ, glTF or GLB. Keep referenced buffers, materials and images
inside the model directory. Geometry exports flatten instances and transforms
into one static mesh. Exporting a drape preserves geometry, UVs and vertex colours
in glTF, with smooth normals regenerated after simulation. Reapply materials and
rigging separately. OBJ stores RGB vertex colours without alpha.

## Try the complete workflow

![A blue cloth with gold edging on two identical supports. The simpler mesh on the right uses the baked maps.](images/cloth-bake.webp)

The left mesh has 4,608 triangles. The right mesh uses 1,152 triangles plus
tangent normals and occlusion projected from the left. Both use the same
base colour texture. The example drapes the cloth over a moving sphere for
120 ticks and writes both glTF meshes and both 256 × 256 maps. With a graphics
adapter it also renders the comparison. Choose a new output directory.

```sh
cargo run --locked -p space3d-assets --features render --example drape -- drape-output
```

## Drape a garment

Start with a subdivided, indexed garment in the same coordinates as the body.
Use metres, with Y pointing up. Pin the waistband or shoulders by zero-based
vertex index in the imported mesh. Keep the garment outside the body at the start.

```sh
space3d mesh remesh torso.glb body.obj --resolution 96
space3d mesh cloth-bake robe.glb draped.gltf --pin 0,1,2 --surface body.obj --move-by 0 0.1 0 --ticks 180
```

Remeshing fills the union of closed shells with consistent outward winding.
Surface nets turn the grid into a connected triangle surface with new normals.
Choose 4–192 voxels on the longest axis. Thin details can disappear. Rebuild
UVs and colours after this operation. Skip remeshing if the body is already suitable.

The mesh collider moves by the specified translation over the entire bake. Its
faces collide on the outward side. For joint motion, supply `--body limbs.json`
alongside or instead of the surface. This example moves a capsule between two poses.

```json
[
  {
    "start": [[0.15, 1.4, 0], [0.35, 1.1, 0]],
    "end": [[0.15, 1.4, 0], [0.40, 1.2, 0.1]],
    "radius": 0.08
  }
]
```

The solver advances at 60 ticks per second. It welds coincident seam vertices
for simulation, distributes mass by triangle area and uses XPBD edge constraints
with opposite-vertex distances for bending. Simulate separate garments separately.
Capsule contacts are discrete. Increase substeps for fast motion. There is no cloth
self-collision or bone animation importer in this command.

For per-tick poses use `space3d_assets::edit::mesh` or `space3d_mesh_edit` directly.
Run CPU work through `space3d_tasks::spawn_compute` when calling from a game.

```rust
use space3d_core::MeshData;
use space3d_mesh_edit::{Cloth, ClothConfig, ClothSurface};

fn drape(robe: &MeshData, body: &MeshData) -> Result<MeshData, &'static str> {
    let mut cloth = Cloth::new(robe, ClothConfig::default())?;
    cloth.pin(0, robe.positions[0].into())?;
    let surface = ClothSurface::new(body)?;
    for _ in 0..180 {
        cloth.step_with_surface(1.0 / 60.0, &[], &surface, [[0.0; 3].into(); 2])?;
    }
    Ok(cloth.bake())
}
```

## Transfer detail

```sh
space3d mesh bake draped.gltf game.glb normals.png ao.png --size 1024 --distance 0.08 --radius 0.15 --samples 32
```

Use a simple mesh with non-overlapping UV0 islands in the same pose as the
detailed mesh. Rays project in both directions along low-mesh normals and choose
the closest surface within `--distance`. The output uses MikkTSpace, green up.
Cosine-weighted hemisphere rays measure visibility within `--radius`.
Use `--samples 0` for white visibility. Import **both maps as linear data**.
Zero alpha marks uncovered texels. Check misses before using the maps with mipmaps.

## Render a card

```sh
space3d mesh card leaves.glb leaves.png --size 512 --eye 0.25 0.1 1
```

The eye vector points from the model to the viewer. The orthographic renderer
fits the model in a square, traces four samples per pixel and composites both
sides of the geometry front to back. Output is straight-alpha sRGB. It supports
vertex colour, material base colour, nearest-sampled UV0 textures and alpha
modes. This is an unlit asset bake. Lighting and custom WGSL hooks belong to
the runtime renderer. Rust callers can use `render_model_card` on a loaded
model or `render_card` and `render_card_with` on a mesh.

## Material controls

```rust
use space3d_render::{CharacterShading, FilterMode, Material, TextureSource};

let wool = Material::srgb(0.3, 0.2, 0.1).with_reflectance(0.25);
let skin = Material::srgb(0.7, 0.45, 0.32).with_character_shading(CharacterShading::Skin);
let hair = Material::default().with_character_shading(CharacterShading::Hair);
let eye = Material::default().with_character_shading(CharacterShading::Eye);

fn ground(image: space3d_core::ImageData) -> TextureSource {
    let mut source = TextureSource::from_image(image);
    source.sampler.filter = FilterMode::Anisotropic(8);
    source
}
```

Dielectric F0 is `0.16 × reflectance²`. The default 0.5 keeps F0 at 0.04.
Metallic F0 follows base colour. The coating has its own reflectance. Skin
uses warm wrapped diffuse lighting, hair uses a strand highlight aligned to
texture V, and eyes add a corneal highlight. These approximations act on
direct lights. They do not model light transport through tissue or refraction.

Anisotropy uses linear filtering and mipmaps. Ratios clamp to 1–16 and the
backend can reduce the effective ratio. Existing sampler literals keep their
layout. Downstream exhaustive matches on `FilterMode` must handle
`Anisotropic(_)`. Build materials with the builders or `..Default::default()`.
