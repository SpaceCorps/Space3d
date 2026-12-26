# C# against Rust: what was measured

Measured on 24 December 2026, before this folder came into the engine's repository, and not repeated since, except the
part [on the desktop](#on-the-desktop-nets-jit-against-rust), of 25 December. The bridge now follows the engine's
version. Every number is from one PC. The commands are here so that you can get your own.

## In short

**It works.** A game in C# plays in Chrome on the unchanged engine: a ball rolls and jumps, cubes fall and collide in
the engine's physics, each one collected gives a point and a sound. A changed line of C# is on the screen after about
a tenth of a second; the same change in the engine's Rust template took 17 s.

**Where Rust is better.**

- **Speed for many things, in the browser.** The same rule, moving things every tick, is 20 to 60 times faster in Rust
  than in C# `Behaviour.Tick`, and 12 to 20 times faster than in C# rows. C# runs in an interpreter in the browser. (The
  `Behaviour` figure compared unequal work, see the desktop part, and was not measured again in the browser.) On the
  desktop, with .NET's JIT, the C# rule takes 1.3 to 2.6 times as long as Rust's
  ([measured there](#on-the-desktop-nets-jit-against-rust)).
- **A smaller download**: 3.0 MB against 5.1 MB, and somewhat less memory, because there is no .NET.
- **Large online games.** A game in C# can be [multiplayer](#multiplayer), on the engine's replication and server,
  but so far its players share one computer, and how many a room holds was not measured.
- **All of the engine.** C# sees only the part that `src/Space3d` offers.

So, for the browser: C# for small and single-player games, up to about a thousand things with rules of their own. Rust
above that.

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

## On the desktop: .NET's JIT against Rust

Measured on 25 December 2026 on the same PC, with the engine as a library without a window and without drawing. The
game is the `game.dll` that the compile service makes for the browser (Release). Desktop .NET 11 runs it with its JIT,
tiered compilation as a shipped game has it, from a self-contained ReadyToRun publish of `tools/Space3d.Measure`, after
2,000 ticks of warm-up. The engine is a release build (Rust 1.98.1). Other builds and headless browsers kept the PC at
78 to 100 % of its processor, so the p99 and the worst tick show that load as much as the code.

Figures with slashes are **median / p99 / worst** in ms: for the first two the median of 5 runs, for the third the worst
tick of all of them. A run is one process and 2,000 ticks; C# and Rust run in turns. No measured tick had a garbage
collection or compiled anything.

The bench (`samples/bench`) steers 1,000 or 5,000 things, each towards a point that circles its home. Its ways did not
do equal work before: a `Behaviour` computed the circle (a cosine and a sine) for every thing, the row loop once a tick,
and in the Rust rule the compiler moved it out of the loop. Now both kinds are there on both sides. The circle once a
tick: rows, `behaviours-once` (new) and Rust `steer`. For every thing: `behaviours`, `entities`, `rows-each` (new) and
Rust `steer_each`. The row loop also does the maths of `Behaviour` now, in three dimensions (it left out the height).
All of these, in C# and in Rust, end with the same positions, bit for bit.

### The rule alone

C#: into .NET, the world's step with the rule, and out again. Rust: the loop as a system in the engine.

| Things | Circle | Rust | C# rows | | C# `Behaviour` for each thing | |
| --- | --- | --- | --- | --- | --- | --- |
| 1,000 | once a tick | 0.0048 / 0.0071 / 0.06 | 0.0094 / 0.013 / 0.89 | 2.0x | 0.011 / 0.017 / 0.46 | 2.2x |
| 1,000 | for every thing | 0.019 / 0.028 / 2.5 | 0.024 / 0.033 / 1.2 | 1.3x | 0.025 / 0.039 / 0.13 | 1.3x |
| 5,000 | once a tick | 0.024 / 0.036 / 5.1 | 0.048 / 0.067 / 1.1 | 2.0x | 0.063 / 0.106 / 2.5 | 2.6x |
| 5,000 | for every thing | 0.096 / 0.129 / 12 | 0.122 / 0.173 / 3.6 | 1.3x | 0.123 / 0.160 / 5.6 | 1.3x |

Through `Entity.Position` instead of the behaviour's own `Position`, 5,000 things take 0.137 ms (1.4x).

### The engine's side of the bridge

Before the rules the engine writes every thing's row (`pack`), after them it reads the changed rows back (`rows`).
Reading back looked up each changed thing on its own, which was most of this side. It now walks the world once, as
`pack` does (`space3d-dotnet-rows`). Measured in turns with the library from before:

| Median, ms | `pack` | `rows` before | `rows` now | Together before | Together now |
| --- | --- | --- | --- | --- | --- |
| 1,000 things that move | 0.0048 | 0.021 | 0.0062 | 0.026 | 0.011 |
| 5,000 things that move | 0.021 | 0.103 | 0.031 | 0.125 | 0.052 |
| 5,000 things, nothing moves | 0.023 | - | - | 0.024 | 0.023 |

At 5,000 moving things the p99 of the two together went from 0.18 to 0.08 ms.

Each setter in C# also writes one static flag that says that something changed. Taking it out, so that the engine always
reads the rows, changed nothing that could be measured (the rule of 5,000 behaviours took 0.122 ms both ways, 7 runs of
each in turns), so it stays.

### The whole tick

The engine's step with the bridge and the rule. The Rust game is `src/crates/space3d-dotnet-scene-bench`: the same scene
from the same files on the same engine, with the rule as a system in it.

| Things | C# way | C# | Rust, same work | |
| --- | --- | --- | --- | --- |
| 1,000 | rows, circle once | 0.031 / 0.041 / 1.1 | 0.011 / 0.017 / 0.07 | 2.7x |
| 1,000 | `Behaviour`, circle once | 0.031 / 0.043 / 0.83 | as above | 2.7x |
| 1,000 | rows, circle for every thing | 0.046 / 0.071 / 1.6 | 0.027 / 0.037 / 2.5 | 1.7x |
| 1,000 | `Behaviour`, circle for every thing | 0.045 / 0.063 / 2.2 | as above | 1.7x |
| 5,000 | rows, circle once | 0.130 / 0.171 / 2.3 | 0.050 / 0.068 / 5.1 | 2.6x |
| 5,000 | `Behaviour`, circle once | 0.151 / 0.236 / 2.6 | as above | 3.0x |
| 5,000 | rows, circle for every thing | 0.210 / 0.295 / 3.7 | 0.129 / 0.170 / 12 | 1.6x |
| 5,000 | `Behaviour`, circle for every thing | 0.208 / 0.263 / 12 | as above | 1.6x |

### Where C# loses

- A tick without drawing takes 1.6 to 3 times as long as Rust's: 0.08 to 0.10 ms more at 5,000 things, about half a
  percent of the 16.7 ms that a tick has. About 0.05 ms of it is the bridge.
- A tick in which nothing moves still takes 0.07 ms at 5,000 things: every row is written, and every behaviour is
  visited.
- **The processor's shadow stack (CET).** .NET builds executables with it turned on; `dotnet.exe` runs without. With it
  `Behaviour` rules take a fifth to a quarter longer: at 5,000 things 0.121 against 0.100 ms with the circle for every
  thing, and 0.061 against 0.048 with it once (7 runs of each in turns). The Rust rule takes at most 4 % longer with it.
  The tables above have it on, as a shipped game would. `<CETCompat>false</CETCompat>` in the program's project gives
  the time back and gives up a protection against attacks through return addresses. That is not decided.

Against the goals set before measuring: rows at most 2 times Rust (2.0, at the line); a `Behaviour` for each thing at
most 4 times (2.6); the engine's side of the bridge at most 0.2 ms at 5,000 things (0.05); a whole frame at most 1.25
times Rust: **not shown**, because a frame with drawing was not measured.

### The start

ReadyToRun does not change the ticks. It saves some tens of milliseconds at the start: the first tick ends 211 ms after
the process starts, against 232 ms without (median of 12 starts of each, in turns; at best 120 against 149 ms). With the
load one start took anything from 0.12 to 1.3 s, so the size of the gain is rough. NativeAOT was not tried.

### Measure it on your desktop

```bash
dotnet="${SPACE3D_DOTNET:-dotnet}"
bash tools/build-dotnet.sh
cargo build --release -p space3d-dotnet-native -p space3d-dotnet-steer-bench -p space3d-dotnet-scene-bench
"$dotnet" build tools/Space3d.Measure -c Release
for r2r in false true; do
  "$dotnet" publish tools/Space3d.Measure -c Release -r win-x64 --self-contained \
    -p:PublishReadyToRun=$r2r -o artifacts/measured/r2r-$r2r
done

# The tables: 5 rounds, about 6 minutes, in artifacts/measured/native.md
node tools/measure/native.mjs --program artifacts/measured/r2r-true/Space3d.Measure.exe
# With the shadow stack (the program's own executable) and without it (`dotnet exec`)
node tools/measure/native.mjs --to own
node tools/measure/native.mjs --exec --to exec
# The start: "first" (wall) and "firstProcessor" (processor time) in every line, in ms
export SPACE3D_NATIVE="$PWD/artifacts/measured/lib/space3d_dotnet_native.dll"
for i in $(seq 12); do
  for r2r in false true; do
    artifacts/measured/r2r-$r2r/Space3d.Measure.exe behaviours 1000 artifacts/games/bench/game.dll samples/bench \
      --warmup 1 --ticks 200
  done
done
```

For the bridge as it was, build `space3d-dotnet-native` from the commit before the change of `space3d-dotnet-rows`,
keep a copy of the library and add `--before <that library>`. The commands are those of Windows; Linux and macOS have
other runtime identifiers and file names, and nothing was measured there.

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

## Multiplayer

Checked on 25 December 2026 on one Windows 11 PC, with everything on `127.0.0.1` and the native libraries built without
optimisation for release. So this shows that it works, not how fast it is.

| What | What happened |
| --- | --- |
| `node tools/try-multiplayer.mjs`: the server and two desktop players of `samples/arena`, without a window | Each saw both walk, got both greetings and saw them counted by the server. One connection was cut: that player came back to the same thing, and both got new greetings |
| The same with `--web`: one player is the page in headless Chrome | The same: the page and the desktop player play in one room |
| The server from `space3d-dotnet-server-win-x64.zip` with a desktop player | Ready, `healthcheck --ready` 0, drained and ended with 0. `--check-config` takes the settings of the Docker image |
| The page behind another tab for 17 s | No frames are drawn, and the server dropped the player after 10 s. When seen again it joined again and had its thing |
| The page frozen for 45 s | It joined anew: the server had given its place up |
| `tests/Space3d.Tests` | 86 passed, of them the codec, rooms with virtual clients and the server's own process over a websocket |

```bash
node tools/try-multiplayer.mjs
node tools/build-site.mjs && node tools/try-multiplayer.mjs --web
```

**What it costs a page.** With the client in it, `engine_bg.wasm` grew from 3.24 to 3.45 MB brotli (10.6 to 12.1 MB
raw). Every page of a C# game loads it, one with a single player too; the first download above is from before.

**Not measured:** what a player or a room costs the server, how much goes over the network, play with delay or lost
packets, `wss`, Linux and macOS, and the Docker image, which only CI builds and starts.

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
   each. It is in the physics library (rapier 0.36.1); a test in `src/crates/space3d-dotnet-growth-tests` holds on to it.
8. **Not there yet:** touch buttons and gamepad; the mouse's wheel, grabbing it, and a ray from the camera to where it
   is; child things in scene files; saves; buttons, bars and pictures on the screen; pushing by force; NativeAOT. The
   desktop player runs games with the JIT; so far it was tried on Windows only, and without opening a window.
