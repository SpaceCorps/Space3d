use super::*;
use crate::material::TextureTransform;
use glam::{Vec2, Vec3, Vec4};

fn handle(i: u32) -> TextureHandle {
    TextureHandle::from_raw(crate::handles::RawHandle {
        index: i,
        generation: 0,
    })
}

/// A default material writes the legacy uniform prefix and class: nothing else is set.
#[test]
fn material_defaults_are_legacy() {
    let m = Material::default();
    let g = gpu_material(&m, wanted_flags(&m));
    assert_eq!(g.base_color, [1.0; 4]);
    assert_eq!(g.emissive, [0.0; 4]);
    assert_eq!(g.params, [0.0, 0.5, 0.0, 0.0]);
    assert_eq!(g.flags, [0; 4]);
    assert_eq!((g.uv_row0, g.uv_row1), ([1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0]));
    assert_eq!(material_class(&m), 0);
    let coat = Material::default().with_vertex_coat_mask();
    assert_eq!(gpu_material(&coat, 0).flags[2], 1);
    assert_eq!(gpu_material(&coat.clone().with_alpha_mask(0.5), 0).flags[2], 0);
    assert_eq!(gpu_material(&coat.with_blend(BlendMode::AlphaBlend), 0).flags[2], 0);
    let legacy = Material {
        alpha_blend: true,
        double_sided: true,
        ..Material::default()
    };
    let class = material_class(&legacy);
    assert_eq!(
        class & (CLASS_BLEND | CLASS_DOUBLE_SIDED),
        CLASS_BLEND | CLASS_DOUBLE_SIDED
    );
    assert_eq!(BlendMode::from_class(class), BlendMode::AlphaBlend);
    let t = handle(1);
    assert_ne!(material_class(&Material::default().with_lightmap(t, 1.)) & CLASS_EXT, 0);
    assert_ne!(
        material_class(&Material::default().with_normal_map(t, 1.0)) & CLASS_EXT,
        0
    );
    assert_ne!(
        material_class(&Material::default().with_uv1_maps(MapMask::EMISSIVE)) & CLASS_EXT,
        0
    );
    assert_eq!(material_class(&Material::default().with_orm_map(t)) & CLASS_EXT, 0);
}

/// Materials differing in any new field intern to different ids; equal ones to one.
#[test]
fn material_key_covers_new_fields() {
    let t = handle(3);
    let base = Material::default();
    let variants = [
        base.clone().with_normal_map(t, 1.0),
        base.clone().with_normal_map(t, 0.5),
        base.clone().with_metallic_roughness_map(t),
        base.clone().with_occlusion_map(t, 1.0),
        base.clone().with_occlusion_map(t, 0.3),
        base.clone().with_emissive_map(t, Vec3::ZERO),
        base.clone().with_blend(BlendMode::Additive),
        base.clone().with_alpha_mask(0.5),
        base.clone().with_alpha_mask(0.2),
        base.clone().with_uv_transform(TextureTransform {
            offset: Vec2::new(0.5, 0.0),
            ..TextureTransform::IDENTITY
        }),
        base.clone().with_uv1_maps(MapMask::NORMAL),
        base.clone().with_shadows(ShadowMode::None),
        base.clone().with_render_order(2),
        base.clone().with_clear_coat(0.9, 0.2),
        base.clone().with_clear_coat(0.9, 0.2).with_vertex_coat_mask(),
        base.clone().with_clear_coat(0.9, 0.3),
        base.clone().with_clear_coat(0.7, 0.3),
        base.clone().with_parallax(0.04),
        base.clone().with_reflectance(0.25),
        base.clone()
            .with_character_shading(space3d_render_data::components::CharacterShading::Skin),
        base.clone().with_lightmap(t, 0.5),
        base.clone().with_lightmap(t, 1.0),
    ];
    let mut keys = vec![MaterialKey::new(&base)];
    for v in &variants {
        let k = MaterialKey::new(v);
        assert!(!keys.contains(&k), "{v:?}");
        keys.push(k);
    }
    // The per-entity fast path agrees with the keys.
    let all: Vec<&Material> = std::iter::once(&base).chain(&variants).collect();
    for (i, a) in all.iter().enumerate() {
        for (j, b) in all.iter().enumerate() {
            assert_eq!(same_material(a, b), i == j, "{a:?} vs {b:?}");
        }
        assert!(same_material(a, &(*a).clone()));
    }
    let mut table = MaterialTable::default();
    let mut buf = TrackedBuffer::new("test", wgpu::BufferUsages::UNIFORM);
    let mut r = 0;
    let ids: Vec<u32> = variants
        .iter()
        .map(|m| table.intern(m, 1, &mut buf, 256, &mut r).0)
        .collect();
    let again: Vec<u32> = variants
        .iter()
        .map(|m| table.intern(&m.clone(), 1, &mut buf, 256, &mut r).0)
        .collect();
    assert_eq!(ids, again);
    // One texture set per distinct map combination: the normal-map variants share one.
    assert_eq!(table.set_of(ids[0]), table.set_of(ids[1]));
    assert_ne!(table.set_of(ids[0]), table.set_of(ids[2]));
}

