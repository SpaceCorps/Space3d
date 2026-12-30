//! Per-view culling, visibility and CPU or GPU sorting.

use super::{
    Aabb, DIRECT, GpuParticleView, GpuSort, MAX_SORT, PackItem, ParticleSettings, ParticlesNode, PrepareContext,
    SortJob, SortedDraw, ViewList, layers::LayerInfo, order_key, soft_clips, sort_size,
};

use space3d_core::glam::Mat4;
use space3d_render::Frustum;

/// Append the visible draws of one view, returning the end of its color range.
/// Transform each visible emitter once. Keep the keys only until the next view.
fn order_draws(
    items: &[PackItem],
    layers: &[LayerInfo],
    frustum: &Frustum,
    view: Mat4,
    keys: &mut Vec<(u64, u32)>,
    out: &mut Vec<u32>,
) -> usize {
    keys.clear();
    let mut end = out.len();
    for (i, it) in items.iter().enumerate() {
        // Unbounded items (GPU world attractors) are always visible.
        if it.min.is_finite()
            && it.max.is_finite()
            && !frustum.intersects_aabb(&Aabb {
                min: it.min,
                max: it.max,
            })
        {
            continue;
        }
        let layer = &layers[it.layer as usize];
        let key = if layer.distortion {
            // All distortion follows color. Only the tie breakers apply.
            u64::MAX
        } else {
            end += 1;
            // Signed order, alpha before additive, then back to front.
            // order_key matches total_cmp, including signed zeros and NaNs.
            let order = (layer.order as u16) ^ 0x8000;
            let depth = if layer.pack.batched {
                0.0
            } else {
                view.transform_point3(it.center).z
            };
            (u64::from(order) << 33) | (u64::from(layer.additive) << 32) | u64::from(order_key(depth))
        };
        keys.push((key, i as u32));
    }
    keys.sort_unstable_by(|&(ka, a), &(kb, b)| {
        ka.cmp(&kb).then_with(|| {
            let (left, right) = (&items[a as usize], &items[b as usize]);
            // Simulated particles precede their render-time bridge on ties.
            (left.layer, left.serial, a).cmp(&(right.layer, right.serial, b))
        })
    });
    out.extend(keys.iter().map(|&(_, i)| i));
    end
}

impl ParticlesNode {
    /// Cull and sort the draw items of every camera view; per-view flags.
    pub(super) fn plan_views(&mut self, ctx: &PrepareContext<'_>, settings: &ParticleSettings) {
        self.view_items.clear();
        self.views.clear();
        self.view_uniforms.clear();
        self.sorted_draws.clear();
        self.sort_jobs.clear();
        self.sort_rows.clear();
        let (mut cpu_sorted, mut gpu_sorted) = (0u32, 0u32);
        for (vi, v) in ctx.views.iter().enumerate() {
            let start = self.view_items.len();
            let mut end = start;
            let sorted_start = self.sorted_draws.len() as u32;
            if settings.enabled {
                end = order_draws(
                    &self.items,
                    &self.layers.info,
                    &v.frustum,
                    v.view,
                    &mut self.view_keys,
                    &mut self.view_items,
                );
                // `ByDistance` layers: their particles back to front in this view, sorted on the
                // CPU (direct draws) or by the GPU sort (indirect draws).
                let row = v.view.row(2).to_array();
                let mut rows_pushed = false;
                for &i in &self.view_items[start..end] {
                    let it = &self.items[i as usize];
                    if !self.layers.info[it.layer as usize].sorted {
                        continue;
                    }
                    if it.args == DIRECT {
                        self.sorted_draws.push(SortedDraw {
                            item: i,
                            first: cpu_sorted,
                            gpu: false,
                        });
                        cpu_sorted += it.count;
                        if !rows_pushed {
                            self.sort_rows.push(row);
                            rows_pushed = true;
                        }
                    } else if let Some(sim) = self.gpu_sim.as_ref() {
                        if sort_size(it.count) > MAX_SORT {
                            if !self.warned_sort {
                                self.warned_sort = true;
                                tracing::warn!(
                                    particles = it.count,
                                    "a SortMode::ByDistance layer holds more than 65 536 particles: drawn unsorted"
                                );
                            }
                            continue;
                        }
                        self.sort_jobs.push(SortJob {
                            src: it.first,
                            capacity: it.count,
                            count_word: (sim.args_offset(it.args) / 4) as u32 + 1,
                            row,
                        });
                        self.sorted_draws.push(SortedDraw {
                            item: i,
                            first: gpu_sorted,
                            gpu: true,
                        });
                        gpu_sorted += it.count;
                    }
                }
            }
            self.views.push(ViewList {
                camera: v.camera,
                start: start as u32,
                end: end as u32,
                dist_end: self.view_items.len() as u32,
                sorted: (sorted_start, self.sorted_draws.len() as u32),
                uniform: vi as u32,
            });
            let soft_clip = settings.direct_soft_clip && soft_clips(v);
            self.view_uniforms.push(GpuParticleView {
                flags: [soft_clip as u32, settings.soft_particles as u32, 0, 0],
                params: [settings.max_screen_size.max(0.0), 0.0, 0.0, 0.0],
            });
        }
        self.sort_on_cpu(ctx.views);
    }

