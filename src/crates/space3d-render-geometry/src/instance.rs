//! Explicit high-count instancing: user-owned [`InstanceBuffer`]s of custom [`InstanceData`].
//!
//! Use this path for 100k–1M+ instances. Unlike ECS batching there is no per-entity cost:
//! the renderer uploads only [dirty ranges](InstanceBuffer::dirty_ranges) of the buffer and
//! (on capable GPUs) frustum-culls every instance in a compute shader.
//!
//! ```
//! use space3d_render_geometry::instance::*;
//! use space3d_render_data::{components::Material,handles::MeshHandle};
//! # fn demo(mesh: MeshHandle, buffers: &mut InstanceBuffers) {
//! let mut buf = InstanceBuffer::new(BufferUsage::Dynamic);
//! for i in 0..10_000 {
//!     buf.push(InstanceCompact::new(glam::Vec3::new(i as f32, 0.0, 0.0), glam::Quat::IDENTITY, 0.5));
//! }
//! let instances = buffers.insert(buf);
//! let _component = InstancedMesh { mesh, material: Material::default(), instances };
//! // Later: buffers.get_mut::<InstanceCompact>(instances).unwrap().set(42, ...) uploads 1 instance.
//! # }
//! ```

use crate::components::Material;
use crate::culling::Aabb;
use crate::dirty::DirtyRanges;
use crate::handles::{InstanceBufferHandle, MeshHandle, SlotMap};
#[cfg(test)]
use glam::{Mat4, Quat, Vec3};
pub use space3d_instance_layout::*;
use std::any::Any;
use std::ops::Range;
#[cfg(test)]
use wgpu::VertexFormat;

/// Upload strategy hint for an [`InstanceBuffer`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum BufferUsage {
    /// Written once; GPU buffer sized exactly. Later edits still work (dirty ranges).
    Static,
    /// Edited sparsely; only dirty ranges are uploaded. GPU buffer grows 1.5x.
    #[default]
    Dynamic,
    /// Fully rewritten every frame (particles): always uploaded whole, no range bookkeeping.
    Stream,
}

/// Instances per CPU culling block: the CPU path keeps one bounding box per block of an
/// [`InstanceBuffer`] and draws only the blocks in view.
pub const CULL_BLOCK: usize = 4096;

/// Stale blocks at or above which a refresh runs on all rayon workers (native).
#[cfg(not(target_arch = "wasm32"))]
const PARALLEL_BLOCKS: usize = 16;

/// Per-block CPU culling bounds: (position AABB, max instance scale) per [`CULL_BLOCK`]
/// instances. Edits only flag their block; bounds are recomputed lazily when CPU culling asks
/// ([`InstanceBuffers`] on GPU culling paths never pay for them), exactly, and only for the
/// flagged blocks — so a sparse edit or a `swap_remove` costs one block, not the buffer.
struct BlockBounds {
    blocks: Vec<(Aabb, f32)>,
    /// One bit per block: edited since its bounds were computed.
    stale: Vec<u64>,
    any_stale: bool,
    /// Union of all blocks as of the last refresh.
    total: (Aabb, f32),
    /// Instances visited by the last refresh.
    scanned: usize,
}

impl Default for BlockBounds {
    fn default() -> Self {
        Self {
            blocks: Vec::new(),
            stale: Vec::new(),
            any_stale: false,
            total: (Aabb::EMPTY, 0.0),
            scanned: 0,
        }
    }
}

impl BlockBounds {
    #[inline]
    fn mark(&mut self, range: Range<usize>) {
        if range.is_empty() {
            return;
        }
        let (first, last) = (range.start / CULL_BLOCK, (range.end - 1) / CULL_BLOCK);
        if self.stale.len() <= last / 64 {
            self.stale.resize(last / 64 + 1, 0);
        }
        for b in first..=last {
            self.stale[b / 64] |= 1 << (b % 64);
        }
        self.any_stale = true;
    }

    /// The buffer shrank to `len`: drop whole blocks past it and re-tighten the new last one.
    fn truncate(&mut self, len: usize) {
        self.blocks.truncate(len.div_ceil(CULL_BLOCK));
        if len > 0 {
            self.mark(len - 1..len);
        }
    }

