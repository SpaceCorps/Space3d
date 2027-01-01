# Optimize a model for Space3d

1. Set a target with the developer's platform, closest camera distance and on-screen size in mind.
   Record the source ID, license and changes. Keep the original and its receipt untouched.
   Run `space3d assets inspect assets/models/khronos-avocado.glb --json` on the source
   (use your model's path). Save bytes, triangles, primitives, materials, UV sets, morph
   targets, skins and animations. Counts cover stored meshes once, regardless of instances.
2. Capture the original at fixed resolution, lighting, pose, exposure and camera. Include
   front, side, back and grazing views plus the normal gameplay distance. Use the same
   headless Space3d test or story for every candidate. Check the silhouette, thin parts,
   seams, normal maps, transparency and specular highlights. Keep goldens unchanged.
3. For a static mesh, try a separate LOD (level of detail) with 75% of the triangles.
   In Blender import the GLB into an empty scene. Select the mesh, add a Decimate
   modifier in Collapse mode, set Ratio to 0.75, enable Triangulate and export a NEW
   GLB with modifiers applied. Keep UVs, normals, textures, materials, transforms and
   scale. Leave small and silhouette-critical pieces intact. Space3d's model editor also
   offers Decimate for simple geometry. Start with a fine grid and inspect each step.
   For a rig, morphs or animation, skip generic collapse. Use a rig-aware LOD workflow,
   preserve weights and joint hierarchy, and test extreme poses and every clip.
   For a reproducible trial on a trusted static GLB, inspect it first. Reject unsupported
   extensions, rigs, clips and morphs. In a scratch directory with new filenames, run

   ```sh
   space3d assets guide --blender-script > measure.py
   blender --background --factory-startup --python-exit-code 1 --python measure.py -- original.glb candidate.glb 0.75
   ```

   Use UTF-8 for the script. It skips meshes under 100 faces and measures the maximum
   shift of the convex outline in three projections at 256 px along the longest axis.
   This misses holes, concave edges and shading. Check the exported GLB in the game.
4. Run `space3d assets inspect candidate.glb --max-triangles 10000 --max-bytes 12000000 --json`
   with your actual limits. Compare counts to the original. Investigate lost attributes,
   changed material slots or missing clips. Inspect checks structure, not visual fidelity.
   If textures dominate bytes, reducing triangles alone may barely change download size.
5. Repeat the captures, run `space3d test` in the game and inspect the screenshot diffs.
   Use the project's image tolerance. As a starting point, reject a silhouette shift
   over one pixel at gameplay size, visible seam damage or changed motion. If the result
   passes, try 50%. If it fails, restore detail locally or try 90%. Keep the original
   up close when needed. Never update a golden just to make the check pass.
6. Report original and chosen paths, tool settings, triangle and byte deltas, target
   platform, camera distances, measured image differences and any untested views.
   Keep the original if no candidate passes. Run `space3d assets verify` for originals
   and `space3d assets credits` for attribution.
