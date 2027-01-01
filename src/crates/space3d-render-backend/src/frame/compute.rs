//! GPU culling dispatch windows, bind groups, indirect draw compaction and visibility counts.

use super::draws::DrawKind;
use super::extract::SourceBuffer;
use super::{ARGS_SIZE, FrameState, WORKGROUP, binding, uniform_binding};
use crate::gpu::align_up;
use crate::pipeline::{CULL_VIEWS, GpuCompactParams, GpuCullJob, GpuCullParams, GpuFrustum, Pipelines};
use crate::renderer::Renderer;
use crate::stats::DrawPath;

/// One mark and one scatter dispatch: the culling jobs of one source buffer, for the views of
/// one window of [`CULL_VIEWS`] frustums.
pub(super) struct Dispatch {
    pub(super) buffer: SourceBuffer,
    pub(super) params: GpuCullParams,
    pub(super) params_offset: u32,
    /// Window of frustums the dispatch's jobs read (bound at a fixed offset of
    /// `cull_params`: one bind group per source buffer and window).
    pub(super) window: u32,
    pub(super) wg: (u32, u32),
}

/// Bytes of one window of frustums (the `frusta` binding of cull.wgsl).
pub(super) const FRUSTA_WINDOW: usize = CULL_VIEWS * std::mem::size_of::<GpuFrustum>();

/// Workgroup grid for `n` workgroups within the 65535-per-dimension limit.
pub(super) fn dispatch_dims(n: u32) -> (u32, u32) {
    const MAX_DIM: u32 = 65535;
    if n <= MAX_DIM {
        (n, 1)
    } else {
        (MAX_DIM, n.div_ceil(MAX_DIM))
    }
}

type CullJob = (SourceBuffer, GpuCullJob);

/// Jobs arrive in view order, with increasing draw indices. Within each frustum window,
/// bring the shared buffer's jobs to the front in draw order. Only the remaining jobs
/// need sorting by buffer and draw after the swaps.
fn dispatch_groups(jobs: &mut [CullJob]) -> impl Iterator<Item = &mut [CullJob]> {
    jobs.chunk_by_mut(|a, b| a.1.view as usize / CULL_VIEWS == b.1.view as usize / CULL_VIEWS)
        .flat_map(|window| {
            if let Some(mut out) = window.iter().position(|(b, _)| *b != SourceBuffer::Ecs) {
                for i in out + 1..window.len() {
                    if window[i].0 == SourceBuffer::Ecs {
                        window.swap(out, i);
                        out += 1;
                    }
                }
                window[out..].sort_unstable_by_key(|(b, job)| (*b, job.draw));
            }
            window.chunk_by_mut(|a, b| a.0 == b.0)
        })
}

#[test]
fn dispatch_groups_preserve_buffer_window_and_draw_order() {
    use SourceBuffer::{Ecs, Explicit};
    // Include empty views, interleaved buffers, repeated slots and the first view of
    // the next window. Draws of one buffer must keep their order after partitioning.
    let mut jobs = Vec::new();
    for (view, buffers) in [
        (0, vec![Explicit(8), Ecs, Explicit(3), Ecs, Explicit(8)]),
        (CULL_VIEWS - 1, vec![Ecs, Explicit(3), Ecs]),
        (CULL_VIEWS, vec![Explicit(3), Explicit(0), Explicit(3)]),
        (2 * CULL_VIEWS, vec![Ecs, Ecs]),
    ] {
        for buffer in buffers {
            let draw = jobs.len() as u32;
            jobs.push((
                buffer,
                GpuCullJob {
                    view: view as u32,
                    draw,
                    ..Default::default()
                },
            ));
        }
    }
    let mut expected = jobs.clone();
    let key = |(b, job): &CullJob| (job.view as usize / CULL_VIEWS, *b, job.draw);
    expected.sort_unstable_by_key(key);
    let groups: Vec<_> = dispatch_groups(&mut jobs).map(|g| g.len()).collect();
    assert_eq!(groups, [4, 2, 2, 1, 2, 2]);
    assert!(jobs.iter().map(key).eq(expected.iter().map(key)));
    assert!(dispatch_groups(&mut []).next().is_none());
}

