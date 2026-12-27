//! Built-in slots, ribbon tracks, lights and hot reload.

use super::*;

/// Pool slots (and ribbon points) each built-in reserves per instance (the sum of its layers'
/// rings: design-particles §5.1), as documented in src/docs/graphics/particles.md "Budgets": on the
/// CPU backend's web budget (8192, `Normal` priority 90 %) that is, e.g., 30 engine exhausts and
/// 40 bolts' laser trails at once. A sprite trail's ring holds it at the game's 3200 units/s
/// without overwriting.
#[test]
fn builtin_slots() {
    use crate::registry::builtin;
    let table = [
        (builtin::EXPLOSION, 82, 0),
        (builtin::HIT_SPARK, 16, 0),
        (builtin::SHIELD_RIPPLE, 8, 0),
        (builtin::WARP_IN, 29, 0),
        (builtin::WARP_OUT, 29, 0),
        (builtin::ENGINE_EXHAUST, 171, 0),
        (builtin::LASER_TRAIL, 5, 64),
        (builtin::LASER_BEAM, 7, 0),
        (builtin::MISSILE_TRAIL, 56, 192),
        (builtin::DEBRIS_SPARKS, 78, 0),
        (builtin::ENGINE_AFTERBURNER, 215, 96),
        (builtin::EMP, 64, 0),
        (builtin::REPAIR_BEAM, 8, 0),
        (builtin::LASER_SHOT, 1, 0),
    ];
    assert_eq!(table.len(), builtin::ALL.len());
    for (h, want, want_points) in table {
        let fx = builtin::effect(h).unwrap();
        let slots: u32 = fx.layers.iter().filter(|l| l.enabled).map(capacity).sum();
        let points: u32 = fx.ribbons.iter().map(|r| r.max_points).sum();
        assert_eq!((slots, points), (want, want_points), "{}", fx.name);
    }
    let web = (8192.0 * priority_limit(EffectPriority::Normal)) as u32;
    assert!(
        30 * 171 + 40 * 5 <= web,
        "30 exhausts and 40 laser trails fit the web budget ({web})"
    );

    // A trail at 3200 units/s (and 3800) fills at most its ring.
    for speed in [3200.0f32, 3800.0] {
        let mut h = Harness::new();
        let fx = h.add(sprite_trail());
        let bolt = h.world.spawn((Transform::IDENTITY,));
        h.world.spawn_effect(fx, EffectSpawn::at(Vec3::ZERO).follow(bolt));
        for t in 1..=60 {
            h.world.get::<&mut Transform>(bolt).unwrap().translation.x = speed * DT * t as f32;
            h.step();
        }
        assert_eq!(h.sim.overwrites, 0, "{speed} units/s: the ring overwrote live glows");
    }
}