    fn is_stale(stale: &[u64], b: usize) -> bool {
        stale.get(b / 64).is_some_and(|w| w & (1 << (b % 64)) != 0)
    }

    /// Recompute the stale blocks of `data`; returns the union of all blocks.
    fn refresh<T: InstanceData>(&mut self, data: &[T]) -> (Aabb, f32) {
        self.scanned = 0;
        let n = data.len().div_ceil(CULL_BLOCK);
        if self.blocks.len() != n {
            // Blocks added since the last refresh were flagged when their instances were.
            self.blocks.resize(n, (Aabb::EMPTY, 0.0));
        }
        if !self.any_stale {
            return self.total;
        }
        let Self { blocks, stale, .. } = self;
        let stale_blocks = (0..n).filter(|&b| Self::is_stale(stale, b)).count();
        let rescan = |b: usize, out: &mut (Aabb, f32), chunk: &[T]| {
            if Self::is_stale(stale, b) {
                *out = scan(chunk);
                chunk.len()
            } else {
                0
            }
        };
        #[cfg(not(target_arch = "wasm32"))]
        let scanned = if stale_blocks >= PARALLEL_BLOCKS {
            use rayon::prelude::*;
            blocks
                .par_iter_mut()
                .zip(data.par_chunks(CULL_BLOCK))
                .enumerate()
                .map(|(b, (out, chunk))| rescan(b, out, chunk))
                .sum()
        } else {
            let mut n = 0;
            for (b, (out, chunk)) in blocks.iter_mut().zip(data.chunks(CULL_BLOCK)).enumerate() {
                n += rescan(b, out, chunk);
            }
            n
        };
        #[cfg(target_arch = "wasm32")]
        let scanned = {
            let _ = stale_blocks;
            let mut n = 0;
            for (b, (out, chunk)) in blocks.iter_mut().zip(data.chunks(CULL_BLOCK)).enumerate() {
                n += rescan(b, out, chunk);
            }
            n
        };
        self.scanned = scanned;
        self.stale.fill(0);
        self.any_stale = false;
        let mut total = (Aabb::EMPTY, 0.0f32);
        for (aabb, s) in &self.blocks {
            total.0.union(aabb);
            total.1 = total.1.max(*s);
        }
        self.total = total;
        total
    }
}

/// Exact (position AABB, max scale) of `chunk`; instances without bounds are skipped.
#[inline]
fn scan<T: InstanceData>(chunk: &[T]) -> (Aabb, f32) {
    let mut aabb = Aabb::EMPTY;
    let mut scale = 0.0f32;
    for v in chunk {
        if let Some((p, s)) = v.bounds() {
            aabb.grow(p);
            scale = scale.max(s);
        }
    }
    (aabb, scale)
}

/// User-owned CPU instance array with dirty-range tracking. Register it in
/// [`InstanceBuffers`] and reference it from an [`InstancedMesh`].
pub struct InstanceBuffer<T: InstanceData> {
    data: Vec<T>,
    dirty: DirtyRanges,
    usage: BufferUsage,
    bounds: BlockBounds,
    user_bounds: Option<Aabb>,
}

