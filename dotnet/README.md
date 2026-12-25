# Space3d games in C#

Games in C# on the [Space3d](../README.md) engine. The engine (loop, physics, drawing, sound) is Rust, built once in
release mode. A game is one small dll of about 10 KB, so a changed line needs a C# compile and a restart inside the
page, and no Rust build.

**This is a preview.** It works in the browser and as a native library for tests. It has no desktop window yet, its
C# names can change with every release, and C# sees only a part of the engine. What was measured, what failed and
what is missing: [docs/PROOF.md](docs/PROOF.md).

**Which one to choose.** C#: small and single-player games, up to about a thousand things with rules of their own.
Rust: online games, very many things, or the best speed there is. Going from C# to Rust later means writing the
rules again; scene files, pictures and sounds stay.

```csharp
public sealed class Ball : Behaviour<RollAndCollect>
{
    public float Speed = 6f, Jump = 5.5f; // the scene file can set these

    public override void Tick()
    {
        var stick = Input.Stick("move");
        var want = new Vector3(stick.X, 0, -stick.Y) * Speed;
        Velocity = Maths.Lerp(Velocity with { Y = 0 }, want, 8f * Time.Step) with { Y = Velocity.Y };
        if (Input.Pressed("jump") && Physics.Ray(Position, Dir.Down, 0.6f, ignore: Entity).Hit)
            Velocity = Velocity with { Y = Jump };
    }

    public override void Hit(Entity other)
    {
        if (other.Get<Cube>() is { } cube) Game.Collect(cube);
    }
}
```

