# Fixing flaky Rust tests at the root: WebSocket close resets and f32 particle pre-aging

*November 21, 2026 · tags: testing, rust, networking, release-notes · https://space3d.dev/blog/fixing-flaky-tests-at-the-root/*

A flaky test is a bug report you have not read yet. In [pull request #64](https://github.com/SpaceCorps/Space3d/pull/64) and [#68](https://github.com/SpaceCorps/Space3d/pull/68) we root-caused every failure: no `#[ignore]` and no longer sleeps. Several of them were real engine bugs.

## 1. A server close that clients saw as a reset

`all_in_one_quick_play_three_clients_then_drain_checkpoints_and_closes` failed on Windows, 8 times in 216 runs under CPU contention. The clients logged `os error 10053/10054` (connection aborted or reset) instead of `Disconnect(ServerShutdown)`. The WebSocket server sent its Close frame and dropped the socket while clients were still sending inputs and acknowledgements, and the operating system answered with a reset. The fix is in #64.

## 2. The mirror image: a client that closed too fast

`room_and_client_over_a_real_websocket` failed about one run in five locally: the slot was still listed after the client left. The client closed its TCP socket while the server's snapshots were still unread, the OS answered with a reset, and the server never saw the client's Leave. The client's close now lingers. In #68 the result was 0 failures in 80 runs, against 12 in 60 before. A separate macOS failure was a round-trip bound of 200 ms against a measured 201.78 ms; because the test's own sleeping loop adds scheduling time, the bound is now a 2 second sanity check.

## 3. f32 cancellation in particle pre-aging

`entry_bounds_contain_every_particle` is a property test, and the failing input replays deterministically (it is now a regression test). `pre_age`'s closed form `(t - k)/drag`, with `k = (1 - e^(-drag*t))/drag`, cancels catastrophically in `f32` for small `drag*t`. With drag 5.6e-5 and gravity 8.8, a particle was born 47 m from its emitter, when the true value is about 1e-4. Small values of `drag*t` (below 0.05) now take a different path.

## 4. A property that ignored a clamp

`capacity_bound_holds` replayed bursts of up to 24 particles every 0.28 ms over a 1.04 s window, which needs about 90,000 live particles, above `MAX_LAYER_CAPACITY` (65,536), which clamps the ring buffer by design. The property claimed there is no overwrite even under the clamp. It now covers unclamped layers only, and `capacity_clamp_overwrites_by_design` pins the clamped behaviour.

## Other flaky tests

[#60](https://github.com/SpaceCorps/Space3d/pull/60) holds the cluster handoff's checkpoint upload instead of racing it (a macOS flake), [#62](https://github.com/SpaceCorps/Space3d/pull/62) makes the multiplayer arena readiness wait report the child's output and fail fast if it exits, and [#63](https://github.com/SpaceCorps/Space3d/pull/63) compares an editor panel width across selections to 1 px.

## Verification

The net, server and particles suites passed with clippy clean, and the particle properties ran 400 times with fresh random seeds (about 32,000 cases) without a failure. Read more about how the engine tests are written in [the testing guide](https://space3d.dev/docs/testing/) and in [our post on deterministic simulation](https://space3d.dev/blog/deterministic-simulation-and-golden-screenshot-tests/).

## Related posts

- [Deterministic simulation and golden-screenshot tests in a Rust game engine](https://space3d.dev/blog/deterministic-simulation-and-golden-screenshot-tests/)
- [A fresh Cargo resolve broke our scaffold: the glam mint fix and a CI guard](https://space3d.dev/blog/fresh-resolve-glam-mint-fix-and-ci-guard/)
- [shield_demo: 3D hull shields in a Rust game engine, deterministic and tested](https://space3d.dev/blog/shield-demo-3d-shields-rust/)