impl<T: InstanceData> InstanceBuffer<T> {
    /// Empty buffer.
    pub fn new(usage: BufferUsage) -> Self {
        Self::from_vec(Vec::new(), usage)
    }
    /// Empty buffer with capacity.
    pub fn with_capacity(capacity: usize, usage: BufferUsage) -> Self {
        Self::from_vec(Vec::with_capacity(capacity), usage)
    }
    /// Take ownership of existing data (all of it is dirty).
    pub fn from_vec(data: Vec<T>, usage: BufferUsage) -> Self {
        let mut buffer = Self {
            data,
            dirty: DirtyRanges::with_merge_gap(16),
            usage,
            bounds: BlockBounds::default(),
            user_bounds: None,
        };
        buffer.touch(0..buffer.data.len());
        buffer
    }
    /// Record an edit of `range` (upload + bounds).
    #[inline]
    fn touch(&mut self, range: Range<usize>) {
        self.dirty.mark(range.clone());
        self.bounds.mark(range);
    }
    /// Number of instances.
    pub fn len(&self) -> usize {
        self.data.len()
    }
    /// No instances.
    pub fn is_empty(&self) -> bool {
        self.data.is_empty()
    }
    /// Usage hint.
    pub fn usage(&self) -> BufferUsage {
        self.usage
    }
    /// Read-only view.
    pub fn as_slice(&self) -> &[T] {
        &self.data
    }
    /// Instance `i`.
    pub fn get(&self, i: usize) -> Option<&T> {
        self.data.get(i)
    }
    /// Overwrite instance `i` (1 instance worth of upload).
    pub fn set(&mut self, i: usize, value: T) {
        self.data[i] = value;
        self.touch(i..i + 1);
    }
    /// Mutable access to instance `i` (marks it dirty).
    pub fn get_mut(&mut self, i: usize) -> &mut T {
        self.touch(i..i + 1);
        &mut self.data[i]
    }
    /// Mutable access to a range (marks it dirty).
    pub fn range_mut(&mut self, range: Range<usize>) -> &mut [T] {
        self.touch(range.clone());
        &mut self.data[range]
    }
    /// Mutable access to everything (marks all dirty).
    pub fn as_mut_slice(&mut self) -> &mut [T] {
        self.touch(0..self.data.len());
        &mut self.data
    }
    /// Append one instance.
    pub fn push(&mut self, value: T) {
        let i = self.data.len();
        self.data.push(value);
        self.touch(i..i + 1);
    }
    /// Append many.
    pub fn extend_from_slice(&mut self, values: &[T]) {
        let start = self.data.len();
        self.data.extend_from_slice(values);
        self.touch(start..self.data.len());
    }
    /// Shorten (no upload needed).
    pub fn truncate(&mut self, len: usize) {
        if len < self.data.len() {
            self.data.truncate(len);
            self.dirty.clamp(len);
            self.bounds.truncate(len);
        }
    }
    /// Remove all instances (keeps capacity).
    pub fn clear(&mut self) {
        self.truncate(0);
    }
    /// Swap-remove instance `i` (moves the last instance into `i`: 1 instance of upload, and
    /// on CPU-culled paths one block of bounds recomputation).
    pub fn swap_remove(&mut self, i: usize) -> T {
        let last = self.data.len() - 1;
        let v = self.data.swap_remove(i);
        self.dirty.clamp(last);
        if i < last {
            self.touch(i..i + 1);
        }
        // The last block only lost an instance: its bounds stay a valid (conservative) box
        // until it is edited again or dropped.
        self.bounds.blocks.truncate(last.div_ceil(CULL_BLOCK));
        v
    }
    /// Replace all contents.
    pub fn replace(&mut self, data: Vec<T>) {
        self.data = data;
        self.dirty.clear();
        self.touch(0..self.data.len());
    }
    /// Override the automatic bounds used for CPU culling with one box for the whole buffer.
    /// `bounds` is a world-space box containing every instance's *position*; the renderer
    /// grows it by the mesh's bounding radius at scale 1, so include any extra extent of
    /// instances scaled above 1. `None` returns to automatic (per-block) bounds; edits made
    /// meanwhile are still tracked.
    pub fn set_bounds(&mut self, bounds: Option<Aabb>) {
        self.user_bounds = bounds;
    }
    /// Pending dirty ranges (instance units).
    pub fn dirty_ranges(&self) -> &[Range<usize>] {
        self.dirty.ranges()
    }
}

/// CPU culling bounds of an instance buffer.
pub enum CullBounds<'a> {
    /// [`InstanceBuffer::set_bounds`] override: one box for the whole buffer, scale 1.
    User(Aabb),
    /// Automatic: the union of all blocks, and one entry per [`CULL_BLOCK`] instances.
    /// Empty boxes mean "unknown" (no decodable positions).
    Blocks {
        total: (Aabb, f32),
        blocks: &'a [(Aabb, f32)],
    },
}

