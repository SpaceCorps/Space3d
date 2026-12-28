use super::*;
use crate::render::{direct_poses, update_poses};

fn scene(n: usize) -> (Harness, Vec<Entity>, Entity) {
    let mut h = Harness::new();
    h.settings.max_particles_cpu = 65536;
    let effect = h.add(ParticleEffect {
        looping: true,
        ..ParticleEffect::new("pose").layer(ParticleLayer::continuous(12.0, 0.5))
    });
    let root = h
        .world
        .spawn((Transform::from_xyz(8.0, 2.0, 1.0).with_rotation(Quat::from_rotation_y(0.6)),));
    let parent = h.world.spawn((
        Transform::from_xyz(-2.0, 1.0, 4.0).with_scale(Vec3::new(0.5, 2.0, 1.0)),
        Parent(root),
    ));
    let emitters: Vec<_> = (0..n)
        .map(|i| {
            let spawn = EffectSpawn::at(Vec3::X * (i as f32)).keep();
            h.world
                .spawn_effect(effect, if i % 2 == 0 { spawn.follow(parent) } else { spawn })
        })
        .collect();
    h.tick();
    assert_eq!(h.rt.instances.len(), n);
    for &e in emitters.iter().step_by(3) {
        h.world.get::<&mut Transform>(e).unwrap().translation.z += 0.125;
    }
    space3d_core::transform::propagate_transforms(&mut h.world);
    (h, emitters, root)
}

#[test]
fn view_matches_direct_reads_across_hierarchy_and_archetype_changes() {
    for n in [8, 64, 256] {
        let (mut h, emitters, root) = scene(n);
        let check = |h: &Harness| {
            let (mut a, mut b, mut x, mut y) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
            direct_poses(&mut a, &mut x, &h.rt, &h.world);
            update_poses(&mut b, &mut y, &h.rt, &h.world);
            assert_eq!(a, b);
            assert_eq!(x, y);
        };
        check(&h);
        // Keep the old global while the local transform advances.
        h.world.get::<&mut Transform>(root).unwrap().translation.x += 3.0;
        h.rt.instances[0].hidden = true;
        h.rt.instances[1].attached = false;
        h.rt.instances[2].orphaned = true;
        h.rt.instances[3].live = false;
        h.world.remove_one::<GlobalTransform>(emitters[4]).unwrap();
        h.world.remove_one::<Transform>(emitters[5]).unwrap();
        h.world.despawn(emitters[6]).unwrap();
        check(&h);
        h.world.despawn(root).unwrap();
        check(&h);
    }
}

#[test]
#[ignore = "alternating particle pose benchmark"]
fn pose_cpu() {
    for n in [64, 256, 1024, 2048] {
        let (mut h, _, _) = scene(n);
        // Keep 128 other transform layouts alive, as in a mixed gameplay world.
        for mask in 0..128 {
            let mut entity = space3d_core::hecs::EntityBuilder::new();
            entity
                .add(Transform::IDENTITY)
                .add(GlobalTransform(Transform::IDENTITY.matrix()));
            macro_rules! component {
                ($bit:literal, $value:expr) => {
                    if mask & (1 << $bit) != 0 {
                        entity.add($value);
                    }
                };
            }
            component!(0, 0u8);
            component!(1, 0u16);
            component!(2, 0u32);
            component!(3, 0u64);
            component!(4, 0i8);
            component!(5, 0i16);
            component!(6, 0i32);
            h.world.spawn(entity.build());
        }
        let (mut poses, mut moved) = (Vec::new(), Vec::new());
        let mut times = [Vec::new(), Vec::new()];
        for pass in 0..55 {
            for mode in [pass % 2, 1 - pass % 2] {
                let start = std::time::Instant::now();
                for _ in 0..32 {
                    if mode == 0 {
                        direct_poses(&mut poses, &mut moved, &h.rt, &h.world);
                    } else {
                        update_poses(&mut poses, &mut moved, &h.rt, &h.world);
                    }
                    std::hint::black_box((&poses, &moved));
                }
                if pass >= 5 {
                    times[mode].push(start.elapsed().as_secs_f64() * 1e6 / 32.0);
                }
            }
        }
        for (name, mut t) in ["direct", "view"].into_iter().zip(times) {
            t.sort_by(f64::total_cmp);
            eprintln!("{name} {n} emitters median {:.3} us p95 {:.3} us", t[25], t[47]);
        }
    }
}