/// The uniform's map flags are what the set can bind: unavailable maps are dropped, ORM
/// packing needs both slots, sRGB data maps get fixups.
#[test]
fn set_flags_follow_availability() {
    let mut set = TextureSetEntry::new([None; 5]);
    let wanted = FLAG_NORMAL | FLAG_METALLIC_ROUGHNESS | FLAG_OCCLUSION | FLAG_ORM_PACKED | FLAG_UV_TRANSFORM;
    assert_eq!(set.flags(wanted), FLAG_UV_TRANSFORM, "nothing uploaded yet");
    set.available = 0b0_1110;
    assert_eq!(set.flags(wanted), wanted);
    set.available = 0b0_0110;
    assert_eq!(
        set.flags(wanted),
        FLAG_NORMAL | FLAG_METALLIC_ROUGHNESS | FLAG_UV_TRANSFORM,
        "no occlusion: no ORM"
    );
    set.available = 0b1_1110;
    set.srgb = 0b0_0010;
    assert_eq!(
        set.flags(FLAG_NORMAL | FLAG_EMISSIVE),
        FLAG_NORMAL | FLAG_EMISSIVE | 1 << (FLAG_FIXUP_SHIFT + 1)
    );
}

/// Draw order: opaque, then alpha-masked, then transparent by render order, alpha before
/// additive at equal order.
#[test]
fn class_bits_and_sort_key() {
    let mut table = MaterialTable::default();
    let mut buf = TrackedBuffer::new("test", wgpu::BufferUsages::UNIFORM);
    let mut r = 0;
    let materials = [
        ("additive", Material::additive(Vec4::ONE)),
        (
            "late alpha",
            Material::color(Vec4::splat(0.5))
                .with_blend(BlendMode::AlphaBlend)
                .with_render_order(1),
        ),
        (
            "alpha",
            Material::color(Vec4::splat(0.5)).with_blend(BlendMode::AlphaBlend),
        ),
        ("early additive", Material::additive(Vec4::ONE).with_render_order(-3)),
        ("mask", Material::default().with_alpha_mask(0.5)),
        ("opaque", Material::default()),
    ];
    let mut sources: Vec<(Source, &str)> = materials
        .iter()
        .map(|(name, m)| {
            let (id, class) = table.intern(m, 1, &mut buf, 256, &mut r);
            let s = Source {
                blend: class & CLASS_BLEND != 0,
                class,
                layout: 0,
                pipeline: pipeline_rank(&table, class, id),
                material: id,
                mesh: GpuMesh {
                    alloc: crate::arena::ArenaAlloc {
                        base_vertex: 0,
                        vertex_count: 4,
                        first_index: 0,
                        index_count: 6,
                    },
                    sphere: crate::culling::Sphere {
                        center: Vec3::ZERO,
                        radius: 1.0,
                    },
                },
                triangles: 2,
                buffer: SourceBuffer::Ecs,
                first: 0,
                count: 1,
                stride: 64,
                cull: CullSource::Matrix { offset: 0 },
            };
            (s, *name)
        })
        .collect();
    sources.sort_by_key(|(s, _)| source_sort_key(s));
    let order: Vec<&str> = sources.iter().map(|(_, n)| *n).collect();
    assert_eq!(
        order,
        ["opaque", "mask", "early additive", "alpha", "additive", "late alpha"]
    );
}

#[test]
fn material_keys_intern() {
    let a = MaterialKey::new(&Material::default());
    let b = MaterialKey::new(&Material::default());
    let c = MaterialKey::new(&Material::srgb(1.0, 0.0, 0.0));
    assert!(a == b && a != c);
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

/// Sparse and bulk retirement must leave the same material and texture slots in use,
/// and reuse the freed ids in the same order, independent of hash table iteration.
#[test]
fn material_retirement_keeps_live_slots_and_reuse_order() {
    for expired in [1_u32, 96] {
        let mut table = MaterialTable::default();
        let mut buf = TrackedBuffer::new("gc", wgpu::BufferUsages::UNIFORM);
        let mut reallocs = 0;
        let material = |i: u32| Material {
            base_color: Vec4::new(i as f32 / 256.0, 1.0, 1.0, 1.0),
            base_color_texture: Some(handle(u32::from(i != 0))),
            ..Material::default()
        };
        for i in 0..128 {
            let id = table.intern(&material(i), 167, &mut buf, 256, &mut reallocs).0;
            assert_eq!(id, i);
        }
        // Exactly 600 frames old at the sweep. The first texture becomes unreachable,
        // the second is shared between expired and refreshed materials in the bulk case.
        for i in expired..128 {
            table.intern(&material(i), 168, &mut buf, 256, &mut reallocs);
        }
        table.gc(767);
        assert!(table.free.is_empty());
        table.gc(768);
        assert_eq!(table.free, (0..expired).collect::<Vec<_>>());
        assert_eq!(table.free_sets, [0]);
        for i in 0..128 {
            let key = MaterialKey::new(&material(i));
            assert_eq!(table.map.get(&key).copied(), (i >= expired).then_some(i));
        }
        for i in 0..expired {
            let id = table.intern(&material(128 + i), 768, &mut buf, 256, &mut reallocs).0;
            assert_eq!(id, expired - 1 - i);
        }
        let restored = table.intern(&material(0), 769, &mut buf, 256, &mut reallocs).0;
        assert_eq!(restored, 128);
        assert_eq!(table.texture(restored), Some(handle(0)));
        assert_eq!(table.set_of(restored), 0);
        assert_eq!(table.set_of(0), 1);
    }
}