/// Type-erased access used by the renderer.
pub trait ErasedInstanceBuffer: Send + Sync {
    fn layout(&self) -> &'static InstanceLayout;
    fn bytes(&self) -> &[u8];
    fn len(&self) -> usize;
    fn is_empty(&self) -> bool {
        self.len() == 0
    }
    fn usage(&self) -> BufferUsage;
    fn dirty(&self) -> &DirtyRanges;
    fn clear_dirty(&mut self);
    /// Bring the CPU culling bounds up to date (recomputing only blocks edited since the
    /// last call) and return them.
    fn cull_bounds(&mut self) -> CullBounds<'_>;
    /// Instances visited by the last bounds refresh.
    #[cfg_attr(not(test), allow(dead_code))]
    fn bounds_scanned(&self) -> usize;
    fn as_any(&self) -> &dyn Any;
    fn as_any_mut(&mut self) -> &mut dyn Any;
}

impl<T: InstanceData> ErasedInstanceBuffer for InstanceBuffer<T> {
    fn layout(&self) -> &'static InstanceLayout {
        T::LAYOUT
    }
    fn bytes(&self) -> &[u8] {
        bytemuck::cast_slice(&self.data)
    }
    fn len(&self) -> usize {
        self.data.len()
    }
    fn usage(&self) -> BufferUsage {
        self.usage
    }
    fn dirty(&self) -> &DirtyRanges {
        &self.dirty
    }
    fn clear_dirty(&mut self) {
        self.dirty.clear();
    }
    fn cull_bounds(&mut self) -> CullBounds<'_> {
        if let Some(b) = self.user_bounds {
            return CullBounds::User(b);
        }
        let total = self.bounds.refresh(&self.data);
        CullBounds::Blocks {
            total,
            blocks: &self.bounds.blocks,
        }
    }
    fn bounds_scanned(&self) -> usize {
        self.bounds.scanned
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}

/// Registry (resource) of user instance buffers, addressed by [`InstanceBufferHandle`].
#[derive(Default)]
pub struct InstanceBuffers {
    buffers: SlotMap<Box<dyn ErasedInstanceBuffer>>,
    removed: Vec<InstanceBufferHandle>,
}

/// Access the storage used for CPU culling and GPU uploads.
pub fn erased_mut(
    buffers: &mut InstanceBuffers,
    h: crate::handles::RawHandle,
) -> Option<&mut (dyn ErasedInstanceBuffer + 'static)> {
    buffers.buffers.get_mut(h).map(Box::as_mut)
}

/// Retrieve retired handles so the renderer can release their GPU allocations.
pub fn drain_removed(buffers: &mut InstanceBuffers) -> impl Iterator<Item = InstanceBufferHandle> + '_ {
    buffers.removed.drain(..)
}

/// Number of instances visited by the most recent bounds update.
pub fn bounds_scanned(buffers: &InstanceBuffers, h: InstanceBufferHandle) -> Option<usize> {
    buffers.buffers.get(h.raw()).map(|b| b.bounds_scanned())
}

impl InstanceBuffers {
    /// Register a buffer. Panics if `T::LAYOUT` is invalid (see [`InstanceLayout::validate`]).
    pub fn insert<T: InstanceData>(&mut self, buffer: InstanceBuffer<T>) -> InstanceBufferHandle {
        if let Err(e) = T::LAYOUT.validate() {
            panic!("invalid instance layout: {e}");
        }
        assert_eq!(
            T::LAYOUT.stride as usize,
            std::mem::size_of::<T>(),
            "{}: stride must equal size_of",
            T::LAYOUT.name
        );
        InstanceBufferHandle::from_raw(self.buffers.insert(Box::new(buffer)))
    }
    /// Typed read access (None if the handle is stale or `T` mismatches).
    pub fn get<T: InstanceData>(&self, h: InstanceBufferHandle) -> Option<&InstanceBuffer<T>> {
        self.buffers.get(h.raw())?.as_any().downcast_ref()
    }
    /// Typed write access (None if the handle is stale or `T` mismatches).
    pub fn get_mut<T: InstanceData>(&mut self, h: InstanceBufferHandle) -> Option<&mut InstanceBuffer<T>> {
        self.buffers.get_mut(h.raw())?.as_any_mut().downcast_mut()
    }
    /// Remove a buffer (its GPU memory is freed next frame).
    pub fn remove(&mut self, h: InstanceBufferHandle) -> bool {
        let ok = self.buffers.remove(h.raw()).is_some();
        if ok {
            self.removed.push(h);
        }
        ok
    }
    /// Number of registered buffers.
    pub fn len(&self) -> usize {
        self.buffers.len()
    }
    /// No buffers registered.
    pub fn is_empty(&self) -> bool {
        self.buffers.is_empty()
    }
}

