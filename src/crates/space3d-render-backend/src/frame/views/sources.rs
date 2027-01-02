//! Record per-view GPU culling jobs, indirect runs and CPU fallback draws.

use super::visibility::{EarlyVisibility, cull_job_encoding, cull_mask, early_visibility};
use crate::culling::{Aabb, Frustum};
use crate::frame::FrameState;
use crate::frame::draws::{DrawCmd, DrawKind, VertexSource};
use crate::frame::extract::{Source, SourceBuffer, source_casts, visible_indices};
use crate::gpu::align_up;
use crate::instance::{CULL_BLOCK, CullBounds, CullSource, InstanceBuffers};
use crate::pipeline::{GpuCullJob, GpuFrustum};
use crate::stats::DrawPath;
use crate::{InstanceBufferHandle, InstanceTransform};
use glam::Mat4;

const MATRIX_BYTES: u32 = std::mem::size_of::<InstanceTransform>() as u32;
const MAX_TINY_BATCH: u32 = 4;

/// Multi-draw supports nonzero first_instance. Bind the entire output stream
/// when every record in the run has a whole-instance address from byte zero.
/// A 256-byte run boundary need not be a multiple of a custom layout's stride.
/// In that case (or if the absolute index could exceed u32) keep the run base.
fn instance_binding(start: u64, stride: u32, storage_limit: u64) -> u64 {
    let stride = u64::from(stride);
    if storage_limit <= stride * u64::from(u32::MAX) && start.is_multiple_of(stride) {
        0
    } else {
        start
    }
}

#[test]
fn binding_preserves_addresses_across_strides_and_runs() {
    for stride in [32, 64, 80, 96, 128, 256, 320] {
        for start in (0..8192).step_by(256) {
            let base = instance_binding(start, stride, 1 << 20);
            let stride = u64::from(stride);
            assert_eq!(base, if start.is_multiple_of(stride) { 0 } else { start });
            for n in [0, 1, 17, 128] {
                let region = start + n * stride;
                let first = u32::try_from((region - base) / stride).unwrap();
                assert_eq!(base + u64::from(first) * stride, region);
            }
        }
    }
    assert_eq!(instance_binding(256, 64, 1 << 40), 256);
}

/// Keep meshes of the same material together. Switching from cull output
/// to the ECS buffer for one draw and straight back costs more than it saves.
/// After an indirect draw, look for a second candidate before switching.
fn prefer_direct(sources: &[Source], after_indirect: bool) -> bool {
    let [current, next, rest @ ..] = sources else {
        return true;
    };
    current.material != next.material
        && (!after_indirect
            || ((1..=MAX_TINY_BATCH).contains(&next.count)
                && matches!(next.cull, CullSource::Matrix { offset: 0 })
                && next.stride == MATRIX_BYTES
                && !next.blend
                && rest.first().is_none_or(|other| other.material != next.material)))
}

/// Return the visibility and first matrix in the shared vertex buffer.
/// Stream offsets are bytes and can follow an unrelated packed layout.
/// Never round a misaligned offset to a neighbouring transform.
fn matrix_batch(
    f: &FrameState,
    s: &Source,
    buffers: &InstanceBuffers,
    frustum: &Frustum,
    direct: bool,
) -> (EarlyVisibility, u32) {
    let range = s.first as usize..(s.first + s.count) as usize;
    let sphere = s.mesh.sphere;
    match s.buffer {
        SourceBuffer::Ecs => {
            let order = if f.scene.ecs_overflow {
                &f.scene.ecs_cut
            } else {
                &f.scene.ecs_order
            };
            let matrices = order[range]
                .iter()
                .map(|&i| Mat4::from_cols_array(&f.scene.ecs_matrices[i as usize]));
            (early_visibility(matrices, direct, sphere, frustum), s.first)
        }
        SourceBuffer::Explicit(slot) => {
            let fallback = (EarlyVisibility::Uncertain, 0);
            let Some(stream) = &f.scene.explicit[slot as usize] else {
                return fallback;
            };
            let Some(offset) = stream.stream_offset.filter(|o| o.is_multiple_of(MATRIX_BYTES)) else {
                return fallback;
            };
            let handle = crate::handles::RawHandle {
                index: slot,
                generation: stream.generation,
            };
            let Some(buffer) = buffers.get::<InstanceTransform>(InstanceBufferHandle::from_raw(handle)) else {
                return fallback;
            };
            let matrices = buffer.as_slice()[range]
                .iter()
                .map(|t| Mat4::from_cols_array_2d(&t.model));
            (
                early_visibility(matrices, direct, sphere, frustum),
                offset / MATRIX_BYTES + s.first,
            )
        }
    }
}

