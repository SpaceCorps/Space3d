# Open models and effects in Space3d

Search the embedded index from anywhere. Only a fetch of a missing file needs the network. The CLI has no API keys, login or telemetry. Run it in the game directory or pass `-C <game>`.

```sh
space3d assets sources
space3d assets browse --kind model --limit 10
space3d assets search "tree oak" --source nature
space3d assets search "wood TinyWorlds" --format ogg --max-bytes 10000
space3d assets show nature-tree-oak
space3d assets fetch nature-tree-oak --dry-run
space3d assets fetch nature-tree-oak
space3d assets fetch sfx-oga-footsteps-wood01
space3d assets inspect assets/models/nature-tree-oak.glb --max-triangles 10000
space3d assets inspect assets/sounds/sfx-oga-footsteps-wood01.ogg --max-bytes 10000
space3d assets verify --json
space3d assets credits
space3d assets guide
```

All commands take `--json`. Search matches every word, ignoring case. Omit the query to browse. Use `--limit` (1–1000) and `--offset` for stable pages in catalog order. IDs are source-prefixed. For automation, take `items[].id` from search, review `asset.evidence` from show, then pass the ID to fetch. A successful fetch reports `saved`, `verified` or `planned`. Use the reported `asset.file` relative to the project. For a model, use that path in [MeshSource](level-assets.md). Keep a derivative under a new name.

## Reproducible imports

The catalog stores metadata, never the assets. The first download trusts the pinned GitHub revision over HTTPS. Fetch bounds the body by the catalog byte count (at most 32 MiB), checks the format and writes a SHA-256 receipt to `space3d-assets/<id>.json` before publishing the asset. Commit the receipt and pin your CLI version. Commit the asset too if a future upstream outage must not break your builds. Git must treat the binary asset as binary.

Running fetch again checks the local file or restores a missing one from the same catalog entry. It refuses to overwrite an untracked or modified file, or to silently change pins. An interrupted write can leave a receipt alone. Rerun fetch with that ID. A changed catalog pin requires the original CLI or deliberate review of a new import. Do not edit receipts to silence a mismatch.

Verify checks files named by receipts, even offline. It cannot discover a deleted receipt or validate edits to both a receipt and its asset. Credits includes all receipts, even if a file is missing. Run verify first. Inspect and verify return exit code 1 on a failed check. Budget violations and verification failures also produce structured reports. Other errors go to stderr. Bad CLI arguments exit with code 2.

Inspect accepts local files up to 512 MiB. Audio checks identify RIFF WAVE, Ogg Vorbis and FLAC headers without decoding samples. GLB checks parse embedded glTF 2.0 metadata and count triangles, including strips and fans, once per stored primitive. Counts include unused meshes and exclude instance multiplication. UV sets are summed across primitives. External images or buffers and some extensions are unsupported. Header checks cannot guarantee playback, rendering or the artistic suitability of any asset.

## Catalog coverage

The selection below uses [CC0 1.0](https://creativecommons.org/publicdomain/zero/1.0/). It covers individual, directly addressable game assets with a recorded license statement. It is a snapshot of upstream claims. Check the pinned evidence in `show`, especially for third-party mirrors. No music packs, archive extraction, arbitrary URL fetching or code execution are part of fetch.

| Key | Files | Selection and evidence |
| --- | ---: | --- |
| kits | 1,542 | [Kenney and Quaternius packs](https://github.com/Touhid-HZ/shooter-asset-library/blob/1009454e3be1490de7e25a14191a3f3248b06a6d/ATTRIBUTION.md) including buildings, characters, props, nature and vehicles |
| nature | 8 | [Environment GLBs](https://github.com/syuhei176/ai-game-assets/tree/ebfd758dea8db5793c765cc72564efadb36a4ed0) |
| khronos | 4 | [glTF Sample Assets](https://github.com/KhronosGroup/glTF-Sample-Assets/tree/6927e3f720516e33929f0361d564a2c075f4b3d2/Models) with individual evidence for Avocado, BoomBox, Lantern and WaterBottle. Other models can carry different terms |
| ui | 100 | [Kenney interface sounds](https://github.com/hipdiscovery/Free-Sound-Effects/tree/ccf4e003cecb43b020e2b03a685a3f76cd732d9f) |
| sfx | 1,266 | [Kenney and OpenGameArt packs](https://github.com/Mcamento8/open-game-sfx-index/blob/34bbe8b525b5ceff3804915ea745532af11f6055/ATTRIBUTION.md), excluding jingles and the interface pack already covered by ui |
| foley | 133 | [Ben Burnes micro packs](https://github.com/lavenderdotpet/CC0-Public-Domain-Sounds/tree/f2b6264f9ab89fabc266914c3654685d68c5a39b) for cats, knives, whooshes, paper cutters and cans |

Counts are indexed files. Different collections may contain identical content. No finite list covers every open repository. The following are useful additional discovery sources.

| Source | Integration considerations |
| --- | --- |
| [Kenney](https://kenney.nl/assets), [Quaternius](https://quaternius.com/) and [OpenGameArt](https://opengameart.org/) | Prefer the original pack to check credits and terms. Individual packs often require archive handling. Only the selections above are indexed. |
| [Poly Haven](https://github.com/Poly-Haven/Public-API/blob/master/ToS.md) | CC0 assets. Identify the application in API requests and handle multi-file materials and textures. |
| [Poly Pizza](https://poly.pizza/l/a8UTwHoG4K/credits) | Mixed CC BY and CC0. Track individual licenses and required credit. |
| [Freesound](https://freesound.org/docs/api/terms_of_use.html) | Per-sound licensing and separate API conditions including commercial access. |
| [Openverse](https://api.openverse.org/v1/) | Rate-limited audio search with mixed licenses. Validate the original page and file host for each result. |
| [SoundKit](https://github.com/soundza/soundkit), [FoleyKit](https://github.com/rudqlsdla/foleykit) and [Free SFX Library](https://github.com/Robj1925/free-sfx-library) | Check external media links, generated or release-only files, duplicate packs and mixed content before indexing. |

## Updating the index

From `src/crates/space3d-cli/src/commands/assets`, run `python refresh.py` with Python 3.10+ and network access to GitHub. It reads pinned Git trees and streams the kits archive (about 373 MB) to a temporary file. It checks GLB JSON chunks without extracting the archive. This excludes 1,767 kits with missing sidecars. To add a pack, verify the license of the actual assets separately from that of the code, pin a commit and evidence path in `SOURCES`, then add an explicit credit and file selection rule. Keep one asset kind per key. Check ID changes and removals, run `cargo test --locked -p space3d-cli`, and fetch representative files from a scratch project before shipping. Never assume a repository-wide software license applies to every file.

## Reducing triangles

Use `space3d assets guide` for a step-by-step agent workflow with visual checks. To repeat the static mesh trial in an empty scratch directory with Blender 5.2 on PATH, use UTF-8 output redirection.

```sh
space3d assets fetch khronos-avocado
space3d assets inspect assets/models/khronos-avocado.glb --json
space3d assets guide --blender-script > measure.py
blender --background --factory-startup --threads 2 --python-exit-code 1 --python measure.py -- assets/models/khronos-avocado.glb candidate.glb 0.75
space3d assets inspect candidate.glb --max-triangles 512 --json
```

The optional script exports a separate candidate for a trusted static mesh. It measures projected convex outlines in 360 directions per view, at a scale of 256 pixels along the longest axis. A small shift can hide changed holes, seams, sampler settings or lighting. Render the original and the candidate under identical conditions in the game before accepting an LOD. Reducing geometry can have little impact on a texture-heavy file.