/// Component: draw every instance of `instances` with `mesh` + `material` (bypasses the
/// per-entity ECS path), or a part of them with an [`InstanceRange`]. Instance data is in world
/// space.
#[derive(Clone, Debug, PartialEq)]
pub struct InstancedMesh {
    /// Mesh to instance.
    pub mesh: MeshHandle,
    /// Shared material (per-instance tint via [`InstanceSemantic::Color`]).
    pub material: Material,
    /// Instance buffer in [`InstanceBuffers`].
    pub instances: InstanceBufferHandle,
}

/// Component beside an [`InstancedMesh`]: it draws only these instances of its buffer. Many
/// meshes can share one buffer that way, which is cheaper than a buffer for each: the GPU
/// culls every buffer in two compute passes of its own, however little is in it.
///
/// Instances past the end of the buffer are not drawn. CPU culling (`DrawPath::CpuDirect`)
/// tests blocks of [`CULL_BLOCK`] instances of the buffer, whatever the ranges are: put
/// instances that are near each other next to each other.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct InstanceRange {
    /// First instance.
    pub first: u32,
    /// Number of instances.
    pub count: u32,
}

impl InstanceRange {
    /// The instances of the range that a buffer of `len` instances has.
    pub fn within(self, len: u32) -> Range<u32> {
        let first = self.first.min(len);
        first..first.saturating_add(self.count).min(len)
    }
}

#[cfg(test)]
#[allow(clippy::single_range_in_vec_init)]
mod tests {
    use super::*;

    #[test]
    fn a_range_ends_with_its_buffer() {
        let range = |first, count, len| InstanceRange { first, count }.within(len);
        assert_eq!(range(3, 4, 100), 3..7);
        assert_eq!(range(3, 4, 7), 3..7);
        assert_eq!(range(3, 4, 5), 3..5);
        assert_eq!(range(3, u32::MAX, 5), 3..5);
        for nothing in [range(3, 0, 5), range(5, 1, 5), range(6, 1, 5), range(u32::MAX, 1, 5)] {
            assert!(nothing.is_empty() && nothing.end <= 5, "{nothing:?}");
        }
    }

    fn totals(b: &mut dyn ErasedInstanceBuffer) -> (Aabb, f32) {
        match b.cull_bounds() {
            CullBounds::User(aabb) => (aabb, 1.0),
            CullBounds::Blocks { total, .. } => total,
        }
    }

    #[test]
    fn dirty_tracking_and_bounds() {
        let mut b = InstanceBuffer::from_vec(
            (0..100)
                .map(|i| InstanceCompact::new(Vec3::splat(i as f32), Quat::IDENTITY, 1.0))
                .collect(),
            BufferUsage::Dynamic,
        );
        assert_eq!(b.dirty_ranges(), &[0..100]);
        let (aabb, s) = totals(&mut b);
        assert_eq!((aabb.min, aabb.max, s), (Vec3::ZERO, Vec3::splat(99.0), 1.0));
        b.clear_dirty();
        b.set(5, InstanceCompact::new(Vec3::splat(500.0), Quat::IDENTITY, 3.0));
        assert_eq!(b.dirty_ranges(), &[5..6]);
        let (aabb, s) = totals(&mut b);
        assert_eq!((aabb.max, s), (Vec3::splat(500.0), 3.0));
        b.clear_dirty();
        b.swap_remove(0);
        assert_eq!(b.dirty_ranges(), &[0..1]);
        assert_eq!(b.len(), 99);
        // Bounds are exact per block: overwriting the far instance shrinks them again.
        b.set(5, InstanceCompact::new(Vec3::splat(5.0), Quat::IDENTITY, 1.0));
        let (aabb, s) = totals(&mut b);
        assert_eq!((aabb.min, aabb.max, s), (Vec3::splat(1.0), Vec3::splat(99.0), 1.0));
    }