/// Instance counts of one view's sources (see [`FrameState::record_sources`]).
#[derive(Clone, Copy, Debug, Default)]
pub(in crate::frame) struct SourceCounts {
    /// Instances submitted for culling.
    pub instances: u64,
    /// Instances drawn: CPU-culled visible ones, and every GPU-culled one (an upper bound until
    /// the readback).
    pub drawn: u64,
    /// Instances rejected by CPU culling.
    pub culled: u64,
    pub triangles: u64,
    /// Of `instances` and `triangles`, the GPU-culled part.
    pub gpu_submitted: u64,
    pub gpu_triangles: u64,
}

impl FrameState {
    /// Record one view's draws of the frame's sources into `draws`, culled against `frustum`:
    /// on GPU paths a culling job (and indirect draw) per source, whose frustum slot this view
    /// takes, so the view shares the dispatches of every other view reading the same source
    /// buffers; on `CpuDirect` (and for sources the GPU culler cannot take) CPU culling and
    /// direct draws. `depth`: a depth view — only opaque sources whose material casts
    /// ([`source_casts`]) are recorded. Returns the index of the view's first
    /// blended draw (`draws.len()` without any). `camera_view`: the camera's view matrix, for
    /// batches sorted back to front per instance (`TransparentSort::PerInstance`; `None` in
    /// depth views, which draw no blended sources).
    #[allow(clippy::too_many_arguments)]
    pub(in crate::frame) fn record_sources(
        &mut self,
        frustum: &Frustum,
        culling: bool,
        depth: bool,
        camera_view: Option<glam::Mat4>,
        buffers: &mut InstanceBuffers,
        out_cursor: &mut u64,
        visible_overflow: &mut bool,
        counts: &mut SourceCounts,
        cpu_reallocs: &mut u32,
    ) -> usize {
        let f = self;
        let path = f.path;
        let gpu = path.gpu_culling();
        let multi = matches!(path, DrawPath::GpuMultiDraw | DrawPath::GpuMultiDrawCount);
        let mut opaque_end = None;
        let jobs_start = f.jobs.len();
        // Mixed streams still need GPU culling. Bound the extra CPU work when
        // a view repeatedly straddles the frustum. Start fresh for each view.
        const MAX_STREAM_MISSES: u8 = 8;
        let mut stream_misses = 0;
        // Current multi-draw run: (layout, class, bound material, binding base, draw cmd index, first args).
        let mut run: Option<(u16, u8, u32, u64, usize, u32)> = None;

        for si in 0..f.scene.sources.len() {
            let s = f.scene.sources[si];
            if s.count == 0 {
                continue;
            }
            if depth && (s.blend || !source_casts(&f.scene.materials, s.material)) {
                continue;
            }
            counts.instances += s.count as u64;
            // Sources are sorted opaque first: the view's blended draws start here.
            if s.blend && opaque_end.is_none() {
                opaque_end = Some(f.draws.len());
            }
            let tris = s.triangles as u64;
            let alloc = s.mesh.alloc;
            let base_cmd = DrawCmd {
                layout: s.layout,
                class: s.class,
                material: s.material,
                shader: None,
                first_index: alloc.first_index,
                index_count: alloc.index_count,
                base_vertex: alloc.base_vertex as i32,
                vb: VertexSource::Ecs,
                vb_offset: 0,
                kind: DrawKind::Direct { first: 0, instances: 0 },
            };

            // GPU culling writes the visible instances into this view's region of
            // `cull_out`, which is bound as one storage binding: a region that would end
            // past it falls back to CPU culling for this view.
            // A vertex-only shadow pipeline binds no material. Keep each mesh's
            // culling job and indirect args, but share the draw across adjacent
            // materials. Color and alpha-tested shadows still need their own bindings.
            let bound_material = if depth && f.caster_pass(s.class) == crate::pipeline::PassKind::Depth {
                0
            } else {
                s.material
            };
            let run_key = (s.layout, s.class, bound_material);
            let same_run = multi && matches!(run, Some((l, c, m, ..)) if (l, c, m) == run_key);
            let region_start = if multi && !same_run {
                align_up(*out_cursor, 256)
            } else {
                *out_cursor
            };
            let fits = region_start + s.count as u64 * s.stride as u64 <= f.scene.max_storage_binding;
            // Instances sorted back to front per view (`TransparentSort::PerInstance`) are
            // culled and ordered on the CPU on every path.
            let sort = camera_view.filter(|_| f.scene.materials.sorts(&s));
            if gpu && s.cull != CullSource::None && fits && sort.is_none() {
                // A source can be behind the player and still cast a shadow or be
                // visible through a second camera. Never mark it hidden in the scene.
                let stream = matches!(s.buffer, SourceBuffer::Explicit(_));
                if culling
                    && s.count <= MAX_TINY_BATCH
                    && (!stream
                        || (stream_misses < MAX_STREAM_MISSES && s.stride == MATRIX_BYTES && !depth && !s.blend))
                {
                    let direct = multi
                        && !depth
                        && !same_run
                        && !s.blend
                        && prefer_direct(&f.scene.sources[si..], run.is_some());
                    let (visibility, first) = matrix_batch(f, &s, buffers, frustum, direct);
                    if stream {
                        stream_misses = if visibility == EarlyVisibility::Uncertain {
                            stream_misses + 1
                        } else {
                            0
                        };
                    }
                    match visibility {
                        EarlyVisibility::Outside => {
                            counts.culled += u64::from(s.count);
                            continue;
                        }
                        // All instances are visible in their original order. Keep the
                        // shared binding and select the range with first_instance.
                        EarlyVisibility::Inside if f.scene.materials.shader(s.material).is_none() => {
                            run = None;
                            f.draws.push(DrawCmd {
                                kind: DrawKind::Direct {
                                    instances: s.count,
                                    first,
                                },
                                ..base_cmd
                            });
                            counts.drawn += u64::from(s.count);
                            counts.triangles += u64::from(s.count) * tris;
                            continue;
                        }
                        _ => {}
                    }
                }
                // GPU culling: reserve an output region, emit a job and an indirect draw.
                if multi && !same_run {
                    *out_cursor = region_start;
                    let binding = instance_binding(region_start, s.stride, f.scene.max_storage_binding);
                    let cmd_index = f.draws.len();
                    let kind = if path == DrawPath::GpuMultiDrawCount {
                        DrawKind::MultiCount {
                            args_first: f.args_count,
                            count: 0,
                            run: f.run_count,
                        }
                    } else {
                        DrawKind::Multi {
                            args_first: f.args_count,
                            count: 0,
                        }
                    };
                    f.draws.push(DrawCmd {
                        vb: VertexSource::CullOut,
                        vb_offset: binding,
                        kind,
                        ..base_cmd
                    });
                    run = Some((s.layout, s.class, bound_material, binding, cmd_index, f.args_count));
                    f.run_count += 1;
                }
                let region = *out_cursor;
                *out_cursor += s.count as u64 * s.stride as u64;
                let draw = f.args_count;
                f.args_count += 1;
                let first_instance = match run {
                    Some((.., base, _, _)) if multi => ((region - base) / s.stride as u64) as u32,
                    _ => 0,
                };
                let template = wgpu::util::DrawIndexedIndirectArgs {
                    index_count: alloc.index_count,
                    instance_count: 0,
                    first_index: alloc.first_index,
                    base_vertex: alloc.base_vertex as i32,
                    first_instance,
                };
                f.templates.push(template.as_bytes(), cpu_reallocs);
                if let Some((.., cmd, _)) = run
                    && multi
                {
                    match &mut f.draws[cmd].kind {
                        DrawKind::Multi { count, .. } | DrawKind::MultiCount { count, .. } => *count += 1,
                        _ => {}
                    }
                }
                if !multi {
                    f.draws.push(DrawCmd {
                        vb: VertexSource::CullOut,
                        vb_offset: region,
                        kind: DrawKind::Indirect { args: draw },
                        ..base_cmd
                    });
                }
                let (kind, t_off, s_off, s_kind) = cull_job_encoding(s.cull);
                let sp = s.mesh.sphere;
                // Only the GPU address changes. Keep the original source in
                // the sorted draw list, even when several meshes share a stream.
                let (buffer, base_word) = match s.buffer {
                    SourceBuffer::Explicit(slot) => {
                        match f.scene.explicit[slot as usize].as_ref().and_then(|g| g.stream_offset) {
                            Some(offset) => (SourceBuffer::Ecs, offset / 4),
                            None => (s.buffer, 0),
                        }
                    }
                    SourceBuffer::Ecs => (s.buffer, 0),
                };
                f.jobs.push((
                    buffer,
                    GpuCullJob {
                        sphere: [sp.center.x, sp.center.y, sp.center.z, sp.radius],
                        src_word: base_word + s.first * (s.stride / 4),
                        count: s.count,
                        stride_words: s.stride / 4,
                        kind,
                        t_off,
                        s_off,
                        s_kind,
                        dst_word: (region / 4) as u32,
                        draw,
                        wg_start: 0,
                        // All jobs of this view share the next frustum slot.
                        view: f.cull_planes.len() as u32,
                        pad: 0,
                    },
                ));
                // Upper bound until the readback of the visible count (see `render_frame`).
                counts.drawn += s.count as u64;
                counts.triangles += s.count as u64 * tris;
                counts.gpu_submitted += s.count as u64;
                counts.gpu_triangles += s.count as u64 * tris;
                continue;
            }

            // CPU path (or buffers the GPU culler cannot decode).
            run = None;
            let mut visible = 0u32;
            match s.buffer {
                SourceBuffer::Ecs => {
                    let range = s.first as usize..(s.first + s.count) as usize;
                    let order = if f.scene.ecs_overflow {
                        &f.scene.ecs_cut[range]
                    } else {
                        &f.scene.ecs_order[range]
                    };
                    visible = if culling {
                        cull_mask(&f.scene.ecs_matrices, order, s.mesh.sphere, frustum, &mut f.cull_mask) as u32
                    } else {
                        s.count
                    };
                    // `cpu_visible` holds every view's partially visible batches and
                    // cannot exceed `max_buffer_size`: a batch that no longer fits is
                    // drawn whole from `ecs` (unculled, so the image is the same).
                    if visible < s.count
                        && visible > 0
                        && f.cpu_visible.len() as u64 + visible as u64 * 64 > f.scene.max_buffer_size
                    {
                        *visible_overflow = true;
                        visible = s.count;
                    }
                    let sorted_fits = f.cpu_visible.len() as u64 + visible as u64 * 64 <= f.scene.max_buffer_size;
                    if let Some(camera_view) = sort.filter(|_| visible > 0 && sorted_fits) {
                        // Back to front: the visible instances in view-depth order, copied
                        // (diffed) into `cpu_visible`.
                        let mask = culling.then_some(&f.cull_mask[..]);
                        let sorted = f.scene.materials.sort_back_to_front(
                            order,
                            mask,
                            &f.scene.ecs_matrices,
                            camera_view,
                            cpu_reallocs,
                        );
                        let at = f.cpu_visible.len();
                        // Use the same parallel dirty gather as opaque ECS batches.
                        f.cpu_visible
                            .write_gather(at, sorted, &f.scene.ecs_matrices, cpu_reallocs);
                        f.draws.push(DrawCmd {
                            vb: VertexSource::CpuVisible,
                            vb_offset: at as u64,
                            kind: DrawKind::Direct {
                                first: 0,
                                instances: visible,
                            },
                            ..base_cmd
                        });
                    } else if visible == s.count {
                        f.draws.push(DrawCmd {
                            vb: VertexSource::Ecs,
                            vb_offset: s.first as u64 * 64,
                            kind: DrawKind::Direct {
                                first: 0,
                                instances: visible,
                            },
                            ..base_cmd
                        });
                    } else if visible > 0 {
                        // Partially visible: copy the visible matrices (diffed) into
                        // `cpu_visible`, in batch order.
                        let at = f.cpu_visible.len();
                        let (mask, matrices) = (&f.cull_mask, &f.scene.ecs_matrices);
                        f.cpu_visible.write_all(
                            at,
                            visible as usize,
                            visible_indices(mask).map(|k| &matrices[order[k] as usize]),
                            cpu_reallocs,
                        );
                        f.draws.push(DrawCmd {
                            vb: VertexSource::CpuVisible,
                            vb_offset: at as u64,
                            kind: DrawKind::Direct {
                                first: 0,
                                instances: visible,
                            },
                            ..base_cmd
                        });
                    }
                }
                SourceBuffer::Explicit(slot) => {
                    // A stream may still need a direct draw (e.g. this view's
                    // output region overflowed). Bind the same bytes as its GPU jobs.
                    let (vb, offset) = match f.scene.explicit[slot as usize].as_ref().and_then(|g| g.stream_offset) {
                        Some(offset) => (VertexSource::Ecs, u64::from(offset)),
                        None => (VertexSource::Explicit(slot), 0),
                    };
                    // Visible runs of culling blocks become one draw each, offset into
                    // the instance buffer (no `first_instance` needed) and cut to the
                    // instances that the source draws.
                    let (first, last) = (s.first as usize, (s.first + s.count) as usize);
                    let mut draw = |f: &mut FrameState, start: usize, end: usize| {
                        let (start, end) = (start.max(first), end.min(last));
                        f.draws.push(DrawCmd {
                            vb,
                            vb_offset: offset + (start * s.stride as usize) as u64,
                            kind: DrawKind::Direct {
                                first: 0,
                                instances: (end - start) as u32,
                            },
                            ..base_cmd
                        });
                        visible += (end - start) as u32;
                    };
                    // Bounds are brought up to date here, lazily: only CPU culling reads
                    // them, and only blocks edited since the last refresh are recomputed.
                    let bounds = if culling {
                        let generation = f.scene.explicit[slot as usize].as_ref().map_or(0, |g| g.generation);
                        crate::instance::erased_mut(
                            buffers,
                            crate::handles::RawHandle {
                                index: slot,
                                generation,
                            },
                        )
                        .map(|ib| ib.cull_bounds())
                    } else {
                        None
                    };
                    let r = s.mesh.sphere.center.length() + s.mesh.sphere.radius;
                    // Empty boxes: no decodable positions, never culled.
                    let seen =
                        |aabb: &Aabb, scale: f32| aabb.is_empty() || frustum.intersects_aabb(&aabb.inflated(r * scale));
                    match bounds {
                        Some(CullBounds::User(aabb)) => {
                            if seen(&aabb, 1.0) {
                                draw(f, first, last);
                            }
                        }
                        Some(CullBounds::Blocks { total, blocks }) => {
                            if seen(&total.0, total.1) {
                                let mut start = None;
                                let touched = first / CULL_BLOCK..last.div_ceil(CULL_BLOCK);
                                for (b, (aabb, scale)) in touched.clone().zip(&blocks[touched]) {
                                    if seen(aabb, *scale) {
                                        start.get_or_insert(b);
                                    } else if let Some(a) = start.take() {
                                        draw(f, a * CULL_BLOCK, b * CULL_BLOCK);
                                    }
                                }
                                if let Some(a) = start {
                                    draw(f, a * CULL_BLOCK, last);
                                }
                            }
                        }
                        None => draw(f, first, last),
                    }
                }
            }
            counts.culled += (s.count - visible) as u64;
            counts.drawn += visible as u64;
            counts.triangles += visible as u64 * tris;
        }

        // This view's frustum, read by its culling jobs. The jobs of all views are grouped
        // into dispatches once every view is recorded (`prepare_dispatches`).
        if f.jobs.len() > jobs_start {
            // Without culling: planes everything is inside of, and no size test.
            let mut planes: GpuFrustum = [[0.0, 0.0, 0.0, 1.0]; 7];
            planes[6] = [0.0; 4];
            if culling {
                for (to, plane) in planes.iter_mut().zip(frustum.planes) {
                    *to = plane.to_array();
                }
                planes[6] = frustum.small.to_array();
            }
            f.cull_planes.push(planes);
        }
        opaque_end.unwrap_or(f.draws.len())
    }
}
