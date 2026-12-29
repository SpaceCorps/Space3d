//! Extraction: ECS entities and explicit instance buffers → batched, sorted sources; material
//! interning (one uniform slot per distinct material, one bind group per texture set), the
//! per-instance transparent sort and the materials' shadow participation.

use space3d_gpu::gpu;
use space3d_render_data::{components, handles, material};
use space3d_render_geometry::{arena, instance};
#[cfg(test)]
use space3d_render_math::culling;
use space3d_render_pipeline::pipeline;
use space3d_render_resources::assets;
use space3d_render_settings::stats;

mod materials;
pub use materials::{MaterialTable, TextureSetEntry, source_casts};

#[cfg(test)]
mod tests;
use crate::assets::{GpuMesh, RenderAssets};
use crate::components::{Material, Mesh3d, Visibility};
use crate::gpu::{GrowBuffer, TrackedBuffer, Uploader};
use crate::handles::FastMap;
use crate::handles::{MeshHandle, ShaderHandle, TextureHandle};
use crate::instance::{BufferUsage, CullSource, ErasedInstanceBuffer, InstanceBuffers, InstanceRange, InstancedMesh};
use crate::material::{
    BlendMode, CLASS_EXT, FLAG_EMISSIVE, FLAG_FIXUP_SHIFT, FLAG_MAPS, FLAG_METALLIC_ROUGHNESS, FLAG_NO_SHADOW,
    FLAG_NORMAL, FLAG_OCCLUSION, FLAG_ORM_PACKED, FLAG_UV_TRANSFORM, MapMask, ShadowMode,
};
use crate::pipeline::{CLASS_BLEND, CLASS_DOUBLE_SIDED, GpuMaterial, KIND_COLOR_LAYERED, KIND_DATA_LAYERED, Pipelines};
use crate::stats::RenderStats;
use space3d_core::{GlobalTransform, World};
use space3d_render_data::lighting::TransparentSort;

/// Visit set bits in increasing batch order. The culler clears padding
/// in the final word, including when a shorter batch reuses the mask.
pub fn visible_indices(mask: &[u64]) -> impl Iterator<Item = usize> + '_ {
    mask.iter().enumerate().flat_map(|(word, &bits)| {
        let mut remaining = bits;
        std::iter::from_fn(move || {
            if remaining == 0 {
                return None;
            }
            let bit = remaining.trailing_zeros() as usize;
            remaining &= remaining - 1;
            Some(word * 64 + bit)
        })
    })
}

#[test]
fn visibility_iteration_preserves_batch_order_and_empty_words() {
    for n in [0_usize, 1, 63, 64, 65, 193, 16_385] {
        let mut mask = vec![0_u64; n.div_ceil(64)];
        for i in 0..n {
            if i < 64 || i >= 128 && i % 7 == 0 {
                mask[i / 64] |= 1 << (i % 64);
            }
        }
        let expected = (0..n).filter(|i| mask[i / 64] >> (i % 64) & 1 != 0);
        assert!(visible_indices(&mask).eq(expected));
    }
}

/// Which GPU buffer a batch reads instances from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum SourceBuffer {
    Ecs,
    Explicit(u32),
}

#[derive(Clone, Copy, Debug)]
pub struct Source {
    pub blend: bool,
    pub class: u8,
    pub layout: u16,
    /// Rest of the pipeline key besides class and layout: custom shader and texture kind of
    /// the material (see [`pipeline_rank`]).
    pub pipeline: u64,
    pub material: u32,
    pub mesh: GpuMesh,
    pub triangles: u32,
    pub buffer: SourceBuffer,
    pub first: u32,
    pub count: u32,
    pub stride: u32,
    pub cull: CullSource,
}

pub struct GpuInstances {
    pub generation: u32,
    pub buf: GrowBuffer,
    /// Byte offset in this frame's ECS upload for a small streamed buffer.
    /// The logical slot remains distinct for sorting and CPU culling bounds.
    pub stream_offset: Option<u32>,
    synced: u64,
    len: u32,
    /// The buffer exceeds the device's `max_buffer_size` (logged once, not drawn).
    too_large: bool,
}