    /// Regression: a single `swap_remove` / `truncate` invalidated the bounds, so the next
    /// frame rescanned every instance (through a per-instance layout search): ~7 ms per frame
    /// for one removal from a 1M buffer, even on GPU paths that never read the bounds. Only
    /// edited blocks are recomputed now, and only when CPU culling asks for them.
    #[test]
    fn bounds_refresh_only_edited_blocks() {
        let n = 100_000;
        let mut b = InstanceBuffer::from_vec(
            (0..n)
                .map(|i| InstanceCompact::new(Vec3::new(i as f32, 0.0, 0.0), Quat::IDENTITY, 1.0))
                .collect(),
            BufferUsage::Dynamic,
        );
        let scanned = |b: &mut InstanceBuffer<InstanceCompact>| {
            let _ = b.cull_bounds();
            b.bounds_scanned()
        };
        assert_eq!(scanned(&mut b), n, "first refresh scans everything");
        assert_eq!(scanned(&mut b), 0, "nothing changed");
        b.set(50_000, InstanceCompact::new(Vec3::ZERO, Quat::IDENTITY, 1.0));
        assert_eq!(scanned(&mut b), CULL_BLOCK);
        b.swap_remove(10);
        assert_eq!(scanned(&mut b), CULL_BLOCK, "the block that received the last instance");
        for _ in 0..100 {
            b.swap_remove(0);
        }
        assert_eq!(scanned(&mut b), CULL_BLOCK);
        b.truncate(10_000);
        assert!(scanned(&mut b) <= CULL_BLOCK);
        b.as_mut_slice();
        assert_eq!(scanned(&mut b), 10_000);
        // Edits keep being tracked without anybody asking for bounds (GPU culling paths).
        for i in 0..10 {
            b.set(i * 1000, InstanceCompact::new(Vec3::splat(-7.0), Quat::IDENTITY, 2.0));
        }
        let (aabb, s) = totals(&mut b);
        assert_eq!((aabb.min, s), (Vec3::splat(-7.0), 2.0));
        assert_eq!(b.bounds_scanned(), 10_000, "the three blocks that were edited");
    }

    /// Every instance lies in its block's box, and the boxes are exact after any edit mix.
    #[test]
    fn block_bounds_contain_their_instances() {
        let mut seed = 7u32;
        let mut rnd = || {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (seed >> 8) as f32 / (1 << 24) as f32 * 200.0 - 100.0
        };
        let mut b = InstanceBuffer::<InstanceTransform>::new(BufferUsage::Dynamic);
        for _ in 0..3 * CULL_BLOCK + 17 {
            b.push(InstanceTransform::from_trs(
                Vec3::new(rnd(), rnd(), rnd()),
                Quat::IDENTITY,
                Vec3::ONE,
            ));
        }
        for round in 0..6 {
            let _ = b.cull_bounds();
            for k in 0..50 {
                let i = (rnd().abs() * 100.0) as usize % b.len();
                match (round + k) % 4 {
                    0 => b.set(
                        i,
                        InstanceTransform::from_trs(Vec3::splat(rnd()), Quat::IDENTITY, Vec3::splat(2.0)),
                    ),
                    1 => {
                        b.swap_remove(i);
                    }
                    2 => b.push(InstanceTransform::from_trs(
                        Vec3::splat(rnd()),
                        Quat::IDENTITY,
                        Vec3::ONE,
                    )),
                    _ => b.get_mut(i).model[3][1] = rnd(),
                }
            }
            if round == 3 {
                b.truncate(2 * CULL_BLOCK + 5);
            }
            let data: Vec<_> = b.as_slice().to_vec();
            let CullBounds::Blocks { total, blocks } = b.cull_bounds() else {
                unreachable!()
            };
            assert_eq!(blocks.len(), data.len().div_ceil(CULL_BLOCK));
            for (k, chunk) in data.chunks(CULL_BLOCK).enumerate() {
                let (aabb, s) = scan(chunk);
                // Conservative, and exact except where only removals happened.
                let (got, gs) = blocks[k];
                assert!(
                    got.min.cmple(aabb.min).all() && got.max.cmpge(aabb.max).all(),
                    "block {k}"
                );
                assert!(gs >= s);
            }
            for (aabb, _) in blocks {
                assert!(total.0.min.cmple(aabb.min).all() && total.0.max.cmpge(aabb.max).all());
            }
        }
    }

