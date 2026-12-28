---
title: Traffic simulation in Rust: signals and car following
description: Traffic simulation in Rust: car following, signal phases, junction permits, turns and lane changes, read from the Space3d city_demo example.
date: 2026-12-27
slug: traffic-simulation-in-space3d
tags: [daily, simulation, traffic, determinism, examples]
image: /img/blog/2026-12-27-traffic-simulation.webp
image_width: 1920
image_height: 1080
alt: A rain-wet city junction at dusk seen from above, with cars on the streets around zebra crossings and lit shopfronts, rendered by the Space3d city_demo example
---

Traffic simulation in Rust does not need a physics engine: each car needs to know the gap ahead, the signal it is approaching and whether the junction is free. The frame above shows that at work in [`city_demo`](https://github.com/SpaceCorps/Space3d/blob/main/src/examples/city_demo/src/main.rs), a generated city built with the [Space3d](https://github.com/SpaceCorps/Space3d) engine, where cars queue, turn and change lanes on a wet street grid.

This post reads [`traffic.rs`](https://github.com/SpaceCorps/Space3d/blob/main/src/examples/city_demo/src/traffic.rs). The streets themselves are covered in the [procedural city generation post](/blog/procedural-city-generation-in-space3d/), and the people on the crossings in the [crowd animation post](/blog/crowd-animation-in-space3d/).

## How does a car decide how fast to go?

The example uses the [intelligent driver model](https://en.wikipedia.org/wiki/Intelligent_driver_model), a car-following rule that turns a desired speed, a gap and a closing speed into one acceleration:

```rust
fn idm(v: f32, v0: f32, gap: f32, dv: f32) -> f32 {
    let s_star = S0 + (v * HEADWAY + v * dv / (2.0 * (A_MAX * B_COMF).sqrt())).max(0.0);
    A_MAX * (1.0 - (v / v0).powi(4) - (s_star / gap.max(0.1)).powi(2))
}
```

`S0` is the standstill distance of 2.2 metres and `HEADWAY` is 1.1 seconds. Maximum acceleration is 1.8 metres per second squared and comfortable braking is 3. The first term fades the throttle out as the car nears its desired speed; the second pushes back as the real gap gets close to the wanted one.

A red light reuses the same function: the stop bar is treated as a stationary obstacle, so queues form without any separate braking code. After that, the position is clamped so a car can never pass into the one ahead.

## How do the traffic signals work?

The signal clock lives in [`city.rs`](https://github.com/SpaceCorps/Space3d/blob/main/src/examples/city_demo/src/city.rs) and repeats every 34 seconds: 12 of green for one axis, 3 of amber, 2 of all red, then the same for the other. It is a pure function of time, so the simulation and the lamp meshes read the same answer.

A driver facing [amber](https://en.wikipedia.org/wiki/Traffic_light) stops only if that can be done at the comfortable braking rate. On red the car stops unless it is already too close to manage even hard braking at 9 metres per second squared. On green it still waits if the queue beyond the junction leaves no room, which keeps the crossing from blocking up.

![Traffic simulation at the same junction at another moment, with a red car and white cars spread across the crossing streets in the city_demo example](/img/blog/2026-12-27-traffic-simulation-2.webp)

## How are turns and junction conflicts handled?

Through routes run straight down a street. Other routes circle three blocks, turning right or left. Before entering a junction, a turning car takes a permit and holds it until its rear has cleared. When several drivers want the same junction, the one that has waited longest wins, and only the front car of a queue may claim it. Iterating cars in a fixed order would starve the last approach.

Turning cars also yield to people: the signal stays shut for that approach while pedestrians are still on the outgoing crosswalk. The curve itself ramps its curvature up and down, like the [clothoid](https://en.wikipedia.org/wiki/Euler_spiral) used in road design, so steering never jumps. Drivers brake before turn-in and speed up again as the rear axle leaves the bend. Buses get a wider profile for the right turn, and a [test](https://github.com/SpaceCorps/Space3d/blob/main/src/examples/city_demo/src/traffic/tests.rs) checks that their body clears the kerb.

## How do cars change lanes?

Each direction has two driving lanes, 1.6 and 4.1 metres from the centre line. A car looks only at drivers on its own route, checks the gap ahead and behind in the other lane, then signals before it steers. The move takes 29 metres and follows a [quintic ease](https://en.wikipedia.org/wiki/Smoothstep), which starts and ends with no sideways speed and no curvature. Indicators blink 84 times a minute, each driver on a different phase.

The body moves too. Road height is read at all four wheels, and a damped oscillator adds heave, pitch under braking and roll in bends. These affect the chassis, not the path.

![Looking straight down between towers at a city street with lanes of cars waiting and driving past several crossings in the city_demo traffic simulation](/img/blog/2026-12-27-traffic-simulation-3.webp)

## Why does the same time give the same picture?

The simulation advances in fixed steps of one sixtieth of a second and starts 45 seconds before time zero, so queues have formed by the first frame. Each step works from the state left by the step before. Asking for an earlier time resets to the start and replays. Rendering interpolates between the last two steps.

That [determinism](https://en.wikipedia.org/wiki/Deterministic_algorithm) is what makes screenshot captures repeatable, a theme of the [deterministic simulation post](/blog/deterministic-simulation-and-golden-screenshot-tests/). One test runs five minutes of traffic on a small grid and fails if two cars overlap, and another run over the real city routes checks every footprint pair with a [separating axis test](https://en.wikipedia.org/wiki/Hyperplane_separation_theorem).

Run the city, or the traffic tests alone:

```bash
cargo run -p city_demo --release
cargo test -p city_demo --release traffic
```

To capture a frame without a window:

```bash
CITY_CAM="26,34,44,0,0,-4" SPACE3D_HEADLESS=1920x1080 SPACE3D_SCREENSHOT=out.png SPACE3D_SCREENSHOT_AT_FRAME=900 cargo run -p city_demo --release
```

`CITY_CAM` fixes the camera. The second and third pictures use `SPACE3D_SHOTS`, which saves frames at chosen seconds into `SPACE3D_SHOT_DIR`.

## Watch it

The [Space3d engine reel](https://spacecorps.tech/blog/media/space3d-engine.mp4) shows the engine in motion, and you can [run the city in your browser](/play/city_demo/). The game built on the engine is covered on the [SpaceCorps blog](https://play.spacecorps.tech/blog/).

## Questions developers ask

### Is this a physics simulation?

No. Cars follow fixed lane paths and only their speed, lane and body sway are simulated. There are no rigid bodies, which is also why a run repeats exactly. For rigid bodies, see the [Rapier physics post](/blog/physics-engine-rust-rapier-playground/).

### What stops two cars from colliding in a junction?

The permit. A junction marked occupied reads as red to everyone else, and a car without a permit is held behind the stop bar even if it would have crept past.

### Can I reuse it in my own game?

The pattern transfers: a car-following function, a signal function of time and a permit per conflict point. The routes assume this city's grid of 75 metre blocks, so that part has to be rewritten for other roads.

## Try it

The code is on [GitHub](https://github.com/SpaceCorps/Space3d), and the [getting started guide](/docs/getting-started/) sets up a project. The [graphics guide](/docs/graphics/) covers how the scene is drawn and the [performance guide](/docs/performance/) how to keep it quick. Change `HEADWAY` and watch the queues stretch or tighten.
