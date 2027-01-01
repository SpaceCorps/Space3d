# Character pipeline foundation (draft)

## Diagnosis from engine main 12ac1435

The quality problem is not only the number of polygons. The ordinary glTF loader
([source](src/loaders/gltf.rs)) imports triangles, scene-node TRS, metallic/roughness
materials, normal and other texture maps, tangents and UV1. The existing
[ModelData](src/model.rs) schema has no skin palettes, inverse-bind matrices,
JOINTS/WEIGHTS streams or animation clips. A rigged human loaded through that
static API is rendered in its base geometry, with no deformation. The city demo
[animation](../../examples/city_demo/src/animation.rs) picks a pre-baked mesh
frame and swaps Mesh3d handles instead of evaluating a continuous skeleton.
Adding vertices to that path cannot fix knee/elbow deformation, transitions,
foot contact, or facial expressions.

Coordinated with the independent asset tooling owner (#334): their CLI inspection reports skins/animations/morph targets/triangles/UV sets, and optional Blender measurement refuses animated or shape-key assets. Keep that tooling independent. The editor parse_model currently calls load_gltf then merged_mesh, before static decimate_to_grid. That is a lossy boundary: future editor import must inspect/reject rig or morph input before merged_mesh, or route it through CharacterModelData; it must not report successful rig-aware simplification. MeshData is deformed render output, not the authoritative rigged authoring format.

The existing [model editor](../space3d-editor-model/src/lib.rs) previews static
meshes with an orbit camera, runs mesh edits on a compute pool, and has undo
and decimation. [Mesh LOD](../space3d-mesh-lod/src/lib.rs) handles static
topology, UV/normal seams and progressive collapse. It has no skin or facial
stream remapping contract; **do not** pass rigged characters to that static
simplifier and assume their skeleton still works. This PR intentionally leaves
the ongoing model-catalog/mesh optimization work independent.

The existing
[render material/geometry pipeline](../space3d-render-resources/src/assets.rs)
already supports ordinary metallic-roughness PBR maps and mesh extras;
the standard forward shading uses GGX/IBL. This is a credible baseline for
authoring detailed skin, eyes, hair cards and clothes, not yet a specialized
photorealistic character shader.

## This draft: actual typed skin/pose reference

Request CharacterModelData instead of ModelData, using CharacterGltfLoader.
Both use the existing typed AssetServer, external dependency resolver and
static mesh/material/texture decode. The ordinary static loader and serialized
ModelData/Primitive/MeshData schemas are unchanged.

The opt-in loader retains node hierarchy, each skin's ordered joint palette,
inverse binds, paired JOINTS_0/WEIGHTS_0 and optional pair 1 (up to 8 influences),
and local translation, rotation and scale channels. Normalized integer skin
weights are converted and renormalized once. It rejects missing/unpaired
streams, invalid palette indices, cyclic/multi-parent graphs, nonfinite keys,
bad timestamps, duplicate channels and mismatched vertex streams. Authored
NORMAL is required for skinning because the static loader can duplicate
vertices when recalculating flat normals. Unsupported CUBICSPLINE, sparse character geometry/rig
streams, and morph targets/weight channels return a diagnostic, never a
pretend static/facial animation. This is an explicit STEP/LINEAR subset of
glTF 2.0, not a fully compliant character importer. The companion bounds nodes, skins, scenes, vertices, triangle indices, primitives and keys, checks dense accessor stride/offset/range and authored rest matrix TRS round-trip before the shared static decode, and rejects unreadable declared attributes/indices. Image decoding retains the existing asset loader path; the draft is for trusted artist/verified asset-authoring inputs, not an untrusted file sandbox or a claim that arbitrary decoded texture allocation is bounded.

Sampling is independent from the renderer. From the authoritative 20 Hz
simulation, use tick_rate=20 and sample_fixed at tick with alpha=0.
For presentation, use the same interval and 0<=alpha<=1. Sample idle and walk
clips, blend local TRS with blend, then propagate parent-first. Quaternion
slerp uses the shortest hemisphere. Do not interpolate two already-skinned
meshes or matrices. For a character's unrelated gameplay state, network the
authoritative state/transition start tick and deterministic clip identity/phase,
not a new simulation clock or 60 Hz simulation. Root motion, IK and collision
are not silently added by this loader.

The reference CPU skin path computes inv(meshGlobal)*jointGlobal*inverseBind
per joint, then a weighted affine matrix per vertex. It returns existing
MeshData, tangent/UV1 extras, material index, and model_from_mesh; apply that
mesh transform exactly once (it cancels the inverse in skinning, leaving the
joint transforms as required by glTF). Normals use the inverse transpose of
the blended linear transform, tangents are transformed and re-orthogonalized
against the normal. Singular matrices fail closed. Depth, shadow, forward and
picking must all use the same pose. This is a diagnostic/authoring reference,
**not** the final real-time crowd implementation. It allocates a mesh per
call. The renderer can retain a stable per-instance dynamic mesh handle and
use existing RenderAssets::update_mesh_with(handle,data,extras), as defined in
[render assets](../space3d-render-resources/src/assets.rs); do not allocate a
new mesh handle every render frame. A production GPU path must use the same
palette and vertex stream contract in all geometry passes.

### Native game or editor reference entry

    use space3d_assets::{AssetServer, Assets, CharacterModelData, PlayMode};
    // AssetsPlugin installed, typed asset requested asynchronously.
    // let handle = asset_server.load::<CharacterModelData>("character.glb");
    // When loaded:
    fn sample(character: &CharacterModelData, clip: usize, tick: u64) {
        let pose = character.sample_fixed(clip, tick, 20, 0.0, PlayMode::Loop).unwrap();
        let geometry = character.posed_primitive(0, 0, &pose).unwrap();
        // Inspect geometry.mesh, geometry.extras, material, model_from_mesh.
        // On GPU: update one stable mesh handle; preserve the same pose across passes.
    }

The tests generate an original four-vertex/two-joint glTF/GLB with translated
mesh node, nontrivial inverse bind, normalized u8 weights, actual mixed skinning,
authored tangents/UV1/PBR and STEP/LINEAR animation. This deliberately minimal
mathematical fixture reproduces the lost information and checks deformation;
it is not a screenshot of a human or an assertion of AAA quality.

## Authoring/profile workflow for realistic humans

1. **Rights and realistic source.** Create an owned anatomically proportioned
   human sculpt/scan, retopologized mesh with neutral pose, defined units and
   handedness; use owned or explicitly licensed scans/mocap/clothing/hair
   textures. Record source/provenance, license and artist authoring file, not
   assets copied from a commercial game. A contemporary AAA human is a quality
   bar (facial expression, silhouette, material/light response), not a source
   asset. Use physically plausible references at consented/authorized scope.
2. **Skinning/retargeting.** In Blender, author a standard deforming rig and
   verify influence regions at shoulder, neck, elbow, knee and hip through
   the complete joint range. Normalize bone weights, retain explicit inverse
   bind, stable joint names, reference pose, authored normals/tangents and UV
   islands. Keep nondeforming rig controls outside the exported skeletal
   definition. Export selected rig+mesh and named actions as glTF/GLB. Bake
   unsupported constraints/curves to LINEAR channels for this draft. Export
   material channels individually or packed according to glTF. The strict
   named joint map validator verifies matching names and joint ancestry;
   artist-specified rest axes and length correction, semantic humanoid roles,
   basis transforms and a proper retargeter are a later deliverable.
3. **Body performance.** Author idle, walk/run, turn, crouch, sit, recover,
   transitions and additive upper-body actions; record root motion separately
   and use in-place variants for authoritative movement. Build a deterministic
   animation graph with speed-driven blend spaces, phase alignment, contact
   curves, upper/lower body masks, and explicit interrupt/transition rules.
   Foot/hand IK and pelvis correction should use sampled geometry at the
   corresponding fixed tick with smoothing at presentation; gameplay
   collision remains authoritative and does not infer a body state from
   rendered skeletal motion. Remote interpolation should not resurrect a
   downed pose or advance its state machine twice.
4. **Faces.** Author neutral face, facial joint rig or named blendshapes,
   expression calibration, phoneme/viseme timing, eye blink/lid/brow/jaw
   channels. Extend the importer to retain facial delta POSITION/NORMAL/TANGENT
   and default/animated morph weights; morph in bind space before skinning.
   Implement expression mixing/limits, lip-sync, eye direction and correctives
   for extreme expressions. Facial shape keys are *not* available in this
   draft: reject them rather than claim facial animation.
5. **Appearance.** Existing PBR path first: color-managed base-color texture,
   nonmetal skin, calibrated roughness/specular, normal/AO, wrinkle detail,
   separate eye/hair/teeth/clothing materials, consistent HDR environment.
   Use actual alpha-tested hair cards with authored normals/tangents and
   correct transparency ordering; physically based eye iris/cornea/moisture
   and later transmission. Dedicated skin subsurface scattering, eye refraction
   and anisotropic hair scattering, cloth simulation/correctives, and higher
   resolution texture streaming are separate renderer milestones. Never
   market a gloss slider or vertex count as subsurface scattering.
6. **Rig-aware LOD.** Start with separately authored low/medium/high LODs
   bound to the same skeleton. Explicitly validate palette/name/hierarchy
   and transfer weights, facial shape deltas, UV/tangent/normal seams,
   and material IDs. Static simplification can be used on isolated rigid
   accessories, not a deforming body without remapping every stream. A future
   skinned simplifier must evaluate a representative range of posed shapes,
   normalize merged weights, maintain seams and measure *posed* geometric
   and shading error. Use cross-fade/hysteresis and reduce update rate at
   distance only after validating contact and expression changes.
7. **Editor/tooling.** A separate rig-aware character inspector (bone hierarchy,
   selected joint heatmap, timeline/pose scrub, blend preview, inspector of
   invalid weights and clips, retarget map and LOD compatibility) should extend
   existing model editor without breaking static undo/mesh operations.
   Refuse topology edits until complete skin/morph remap. Preserve asset-source
   checksums and artist .blend/project metadata; stable import manifests and
   automated validation for release. Existing external asset catalog owner
   continues static polygon budgeting independently; do not make catalog
   mesh decimation imply skin-safe processing.
8. **GPU/scale.** Upload immutable per-character bind meshes/influence data,
   dynamic per-instance palette buffers and previous/current pose, and
   introduce a shared skinning vertex path for depth/shadows/forward/picking
   and previous pose for motion vectors. Use measured batch/cull and LOD
   strategies, with an explicit CPU reference comparison. No per-frame
   duplicated topology or mesh recreation.

## Focused validation and actual original artist export

The isolated exact locked assets build (no default features, no renderer) passed
18 existing library tests, 24 existing integration tests and seven new character tests (49 automated). Scoped strict Clippy and formatting passed. An opt-in ignored test
also sampled an original CC0-derived custom human authored in Blender and supplied
privately by the character tooling collaborator. The verified GLB SHA-256 was
cb316034cc024f30b4b8a143330876b13d56fbf25a29e12efc26be8ad6e8da70 (3,248,148 bytes).
The asset imported as 63 nodes, 11 meshes, one 51-joint skin and one 0.8-second
run animation. Actual CPU deformation at 0.0, 0.2, 0.4, 0.6 and 0.8 seconds
preserved 56,923 vertices and 110,124 triangles with finite positions, normals,
and authored tangents, and changed geometry across phases. This is actual importer
and reference pose compatibility; not a renderer frame, a GPU benchmark, visual
photorealism sign-off or a claim that the model is integrated into a game.

Reproduce the original minimal tests with:

    cargo test --locked -p space3d-assets --no-default-features --lib --test character

To check a rights-verified original external GLB, set SPACE3D_CHARACTER_REFERENCE_GLB
to the local file and explicitly run:

    cargo test --locked -p space3d-assets --no-default-features --test character external_artist_glb_samples_actual_animated_geometry -- --ignored --nocapture

No external human mesh, textures, private file location or proprietary assets are
committed by this draft.

## Acceptance and measured quality gate (proposed, not achieved)

- Exact bind/reference pose and CPU/GPU agreement within a chosen epsilon
  under translation, nonuniform scaling, opposite-quaternion keys and
  normalization. Real pose/silhouette comparison, no collision/state jumps.
- Original artist-authored full human fixture, same rig and three LODs,
  motion clips and face expressions, source rights verified; at identical
  key/fill/HDR lighting and camera compare neutral/expressive close-ups,
  hands, hair, elbows/knees and gait. Save real renderer captures, not generated
  mockups. Inspect normal/tangent seams, contact slip and shadow consistency.
- Profile per-character pose sampling, skinning, draw passes, GPU buffers,
  memory/texture residency, LOD switch and frame-time p50/p95 using a measured
  target workload (e.g. 1 close-up actor, 10 midrange, 100 distant). Initial
  budgets should be selected from actual hardware/scene traces, not a generic
  promise of AAA speed or a universal target polygon count. Preserve the
  50 ms authoritative tick budget independently from render frame time.
- Use actual asset-validator errors and expected appearance review as a
  developer/artist sign-off; a passing minimal unit test is not a beauty bar.

References: [Khronos glTF 2.0 sections 3.7.3 and 3.11](https://registry.khronos.org/glTF/specs/2.0/glTF-2.0.html),
[Blender glTF export manual](https://docs.blender.org/manual/en/latest/addons/scene_gltf2.html).
Only original test data is in this draft; no commercial-game assets or
unlicensed human scans.

## Reference runtime and authoring vertical

The CPU-reference `CharacterFrame` and `render::CharacterRenderInstance` connect the rig to actual renderer assets. `prepare_frame` evaluates the active scene once, bounds duplicated mesh instances before allocating (default 150k vertices, 900k indices, 128 parts), and bakes full mesh-node affine transforms into model space with inverse-transpose normals, orthogonal tangents and unskinned mirrored winding (the skinned mesh-node transform cancels its inverse in the skin palette, preserving skin topology). Each visible part has an independent stable `MeshHandle`, real material and texture conversion; parts start hidden, and `show_when_ready` reveals the whole instance after its initial asset uploads (use the default synchronous first-pipeline mode for no missing pipeline parts); `submit` updates the existing `RenderAssets::update_mesh_with` handle rather than creating a new mesh per frame. `destroy` removes all owned entities/assets explicitly. The root transform remains game-controlled and never receives animation root displacement from this API. Authored tangents transfer intact; missing tangents use the existing renderer fallback, never static MikkTSpace topology splits on rig weights. Done on a compute pool, one pending job per visible reference actor and at most one new frame per committed tick; drop obsolete results by generation/tick, keep the last valid frame and do not backlog jobs. `CharacterAnimator` chooses real imported clips at host-supplied ticks, supports smooth blend/interruption/explicit one-shot restart and presentation alpha; there is no second simulation or implicit root-motion authority.

```rust,ignore
let mut anim = CharacterAnimator::new(&model, run_clip, PlayMode::Loop, committed_tick, 20)?;
let pose = anim.sample(&model, committed_tick, alpha)?;
let frame = model.prepare_frame(&pose, CharacterFrameBudget::default())?; // compute worker
let mut visual = CharacterRenderInstance::spawn(world, render_assets, &model, frame,
    Transform::IDENTITY, &ModelUploadOptions::default())?; // renderer owner
// Poll until true, keeping any proxy while false. Do not start CPU updates prematurely.
let _ready = visual.show_when_ready(world, render_assets)?;
// New state event only (not each render frame):
anim.transition_to(&model, another_real_clip, PlayMode::Clamp, next_tick, 4)?;
let frame = model.prepare_frame(&anim.sample(&model, next_tick, 0.)?, CharacterFrameBudget::default())?;
visual.submit(world, render_assets, frame)?;
visual.destroy(world, render_assets);
```

This path draws normal Mesh3d geometry for forward/depth/shadow passes. The backend can reuse equal-sized arena allocations but still converts and uploads all vertex/index/extra bytes and invalidates geometry epochs/RT data. This is intentionally a bounded one-actor correctness/authoring bridge, **not crowd GPU skinning**. For production GPU skinning add an opt-in skin stream, typed palette-index instance data, one shared deformation helper used by forward/GBuffer/GBufferSun/depth/depth-mask/shadow and other geometry passes, conservative animated bounds, previous pose motion vectors, resident shared material/texture cache and rigged LOD. Existing custom forward-only hooks cannot supply shadow/depth parity. Neither existing static decimator nor generic static batching can be treated as skin-aware.

Run the actual native preview with a locally authorized self-contained GLB (no asset bundled):

```sh
SPACE3D_CHARACTER_REFERENCE_GLB=/your/licensed/model.glb cargo run -p space3d --example character_preview
SPACE3D_HEADLESS=640x640 SPACE3D_SCREENSHOT=preview.png SPACE3D_SCREENSHOT_AT_FRAME=30 SPACE3D_CHARACTER_REFERENCE_GLB=/your/licensed/model.glb cargo run -p space3d --features test --example character_preview
```

The preview loads one rig, creates real Mesh3d children, submits async CPU poses at up to 20 Hz and actual materials/light/camera. The explicit local GLB path never goes into version control. The original Aren reference revised captured loop passed typed CPU import at 0/.1875/.375/.5625/.75 seconds (51 joints, 56,923 vertices, 110,124 triangles; finite normals/tangents); capture output and performance remain separate gates.

## Reusable capture conversion

See `src/scripts/character/README.md` for a generic BVH→export-rig→GLB workflow using Blender's background Python APIs, an explicit source/target mapping and per-clip author profile. The default does not infer a people's motion style from population labels. Record your own captures or obtain rights for intended deployment. No raw public dataset/converted motion or private model is bundled. Source capture licensing, original attribution, per-clip name/source/range/checksum and export review belong to the game asset pipeline. For a future native `space3d-mocap` library/CLI, use the same explicit profile contract, no implicit downloads or static fallback.
