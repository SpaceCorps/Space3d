//! A view can alternate between per-emitter draws from the compacted pool
//! and a separately sorted stream. Check the addresses with distinct pixels.
use crate::common::*;
use space3d_core::prelude::*;
use space3d_particles::prelude::*;
use space3d_particles::{ParticleBackend, ParticleBlend, SortMode};
use space3d_render::Renderer;

fn grid(backend: ParticleBackend, n: u32, mixed: bool) -> Option<App> {
    let mut app = app_with(256, 256, ParticleSettings { backend, ..settings() })?;
    ortho_camera(&mut app, 16.0, Vec4::W);
    let mut layer = dot(Vec4::ONE, ParticleBlend::Alpha, 0.75);
    layer.render.sort = SortMode::ByEmitter;
    let plain = effect(&mut app, layer.clone());
    layer.render.sort = SortMode::ByDistance;
    let sorted = effect(&mut app, layer);
    for i in 0..n {
        // The odd and even slots lie on opposite sides of the sorted
        // group. Adjacent draws rarely address adjacent instance slots.
        let z = if i % 2 == 0 { -1.0 } else { 1.0 };
        let pos = Vec3::new((i % 16) as f32 - 7.5, (i / 16) as f32 - 7.5, z);
        let tint = match i % 3 {
            0 => Vec4::new(1.0, 0.0, 0.0, 1.0),
            1 => Vec4::new(0.0, 1.0, 0.0, 1.0),
            _ => Vec4::new(0.0, 0.0, 1.0, 1.0),
        };
        let fx = if mixed && i % 5 == 2 { sorted } else { plain };
        app.spawn_effect(fx, EffectSpawn::at(pos).tint(tint).seed(i + 1).keep());
    }
    app.step_ticks(2);
    Some(app)
}

fn check_grid(app: &mut App, n: u32) -> Vec<u8> {
    let image = render(app);
    for i in 0..n {
        let pixel = image.get(8 + 16 * (i % 16), 248 - 16 * (i / 16));
        for (c, &value) in pixel[..3].iter().enumerate() {
            assert_eq!(value, if c as u32 == i % 3 { 255 } else { 0 }, "slot {i}: {pixel:?}");
        }
    }
    assert_eq!(gpu_errors(app), 0);
    image.pixels
}

#[test]
fn mixed_sprite_streams_keep_their_slots() {
    let mut images = Vec::new();
    for backend in [ParticleBackend::Cpu, ParticleBackend::Gpu] {
        let Some(mut app) = grid(backend, 80, true) else { return };
        let pixels = check_grid(&mut app, 80);
        assert_eq!(stats(&app).draw_calls, 65);
        assert!(pixels == check_grid(&mut app, 80));
        app.step_ticks(1);
        assert!(pixels == check_grid(&mut app, 80));
        images.push(pixels);
    }
    assert!(images[0] == images[1]);
}

#[test]
#[ignore = "headless particle render timing"]
fn emitter_draw_cpu() {
    for n in [1, 80, 256] {
        let Some(mut app) = grid(ParticleBackend::Gpu, n, false) else {
            return;
        };
        let pixels = check_grid(&mut app, n);
        if stats(&app).backend != Some(ParticleBackend::Gpu) {
            eprintln!("skipping: GPU particles unavailable");
            return;
        }
        assert_eq!(stats(&app).draw_calls, n);
        let mut renderer = app.resources.remove::<Renderer>().unwrap();
        let mut ns = Vec::with_capacity(600);
        for i in 0..660 {
            let start = std::time::Instant::now();
            renderer.render_frame(&app.world, &mut app.resources);
            if i >= 60 {
                ns.push(start.elapsed().as_nanos())
            }
        }
        app.resources.insert(renderer);
        assert!(pixels == check_grid(&mut app, n));
        ns.sort_unstable();
        eprintln!("draws={n} p50_ns={} p95_ns={} p99_ns={}", ns[299], ns[569], ns[593]);
    }
}

/// A hot reload may change the draw's addressing without moving any
/// particles. Keep the second group's nonzero offset in the unsorted
/// stream and use zero in the separately sorted stream.
#[test]
fn changing_sort_without_a_tick_updates_indirect_addresses() {
    let Some(mut app) = app_with(
        256,
        256,
        ParticleSettings {
            backend: ParticleBackend::Gpu,
            ..settings()
        },
    ) else {
        return;
    };
    ortho_camera(&mut app, 16.0, Vec4::W);
    let mut layer = dot(Vec4::ONE, ParticleBlend::Alpha, 0.75);
    layer.render.sort = SortMode::ByEmitter;
    let first = effect(&mut app, layer.clone());
    let second = effect(&mut app, layer);
    for (i, fx) in [first, second].into_iter().enumerate() {
        let pos = Vec3::new(i as f32 - 7.5, -7.5, 0.0);
        let tint = if i == 0 { Vec4::X + Vec4::W } else { Vec4::Y + Vec4::W };
        app.spawn_effect(fx, EffectSpawn::at(pos).tint(tint).keep());
    }
    app.step_ticks(2);
    let pixels = check_grid(&mut app, 2);
    for mode in [SortMode::ByDistance, SortMode::ByEmitter] {
        let effects = app.resources.expect_mut::<ParticleEffects>();
        let mut fx = effects.get(second).unwrap().clone();
        fx.layers[0].render.sort = mode;
        effects.set(second, fx).unwrap();
        assert!(pixels == check_grid(&mut app, 2));
        assert!(pixels == check_grid(&mut app, 2));
        assert_eq!(stats(&app).dispatches, 0);
    }
}

/// Give the reference sprites distinct layers so no two can share a command.
/// Equal depths make their increasing layer IDs match the single layer's spawn
/// order. The middle emitter is culled. Its argument must not replace the first
/// visible sprite after the gap.
#[test]
fn adjacent_emitters_keep_blend_order_and_visible_slots() {
    let mut reference = None;
    for backend in [ParticleBackend::Cpu, ParticleBackend::Gpu] {
        for separate in [true, false] {
            let Some(mut app) = app_with(96, 96, ParticleSettings { backend, ..settings() }) else {
                return;
            };
            ortho_camera(&mut app, 6.0, Vec4::W);
            let mut layer = dot(Vec4::ONE, ParticleBlend::Alpha, 1.5);
            layer.render.sort = SortMode::ByEmitter;
            let shared = effect(&mut app, layer.clone());
            for (i, (x, color)) in [
                (-1.5, Vec4::X),
                (-1.5, Vec4::Y),
                (-1.5, Vec4::Z),
                (300.0, Vec4::Z),
                (1.5, Vec4::Z),
                (1.5, Vec4::Y),
                (1.5, Vec4::X),
            ]
            .into_iter()
            .enumerate()
            {
                let fx = if separate {
                    effect(&mut app, layer.clone())
                } else {
                    shared
                };
                let spawn = EffectSpawn::at(Vec3::new(x, 0.0, 0.0))
                    .tint(color.with_w(0.5))
                    .seed(i as u32 + 1)
                    .keep();
                app.spawn_effect(fx, spawn);
            }
            app.step_ticks(2);
            let image = render(&mut app);
            assert_eq!(gpu_errors(&app), 0);
            assert_eq!(stats(&app).draw_calls, 6);
            let left = image.get(24, 48);
            let right = image.get(72, 48);
            assert!(left[2] > left[1] && left[1] > left[0] && left[0] > 0, "{left:?}");
            assert!(right[0] > right[1] && right[1] > right[2] && right[2] > 0, "{right:?}");
            assert!(reference.get_or_insert_with(|| image.pixels.clone()) == &image.pixels);
        }
    }
}
