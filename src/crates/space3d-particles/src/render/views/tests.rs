//! Compare against the two-pass cull and comparison-based depth sort.
use super::*;
use crate::cpu::PackLayer;
use crate::render::layers::LayerKind;
use space3d_core::glam::Vec3;

fn reference(items: &[PackItem], layers: &[LayerInfo], frustum: &Frustum, view: Mat4, out: &mut Vec<u32>) -> usize {
    let start = out.len();
    let mut end = start;
    // Color draws first, then distortion draws (culled alike).
    for distortion in [false, true] {
        for (i, it) in items.iter().enumerate() {
            if layers[it.layer as usize].distortion != distortion {
                continue;
            }
            // Unbounded items (world attractors on the GPU backend) are never culled.
            let unbounded = !(it.min.is_finite() && it.max.is_finite());
            if unbounded
                || frustum.intersects_aabb(&Aabb {
                    min: it.min,
                    max: it.max,
                })
            {
                out.push(i as u32);
            }
        }
        if !distortion {
            end = out.len();
        }
    }
    // Order, then alpha/premultiplied before additive, then back to front for sorted
    // layers; ties by layer and allocation serial, then the simulated particles
    // before their render-time bridge (deterministic).
    let key = |i: u32| {
        let it = &items[i as usize];
        let l = &layers[it.layer as usize];
        let depth = if l.pack.batched {
            0.0
        } else {
            view.transform_point3(it.center).z
        };
        (l.order, l.additive, depth, it.layer, it.serial)
    };
    out[start..end].sort_unstable_by(|&a, &b| {
        let (ka, kb) = (key(a), key(b));
        ka.0.cmp(&kb.0)
            .then(ka.1.cmp(&kb.1))
            .then(ka.2.total_cmp(&kb.2))
            .then(ka.3.cmp(&kb.3))
            .then(ka.4.cmp(&kb.4))
            .then(a.cmp(&b))
    });
    // Distortion adds up (order-independent): layer and serial, for determinism.
    out[end..].sort_unstable_by_key(|&i| {
        let it = &items[i as usize];
        (it.layer, it.serial, i)
    });

    end
}

fn scene(n: u32) -> (Vec<PackItem>, Vec<LayerInfo>) {
    let layers = (0..12)
        .map(|id| LayerInfo {
            pack: PackLayer {
                id,
                batched: id % 4 == 0,
                extent: 0.1,
            },
            distortion: id % 7 == 6,
            sorted: false,
            order: [i16::MIN, -1, 0, i16::MAX][id as usize % 4],
            additive: id % 3 == 0,
            kind: LayerKind::Sprite,
            texture: None,
        })
        .collect();
    let items = (0..n)
        .map(|i| {
            let center = Vec3::new((i % 17) as f32 * 0.1 - 0.8, 0.0, ((i * 47) % 101) as f32 * 0.01);
            PackItem {
                first: i,
                count: 1,
                layer: i % 12,
                serial: u64::MAX - u64::from(i / 3),
                min: center - 0.01,
                max: center + 0.01,
                center,
                args: i,
            }
        })
        .collect();
    (items, layers)
}

#[test]
fn visibility_and_draw_order_across_views() {
    let (mut items, layers) = scene(535);
    // Offscreen, unbounded, non-finite depth, and identical sort keys for
    // an emitter and its direct bridge. Keep every earlier view intact.
    items[0].min = Vec3::splat(4.0);
    items[0].max = Vec3::splat(5.0);
    items[1].max = Vec3::splat(f32::INFINITY);
    items[2].center.z = f32::NAN;
    items.push(PackItem {
        args: DIRECT,
        ..items[5]
    });
    let (mut keys, mut got, mut expected) = (Vec::new(), Vec::new(), Vec::new());
    for view in [
        Mat4::IDENTITY,
        Mat4::from_rotation_y(0.7),
        Mat4::from_translation(Vec3::splat(8.0)),
    ] {
        let frustum = Frustum::from_view_proj(&view);
        for n in [0, 1, 7, 80, items.len()] {
            let input = &items[..n];
            let end = order_draws(input, &layers, &frustum, view, &mut keys, &mut got);
            assert_eq!(end, reference(input, &layers, &frustum, view, &mut expected));
            assert_eq!(got, expected);
        }
    }
}

#[test]
#[ignore = "release particle view CPU benchmark"]
fn view_order_cpu() {
    let frustum = Frustum::from_view_proj(&Mat4::IDENTITY);
    for n in [1, 23, 80, 256, 535] {
        let (items, layers) = scene(n);
        let (mut keys, mut got, mut expected) = (Vec::new(), Vec::new(), Vec::new());
        for i in 0..1100 {
            let view = Mat4::from_rotation_y(i as f32 * 0.013);
            got.clear();
            expected.clear();
            let mut ends = [0; 2];
            let mut times = [0; 2];
            let first = usize::from(matches!(i % 4, 1 | 2));
            for path in [first, 1 - first] {
                let start = std::time::Instant::now();
                ends[path] = if path == 0 {
                    reference(&items, &layers, &frustum, view, &mut expected)
                } else {
                    order_draws(&items, &layers, &frustum, view, &mut keys, &mut got)
                };
                times[path] = start.elapsed().as_nanos();
            }
            assert_eq!(ends[0], ends[1]);
            assert_eq!(got, expected);
            if i >= 100 {
                println!("view,{n},{i},{},{}", times[0], times[1]);
            }
        }
    }
}

#[test]
fn sprite_runs_stop_before_gaps_reversals_layer_changes_and_bridges() {
    use crate::render::batches::{commands, instances};

    let (mut items, _) = scene(10);
    for (i, item) in items.iter_mut().enumerate() {
        item.layer = 1;
        item.args = i as u32 + 2;
        item.first = i as u32 * 3;
        item.count = 3;
    }
    items[6].layer = 2;
    items[8].args = DIRECT;
    let order = [0, 1, 2, 4, 3, 5, 6, 7, 8, 9];
    let mut left = order.as_slice();
    for (start, expected) in [(0, 3), (4, 1), (3, 1), (5, 1), (6, 1), (7, 1)] {
        let (&i, rest) = left.split_first().unwrap();
        assert_eq!(i, start);
        left = rest;
        assert_eq!(commands(&items[i as usize], &items, &mut left), expected);
    }
    assert_eq!(left, &[8, 9]);

    for item in &mut items[..8] {
        item.args = DIRECT;
    }
    let mut left = order.as_slice();
    for (start, expected) in [(0, 9), (4, 3), (3, 3), (5, 3), (6, 3), (7, 6)] {
        let (&i, rest) = left.split_first().unwrap();
        assert_eq!(i, start);
        left = rest;
        assert_eq!(instances(&items[i as usize], &items, &mut left), expected);
    }
    assert_eq!(left, &[9]);
}