impl FrameState {
    /// Group the culling jobs of all views into dispatches (one mark and one scatter per
    /// source buffer and window of frustums), the compaction and the scan, and write their
    /// parameters. Returns the first word of the per-workgroup records in `args`.
    pub(super) fn prepare_dispatches(&mut self, reallocs: &mut u32) -> u32 {
        let f = self;
        let mut cpu_reallocs = 0u32;
        let path = f.path;
        let params_stride = f.params_stride();
        // Culling dispatches: every job reading the same source buffer, over all views (in
        // windows of CULL_VIEWS frustums), is one mark and one scatter dispatch — the dispatch
        // count depends on the number of source buffers, not on buffers × views. Jobs keep
        // their output regions and draws, so their order here does not change the image.
        for jobs in dispatch_groups(&mut f.jobs) {
            let buffer = jobs[0].0;
            let window = jobs[0].1.view as usize / CULL_VIEWS;
            let offset = f.cull_jobs.len();
            let job_start = (offset / std::mem::size_of::<GpuCullJob>()) as u32;
            let mut wg = 0u32;
            let count = jobs.len();
            // Assign workgroups while comparing records with the last frame in one pass.
            let records = jobs.iter_mut().map(|(_, job)| {
                job.wg_start = f.wg_total + wg;
                wg += job.count.div_ceil(WORKGROUP);
                // After grouping, the shader only needs the slot within this window.
                job.view %= CULL_VIEWS as u32;
                &*job
            });
            f.cull_jobs.write_all(offset, count, records, &mut cpu_reallocs);
            f.wg_total += wg;
            let wgs = dispatch_dims(wg);
            f.dispatches.push(Dispatch {
                buffer,
                // `wg_word` is set below, once the record offset is known.
                params: GpuCullParams {
                    job_start,
                    job_count: count as u32,
                    total_workgroups: wg,
                    workgroups_x: wgs.0,
                    wg_word: 0,
                    pad: [0; 3],
                },
                params_offset: 0,
                window: window as u32,
                wg: wgs,
            });
        }
        if path == DrawPath::GpuMultiDrawCount && f.run_count > 0 {
            // Draw compaction of every view's runs: one workgroup per run.
            for d in &f.draws {
                if let DrawKind::MultiCount { args_first, count, run } = d.kind {
                    f.run_meta.write_at(
                        run as usize * 8,
                        bytemuck::cast_slice(&[args_first, count]),
                        &mut cpu_reallocs,
                    );
                }
            }
            let wg = dispatch_dims(f.run_count);
            let p = GpuCompactParams {
                run_start: 0,
                run_count: f.run_count,
                workgroups_x: wg.0,
                pad: 0,
            };
            f.compact_params.write_at(0, bytemuck::bytes_of(&p), &mut cpu_reallocs);
            f.compact = Some(wg);
        }

        // Cull params: the frustums first, in whole windows of CULL_VIEWS (bound at fixed
        // offsets, in the same uniform buffer so culling binds no extra buffer), then one
        // params block per dispatch and the scan's (dynamic offsets; all offsets are
        // multiples of FRUSTA_WINDOW or `params_stride`, hence aligned). The per-workgroup
        // compaction records follow the indirect args.
        let wg_word = align_up(f.args_count as u64 * 5, 4) as u32;
        f.cull_params
            .write_at(0, bytemuck::cast_slice(&f.cull_planes), &mut cpu_reallocs);
        let params_base = f.cull_planes.len().div_ceil(CULL_VIEWS) * FRUSTA_WINDOW;
        f.cull_params.ensure_len(params_base, &mut cpu_reallocs);
        for (i, d) in f.dispatches.iter_mut().enumerate() {
            d.params.wg_word = wg_word;
            d.params_offset = (params_base + i * params_stride) as u32;
            f.cull_params.write_at(
                d.params_offset as usize,
                bytemuck::bytes_of(&d.params),
                &mut cpu_reallocs,
            );
        }
        let job_total = (f.cull_jobs.len() / std::mem::size_of::<GpuCullJob>()) as u32;
        if job_total > 0 {
            // One prefix-sum workgroup per job, over the jobs of every view.
            let wg = dispatch_dims(job_total);
            let p = GpuCullParams {
                job_start: 0,
                job_count: job_total,
                total_workgroups: job_total,
                workgroups_x: wg.0,
                wg_word,
                pad: [0; 3],
            };
            let off = params_base + f.dispatches.len() * params_stride;
            f.cull_params.write_at(off, bytemuck::bytes_of(&p), &mut cpu_reallocs);
            f.scan = Some((off as u32, wg));
        }
        *reallocs += cpu_reallocs;
        wg_word
    }