/// Scratch of [`order_by_key`].
#[derive(Default)]
struct KeyBuckets {
    map: FastMap<u64, u32>,
    /// Direct-mapped `(key, bucket)` cache in front of `map` (`u32::MAX` = empty).
    cache: Vec<(u64, u32)>,
    /// Per bucket: its key, then its item count, then its write cursor.
    keys: Vec<u64>,
    counts: Vec<u32>,
    /// Bucket of each item.
    of: Vec<u32>,
    /// Buckets sorted by key.
    sorted: Vec<u32>,
}

/// Group item indices by key: `order` lists the items by ascending key and, within a key, in
/// their original order — exactly a sort by `(key, index)`, but a counting sort: O(items +
/// keys · log keys), no element moves. `runs` gets `(key, start, count)` per key.
fn order_by_key(keys: &[u64], order: &mut Vec<u32>, runs: &mut Vec<(u64, u32, u32)>, s: &mut KeyBuckets) {
    const CACHE: usize = 256;
    s.map.clear();
    s.keys.clear();
    s.counts.clear();
    s.of.clear();
    s.cache.clear();
    s.cache.resize(CACHE, (0, u32::MAX));
    let mut last = None;
    for &k in keys {
        let b = match last {
            Some((lk, lb)) if lk == k => lb,
            _ => {
                let slot = (k.wrapping_mul(0x9E37_79B9_7F4A_7C15) >> (64 - CACHE.trailing_zeros())) as usize;
                let b = match s.cache[slot] {
                    (ck, cb) if cb != u32::MAX && ck == k => cb,
                    _ => {
                        let next = s.keys.len() as u32;
                        let b = *s.map.entry(k).or_insert(next);
                        if b == next {
                            s.keys.push(k);
                            s.counts.push(0);
                        }
                        s.cache[slot] = (k, b);
                        b
                    }
                };
                last = Some((k, b));
                b
            }
        };
        s.counts[b as usize] += 1;
        s.of.push(b);
    }
    s.sorted.clear();
    s.sorted.extend(0..s.keys.len() as u32);
    let bucket_keys = &s.keys;
    s.sorted.sort_unstable_by_key(|&b| bucket_keys[b as usize]);
    runs.clear();
    let mut at = 0u32;
    for &b in &s.sorted {
        let count = s.counts[b as usize];
        runs.push((s.keys[b as usize], at, count));
        s.counts[b as usize] = at;
        at += count;
    }
    order.clear();
    order.resize(keys.len(), 0);
    for (i, &b) in s.of.iter().enumerate() {
        let cursor = &mut s.counts[b as usize];
        order[*cursor as usize] = i as u32;
        *cursor += 1;
    }
}

/// Extracted ECS entities at or above this count (per archetype) gather their matrices on all
/// rayon workers.
#[cfg(not(target_arch = "wasm32"))]
const PARALLEL_GATHER: usize = 32_768;

/// `dst[k] = transforms[rows[k]]` as column arrays (a strided 64-byte copy per entity).
fn gather_matrices(transforms: &[GlobalTransform], rows: &[u32], dst: &mut [[f32; 16]]) {
    debug_assert_eq!(rows.len(), dst.len());
    let copy = |(d, &r): (&mut [f32; 16], &u32)| *d = transforms[r as usize].0.to_cols_array();
    #[cfg(not(target_arch = "wasm32"))]
    if rows.len() >= PARALLEL_GATHER {
        use rayon::prelude::*;
        dst.par_iter_mut()
            .zip(rows.par_iter())
            .with_min_len(4096)
            .for_each(copy);
        return;
    }
    dst.iter_mut().zip(rows).for_each(copy);
}

/// How many instances of each batch (`counts`) to keep so that at most `cap` are kept in
/// total, taking the overflow from the largest batches: every batch keeps `min(count, t)` for
/// the largest `t` that fits, and what remains below `cap` goes one instance each to the first
/// batches (in batch order) that are still cut. A small batch is never dropped because a large
/// one sorts before it. Deterministic; only runs when the ECS data outgrows `max_buffer_size`.
fn fair_share(counts: impl Iterator<Item = u32> + Clone, cap: u64, kept: &mut Vec<u32>) {
    let total = |t: u32| counts.clone().map(|c| c.min(t) as u64).sum::<u64>();
    let (mut lo, mut hi) = (0u32, counts.clone().max().unwrap_or(0));
    while lo < hi {
        let mid = lo + (hi - lo).div_ceil(2);
        if total(mid) <= cap {
            lo = mid;
        } else {
            hi = mid - 1;
        }
    }
    let mut spare = cap - total(lo);
    kept.clear();
    for c in counts {
        let extra = u32::from(c > lo && spare > 0);
        spare -= extra as u64;
        kept.push(c.min(lo) + extra);
    }
}

