---
title: Rust Game Engine Hello World: A Spinning Cube
description: The smallest complete Space3d game in Rust: a window, a lit orange spinning cube, two lights and a test, in about 140 lines, plus how to run it headless.
date: 2026-12-05
slug: rust-game-engine-hello-world-spinning-cube
tags: [daily, getting-started, examples]
image: /img/blog/2026-12-05-hello-cube.webp
image_width: 1920
image_height: 1080
alt: A glossy orange cube tilted in mid-air above a large grey-blue ground plane against a dark blue background, lit from the upper right with a soft blue light on the left, in the Space3d hello_cube example
---

A Rust game engine hello world should be small enough to read in one sitting, and the `hello_cube` example is: a window with a lit, spinning cube in about 140 lines, tests included. The picture above is one frame rendered headless by Space3d itself: an orange cube floating above a grey ground plane, lit by a warm sun from the upper right and a blue point light from the left.

This post walks through every part of that file, from the plugin that opens the window to the test that presses `Space`, and shows how to run it, capture it without a window and then grow it into your own game.

## What does a minimal Rust game need?

Three things: an `App` with the engine's plugins, a startup system that spawns the scene, and update systems that move it. The example's entire entry point is:

```rust
pub fn build(app: &mut App) {
    app.add_plugin(DefaultPlugins::new().title("Space3d — hello cube"));
    add_game(app);
}

fn add_game(app: &mut App) {
    app.init_resource::<Paused>();
    app.add_system(Stage::Startup, setup);
    app.add_system(Stage::Update, controls);
    app.add_system(Stage::Update, spin);
}
```

`DefaultPlugins` brings the window, renderer, input, assets, audio, physics, scenes, networking clients and egui, depending on the facade's cargo features, as listed in the [getting started guide](/docs/getting-started/). The game itself is split from the plugins on purpose: `add_game` has no window, so tests add it to a headless app. The binary is three lines, `space3d::main!(hello_cube::build);` in [`src/main.rs`](https://github.com/SpaceCorps/Space3d/blob/main/src/examples/hello_cube/src/main.rs), and the game lives in [`src/lib.rs`](https://github.com/SpaceCorps/Space3d/blob/main/src/examples/hello_cube/src/lib.rs) so that the phone build, `src/examples/hello_cube_mobile`, can hand the same `build` function to the same macro.

## How do you put a lit cube on screen?

Spawn entities with components. The cube is a `Transform`, a `Mesh3d`, a `Material` and a custom `Spin` component:

```rust
ctx.world.spawn((
    Name("cube".into()),
    Transform::from_xyz(0.0, 0.75, 0.0),
    Mesh3d(cube),
    Material::srgb(0.95, 0.45, 0.2).with_metallic_roughness(0.1, 0.35),
    Spin {
        axis: Vec3::new(0.3, 1.0, 0.2).normalize(),
        speed: 1.0,
    },
));
```

The meshes come from `RenderAssets`: `MeshData::cube(1.0)` and `MeshData::plane(8.0)`. The cube is at height 0.75 while its half-size is 0.5, so it hovers a quarter of a unit above the ground, which you can see in the picture. The material is a plain sRGB orange with a low metallic value of 0.1 and a roughness of 0.35, which is the glossy look. For everything a material can do, including maps and blend modes, see the [PBR materials and shadows post](/blog/pbr-materials-shadows-rust-game-engine/) and the [graphics guide](/docs/graphics/).

## How is the scene lit?

With one `DirectionalLight`, one `PointLight`, an `AmbientLight` resource and a camera:

```rust
ctx.world.spawn((
    Transform::from_xyz(3.0, 5.0, 2.0).looking_at(Vec3::ZERO, Vec3::Y),
    DirectionalLight {
        color: Vec3::new(1.0, 0.96, 0.9),
        intensity: 2.5,
    },
));
ctx.world.spawn((
    Transform::from_xyz(-2.0, 2.0, 2.0),
    PointLight {
        color: Vec3::new(0.3, 0.5, 1.0),
        intensity: 6.0,
        range: 8.0,
    },
));
```

The sun is a warm white with intensity 2.5, the point light is blue with intensity 6 and a range of 8 units, and the ambient light is a pale blue at 0.15. The camera sits at `(0, 2.2, 4.5)` looking at `(0, 0.6, 0)` with a dark blue clear color. There is no shadow in this scene on purpose: adding a `DirectionalShadow` is one more component, which the PBR post shows.

![Rust game engine hello world: the Space3d hello_cube example at frame 150, the orange cube turned with its brighter top face toward the camera](/img/blog/2026-12-05-hello-cube-2.webp)

This is the same scene a few frames later, rendered with `SPACE3D_HEADLESS=1920x1080` at frame 150: the cube has turned, and a different face catches the sun.

## How does the cube spin at the same speed on every machine?

The `spin` system multiplies the cube's rotation by a small turn each frame, scaled by the frame's delta time:

