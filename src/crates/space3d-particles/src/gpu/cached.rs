//! Between two simulation ticks the ring contents, world-space paths, layer
//! parameters and tint are fixed. Render transforms and layer readiness are not.
//! Keep one plan and rewrite every job pose and every local-space box on reuse.

use super::*;
use std::sync::Arc;

#[derive(Default)]
pub(super) struct TickPlan {
    runtime: Option<Arc<()>>,
    tick: u64,
    dt: u32,
    // Include layers still waiting for a texture. A new binding must appear immediately.
    pub layers: Vec<(u32, Option<PackLayer>)>,
    pub jobs: Vec<(u32, Option<f32>)>,
    items: Vec<PackItem>,
    pub mixed: bool,
}

impl TickPlan {
    pub fn owns(&self, rt: &Runtime) -> bool {
        matches!((&self.runtime, &rt.draw_identity), (Some(prev), Some(current)) if Arc::ptr_eq(prev, current))
    }

    pub fn capacity(&self) -> usize {
        self.layers.capacity() + self.jobs.capacity() + self.items.capacity()
    }
}

impl GpuSim {
    pub(super) fn plan_frame(
        &mut self,
        rt: &mut Runtime,
        layer_of: &dyn Fn(&Entry) -> Option<PackLayer>,
        input: &GpuInput<'_>,
        items: &mut Vec<PackItem>,
    ) {
        let cache = &mut self.tick_plan;
        let same = cache.owns(rt);
        if !same {
            cache.runtime = Some(rt.draw_identity.get_or_insert_with(|| Arc::new(())).clone());
        }
        debug_assert!(items.is_empty());
        let jobs_at = self.entry_cap * ENTRY_WORDS;
        if same
            && cache.tick == rt.tick
            && cache.dt == input.dt.to_bits()
            && !cache.mixed
            && input.carry.is_none()
            && input.poses.len() == rt.instances.len()
            && cache
                .layers
                .iter()
                .all(|&(i, layer)| layer_of(&rt.entries[i as usize]) == layer)
        {
            // The first job of a local group replaces its box and center.
            // A world group still uses this tick's swept path and center.
            items.extend_from_slice(&cache.items);
            debug_assert_eq!(cache.jobs.len(), self.jobs_len);
            let jobs = &mut self.words[jobs_at..jobs_at + self.jobs_len * 4];
            let mut last_local = None;
            for (job, &(instance, radius)) in jobs.as_chunks_mut::<4>().0.iter_mut().zip(&cache.jobs) {
                let (p, q) = input.poses[instance as usize];
                job[2][..3].copy_from_slice(&p.to_array().map(f32::to_bits));
                job[3] = q.to_array().map(f32::to_bits);
                if let Some(radius) = radius {
                    let item = &mut items[job[0][3] as usize];
                    let r = Vec3::splat(radius);
                    if last_local != Some(item.args) {
                        last_local = Some(item.args);
                        item.center = p;
                        item.min = p - r;
                        item.max = p + r;
                    } else {
                        item.min = item.min.min(p - r);
                        item.max = item.max.max(p + r);
                    }
                }
            }
            return;
        }

        cache.tick = rt.tick;
        cache.dt = input.dt.to_bits();
        self.plan(rt, layer_of, input, items);
        self.tick_plan.items.clone_from(items);
    }
}