/// The draw-order rank of a source beyond its class and layout: the render order of
/// transparent batches (bits 48..63, `Material::render_order` + 32768), the custom shader
/// (slot + 1, 0 for none; bits 2..) and the texture kinds of the material's maps (bits 0..1,
/// the texture-array pipeline variants).
fn pipeline_rank(materials: &MaterialTable, class: u8, material: u32) -> u64 {
    let shader = materials.shader(material).map_or(0, |h| h.index() as u64 + 1);
    let kinds = materials
        .sets
        .get(materials.set_of(material) as usize)
        .map_or(0, |s| s.kinds);
    let order = if class & CLASS_BLEND != 0 {
        (materials.render_order(material) as i32 + 32768) as u64
    } else {
        0
    };
    order << 48 | shader << 2 | kinds as u64
}

/// Pipeline class bits of a material (`PipelineKey::class`): double-sided, transparent, the
/// blend mode (`BlendMode::class_bits`) and the extension vertex stream (a normal map, for
/// vertex tangents, or maps on the second UV set).
pub fn material_class(m: &Material) -> u8 {
    let blend = m.effective_blend();
    let mut class = blend.class_bits();
    if m.double_sided {
        class |= CLASS_DOUBLE_SIDED;
    }
    if blend.is_transparent() {
        class |= CLASS_BLEND;
    }
    if m.normal_texture.is_some() || m.uv1_maps != MapMask::NONE || m.lightmap_gain > 0.0 {
        class |= CLASS_EXT;
    }
    class
}

/// Draw order of batches (graphics spec §1.7): phase (opaque, then alpha-masked, then
/// transparent), the transparent render order (`Material::render_order`), alpha-blended and
/// premultiplied before additive, then pipeline (class, instance layout, shader/texture kinds),
/// then material, then mesh — so each pipeline is bound once per view and each material once
/// per pipeline, and multi-draw runs (equal pipeline and material) are contiguous whatever the
/// spawn order. Buffer and first instance make the order total. With every render order 0 and
/// no masks or additive materials, this is the order before blend modes existed.
#[allow(clippy::type_complexity)]
fn source_sort_key(s: &Source) -> (u8, u16, bool, u8, u16, u64, u32, u32, SourceBuffer, u32) {
    let mode = BlendMode::from_class(s.class);
    let phase = if s.blend {
        2
    } else if mode == BlendMode::AlphaMask {
        1
    } else {
        0
    };
    (
        phase,
        (s.pipeline >> 48) as u16,
        mode == BlendMode::Additive,
        s.class,
        s.layout,
        s.pipeline,
        s.material,
        s.mesh.alloc.first_index,
        s.buffer,
        s.first,
    )
}

/// Upload an explicit instance buffer's dirty ranges (or all of it after reallocation / when
/// more than half changed / for `Stream` buffers).
fn sync_instances(
    device: &wgpu::Device,
    encoder: &mut wgpu::CommandEncoder,
    up: &mut crate::gpu::Uploader,
    g: &mut GpuInstances,
    ib: &mut dyn ErasedInstanceBuffer,
) {
    let stride = ib.layout().stride as usize;
    let len = ib.len();
    let needed = len * stride;
    let realloc = g
        .buf
        .ensure(device, needed as u64, ib.usage() == BufferUsage::Static, up);
    let before = up.bytes;
    if needed > 0 {
        let bytes = ib.bytes();
        let full = realloc || ib.usage() == BufferUsage::Stream || ib.dirty().total() * 2 > len;
        if full {
            up.write(encoder, g.buf.get(), 0, &bytes[..needed]);
        } else {
            for r in ib.dirty().ranges() {
                let (a, b) = (r.start.min(len) * stride, r.end.min(len) * stride);
                if a < b {
                    up.write(encoder, g.buf.get(), a as u64, &bytes[a..b]);
                }
            }
        }
    }
    up.instance_bytes += up.bytes - before;
    g.len = len as u32;
    // CPU culling bounds are refreshed lazily by the CPU path (`cull_bounds`): GPU culling
    // paths never pay for them.
    ib.clear_dirty();
}