```rust
fn spin(ctx: &mut SystemCtx) {
    if ctx.resources.expect::<Paused>().0 {
        return;
    }
    let dt = ctx.time().delta_secs();
    for (transform, spin) in ctx.world.query_mut::<(&mut Transform, &Spin)>() {
        transform.rotation = (Quat::from_axis_angle(spin.axis, spin.speed * dt) * transform.rotation).normalize();
    }
}
```

The speed is one radian per second around a fixed axis, so the rotation does not depend on the frame rate. This is a visual effect, so it runs in `Stage::Update`, once per frame. Gameplay that must be identical for any frame rate belongs in `Stage::FixedUpdate`, which runs at 60 Hz and uses `ctx.time().fixed_delta`, as the getting started guide explains; the [physics post](/blog/physics-engine-rust-rapier-playground/) builds on that. The `normalize()` after each step keeps rounding error from bending the quaternion.

![The Space3d hello_cube example at frame 300: the cube tilted further, the ground plane unchanged, same lights](/img/blog/2026-12-05-hello-cube-3.webp)

Frame 300 shows the cube at yet another angle. The pause control is a `Paused` resource toggled by `Space`, and `Esc` sends `AppExit`.

## How do you test a game that has a window?

You do not open one. The example's test builds a headless app with `DefaultPlugins::headless(64, 64)`, adds the game and steps the fixed tick by hand:

```rust
let mut app = headless();
app.step_ticks(30);
let spinning = cube_rotation(&app);
assert!(spinning.angle_between(Quat::IDENTITY) > 0.3, "{spinning:?}");

app.resources.expect_mut::<Input>().inject_key_tap(KeyCode::Space);
app.step_ticks(1);
let paused = cube_rotation(&app);
app.step_ticks(30);
assert_eq!(cube_rotation(&app), paused);
```

The test asserts that the cube turns, that `Space` freezes it exactly, and that `Esc` makes `should_exit()` true. The [testing guide](/docs/testing/) covers `TestApp`, simulated input, golden screenshots and `assert_deterministic`, and the [deterministic simulation post](/blog/deterministic-simulation-and-golden-screenshot-tests/) explains why the headless renderer is a good way to check pictures.

## How do you run it, and capture the frame without a window?

```text
cargo run -p hello_cube
SPACE3D_EXIT_AFTER_FRAMES=120 cargo run -p hello_cube
SPACE3D_HEADLESS=1 SPACE3D_EXIT_AFTER_FRAMES=60 cargo run -p hello_cube
```

The second line is a smoke test that quits after 120 frames, and the third runs without a window, which is what CI does. The environment switches are in the getting started guide. To save the frame in this post:

```text
SPACE3D_HEADLESS=1920x1080 SPACE3D_SCREENSHOT=cube.png SPACE3D_SCREENSHOT_AT_FRAME=60 \
  cargo run -p hello_cube --release --features space3d/test
```

When you want your own project instead of this example, the guide's `space3d new my_game` creates a project with the same `src/lib.rs` plus `src/main.rs` shape, a storybook, an editor binary, tests and a CI workflow. The post about the [setup from zero with Claude Code](/blog/claude-code-setup-from-zero/) walks through that start, and the engine also runs in the browser: see [every example now runs in your browser](/blog/examples-run-in-your-browser/).

## Watch it

[Rust Graphics Programming from Scratch: wgpu for Beginners](https://www.youtube.com/watch?v=EiAMaHQiHN4) shows the lower layer that an engine like this hides, and [Bevy-ECS explained](https://www.youtube.com/watch?v=TBjmRmjr4JA) from Rust Vienna explains the entity-component idea behind `world.spawn((..))`, which Space3d shares in spirit. The [Space3d engine reel](https://spacecorps.tech/blog/media/space3d-engine.mp4) shows the engine at work, and the [SpaceCorps blog](https://play.spacecorps.tech/blog/) follows the game that grew out of it.

## Questions developers ask

### Which Rust version do I need?

The getting started guide says Rust 1.98 or newer (`rustup update stable`), and recommends running `space3d doctor` to see what is missing for each platform. The [Rust install page](https://www.rust-lang.org/tools/install) has `rustup`.

### Is this an entity component system?

Systems are functions that take a `SystemCtx`, with `ctx.world` as the ECS (the guide names hecs) and `ctx.resources` for singletons such as `Input`, `RenderAssets` and `Time`. The general pattern is described in [entity component system on Wikipedia](https://en.wikipedia.org/wiki/Entity_component_system).

### Why is the cube floating?

Because the example puts its center at 0.75 and the cube is one unit tall, leaving a gap of a quarter of a unit above the plane. Lower the y value to 0.5 and it sits on the ground.

## Try it

Space3d is open source. Read the whole [`src/examples/hello_cube/src/lib.rs`](https://github.com/SpaceCorps/Space3d/blob/main/src/examples/hello_cube/src/lib.rs) in one sitting, follow the [getting started guide](/docs/getting-started/) to make your own game, see the [wgpu project](https://wgpu.rs) the renderer runs on, and open an issue on [GitHub](https://github.com/SpaceCorps/Space3d) if something in the first five minutes trips you up.