    /// Culling and compaction bind groups (rebuilt only when a buffer they bind changed).
    pub(super) fn prepare_cull_bind_groups(&mut self, device: &wgpu::Device, pipelines: &Pipelines, frame_index: u64) {
        let f = self;
        let gpu = f.path.gpu_culling();
        if gpu && let Some(cull) = &pipelines.cull {
            if frame_index.is_multiple_of(256) {
                // Bind groups of windows no longer dispatched would keep reallocated buffers
                // alive: drop the outdated ones.
                let (params, jobs, out, args) = (
                    f.cull_params.gpu.generation,
                    f.cull_jobs.gpu.generation,
                    f.cull_out.generation,
                    f.args.generation,
                );
                let (ecs, explicit) = (f.scene.ecs.gpu.generation, &f.scene.explicit);
                f.scene.cull_bgs.retain(|(b, _), (_, g)| {
                    let src = match b {
                        SourceBuffer::Ecs => Some(ecs),
                        SourceBuffer::Explicit(slot) => explicit
                            .get(*slot as usize)
                            .and_then(Option::as_ref)
                            .map(|e| e.buf.generation),
                    };
                    src.is_some_and(|src| *g == [params, jobs, src, out, args])
                });
            }
            for d in 0..f.dispatches.len() {
                let buffer = f.dispatches[d].buffer;
                let src = match buffer {
                    SourceBuffer::Ecs => &f.scene.ecs.gpu,
                    SourceBuffer::Explicit(slot) => &f.scene.explicit[slot as usize].as_ref().expect("synced").buf,
                };
                let gens = [
                    f.cull_params.gpu.generation,
                    f.cull_jobs.gpu.generation,
                    src.generation,
                    f.cull_out.generation,
                    f.args.generation,
                ];
                let window = f.dispatches[d].window;
                if f.scene.cull_bgs.get(&(buffer, window)).is_some_and(|(_, g)| *g == gens) {
                    continue;
                }
                let max = f.scene.max_storage_binding;
                let bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("space3d cull"),
                    layout: &cull.bgl,
                    entries: &[
                        wgpu::BindGroupEntry {
                            binding: 0,
                            resource: uniform_binding(f.cull_params.buffer(), std::mem::size_of::<GpuCullParams>()),
                        },
                        wgpu::BindGroupEntry {
                            binding: 1,
                            resource: binding(f.cull_jobs.buffer(), max),
                        },
                        wgpu::BindGroupEntry {
                            binding: 2,
                            resource: binding(src.get(), max),
                        },
                        wgpu::BindGroupEntry {
                            binding: 3,
                            resource: binding(f.cull_out.get(), max),
                        },
                        wgpu::BindGroupEntry {
                            binding: 4,
                            resource: binding(f.args.get(), max),
                        },
                        wgpu::BindGroupEntry {
                            binding: 5,
                            resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                                buffer: f.cull_params.buffer(),
                                offset: window as u64 * FRUSTA_WINDOW as u64,
                                size: wgpu::BufferSize::new(FRUSTA_WINDOW as u64),
                            }),
                        },
                    ],
                });
                f.scene.cull_bgs.insert((buffer, window), (bg, gens));
            }
            if f.compact.is_some() {
                let gens = [
                    f.compact_params.gpu.generation,
                    f.run_meta.gpu.generation,
                    f.args.generation,
                    f.counts.generation,
                    f.compact_args.generation,
                ];
                if f.compact_bg.as_ref().is_none_or(|(_, g)| *g != gens) {
                    let max = f.scene.max_storage_binding;
                    let bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
                        label: Some("space3d compact"),
                        layout: &cull.compact_bgl,
                        entries: &[
                            wgpu::BindGroupEntry {
                                binding: 0,
                                resource: uniform_binding(
                                    f.compact_params.buffer(),
                                    std::mem::size_of::<GpuCompactParams>(),
                                ),
                            },
                            wgpu::BindGroupEntry {
                                binding: 1,
                                resource: binding(f.run_meta.buffer(), max),
                            },
                            wgpu::BindGroupEntry {
                                binding: 2,
                                resource: binding(f.args.get(), max),
                            },
                            wgpu::BindGroupEntry {
                                binding: 3,
                                resource: binding(f.counts.get(), max),
                            },
                            wgpu::BindGroupEntry {
                                binding: 4,
                                resource: binding(f.compact_args.get(), max),
                            },
                        ],
                    });
                    f.compact_bg = Some((bg, gens));
                }
            }
        }
    }
}

