use super::*;
use crate::arena::ArenaAlloc;
use glam::Vec3;
use space3d_render_math::culling::Sphere;

#[test]
fn material_keys_intern() {
    let a = MaterialKey::new(&Material::default());
    let b = MaterialKey::new(&Material::default());
    let c = MaterialKey::new(&Material::srgb(1.0, 0.0, 0.0));
    assert!(a == b && a != c);
}

#[test]
fn fair_share_cuts_the_largest_batches() {
    let mut kept = Vec::new();
    let mut share = |counts: &[u32], cap: u64| {
        fair_share(counts.iter().copied(), cap, &mut kept);
        kept.clone()
    };
    assert_eq!(share(&[60_000, 10_000, 1], 65_536), [55_535, 10_000, 1]);
    assert_eq!(share(&[1, 60_000, 10_000], 65_536), [1, 55_535, 10_000]);
    // Equal batches share the cut; the remainder goes to the first ones.
    assert_eq!(share(&[5, 5, 5], 7), [3, 2, 2]);
    assert_eq!(share(&[9, 4, 9], 20), [8, 4, 8]);
    assert_eq!(share(&[9, 4, 9], 21), [9, 4, 8]);
    // Everything fits: unchanged.
    assert_eq!(share(&[10, 20], 30), [10, 20]);
    assert_eq!(share(&[10, 20], 1000), [10, 20]);
    assert_eq!(share(&[3, 3], 0), [0, 0]);
    assert_eq!(share(&[], 5), [] as [u32; 0]);
    for cap in 0..40 {
        let k = share(&[17, 2, 11, 0, 6], cap);
        assert_eq!(k.iter().map(|&x| x as u64).sum::<u64>(), cap.min(36), "cap {cap}");
    }
}

/// Batches sort opaque → blended, then by pipeline (class, layout, shader/texture kind),
/// material and mesh: an interleaved spawn order groups every material's meshes together.
#[test]
fn sources_sort_pipeline_then_material_then_mesh() {
    let source = |blend: bool, layout: u16, pipeline: u64, material: u32, first_index: u32| Source {
        blend,
        class: if blend { CLASS_BLEND } else { 0 },
        layout,
        pipeline,
        material,
        mesh: GpuMesh {
            alloc: ArenaAlloc {
                base_vertex: 0,
                vertex_count: 0,
                first_index,
                index_count: 36,
            },
            sphere: Sphere {
                center: Vec3::ZERO,
                radius: 1.0,
            },
        },
        triangles: 12,
        buffer: SourceBuffer::Ecs,
        first: first_index,
        count: 1,
        stride: 64,
        cull: CullSource::Matrix { offset: 0 },
    };
    let mut sources = [
        source(true, 0, 0, 0, 0),   // blended: last
        source(false, 0, 0, 1, 36), // (mesh B, material 1)
        source(false, 0, 0, 0, 36), // (mesh B, material 0)
        source(false, 0, 2, 0, 0),  // custom shader: after the built-in pipeline
        source(false, 0, 0, 1, 0),  // (mesh A, material 1)
        source(false, 1, 0, 0, 0),  // another instance layout: after layout 0
        source(false, 0, 0, 0, 0),  // (mesh A, material 0)
    ];
    sources.sort_unstable_by_key(source_sort_key);
    let order: Vec<_> = sources
        .iter()
        .map(|s| (s.blend, s.layout, s.pipeline, s.material, s.mesh.alloc.first_index))
        .collect();
    assert_eq!(
        order,
        [
            (false, 0, 0, 0, 0),
            (false, 0, 0, 0, 36),
            (false, 0, 0, 1, 0),
            (false, 0, 0, 1, 36),
            (false, 0, 2, 0, 0),
            (false, 1, 0, 0, 0),
            (true, 0, 0, 0, 0),
        ]
    );
}

/// `order_by_key` is exactly a sort by (key, index).
#[test]
fn counting_sort_matches_a_key_index_sort() {
    let mut seed = 99u64;
    let mut scratch = KeyBuckets::default();
    let (mut order, mut runs) = (Vec::new(), Vec::new());
    for distinct in [1u64, 3, 40, 1000, 5000] {
        let keys: Vec<u64> = (0..5000)
            .map(|_| {
                seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
                ((seed >> 20) % distinct) << 32 | (seed >> 60)
            })
            .collect();
        order_by_key(&keys, &mut order, &mut runs, &mut scratch);
        let mut reference: Vec<u32> = (0..keys.len() as u32).collect();
        reference.sort_by_key(|&i| (keys[i as usize], i));
        assert_eq!(order, reference, "{distinct} keys");
        let mut at = 0;
        for &(key, first, count) in &runs {
            assert_eq!(first, at);
            assert!(
                order[at as usize..(at + count) as usize]
                    .iter()
                    .all(|&i| keys[i as usize] == key)
            );
            at += count;
        }
        assert_eq!(at as usize, keys.len());
    }
}

/// Regression: interning hashed every entity's material; the cache must also never map a
/// key to an id that the garbage collector freed and handed to another material.
#[test]
fn material_cache_survives_id_reuse() {
    let mut t = MaterialTable::default();
    let mut buf = TrackedBuffer::new("test", wgpu::BufferUsages::UNIFORM);
    let mut r = 0;
    let a = Material::srgb(1.0, 0.0, 0.0);
    let b = Material::srgb(0.0, 1.0, 0.0);
    let (ia, _) = t.intern(&a, 1, &mut buf, 256, &mut r);
    for frame in 2..10 {
        assert_eq!(t.intern(&a, frame, &mut buf, 256, &mut r).0, ia);
    }
    assert_eq!(t.misses, 1, "only the first intern misses");
    // `a` idle long enough to be collected; `b` takes over its id.
    t.gc(1024);
    let (ib, _) = t.intern(&b, 1024, &mut buf, 256, &mut r);
    assert_eq!(ib, ia, "freed id reused");
    let (ia2, _) = t.intern(&a, 1025, &mut buf, 256, &mut r);
    assert_ne!(ia2, ib, "a stale cache entry must not map `a` to `b`'s id");
    assert!(t.entries[ia2 as usize].key == MaterialKey::new(&a));
    assert!(t.entries[ib as usize].key == MaterialKey::new(&b));
}

#[test]
#[cfg(not(target_arch = "wasm32"))]
fn gather_preserves_repeated_and_unordered_rows_across_parallel_threshold() {
    let transforms: Vec<_> = (0..257)
        .map(|i| GlobalTransform(glam::Mat4::from_translation(Vec3::splat(i as f32))))
        .collect();
    let rows: Vec<_> = (0..=PARALLEL_GATHER)
        .map(|i| ((i * 13) % transforms.len()) as u32)
        .collect();
    let mut dst = vec![[0.0; 16]; rows.len()];
    for n in [PARALLEL_GATHER - 1, PARALLEL_GATHER, PARALLEL_GATHER + 1] {
        dst.fill([f32::NAN; 16]);
        gather_matrices(&transforms, &rows[..n], &mut dst[..n]);
        for (&row, matrix) in rows.iter().zip(&dst[..n]) {
            assert_eq!(*matrix, transforms[row as usize].0.to_cols_array());
        }
    }
}