/// A ribbon records a point whenever its emitter moved `min_distance` (× scale) from the newest
/// one, stamped with the end-of-tick time, the tint and the distance along the trail; the ring
/// keeps the newest `max_points`; the effect finishes exactly when the newest point has lived
/// its `lifetime` after the emitter stopped.
#[test]
fn ribbon_tracks_record_and_expire() {
    use crate::effect::RibbonLayer;
    let mut h = Harness::new();
    let fx = h.add(ParticleEffect {
        duration: 0.5,
        ..ParticleEffect::new("trail").ribbon(RibbonLayer {
            min_distance: 1.0,
            max_points: 8,
            lifetime: 0.25,
            ..RibbonLayer::default()
        })
    });
    let e = h.world.spawn_effect(fx, EffectSpawn::at(Vec3::ZERO).scale(2.0));
    let mut last_point = 0;
    for t in 1..=60u64 {
        // 1.5 units per tick: a point every 2 ticks (min_distance 1 × scale 2).
        if t <= 30 {
            h.world.get::<&mut Transform>(e).unwrap().translation.x = 1.5 * t as f32;
        }
        h.step();
        let i = h.rt.by_entity.get(&e).copied();
        let Some(i) = i else { break };
        let inst = h.rt.instances[i as usize];
        if inst.finished {
            // The newest point (tick `last_point`) lived its 0.25 s (15 ticks) + 1.
            assert_eq!(
                t,
                last_point + window_ticks(0.25, DT) as u64,
                "finished on the exact tick"
            );
            assert_eq!(inst.n_tracks, 0, "the track is freed");
            assert_eq!(h.rt.ribbon_pool.reserved(), 0);
            return;
        }
        let tr = h.rt.tracks[inst.tracks[0] as usize];
        if tr.last_tick == t {
            last_point = t;
        }
        if t == 20 {
            // Points at ticks 1 (first sight), 3, 5, ..., 19 → 10 recorded, the ring holds 8.
            assert_eq!(tr.len, 8);
            let newest = h.rt.points[tr.newest().unwrap()];
            assert_eq!(newest.pos, Vec3::new(28.5, 0.0, 0.0));
            assert!((newest.time - 19.0 * DT as f64).abs() < 1e-9, "{}", newest.time);
            assert!(
                (newest.dist - 27.0).abs() < 1e-4,
                "distance along the trail {}",
                newest.dist
            );
            let oldest = h.rt.points[tr.slot(0)];
            assert_eq!(oldest.pos.x, 7.5, "the ring kept the newest 8");
        }
    }
    panic!("the effect never finished");
}

/// A light flash is a `PointLight` child entity of the emitter while it plays: spawned on its
/// first tick with the flash curve's intensity, updated every tick, despawned when it ends; the
/// effect finishes only after it (then despawns).
#[test]
fn light_flash_plays_a_point_light() {
    use crate::effect::LightFlash;
    use crate::{ParticleEffectFinished, ParticlesPlugin, builtin};
    use space3d_core::prelude::{App, EventReader, Events};
    use space3d_render::PointLight;
    let mut app = App::new();
    app.add_plugin(ParticlesPlugin::default());
    let fx = app
        .resources
        .expect_mut::<ParticleEffects>()
        .add(ParticleEffect {
            duration: 0.0,
            light: Some(LightFlash {
                start: 0.05,
                duration: 0.2,
                color: Vec3::new(1.0, 0.5, 0.2),
                peak: 30.0,
                range: 40.0,
                offset: Vec3::new(0.0, 5.0, 0.0),
                tinted: true,
                ..LightFlash::default()
            }),
            ..ParticleEffect::new("flash")
        })
        .unwrap();
    let e = app.spawn_effect(
        fx,
        EffectSpawn::at(Vec3::new(10.0, 0.0, 0.0))
            .scale(2.0)
            .tint(space3d_core::glam::Vec4::new(1.0, 1.0, 0.5, 1.0)),
    );
    let lights = |app: &App| {
        app.world
            .query::<(&PointLight, &Parent, &Transform)>()
            .iter()
            .map(|(l, p, t)| (*l, p.0, t.translation))
            .collect::<Vec<_>>()
    };
    let mut reader = EventReader::default();
    let (mut first, mut last) = (None, None);
    // Disabled particles light nothing: a flash under way goes out.
    {
        let mut probe = App::new();
        probe.add_plugin(ParticlesPlugin::default());
        let fx = probe
            .resources
            .expect_mut::<ParticleEffects>()
            .add(ParticleEffect {
                duration: 0.0,
                light: Some(LightFlash::default()),
                ..ParticleEffect::new("flash")
            })
            .unwrap();
        probe.spawn_effect(fx, EffectSpawn::at(Vec3::ZERO).keep());
        probe.step_ticks(2);
        assert_eq!(probe.world.query::<&PointLight>().iter().count(), 1);
        probe.resources.expect_mut::<crate::ParticleSettings>().enabled = false;
        probe.step_ticks(1);
        assert_eq!(probe.world.query::<&PointLight>().iter().count(), 0);
    }
    for t in 1..=40u32 {
        app.step_ticks(1);
        let l = lights(&app);
        let finished = reader
            .read(app.resources.expect::<Events<ParticleEffectFinished>>())
            .count();
        if let Some((light, parent, at)) = l.first() {
            first.get_or_insert(t);
            last = Some(t);
            assert_eq!(parent, &e);
            assert_eq!(at, &Vec3::new(0.0, 10.0, 0.0), "offset × scale, local to the emitter");
            assert_eq!(light.range, 80.0);
            assert_eq!(light.color, Vec3::new(1.0, 0.5, 0.1), "tinted");
            assert!(light.intensity > 0.0 && light.intensity <= 30.0 * 4.0, "peak × scale²");
            assert!(app.world.contains(e));
        }
        if finished > 0 {
            assert!(l.is_empty(), "the light went before the effect finished");
            assert!(!app.world.contains(e), "then the one-shot despawned");
            // Flash from 0.05 s (tick 3) for 0.2 s (12 ticks).
            assert_eq!((first, last), (Some(3), Some(14)), "on for the flash only");
            let _ = builtin::EXPLOSION;
            return;
        }
    }
    panic!("never finished (lights {first:?}..{last:?})");
}