    /// Record the GPU sort of this frame's `ByDistance` draw groups (GPU backend); returns the
    /// buffers created and the bytes uploaded.
    pub(super) fn sort_on_gpu(&mut self, ctx: &mut PrepareContext<'_>) -> (u32, u64) {
        let Some(sim) = self.gpu_sim.as_ref() else {
            return (0, 0);
        };
        if self.sort_jobs.is_empty() && self.gpu_sort.is_none() {
            return (0, 0);
        }
        let Some((work, instances)) = sim.draw_buffers() else {
            return (0, 0);
        };
        let compacted = sim.stats.compacted;
        let (work, instances) = (work.clone(), instances.clone());
        let sort = self.gpu_sort.get_or_insert_with(|| GpuSort::new(ctx.device));
        sort.prepare(ctx, (&work, &instances), &self.sort_jobs, compacted)
    }

    /// Sort the direct draws of `ByDistance` layers per view (`sorted_draws` without `gpu`)
    /// into `sorted_instances`: farthest first by view depth, ties by instance order (the GPU
    /// sort's keys). Skipped while the instance stream and the sorting views are unchanged.
    fn sort_on_cpu(&mut self, views: &[space3d_render::ViewInfo]) {
        if self.sort_rows.is_empty() {
            self.sorted_instances.clear();
            return;
        }
        let same_draws = self.sort_source.2.len() == self.sorted_draws.len()
            && self.sort_source.2.iter().zip(&self.sorted_draws).all(|(a, b)| a == b);
        if self.sort_source.0 == self.pack_gen && self.sort_source.1 == self.sort_rows && same_draws {
            return;
        }
        self.sort_source.0 = self.pack_gen;
        self.sort_source.1.clear();
        self.sort_source.1.extend_from_slice(&self.sort_rows);
        self.sort_source.2.clear();
        self.sort_source.2.extend_from_slice(&self.sorted_draws);
        self.sorted_instances.clear();
        for list in &self.views {
            let Some(v) = views.get(list.uniform as usize) else {
                continue;
            };
            let row = v.view.row(2);
            for d in &self.sorted_draws[list.sorted.0 as usize..list.sorted.1 as usize] {
                if d.gpu {
                    continue;
                }
                let it = &self.items[d.item as usize];
                let instances = &self.instances[it.first as usize..(it.first + it.count) as usize];
                self.sort_keys.clear();
                for (j, p) in instances.iter().enumerate() {
                    let z = row.dot(space3d_core::glam::Vec4::new(
                        p.pos_size[0],
                        p.pos_size[1],
                        p.pos_size[2],
                        1.0,
                    ));
                    self.sort_keys.push((order_key(z), j as u32));
                }
                self.sort_keys.sort_unstable();
                debug_assert_eq!(self.sorted_instances.len(), d.first as usize);
                self.sorted_instances
                    .extend(self.sort_keys.iter().map(|&(_, j)| instances[j as usize]));
            }
        }
    }
}

#[cfg(test)]
mod tests;
