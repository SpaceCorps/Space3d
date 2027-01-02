# Fast tests for Space3d games

Prepare once, then let every test run in what was prepared. A test should cost microseconds to a
few milliseconds: what it asserts, not the world it needs.

## Rust

`space3d-prepared` has no dependencies, so pure logic tests can use it without the renderer.
`space3d-test` re-exports it as `space3d_test::{Prepared, Snapshot}`.

```rust
use space3d_prepared::{Prepared, Snapshot};

// Built on first use, once per test process.
static LEVEL: Prepared<Level> = Prepared::new(|| {
    // Kept on disk as well, for runners with one process per test (cargo-nextest).
    let bytes = Snapshot::new("level")
        .input_path(concat!(env!("CARGO_MANIFEST_DIR"), "/assets")) // files the builder reads
        .input("seed=7")                                            // anything else it depends on
        .get_or_build(|| generate_level(7).to_bytes());             // the slow step
    Level::from_bytes(&bytes)
});

#[test]
fn door_opens() {
    let mut level = LEVEL.fresh();      // a copy of my own; LEVEL.get() to only read
    level.use_door(3);
    assert!(level.door(3).open);
}
```

* The disk key holds the test program's path, size and time, so changed code builds again. Files and
  environment variables read at run time count only when you name them. `SPACE3D_PREPARED_DIR` moves
  the snapshots; by default they are in `<target>/<profile>/space3d-prepared`.
* An app is not `Sync`: keep data in `Prepared` and make the app in each test, without a renderer:
  `let mut app = TestApp::no_render(); load(&mut app, &LEVEL.fresh());`
* Loading the snapshot must be much cheaper than building. If it is not, keep less in it.

## C# (`Space3d.Testing`)

```csharp
static readonly Prepared<Level> Level = new(() =>
    Level.FromBytes(Snapshot.GetOrBuild("level", () => Generate(7).ToBytes(),
        inputs: ["seed=7"], paths: ["assets"])),
    copy: level => level.Clone());

[Fact]
public void DoorOpens()
{
    var level = Level.Fresh();          // a copy of my own; Level.Value to only read
    level.Use(3);
    Assert.True(level.Door(3).Open);
}
```

A `TestGame` runs on one engine at a time and holds state: make one per test and dispose it. Keep
the expensive parts (compiled game, generated data, file bytes) in `Prepared`.

## Common mistakes

1. **The world is built in every test.** Put it in `Prepared`. Give tests a copy, not a rebuild.
2. **A renderer in a test that looks at no picture.** `TestApp::headless` and the builder's default
   open a GPU device per app. Use `TestApp::no_render()`; keep screenshot tests few.
3. **Waiting on the clock** (`sleep`, polling with a timeout, asserting "under 50 ms"). Step ticks
   (`app.step_ticks`, `app.run_until`, `game.Step`). Time budgets belong in benchmarks: on a busy
   machine they fail, and waiting is pure loss.
4. **Hours of simulation to assert one thing.** Start from a prepared state just before the event
   (settle it once, snapshot it), or call the function that decides it with that input.
5. **One test program per file.** Every file in `tests/` is linked on its own and prepares its own
   fixtures. Use one `tests/it.rs` (or `tests/it/main.rs`) with modules.
6. **Changing a shared fixture** (a `static` with a `Mutex`, a file several tests write, a
   `TestGame` kept between tests). Tests then depend on their order. Share read only, copy to change.
7. **Process-per-test runners.** Under cargo-nextest `Prepared` alone builds once per test. Add
   `Snapshot`.
8. **Unoptimised simulation code.** In `Cargo.toml` of the workspace:
   ```toml
   [profile.dev]
   opt-level = 1
   [profile.dev.package."*"]
   opt-level = 3
   [profile.dev.package.my-sim]   # the crate whose loops the tests spend their time in
   opt-level = 3
   ```

## Find the slow ones

`cargo nextest run` prints the time of every test. Time one preparation and one test apart: if a
test takes about as long as the preparation, it is preparing again.