/// Hot reload (`ParticleEffects::set`): a change that keeps the layers' structure updates the
/// running instance in place (same layer instances, new parameters); a structural change (a
/// layer added, a ring resized, a ribbon added) restarts the emitter as a new instance while the
/// old one's particles drain and it is freed once they are dead.
#[test]
fn hot_reload_structure_change_drains() {
    use crate::effect::RibbonLayer;
    let mut h = Harness::new();
    let layer = ParticleLayer::continuous(60.0, 0.5).speed((1.0, 2.0));
    let fx = h.add(ParticleEffect {
        looping: true,
        ..ParticleEffect::new("reload").layer(layer.clone())
    });
    let e = h.world.spawn_effect(fx, EffectSpawn::at(Vec3::ZERO).keep());
    for _ in 0..30 {
        h.step();
    }
    let i = h.rt.by_entity[&e];
    let entry = h.rt.instances[i as usize].entries()[0];
    // Same structure, new color and speed: in place.
    let mut tweaked = layer.clone();
    tweaked.speed = FloatRange::new(3.0, 4.0);
    h.effects
        .set(
            fx,
            ParticleEffect {
                looping: true,
                ..ParticleEffect::new("reload").layer(tweaked.clone())
            },
        )
        .unwrap();
    h.step();
    assert_eq!(h.rt.by_entity[&e], i, "same instance");
    assert_eq!(h.rt.instances[i as usize].entries()[0], entry, "same layer instance");
    assert_eq!(h.rt.entries[entry as usize].sim.speed, (3.0, 4.0), "new parameters");
    // A second layer and a ribbon: a new instance; the old one drains.
    h.effects
        .set(
            fx,
            ParticleEffect {
                looping: true,
                ..ParticleEffect::new("reload")
                    .layer(tweaked.clone())
                    .layer(tweaked)
                    .ribbon(RibbonLayer::default())
            },
        )
        .unwrap();
    h.step();
    let j = h.rt.by_entity[&e];
    assert_ne!(j, i, "a new instance for the entity");
    assert_eq!(
        (
            h.rt.instances[j as usize].n_entries,
            h.rt.instances[j as usize].n_tracks
        ),
        (2, 1)
    );
    assert!(
        h.rt.instances[i as usize].live && !h.rt.instances[i as usize].attached,
        "draining"
    );
    assert!(
        h.alive().iter().any(|(_, p)| p.misc[2] == entry),
        "the old particles still live"
    );
    for _ in 0..window_ticks(0.5, DT) + 1 {
        h.step();
    }
    assert!(
        !h.rt.instances[i as usize].live || h.rt.instances[i as usize].entity != e,
        "drained and freed"
    );
    assert!(
        !h.alive()
            .iter()
            .any(|(_, p)| p.misc[2] == entry && h.rt.entries[entry as usize].live)
    );
    assert_eq!(h.rt.entries.iter().filter(|x| x.live).count(), 2, "only the new layers");
}
