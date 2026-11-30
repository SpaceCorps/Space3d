# city_demo: fog, SSAO and screen-space reflections in a Rust wgpu renderer

*November 28, 2026 · tags: graphics, examples, webgpu, release-notes · https://space3d.dev/blog/city-demo-fog-ssao-ssr/*

[Pull request #76](https://github.com/SpaceCorps/Space3d/pull/76) added both a new example and three renderer effects. [Pull requests #77 and #78](https://github.com/SpaceCorps/Space3d/pull/78) listed the example on the site, and [#79](https://github.com/SpaceCorps/Space3d/pull/79) restored files that #78 had reverted. Play it at [/play/city_demo/](https://space3d.dev/play/city_demo/).

## The renderer additions

All of these are opt-in on `PostProcess` and off by default; the output is pixel-identical when they are unused.

- **Height and distance fog.** The Low quality tier keeps fog only.
- **SSAO,** screen-space ambient occlusion.
- **Screen-space reflections,** with blur, stretch and denoise.
- **World-scale texture tiling:** `cuboid_tiled`, `plane_tiled` and `Material::with_tiling`.
- **`Skybox::with_ground`.**

On WebGL2 the three screen-space effects are disabled. The API is documented in the [city effects API reference](https://space3d.dev/docs/graphics/city-effects-api/).

## The example

`examples/city_demo` is a procedural, rain-wet city at dusk with a flythrough of about two minutes, a free-fly mode (F) and quality tiers (Q). It uses CC0 assets from Poly Haven and Kenney, 34 MB in all, listed in the example's `ASSETS.md`.

## What was checked, and what was not

`cargo test -p city_demo`, clippy and fmt were clean, all nine GPU tests in `tests/city_effects.rs` passed, and `cargo check --target wasm32-unknown-unknown -p city_demo` passed. On an RTX 4090 the example ran at about 240 fps, which is the vsync cap, at High and Medium. When the pull request was written the web build had only been compiled, not run in a browser.

The limits are real: road reflections are still weak, cars and trees are low-poly, there are no people, and the author's own verdict was that it is not photoreal. Two tests that were already failing on that machine were noted in the pull request.

## Related

See the [graphics guide](https://space3d.dev/docs/graphics/), the [other examples](https://space3d.dev/examples.html), and the [W3C WebGPU specification](https://www.w3.org/TR/webgpu/).

## Related posts

- [Every Space3d example now runs in your browser (WebGPU with a WebGL2 fallback)](https://space3d.dev/blog/examples-run-in-your-browser/)
- [The Space3d editor in your browser: a Rust game engine editor on WebGPU](https://space3d.dev/blog/the-space3d-editor-in-your-browser/)
- [shield_demo: 3D hull shields in a Rust game engine, deterministic and tested](https://space3d.dev/blog/shield-demo-3d-shields-rust/)
