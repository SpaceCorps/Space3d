---
title: Point lights in Rust: a city lit by the 16 nearest
description: Point lights in Rust with Space3d: how the renderer picks the 16 nearest, how they fall off, and how city_demo lights a whole street from a small pool.
date: 2026-12-22
slug: point-lights-in-space3d
tags: [daily, rendering, lighting, examples]
image: /img/blog/2026-12-22-point-lights.webp
image_width: 1920
image_height: 1080
alt: A dusk city street with lit street lamps, shop windows, parked and moving cars with headlights, and a long avenue between tall buildings
---

Point lights in Rust are easy to add and hard to scale: a city has far more lamps than a forward renderer can shade at once. The picture above is a frame of the [`city_demo` example](https://github.com/SpaceCorps/Space3d/blob/main/src/examples/city_demo/src/main.rs) from Space3d, rendered headless with the sun turned down so that the street lamps, headlights and signals do visible work. The renderer shades at most 16 point lights per view, and the example is built around that number.

This post covers what a point light is in the engine, which lights win when there are too many, how brightness falls off with distance, and how the city demo keeps the street lit as the camera flies through it. Everything comes from the example, the renderer source and the [graphics API guide](/docs/graphics/api/).

## What is a point light in Space3d?

It is a small component placed on an entity that has a transform. The definition in [`components.rs`](https://github.com/SpaceCorps/Space3d/blob/main/src/crates/space3d-render-data/src/components.rs) has three fields:

```rust
pub struct PointLight {
    /// Linear color.
    pub color: Vec3,
    /// Intensity multiplier.
    pub intensity: f32,
    /// Distance at which the light fades to zero.
    pub range: f32,
}
```

The default is white, intensity 1 and a range of 10. There is no position field, because the light sits wherever the entity's transform puts it. Moving a light is moving its entity, and switching it off is setting `intensity` to zero.

The city demo uses very different values for different sources. A headlight is warm white with intensity 7 and range 17. A tail light is red with intensity 1.6 and range 6. A traffic signal takes the signal's color with intensity 3 and range 11.

## How many point lights can a view shade?

Sixteen. With 16 or fewer lights in the world, a view uses all of them in query order. With more, each view is lit by the 16 nearest to its camera, and the rest go unlit for that view. This is the selection function from [`views.rs`](https://github.com/SpaceCorps/Space3d/blob/main/src/crates/space3d-render-backend/src/frame/views.rs), after the early return for the small case:

```rust
scratch.clear();
scratch.extend(all.iter().enumerate().map(|(i, l)| {
    let p = Vec3::from_slice(&l.position_range[..3]);
    (p.distance_squared(camera), i as u32)
}));
let nearer = |a: &(f32, u32), b: &(f32, u32)| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1));
scratch.select_nth_unstable_by(MAX_POINT_LIGHTS - 1, nearer);
let chosen = &mut scratch[..MAX_POINT_LIGHTS];
chosen.sort_unstable_by_key(|&(_, i)| i);
```

It does a partial selection instead of a full sort, then puts the winners back in query order. Ties go to the earlier light. Because the choice is made per view, two cameras in different places can shade with two different sets. Note that the measure is distance to the camera, not to the surface being lit, so a bright lamp far down a street can lose to a dim one beside the lens.

![A crossroads at dusk seen from above, with red traffic signals, two cars at the line and lit shop fronts](/img/blog/2026-12-22-point-lights-2.webp)

## How does a point light fall off with distance?

The forward shader, [`forward.wgsl`](https://github.com/SpaceCorps/Space3d/blob/main/src/crates/space3d-render-pipeline/src/shaders/forward.wgsl), written in [WGSL](https://www.w3.org/TR/WGSL/), combines two terms:

```wgsl
let falloff = clamp(1.0 - pow(d / range, 4.0), 0.0, 1.0);
let atten = falloff * falloff / (d * d + 1.0);
```

The division is the [inverse-square law](https://en.wikipedia.org/wiki/Inverse-square_law), with 1 added so that a light touching a surface does not divide by zero. The first line is a window that brings the light smoothly to exactly zero at `range`. At half the range the window is still 0.9375 before squaring, so most of the fade there comes from the inverse square. The practical result is that `range` sets where a light stops, while `intensity` sets how bright the pool under it looks.

This also explains why effect flashes use large peaks. The [particles guide](/docs/graphics/particles/) notes that a flash lighting a hull 20 to 40 units away wants a peak in the hundreds to thousands.

## How does city_demo light a whole street with point lights?

It does not spawn a light per lamp. It spawns a pool of 18 `PointLight` entities once, parked below the ground with zero intensity, and hands them out every frame. The example's comment reads "The light pool: the lights the street lights and cars hand to the 16 nearest."

Each frame the `street_lights` system gathers candidates: fixed lamps and signals within 110 units of the camera, and headlights and tail lights of cars within 90 units. It then ranks them by distance discounted by reach:

```rust
// Rank by distance discounted by reach and keep the best 14.
cands.sort_by(|a, b| {
    let ka = a.1.sqrt() - a.2.range * 0.6;
    let kb = b.1.sqrt() - b.2.range * 0.6;
    ka.total_cmp(&kb)
});
cands.truncate(14);
```

A light with a long range can therefore beat a closer, shorter one. Slots remember which source they hold, and a new assignment ramps in instead of popping:

```rust
slot.fade = (slot.fade + dt * 3.0).min(1.0);
let f = slot.fade * slot.fade * (3.0 - 2.0 * slot.fade);
l.intensity = c.2.intensity * lamp_scale * f;
```

That is a smoothstep over about a third of a second. The `lamp_scale` factor comes from the `CITY_LAMPS` environment variable, which makes a clean comparison possible. The image below is the difference between the hero view and the same view rendered with `CITY_LAMPS=0`, brightened four times. What shows is mostly what the point lights add: headlights on the road and cars, and warm light on the lamp posts, trees and building fronts. The rain shows up too, because the drops are not in the same places in the two runs.

![Difference image on black showing what the point lights add: headlight glare on the road and warm light on cars, lamp posts, trees and walls](/img/blog/2026-12-22-point-lights-3.webp)

A lot of the street's glow is not in that difference, and that is deliberate in the demo. The soft pools under the lamps and the long reflections on the wet road are flat quads with an additive material, built in [`city.rs`](https://github.com/SpaceCorps/Space3d/blob/main/src/examples/city_demo/src/city.rs) with `pool` and `streak`. They cost no light slot. The lamp heads and windows are [emissive materials](/docs/graphics/materials/): emission is what a surface shows, while a point light is what it gives to others. The [PBR materials post](/blog/materials-guide-in-space3d/) covers the material side, and [bloom](/blog/bloom-rust-game-engine-hdr-glow/) adds the halo. When you have more lamps than slots, this split is worth copying: let quads fake the glow on the ground, and let the 16 lights shade the objects that stand in it.

## Run it and capture the frame

To fly the city, with [Rust](https://www.rust-lang.org) installed:

```bash
cargo run -p city_demo --release
```

The headless capture used here renders the flythrough at chosen seconds, with the sun and ambient light lowered:

```bash
CITY_SUN=0.35 CITY_AMBIENT=0.01 CITY_EXPOSURE=-0.3 SPACE3D_HEADLESS=1920x1080 SPACE3D_SHOTS=0,12,24,40 SPACE3D_SHOT_DIR=out cargo run -p city_demo --release
```

The general one-frame form is `SPACE3D_HEADLESS=1920x1080 SPACE3D_SCREENSHOT=out.png SPACE3D_SCREENSHOT_AT_FRAME=900 cargo run -p city_demo --release`, explained in the [headless capture post](/blog/headless-rendering-rust-render-to-png/). The demo's own look, with fog and reflections, is in the [city demo post](/blog/city-demo-fog-ssao-ssr/), and its sun shadows work as in the [directional shadows post](/blog/directional-shadows-rust-game-engine/).

## Watch it

The [Space3d engine reel](https://spacecorps.tech/blog/media/space3d-engine.mp4) shows the engine in motion, and the game it was built for keeps a development log on the [SpaceCorps blog](https://play.spacecorps.tech/blog/).

## Questions developers ask

### What happens to the seventeenth light?

It is not shaded in a view where 16 others are nearer to the camera. Nothing errors, so a scene with many lights should either accept that or rank its own lights, as the city demo does.

### Is this a deferred renderer?

No. The lights are looped over in the forward fragment shader. [Deferred shading](https://en.wikipedia.org/wiki/Deferred_shading) is a different design; the engine keeps a fixed array of 16 per view.

### Do point lights cast shadows?

The shadow map in the engine belongs to one directional light. With hardware ray tracing on, the [ray tracing guide](/docs/graphics/ray-tracing/) describes rays toward each contributing point light.

## Try it

The source is in the [Space3d repository](https://github.com/SpaceCorps/Space3d), and the frame layout is described in the [frame guide](/docs/graphics/frame/). Start with `city_demo`, then try `CITY_LAMPS=2` and watch what the pool does.