impl Renderer {
    /// Reset indirect args from templates, then run culling (mark → scan → scatter, see
    /// `shaders/cull.wgsl`) and, for `GpuMultiDrawCount`, draw compaction.
    pub(super) fn encode_compute(&mut self, encoder: &mut wgpu::CommandEncoder) {
        let f = &mut self.frame;
        if !f.path.gpu_culling() || f.dispatches.is_empty() {
            return;
        }
        let Some(cull) = &self.pipelines.cull else {
            return;
        };
        let args_bytes = f.args_count as u64 * ARGS_SIZE;
        encoder.copy_buffer_to_buffer(f.templates.buffer(), 0, f.args.get(), 0, args_bytes);
        if f.compact.is_some() {
            encoder.clear_buffer(f.counts.get(), 0, Some(align_up(f.run_count as u64 * 4, 4)));
        }
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("space3d cull"),
            timestamp_writes: self.timer.compute("cull", None),
        });
        // Each dispatch is its own usage scope, so wgpu orders the passes' storage accesses.
        pass.set_pipeline(&cull.mark);
        for d in &f.dispatches {
            let (bg, _) = &f.scene.cull_bgs[&(d.buffer, d.window)];
            pass.set_bind_group(0, bg, &[d.params_offset]);
            pass.dispatch_workgroups(d.wg.0, d.wg.1, 1);
            self.stats.compute_dispatches += 1;
        }
        if let Some((offset, wg)) = f.scan {
            // The scan only touches jobs and args, which every cull bind group shares.
            let d = &f.dispatches[0];
            let (bg, _) = &f.scene.cull_bgs[&(d.buffer, d.window)];
            pass.set_pipeline(&cull.scan);
            pass.set_bind_group(0, bg, &[offset]);
            pass.dispatch_workgroups(wg.0, wg.1, 1);
            self.stats.compute_dispatches += 1;
        }
        pass.set_pipeline(&cull.scatter);
        for d in &f.dispatches {
            let (bg, _) = &f.scene.cull_bgs[&(d.buffer, d.window)];
            pass.set_bind_group(0, bg, &[d.params_offset]);
            pass.dispatch_workgroups(d.wg.0, d.wg.1, 1);
            self.stats.compute_dispatches += 1;
        }
        if let Some((bg, _)) = &f.compact_bg
            && let Some(wg) = f.compact
        {
            pass.set_pipeline(&cull.compact);
            pass.set_bind_group(0, bg, &[0]);
            pass.dispatch_workgroups(wg.0, wg.1, 1);
            self.stats.compute_dispatches += 1;
        }
        drop(pass);
        // Visible counts for `RenderStats`, read back without waiting (see `readback.rs`).
        // (The camera views' args only: depth views' draws are not in `instances_drawn`.)
        self.uploader.reallocations += f.readback.record(
            &self.device,
            encoder,
            f.args.get(),
            f.camera_args,
            f.gpu_submitted,
            self.frame_index,
        );
    }

    /// Replace the upper bounds of GPU-culled batches in the stats with the newest read-back
    /// visible counts (of an earlier frame).
    pub(super) fn apply_gpu_cull_counts(&mut self) {
        let f = &mut self.frame;
        if f.gpu_submitted == 0 {
            f.readback.clear_latest();
            return;
        }
        if let Some(c) = f.readback.latest() {
            let s = &mut self.stats;
            s.instances_drawn = s.instances_drawn - f.gpu_submitted + c.visible;
            s.culled += c.submitted.saturating_sub(c.visible);
            s.triangles = s.triangles - f.gpu_triangles + c.triangles;
            s.gpu_counts_frame = Some(c.frame);
        }
    }
}