/// Persistent scene extraction state. Buffers, caches and scratch space are reused across frames.
pub struct ExtractState {
    pub ecs: TrackedBuffer,
    pub materials_buf: TrackedBuffer,
    pub explicit: Vec<Option<GpuInstances>>,
    pub materials: MaterialTable,
    /// Culling bind group per (source buffer, window of frustums).
    pub cull_bgs: FastMap<(SourceBuffer, u32), (wgpu::BindGroup, [u32; 5])>,
    /// Visible ECS entities in query order: batch key (class | material | mesh), matrix, mesh.
    ecs_keys: Vec<u64>,
    pub ecs_matrices: Vec<[f32; 16]>,
    ecs_meshes: Vec<MeshHandle>,
    /// Row of each extracted entity in its archetype (gather source of `ecs_matrices`).
    ecs_rows: Vec<u32>,
    /// Last frame's `ecs_keys`: while the key sequence is unchanged, so is the batch order.
    ecs_prev_keys: Vec<u64>,
    /// Batch order (indices into the `ecs_*` vectors) and `(key, start, count)` per batch.
    pub ecs_order: Vec<u32>,
    ecs_runs: Vec<(u64, u32, u32)>,
    ecs_buckets: KeyBuckets,
    /// The ECS matrices exceed `max_buffer_size` (this frame once batched; logged once).
    pub ecs_overflow: bool,
    /// On overflow: instances kept per batch of `ecs_runs`, and the kept entries of
    /// `ecs_order` (what `ecs` holds and ECS sources index instead of `ecs_order`).
    pub ecs_kept: Vec<u32>,
    pub ecs_cut: Vec<u32>,
    pub sources: Vec<Source>,
    storage: bool,
    /// Largest storage binding, a multiple of 4 and at most `max_buffer_size`.
    pub max_storage_binding: u64,
    pub max_buffer_size: u64,
    /// Times the ECS batch order was rebuilt.
    #[cfg(feature = "test-support")]
    pub ecs_reorders: u64,
}

impl ExtractState {
    pub fn new(storage: bool, max_storage_binding: u64, max_buffer_size: u64) -> Self {
        use wgpu::BufferUsages as U;
        let s = if storage { U::STORAGE } else { U::empty() };
        Self {
            ecs: TrackedBuffer::new("space3d ecs instances", U::VERTEX | s),
            materials_buf: TrackedBuffer::new("space3d materials", U::UNIFORM),
            explicit: Vec::new(),
            materials: MaterialTable::default(),
            cull_bgs: FastMap::default(),
            ecs_keys: Vec::new(),
            ecs_matrices: Vec::new(),
            ecs_meshes: Vec::new(),
            ecs_rows: Vec::new(),
            ecs_prev_keys: Vec::new(),
            ecs_order: Vec::new(),
            ecs_runs: Vec::new(),
            ecs_buckets: KeyBuckets::default(),
            ecs_overflow: false,
            ecs_kept: Vec::new(),
            ecs_cut: Vec::new(),
            sources: Vec::new(),
            storage,
            max_storage_binding,
            max_buffer_size,
            #[cfg(feature = "test-support")]
            ecs_reorders: 0,
        }
    }

    fn capacities(&self) -> [usize; 12] {
        [
            self.ecs_keys.capacity(),
            self.ecs_rows.capacity(),
            self.ecs_prev_keys.capacity(),
            self.ecs_matrices.capacity(),
            self.ecs_meshes.capacity(),
            self.ecs_buckets.of.capacity(),
            self.ecs_buckets.sorted.capacity(),
            self.ecs_order.capacity(),
            self.ecs_runs.capacity(),
            self.ecs_kept.capacity(),
            self.ecs_cut.capacity(),
            self.sources.capacity(),
        ]
    }
}