    #[test]
    fn builtin_bounds_match_the_layout_decoder() {
        const _: () = assert!(matches!(
            InstanceCompact::LAYOUT.cull_source(),
            CullSource::TranslationScale {
                translation: 0,
                format: CullFloat::F32,
                scale: Some((12, ScaleKind::Uniform, CullFloat::F32))
            }
        ));
        let m = Mat4::from_cols_array(&std::array::from_fn(|i| i as f32 * 0.37 - 2.0));
        let t = InstanceTransform::from_mat4(m);
        let tc = InstanceTransformColor::new(m, glam::Vec4::ONE);
        let c = InstanceCompact::new(Vec3::new(1.0, -2.0, 3.0), Quat::IDENTITY, -1.5);
        let p = InstancePacked::new(Vec3::new(4.0, 5.0, 6.0), Quat::IDENTITY, 0.5, glam::Vec4::ONE, 3);
        assert_eq!(
            t.bounds(),
            InstanceTransform::LAYOUT.decode_bounds(bytemuck::bytes_of(&t))
        );
        assert_eq!(
            tc.bounds(),
            InstanceTransformColor::LAYOUT.decode_bounds(bytemuck::bytes_of(&tc))
        );
        assert_eq!(
            c.bounds(),
            InstanceCompact::LAYOUT.decode_bounds(bytemuck::bytes_of(&c))
        );
        assert_eq!(p.bounds(), InstancePacked::LAYOUT.decode_bounds(bytemuck::bytes_of(&p)));
        assert_eq!(c.bounds(), Some((Vec3::new(1.0, -2.0, 3.0), 1.5)));

        /// A user type relying on the default `bounds` (vector scale at a non-zero offset).
        #[repr(C)]
        #[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
        struct Custom {
            color: [f32; 4],
            scale: [f32; 3],
            pos: [f32; 3],
        }
        impl InstanceData for Custom {
            const LAYOUT: &'static InstanceLayout = &InstanceLayout {
                name: "Custom",
                stride: 40,
                attributes: &[
                    InstanceAttribute::new(InstanceSemantic::Color, VertexFormat::Float32x4, 0),
                    InstanceAttribute::new(InstanceSemantic::Scale, VertexFormat::Float32x3, 16),
                    InstanceAttribute::new(InstanceSemantic::Translation, VertexFormat::Float32x3, 28),
                ],
            };
        }
        let u = Custom {
            color: [0.0; 4],
            scale: [1.0, -4.0, 2.0],
            pos: [7.0, 8.0, 9.0],
        };
        assert_eq!(u.bounds(), Some((Vec3::new(7.0, 8.0, 9.0), 4.0)));
    }

    #[test]
    fn user_bounds_override_and_lifting() {
        let mut b = InstanceBuffer::from_vec(
            (0..100)
                .map(|i| InstanceCompact::new(Vec3::new(i as f32 * 0.01, 0.0, 0.0), Quat::IDENTITY, 1.0))
                .collect(),
            BufferUsage::Dynamic,
        );
        let _ = b.cull_bounds();
        b.clear_dirty();
        let user = Aabb::new(Vec3::splat(-1e5), Vec3::splat(1e5));
        b.set_bounds(Some(user));
        for round in 0..10 {
            for i in round * 10..round * 10 + 10 {
                b.set(
                    i,
                    InstanceCompact::new(Vec3::new(1000.0, 0.0, 0.0), Quat::IDENTITY, 2.0),
                );
            }
            assert_eq!(totals(&mut b), (user, 1.0));
            b.clear_dirty();
        }
        b.set_bounds(None);
        let (aabb, s) = totals(&mut b);
        assert_eq!(
            (aabb.min, aabb.max, s),
            (Vec3::new(1000.0, 0.0, 0.0), Vec3::new(1000.0, 0.0, 0.0), 2.0)
        );
    }

    #[test]
    fn registry_is_typed() {
        let mut r = InstanceBuffers::default();
        let h = r.insert(InstanceBuffer::<InstanceTransform>::new(BufferUsage::Static));
        assert!(r.get::<InstanceTransform>(h).is_some());
        assert!(r.get::<InstanceCompact>(h).is_none());
        assert!(r.remove(h));
        assert!(r.get::<InstanceTransform>(h).is_none());
        assert_eq!(r.removed, vec![h]);
    }
}
