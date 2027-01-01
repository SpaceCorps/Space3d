# Character authoring: captured BVH to engine GLB

This standalone Blender-background tool converts a local motion recording and your already bound export armature. It doesn't download captures, bundle dataset assets, invent a universal human skeleton, or provide a live IK solver. It supports legacy and layered Blender actions (verified Blender 4.3.2 and 5.2.3), an identity, unparented unconstrained target export armature with existing skin weights, no NLA, drivers or shape keys; exported meshes must not carry their own animation, constraints or external parent. **Always run in an isolated Blender background process.** Blender may export old fake-user actions even after the rig unlinks them, so the script clears all prior action datablocks from this unsaved working session and asserts exactly one new action. It never saves or changes your original .blend or overwrites your requested GLB.

```bash
blender -b your-character.blend --python-exit-code 1 --python src/scripts/character/retarget_bvh.py -- \
  --bvh /your/authorized/capture.bvh --profile /your/rig-profile.json --rig ExportRig --output /your/new-clip.glb
blender -b --factory-startup --threads 2 --python-exit-code 1 --python src/scripts/character/test_retarget_bvh.py
```

Profile schema v1, example synthetic names (replace all names/axes/frame choices with *your* rig/capture):

```json
{
  "schema_version": 1,
  "clip_name": "locomotion.run",
  "fps": 60,
  "reference_frame": 0,
  "start_frame": 42,
  "end_frame": 132,
  "source_to_target_basis": [[1,0,0],[0,0,-1],[0,1,0]],
  "mapping": {
    "pelvis": {"source":"Hips", "mode":"orientation"},
    "thigh.L": {"source":"LeftUpLeg", "mode":"aim", "child":"LeftLeg"},
    "shin.L": {"source":"LeftLeg", "mode":"aim", "child":"LeftFoot"},
    "foot.L": {"source":"LeftFoot", "mode":"orientation"}
  },
  "root": {"source":"Hips", "target":"pelvis", "policy":"in_place", "scale":0.01},
  "contacts": [{"source":"LeftFoot", "target":"foot.L"}],
  "target_contact_height": 0.06,
  "loop_correction_fraction": 0.25
}
```

- Source frame indices are zero-based, inclusive. `reference_frame` must be a known source neutral/reference pose for orientation mappings. The face/rig author must review reference orientations; bone names do not prove the same rest axes.
- `source_to_target_basis` must be a right-handed proper orthonormal rotation into Blender Z-up armature authoring coordinates. Export to glTF uses its ordinary axis conversion. Pick a heading per motion, not trajectory inference for idle/turn.
- `orientation` applies a world-space rotation delta relative to the source reference frame; `aim` maps a direct source segment direction onto target bone rest direction (twist is **not** reconstructed). Unmapped bones remain neutral. Use explicit scale from measured anatomical segment ratios and author controls; don't stand in invented finger/face capture.
- `root.policy`: `in_place` cancels net horizontal travel across the clip (keeps measured bob/residual), `stationary` removes horizontal displacement, `preserve` retains full observed source travel. The reported source displacement/speed is separate from game simulation velocities. Explicit endpoint correction is only for cyclic in-place/stationary motion; noncycling get-up/hit/start/stop actions should not be closed or looped.
- Optional contact pairs use measured source height and target **bone head** clearance; this is vertical floor adjustment, not shoe mesh collision, horizontal foot locking or terrain IK. Fine art contact/ground reaction and retarget fidelity must be reviewed. Use both feet where relevant. Without contacts, never synthesize unsupported clearance.
- Report exposes raw endpoint mismatch and actual source travel; reject bad source/range/mapping, inspect output and test importer before release. The completed output GLB has the profile’s exact clip name even when Blender exports a generic `Animation` name; duplicate/empty channels or multiple selected clips fail closed. Every actual binary animation sampler must span the complete new bake interval with strictly increasing times on the target FPS grid and finite matching output values. The exported root translation is compared at every baked frame to the newly keyed motion in glTF coordinates; a stale, truncated or mismatched channel aborts before any output is published. Multiple motions are separate reviewed clip exports on a compatible rig; a future asset assembly tool can consolidate them into one multi-animation GLB. The Rust animator consumes all real clips in the imported GLB, not placeholders.
- Keep source/checksum, explicit license, reference frame, mapping, duration, root/contact policy, motion provenance and rights in your game asset manifest. Commercial incorporation is not a blanket right to redistribute a raw or converted mocap dataset. Only redistribution-cleared or own recordings belong in a public release. Runtime never fetches raw BVH.

The synthetic regression creates and saves an original two-bone skinned strip with both active and orphan fake-user prior actions, then reopens it and bakes a distinct captured motion. It checks full sampler ranges/new root travel, rejects a truncated sampler and wrong root values with valid timestamps, verifies repeat loop export, source .blend SHA-256 unchanged, and no output overwrite. No downloaded or real person's capture is redistributed here.