impl ExtractState {
    /// ECS extraction and batching, then explicit instance buffers: this frame's sources, in
    /// draw order (see [`source_sort_key`]).
    #[allow(clippy::too_many_arguments)]
    pub fn extract(
        &mut self,
        material_stride: usize,
        globals: u8,
        transparent_sort: TransparentSort,
        world: &World,
        assets: &RenderAssets,
        buffers: &mut InstanceBuffers,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        up: &mut Uploader,
        pipelines: &mut Pipelines,
        frame_index: u64,
        stats: &mut RenderStats,
        reallocs: &mut u32,
    ) {
        let f = self;
        let mut cpu_reallocs = 0u32;
        let before = f.capacities();
        f.materials.globals = globals;
        f.materials.transparent_sort = transparent_sort;
        // ---- ECS batching ------------------------------------------------------------
        // (Unused texture sets go with their materials, and with them their bind groups, which
        // keep GPU textures alive.)
        f.materials.gc(frame_index);
        if frame_index.is_multiple_of(256) {
            // Pipelines of removed custom shaders.
            pipelines.retain_custom(|h| assets.contains_shader(h));
        }
        // Extract visible entities in query order: archetype by archetype (the order hecs
        // queries use), so component columns are plain slices. Keys (material interning)
        // are computed serially; the matrices of the kept rows are gathered afterwards, on all
        // workers for large archetypes.
        f.ecs_keys.clear();
        f.ecs_meshes.clear();
        f.ecs_rows.clear();
        let mut last_mesh: Option<(MeshHandle, bool)> = None;
        let mut kept = 0usize;
        for arch in world.archetypes() {
            if arch.is_empty() || !(arch.has::<GlobalTransform>() && arch.has::<Mesh3d>() && arch.has::<Material>()) {
                continue;
            }
            let (Some(transforms), Some(meshes), Some(materials)) = (
                arch.get::<&GlobalTransform>(),
                arch.get::<&Mesh3d>(),
                arch.get::<&Material>(),
            ) else {
                continue;
            };
            let visibility = arch.get::<&Visibility>();
            let first = kept;
            for (row, (mesh, mat)) in meshes.iter().zip(materials.iter()).enumerate() {
                if visibility.as_ref().is_some_and(|v| v[row] == Visibility::Hidden) {
                    continue;
                }
                // Drawn while it has a GPU copy: a mesh whose update waits for upload keeps
                // drawing its previous data (as an `InstancedMesh` does), and `MeshHandle::NONE`
                // or a mesh not uploaded yet is skipped.
                let uploaded = match last_mesh {
                    Some((m, uploaded)) if m == mesh.0 => uploaded,
                    _ => {
                        let uploaded = assets.is_mesh_drawable(mesh.0);
                        last_mesh = Some((mesh.0, uploaded));
                        uploaded
                    }
                };
                if !uploaded {
                    continue;
                }
                let (material, class) = f.materials.intern(
                    mat,
                    frame_index,
                    &mut f.materials_buf,
                    material_stride,
                    &mut cpu_reallocs,
                );
                f.ecs_keys
                    .push((class as u64) << 56 | (material as u64) << 32 | mesh.0.index() as u64);
                f.ecs_meshes.push(mesh.0);
                f.ecs_rows.push(row as u32);
                kept += 1;
            }
            // `ecs_matrices` is only resized, never cleared: an unchanged entity count costs
            // no zero-fill, and every element up to `kept` is overwritten here.
            if f.ecs_matrices.len() < kept {
                f.ecs_matrices.resize(kept, [0.0; 16]);
            }
            gather_matrices(&transforms, &f.ecs_rows[first..kept], &mut f.ecs_matrices[first..kept]);
        }
        f.ecs_matrices.truncate(kept);
        // Batches: by key, in query (spawn) order within a key. The order depends only on the
        // key sequence, so while that is unchanged (a static scene, or only transforms
        // moving) last frame's order is reused as is.
        if f.ecs_keys != f.ecs_prev_keys || f.ecs_order.len() != f.ecs_keys.len() {
            order_by_key(&f.ecs_keys, &mut f.ecs_order, &mut f.ecs_runs, &mut f.ecs_buckets);
            f.ecs_prev_keys.clone_from(&f.ecs_keys);
            #[cfg(feature = "test-support")]
            {
                f.ecs_reorders += 1;
            }
        }
        // The `ecs` buffer cannot exceed the device's `max_buffer_size` (creating it would fail
        // validation and lose every frame). Past it the largest batches are cut (see
        // `fair_share`: smaller batches are kept whole), their kept entities are listed in
        // `ecs_cut` in place of `ecs_order`, and the overflow is logged once.
        let max_entities = f.max_buffer_size / 64;
        let overflow = f.ecs_order.len() as u64 > max_entities;
        if overflow {
            fair_share(f.ecs_runs.iter().map(|r| r.2), max_entities, &mut f.ecs_kept);
            f.ecs_cut.clear();
            for (&(_, first, _), &kept) in f.ecs_runs.iter().zip(&f.ecs_kept) {
                f.ecs_cut
                    .extend_from_slice(&f.ecs_order[first as usize..(first + kept) as usize]);
            }
            if !f.ecs_overflow {
                tracing::error!(
                    entities = f.ecs_order.len(),
                    drawn = f.ecs_cut.len(),
                    max_buffer_size = f.max_buffer_size,
                    "ECS instance data exceeds the device's max_buffer_size; the largest batches \
                     are not drawn whole (use InstanceBuffers for this many instances)"
                );
            }
        }
        f.ecs_overflow = overflow;
        let ecs_order = if overflow { &f.ecs_cut } else { &f.ecs_order };
        // Matrices in batch order, diffed against last frame's.
        f.ecs.begin();
        f.ecs.write_gather(0, ecs_order, &f.ecs_matrices, &mut cpu_reallocs);
        f.sources.clear();
        let mut cut_first = 0u32;
        for (i, &(key, first, count)) in f.ecs_runs.iter().enumerate() {
            let (first, count) = if overflow {
                let kept = f.ecs_kept[i];
                cut_first += kept;
                (cut_first - kept, kept)
            } else {
                (first, count)
            };
            if count == 0 {
                continue;
            }
            let Some((mesh, triangles)) = assets.gpu_mesh(f.ecs_meshes[ecs_order[first as usize] as usize]) else {
                continue;
            };
            // GPU culling reads the ECS buffer through one storage binding (from offset 0): a
            // batch ending past it is culled on the CPU instead.
            let cull = if (first as u64 + count as u64) * 64 <= f.max_storage_binding {
                CullSource::Matrix { offset: 0 }
            } else {
                CullSource::None
            };
            let class = (key >> 56) as u8;
            f.sources.push(Source {
                blend: class & CLASS_BLEND != 0,
                class,
                layout: 0,
                pipeline: 0,
                material: (key >> 32) as u32 & 0x00FF_FFFF,
                mesh,
                triangles,
                buffer: SourceBuffer::Ecs,
                first,
                count,
                stride: 64,
                cull,
            });
        }

        // Batch small, fully rewritten streams behind the ECS matrices. The
        // shader already reads word offsets and strides per job. Limit the extra
        // shadow copy and leave large streams on the direct staging path.
        let stream_end = (f.ecs.len() as u64 + 256 * 1024)
            .min(f.max_storage_binding)
            .min(f.max_buffer_size);
        // ---- explicit instance buffers -----------------------------------------------
        let mut query = world.query::<(&InstancedMesh, Option<&InstanceRange>, Option<&Visibility>)>();
        for (im, range, vis) in query.iter() {
            if vis == Some(&Visibility::Hidden) {
                continue;
            }
            let Some((mesh, triangles)) = assets.gpu_mesh(im.mesh) else {
                continue;
            };
            let Some(ib) = crate::instance::erased_mut(buffers, im.instances.raw()) else {
                continue;
            };
            let slot = im.instances.index() as usize;
            if f.explicit.len() <= slot {
                f.explicit.resize_with(slot + 1, || None);
            }
            let fresh = !matches!(&f.explicit[slot], Some(g) if g.generation == im.instances.generation());
            if fresh {
                // A reused slot must not pick up a bind group of the previous buffer.
                let reused = SourceBuffer::Explicit(slot as u32);
                f.cull_bgs.retain(|(b, _), _| *b != reused);
                use wgpu::BufferUsages as U;
                let s = if f.storage { U::STORAGE } else { U::empty() };
                f.explicit[slot] = Some(GpuInstances {
                    generation: im.instances.generation(),
                    buf: GrowBuffer::new("space3d instance buffer", U::VERTEX | U::COPY_DST | s),
                    stream_offset: None,
                    synced: 0,
                    len: 0,
                    too_large: false,
                });
            }
            let g = f.explicit[slot].as_mut().expect("just ensured");
            let bytes = ib.len() as u64 * ib.layout().stride as u64;
            if bytes > f.max_buffer_size {
                // Creating the GPU buffer would fail validation: skip the buffer (its dirty
                // ranges stay pending) until it shrinks.
                if !g.too_large {
                    tracing::error!(
                        bytes,
                        max = f.max_buffer_size,
                        "instance buffer exceeds the device's max_buffer_size; not drawn"
                    );
                }
                g.too_large = true;
                continue;
            }
            g.too_large = false;
            if g.synced != frame_index {
                g.stream_offset = None;
                if stats.gpu_culling
                    && ib.usage() == BufferUsage::Stream
                    && (1..=16 * 1024).contains(&bytes)
                    && f.ecs.len() as u64 + bytes <= stream_end
                {
                    g.stream_offset = Some(f.ecs.push_stream(ib.bytes(), &mut cpu_reallocs) as u32);
                    g.len = ib.len() as u32;
                    ib.clear_dirty();
                } else {
                    // Stream uploads always copy the entire buffer, including
                    // when switching draw paths or growing past the limit.
                    sync_instances(device, encoder, up, g, ib);
                }
                g.synced = frame_index;
            }
            let part = range.map_or(0..g.len, |r| r.within(g.len));
            if part.is_empty() {
                continue;
            }
            let layout = ib.layout();
            let layout_id = pipelines.layout_id(layout);
            let (material, class) = f.materials.intern(
                &im.material,
                frame_index,
                &mut f.materials_buf,
                material_stride,
                &mut cpu_reallocs,
            );
            let class = f.materials.class_for_layout(class, layout_id, layout);
            let mut cull = layout.cull_source();
            if (g.len as u64) * layout.stride as u64 > f.max_storage_binding {
                cull = CullSource::None;
            }
            f.sources.push(Source {
                blend: class & CLASS_BLEND != 0,
                class,
                layout: layout_id,
                pipeline: 0,
                material,
                mesh,
                triangles,
                buffer: SourceBuffer::Explicit(slot as u32),
                first: part.start,
                count: part.end - part.start,
                stride: layout.stride,
                cull,
            });
        }
        // The texture sets drawn this frame, against the uploaded textures (texture kinds, map
        // flags), and the frame's default maps and extension stream.
        let mut ext_used = false;
        for s in &f.sources {
            f.materials.resolve_set(
                s.material,
                assets,
                frame_index,
                &mut f.materials_buf,
                material_stride,
                &mut cpu_reallocs,
            );
            ext_used |= s.class & CLASS_EXT != 0;
        }
        f.materials.prepare_gpu(device, encoder, assets, ext_used, up);
        for s in &mut f.sources {
            s.pipeline = pipeline_rank(&f.materials, s.class, s.material);
        }
        f.sources.sort_unstable_by_key(source_sort_key);
        stats.batches = f.sources.len() as u32;
        cpu_reallocs += before.into_iter().zip(f.capacities()).filter(|(a, b)| a != b).count() as u32;
        *reallocs += cpu_reallocs;
    }
}

/// Whether a material casts shadows (`ShadowMode` with `Auto`: lit opaque and alpha-masked
/// materials).
pub fn material_casts(m: &Material) -> bool {
    match m.shadows {
        ShadowMode::CastAndReceive | ShadowMode::CastOnly => !m.effective_blend().is_transparent(),
        ShadowMode::ReceiveOnly | ShadowMode::None => false,
        _ => !m.unlit && !m.effective_blend().is_transparent(),
    }
}

/// The depth pipeline a caster of pipeline class `class` draws with in depth views:
/// `PassKind::Depth` (vertex only), or `PassKind::DepthMask` for alpha-masked materials (the
/// depth pass then binds the material's group 1 and discards masked texels).
pub fn caster_pass(class: u8) -> crate::pipeline::PassKind {
    if BlendMode::from_class(class) == BlendMode::AlphaMask {
        crate::pipeline::PassKind::DepthMask
    } else {
        crate::pipeline::PassKind::Depth
    }
}
