---
title: Character animation in Space3d, from motion capture to a walk cycle
description: Retarget a BVH recording in Blender, preview the rigged GLB in Space3d, blend idle and walk clips in Rust and time a footstep sound to each landing.
date: 2027-01-01
slug: character-animation-bvh-to-glb
tags: [animation, tutorial, assets]
---

Watch a character's heel as it lands. If it slides backwards across the floor while the knee bends correctly, the animation may be fine. The game could be moving the character at the wrong speed.

Here's how to take a walk from a motion recording into a Rust game, check the stride and add a sound at each landing. The [character tools](https://github.com/SpaceCorps/Space3d/pull/336) ship in [Space3d 0.5.0](https://github.com/SpaceCorps/Space3d/releases/tag/v0.5.0). Use a source checkout for the scripts and examples below.

## Choose a model that can move

A static model works well for a tree. The [level loader](/docs/level-assets/) combines geometry by material. For a character, the engine needs the skeleton, the weights that bind vertices to joints and an animation clip. Load that data with [CharacterModelData](https://github.com/SpaceCorps/Space3d/blob/main/src/crates/space3d-assets/src/character.rs).

If you already have a rigged GLB with a walk clip, skip to the preview. From your game directory, check the file first.

```sh
space3d assets inspect assets/models/walk.glb --json
```

Look for nonzero skin and animation counts. The character loader needs authored normals and supports STEP and LINEAR keys. Bake cubic curves to linear keys before export and leave out morph targets. Inspection alone cannot confirm a good bind pose.

## Map a recording to your rig

Start with a local BVH recording you have permission to use and a Blender file with a weighted character. The engine includes the conversion script. You supply both the recording and the rig. The [authoring guide](https://github.com/SpaceCorps/Space3d/blob/main/src/scripts/character/README.md) includes a sample JSON profile and the rig requirements.

1. Choose a neutral reference frame. Match the capture's hips, thighs, shins and feet to your own bone names and axes.
2. Pick two successive landings of the **same foot** as your cycle boundaries. Set the frame range and the capture rate in the profile.
3. Choose `in_place` when gameplay controls travel. This removes net horizontal displacement while keeping the bounce. Choose `preserve` to keep the recorded travel. Applying the same displacement again in gameplay will move the character twice.

From the repository root, run Blender in a separate background process. Replace the paths and armature name with your own. The script clears old actions in that session and writes one clip to a new file.

```sh
blender -b walker.blend --python-exit-code 1 --python src/scripts/character/retarget_bvh.py -- --bvh walk.bvh --profile walk.json --rig ExportRig --output walk.glb
```

Check the reported travel and duration. For example, a 1.4 metre stride over one second needs a game speed of 1.4 metres per second at normal playback. Contact pairs can adjust vertical clearance. You still need to check horizontal sliding and uneven ground yourself.

## Preview the first clip

Run the [character preview](https://github.com/SpaceCorps/Space3d/blob/main/src/crates/space3d/examples/character_preview.rs) from the checkout. The example prints the joint count and clip name and loops the first clip over a floor.

```sh
SPACE3D_CHARACTER_REFERENCE_GLB=walk.glb cargo run --locked -p space3d --example character_preview
```

```powershell
$env:SPACE3D_CHARACTER_REFERENCE_GLB = "walk.glb"
cargo run --locked -p space3d --example character_preview
```

Watch one full loop. A sudden jump at the seam usually calls for a better frame range. A twisted knee calls for a second look at the reference pose and mapping. For an in-place walk, check foot sliding again **in the moving game**.

## Blend into the walk

The Blender command exports a single clip. For transitions, export a GLB that contains both idle and walk on the same rig. In this example the game has already looked up their indices as `idle` and `walk`. Keep one [CharacterAnimator](https://github.com/SpaceCorps/Space3d/blob/main/src/crates/space3d-assets/src/character/animator.rs) per character.

```rust
// Start idle at tick 0 in a game running at 60 ticks per second.
let mut player = CharacterAnimator::new(model, idle, PlayMode::Loop, 0, 60)?;

// When movement starts, crossfade over 12 ticks (0.2 seconds).
player.transition_to(model, walk, PlayMode::Loop, tick, 12)?;
let pose = player.sample(model, tick, 0.0)?;
```

Use the game's actual tick rate. Sample on subsequent ticks and pass the pose to `prepare_frame` as in the preview. Try stopping halfway through the blend. Switching back to idle starts from the current pose, so the character shouldn't snap to a fully extended leg.

## Give the landing a sound

The [CLI catalog](/#catalog) includes a wooden footstep. From the game directory, review the source and licence before fetching the file.

```sh
space3d assets show sfx-oga-footsteps-wood01
space3d assets fetch sfx-oga-footsteps-wood01
space3d assets verify
```

Use `assets/sounds/sfx-oga-footsteps-wood01.ogg` with the [audio module](https://github.com/SpaceCorps/Space3d/blob/main/src/crates/space3d-audio/src/lib.rs). Put an `AudioEmitter` on the character and an `AudioListener` at the listening position. Have gameplay trigger the sound once when a simulation tick crosses a landing. The animator supplies poses and leaves event timing to the game.

A useful [fixed-tick test](/docs/testing/) advances one stride, counts two landings and then advances through idle with no further sounds. Review side-view screenshots at both contacts. The [Space3d skill](/claude-code.html) gives Claude Code the commands to run the tests and inspect the results.

The [Blender regression test](https://github.com/SpaceCorps/Space3d/blob/main/src/scripts/character/test_retarget_bvh.py) uses a synthetic rig to check the export. We ran that test and verified the downloaded footstep receipt. Foot placement, timing and the final look depend on your rig and recording. For a different way to animate a street full of pedestrians, see the [city demo's baked walk cycle](/blog/crowd-animation-in-space3d/).
