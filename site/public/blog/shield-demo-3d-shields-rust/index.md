# shield_demo: 3D hull shields in a Rust game engine, deterministic and tested

*November 21, 2026 · tags: examples, deterministic-simulation, rust, release-notes · https://space3d.dev/blog/shield-demo-3d-shields-rust/*

`shield_demo` is an example in the Space3d repository that builds the shield system for SpaceCorps 2027 on the engine. It arrived in [pull request #58](https://github.com/SpaceCorps/Space3d/pull/58), became [playable in the browser in #61](https://github.com/SpaceCorps/Space3d/pull/61) and got a new rule in [#70](https://github.com/SpaceCorps/Space3d/pull/70). You can play it at [/play/shield_demo/](https://space3d.dev/play/shield_demo/) (it loads about 40 MB of ship models) or read [the source](https://github.com/SpaceCorps/Space3d/tree/main/examples/shield_demo).

## What the shield does

Every ship gets a shield that hugs its hull. Each bolt makes a wave on it. The share of a hit that the shield does not absorb pierces it, and when the shield breaks it dissolves into fragments. The Aegis stretches the carrier's shield into a bubble over its group. Controls: click or Space to fire, F for the Aegis, B to break, R to restore and 1 to 4 for the quality tier.

## The follow-up: your own Siphon

In #70 your own Siphon refills your shield, and you see it happen. The probe leaves from your ship, and the packets come back into your shield on the side facing the target. When the first packet lands, your shield takes in 7% once per drain, up to 100%. The gain is a game rule applied in the simulation step, so its timing does not depend on how many visual packets the effects draw.

## Why it is a good test of the engine

- **Deterministic simulation.** Rules run in `Stage::FixedUpdate` at the engine's fixed tick rate. Keyboard, mouse and panel commands are queued and applied on the next tick. The rules and the effects use separate random generators, so the outcome does not depend on the quality tier or on whether sounds are loaded.
- **Tests without a GPU.** The tests drive time with `App::step_ticks` and need no graphics adapter. They cover a volley making waves, wear down to a break and restore, the Aegis taking hits and ending, and the same result across runs and across quality tiers. `the_simulation_is_deterministic` still passes after the Siphon change.
- **Regression checks that bite.** For one Siphon test, the author checked that it fails if either of the two Aegis fixes is removed.
- **Web and native.** The example builds for the browser; its clippy and `cargo check` pass for `wasm32-unknown-unknown`.

See [the testing guide](https://space3d.dev/docs/testing/) for how `step_ticks` and golden screenshots work, and [our explainer on deterministic simulation](https://space3d.dev/blog/deterministic-simulation-and-golden-screenshot-tests/).

## Related posts

- [city_demo: fog, SSAO and screen-space reflections in a Rust wgpu renderer](https://space3d.dev/blog/city-demo-fog-ssao-ssr/)
- [Deterministic simulation and golden-screenshot tests in a Rust game engine](https://space3d.dev/blog/deterministic-simulation-and-golden-screenshot-tests/)
- [Fixing flaky Rust tests at the root: WebSocket close resets and f32 particle pre-aging](https://space3d.dev/blog/fixing-flaky-tests-at-the-root/)
