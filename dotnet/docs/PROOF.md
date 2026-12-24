# C# against Rust: what was measured

Measured on 24 December 2026, before this folder came into the engine's repository, and not repeated since. The bridge
now follows the engine's version. Every number is from one PC. The commands are here so that you can get your own.

## In short

**It works.** A game in C# plays in Chrome on the unchanged engine: a ball rolls and jumps, cubes fall and collide in
the engine's physics, each one collected gives a point and a sound. A changed line of C# is on the screen after about
a tenth of a second; the same change in the engine's Rust template took 17 s.

**Where Rust is better.**

- **Speed for many things.** The same rule, moving things every tick, is 20 to 60 times faster in Rust than in C#
  `Behaviour.Tick`, and 12 to 20 times faster than in C# rows. C# runs in an interpreter in the browser.
- **A smaller download**: 3.0 MB against 5.1 MB, and somewhat less memory, because there is no .NET.
- **Online games.** The engine's servers and replication are Rust only.
- **All of the engine.** C# sees only the part that `src/Space3d` offers.

So: C# for small and single-player games, up to about a thousand things with rules of their own. Rust above that.

## The numbers

| | C# | Rust, 3d template |
| --- | --- | --- |
| Changed line to the new picture, median / 95 % / most | 0.08 / 0.13 / 0.18 s | 17 s |
| Of it compiling, warm | 0.02 s (95 %: 0.07 s) | 12 to 15 s |
| First compile of a new compiler process | 0.9 to 3.2 s | - |
| First download, brotli | 5.1 MB (engine 3.25, .NET 1.81, library and game 0.04) | 3.0 MB of wasm |
| Start with an empty browser profile, median | 3.4 and 2.8 s in two runs, 4.5 s in a third of C# alone | 3.9 and 3.1 s |
| Memory of the page after a minute | 8 to 64 MB more | |

One tick has 16.7 ms, for the engine and C# together:

| Median of one tick, C# and the way between the halves | |
| --- | --- |
| 1,000 things steered by `Behaviour.Tick` | 0.6 ms |
| 5,000 things by `Behaviour.Tick` | 2.5 ms |
| 5,000 things by rows | 1.0 ms |
| 100 rays in one call | 0.1 ms |
| The same with the processor slowed down 4 times: 1,000 by `Tick`; 5,000 by `Tick`; 5,000 by rows | 2.5; 11.8; 5.7 ms |

On a computer that is both slow and busy, 1,000 things took 5 ms and 5,000 by `Tick` did not fit into a tick (37 ms).

- **Garbage collector**: in 60 s with 1,000 things the benchmark had no collection at all. A careless game that makes
  96 KB of new objects in every tick had 76, the longest adding 2.3 ms.
- **The same input gives the same end**: 3,600 ticks twice, in one process and in two, equal at every tick. Not
  promised: the same bits in a browser and on the desktop (not compared), or after a restart inside the same engine.

## How to measure it yourself

In the folder `dotnet`, after the build steps of the [README](../README.md):

| Command | What it measures |
| --- | --- |
| `node tools/measure/change.mjs` | Changed line to the new picture |
| `node tools/measure/rust.mjs <space3d CLI> <project of the 3d template>` | The same in Rust |
| `node tools/measure/ticks.mjs [slowdown]` | One tick, in C# and between the halves |
| `node tools/measure/steer.mjs` | The same rule in Rust |
| `node tools/measure/minute.mjs`, `churn.mjs` | Garbage collector and memory |
| `node tools/measure/start.mjs <dist/release of the template>` | Start of both games |
| `node tools/measure/all.mjs <space3d CLI> <project> [names]` | All of them |

Outputs go to `artifacts/measured/`. The conditions of the numbers above: 32 logical processors, NVIDIA graphics,
128 GB, Windows 11, headless Chrome with WebGPU and an empty profile for each start, files from the same computer,
.NET SDK 11 with the Mono interpreter and no workload. The computer was busy with other work; where that mattered, the
programs under test ran with priority "High", the C# and the Rust side alike.

## The game, played by key presses

`node tools/play.mjs` starts a headless Chrome, presses keys as a player would and takes these pictures.

| | |
| --- | --- |
| ![start](pictures/1-start.png) | ![a cube falls](pictures/2-cube-falls.png) |
| ![first cube collected](pictures/3-first-cube.png) | ![jump](pictures/4-jump.png) |
| ![five points](pictures/5-score.png) | ![falling off](pictures/6-falls.png) |

## Without a window: the same input, the same end

```bash
bash tools/build-engine.sh native                       # once
bash tools/build-dotnet.sh
"${SPACE3D_DOTNET:-dotnet}" build tools/Space3d.Headless -c Release
node tools/serve.mjs samples/roll-and-collect           # makes artifacts/games/roll-and-collect/game.dll; stop it after
"${SPACE3D_DOTNET:-dotnet}" exec artifacts/dotnet/bin/Space3d.Headless/release/Space3d.Headless.dll \
  artifacts/games/roll-and-collect/game.dll samples/roll-and-collect 3600
```

It plays `samples/roll-and-collect/play.txt` (keys at ticks) with the same `game.dll` that the browser gets. A
fingerprint over the exact bits of every thing and the fields of the C# objects is printed every 600 ticks.

## What happens when something goes wrong

`node tools/measure/break.mjs` for the page, `tests/Space3d.Tests/BreakTests.cs` for the rest.

| What | What happens |
| --- | --- |
| Exception in `Tick` | The game stops, the page shows message, class, method, thing, file and line; the next good build plays |
| Wrong type or unknown field in the scene file, unknown class, missing file | The game does not start and says which file, thing and field |
| Mistake in C# | File, line and column in the page; the old game plays on |
| Halves from different builds, or a game compiled for another bundle | It does not start, and says so |
| A thing used after it is gone | An exception with words; an old handle never reaches the thing that took its place |
| NaN as a position | Refused and counted, the game plays on |
| More than 16,384 things | An exception |
| An endless `while`, `do` or `for` | After 5 seconds an error with its line |
| An endless loop made with `goto` | The page around the game notices, stops it and starts it again |
| A method that calls itself without end | "The calls go too deep", with the behaviour |
| A damaged model, a missing sound | One sentence in the page; the game plays on |

## Known limits

1. **Phones and Safari were not tried**, a slow computer was only imitated, and no game of real size was made with it.
2. **`goto`, and one call that takes for ever, are not seen by the guard in loops.** `web/watch.js` stops them after
   15 seconds, without a line. It needs the game in a frame of its own (`sandbox` without `allow-same-origin`).
3. **The guard counts seconds**, so on a computer that stands still for 5 seconds in the middle of a long loop it can
   stop a good game.
4. **The compiler wants a free core.** It takes 0.02 s when it goes first and over a second when many compete with it.
5. **The compiler refuses files, network, threads and reflection, but that is no security border.** A game that
   somebody else wrote may run without a window only in a container of its own.
6. **A game may use what is left of .NET after trimming.** What is missing is an error with its line.
7. **Memory grows a little when bodies that touch each other go and are replaced in the same step**, about 10 bytes
   each. It is in the physics library (rapier 0.36.1); a test in `crates/space3d-dotnet-growth-tests` holds on to it.
8. **Not there yet:** touch buttons, mouse and gamepad; child things in scene files; saves; buttons, bars and pictures
   on the screen; pushing by force; a desktop window and NativeAOT.