There are two ways to begin: from the repository, with Rust, as below; or with the finished [bundle](#the-bundle)
of a release and nothing but the .NET SDK.

## From nothing to a game in the browser

You need

- [Rust](https://rustup.rs); rustup takes the right version by itself,
- the [.NET SDK 11](https://dotnet.microsoft.com/download), without any workload,
- [Node](https://nodejs.org) 24 or newer,
- on Linux what the engine needs: `libasound2-dev libudev-dev libxkbcommon-dev libwayland-dev libdbus-1-dev pkg-config`,
- and, if you like, `wasm-opt` from [binaryen](https://github.com/WebAssembly/binaryen/releases), which makes the engine a
  little smaller.

On Windows run the commands in Git Bash. When the `dotnet` on your path is an older one, name the right one:
`export SPACE3D_DOTNET=/path/to/dotnet`.

```bash
git clone https://github.com/SpaceCorps/Space3d
cd Space3d/dotnet
cargo install wasm-bindgen-cli --locked --version 0.2.130

bash tools/build-engine.sh web      # the engine for the browser: many minutes, once
bash tools/build-dotnet.sh          # .NET, the C# library and the compile service: a minute, once
node tools/build-site.mjs           # puts both together
node tools/serve.mjs samples/roll-and-collect
```

Play at <http://localhost:4780/?live>: arrow keys or WASD roll the ball, Space jumps. Then change a line in
`samples/roll-and-collect/src/Game.cs`, for example `Jump = 5.5f` to `Jump = 9f`, and save. The page plays the new game;
a mistake shows as a message with file and line, and the old game goes on.

`node tools/serve.mjs templates/basic` plays the other game, which also takes a finger.

## Tests

```bash
bash tools/build-engine.sh native                                          # the engine as a native library, once
"${SPACE3D_DOTNET:-dotnet}" run --project tests/Space3d.Tests -c Release   # C# games on the real engine
cargo test -p space3d-dotnet-bridge-tests                                  # layout, rows, scene files
cargo test -p space3d-dotnet-growth-tests                                  # what is left when things come and go
bash tools/check-drift.sh                                                  # a field moved only in Rust is noticed
node tools/play.mjs                                                        # plays in a headless Chrome, with pictures
```

A game is tested without a window, tick by tick, and the same input gives the same end:
[templates/basic/tests](templates/basic/tests/Program.cs) shows how.

## The bundle

`bash tools/bundle.sh` makes, in `artifacts/bundle`, what a release offers to those who do not want to build Rust:

| File | What is in it |
| --- | --- |
| `space3d-dotnet-web.tar.zst` | `page/` (loader, engine, trimmed .NET), `references/` (what a game is compiled against), `game.props` (how), `template/`, licences, `bundle.json` |
| `space3d-dotnet-<system>.zip` | `native/`: the engine as a library, `Space3d.Testing.dll`, `test.props`, `bundle.json` |
| `space3d-dotnet-SHA256SUMS` | The sums of the others |

`bundle.json` holds the version, the hash of the memory layout, the commit, the tools and the sum of each file. **Files of
different bundles do not belong together.** A game compiled for one bundle has to be compiled again for the next.

Releases after 0.2.0 get these files. A new game from them, on a computer with the .NET SDK only:

```bash
mkdir -p my-game/space3d && cd my-game
tar -xf ../space3d-dotnet-web.tar.zst -C space3d       # needs zstd; the tar.exe of Windows 11 has it
unzip -q ../space3d-dotnet-linux-x64.zip -d space3d    # for the tests: the one of your system
cp -r space3d/template/. .
dotnet build                                           # the finished page: bin/page
dotnet run --file serve.cs                             # play at http://localhost:4790/
dotnet run --project tests                             # plays it without a window
```

On Linux the tests need three libraries of the system: `libasound2 libudev1 libdbus-1-3` (on Ubuntu 24.04 `libasound2t64`).
The page needs none of them. `bin/page` is plain files for any web server. Compress them there (brotli makes the page about a third of its size).
`bash tools/try-bundle.sh` does the steps above with the files in `artifacts/bundle` and plays the page in headless Chrome.

## Where things are

| Folder | What |
| --- | --- |
| `../crates/space3d-dotnet-wire` | The memory both halves share: the only place where it is written by hand |
| `../crates/space3d-dotnet-gen` | Makes `Wire.g.cs`, `wire.g.js` and `docs/wire.md` from it |
| `../crates/space3d-dotnet-rows`, `-scenes`, `-host` | Slots and rows; scene files; the plugin with loop, commands and calls |
| `../crates/space3d-dotnet-bounds`, `-files` | The box around a model file; the files of a game |
| `../crates/space3d-dotnet-web`, `-native` | The two shells of the engine: browser module, native library |
| `../crates/space3d-dotnet-bridge-tests`, `-growth-tests` | The Rust tests of these |
| `../crates/space3d-dotnet-steer-bench` | The bench's steering in Rust, for `tools/measure/steer.mjs` and `native.mjs` |
| `../crates/space3d-dotnet-scene-bench` | The bench scene as a game in Rust, for `tools/measure/native.mjs` |
| `src/Space3d` | What games use. Knows no platform |
| `src/Space3d.Browser` | .NET for the browser, trimmed by `games-may-use.xml`. The only project that knows the browser |
| `src/Space3d.Testing` | `TestGame`: a game without a window |
| `samples/roll-and-collect` | The sample: one C# file, two scene files, one sound |
| `templates/basic` | What a new game starts from |
| `web` | The page: loads both modules, compares their hash, copies the blocks |
| `tools/Space3d.Compile` | The compile service: text in, dll or messages out, without MSBuild and without running the game |
| `tools/bundle.sh`, `tools/bundle` | The files for others, and how a game and its tests are compiled with them |
| `tools/measure` | The measurements of `docs/PROOF.md` |
| `tools/Space3d.Measure` | Times ticks on desktop .NET, for `tools/measure/native.mjs` |
| `artifacts` | Everything that is built, not in git. Several GB with the cargo folder of the prebuilt engine |

After a change of `space3d-dotnet-wire` run `cargo run -p space3d-dotnet-gen` and build all parts again; CI fails when the
made files are older than the layout. The version is that of the engine, taken from the workspace's `Cargo.toml`.
