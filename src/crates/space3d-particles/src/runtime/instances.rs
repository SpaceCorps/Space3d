//! Instance, layer and track allocation, retention and release.

use super::{
    EffectHandle, EffectPriority, Entity, Entry, Instance, LayerSim, MAX_LAYERS_PER_EFFECT, OnRemove, ParticleEffect,
    ParticleEmitter, ParticleSettings, Path, Quat, RibbonPoint, Runtime, Track, Vec3, capacity, layer, priority_limit,
    reserve_to, ribbon, ring_speed_for, rng,
};

impl Runtime {
    /// Size the collections whose length is bounded by the effect instances, the layer
    /// instances or the ribbon tracks (free lists, the pool's free ranges, finish events, the
    /// entity map, a tick's log) for the capacity of those, whenever that grows. They would
    /// otherwise grow on their own, at a new peak of their own length long after the load
    /// stopped growing (the Battle at Low, 10–20 s in: the entry free list at 320, the finish
    /// list at 16, the entity map), which the steady state counts as allocations (graphics
    /// spec §4.4). Now they grow only on the tick their primary does.
    pub(super) fn reserve_companions(&mut self) {
        let key = (
            self.instances.capacity(),
            self.entries.capacity(),
            self.tracks.capacity(),
        );
        if key == self.companions {
            return;
        }
        self.companions = key;
        let (instances, entries, tracks) = key;
        reserve_to(&mut self.paths, instances);
        reserve_to(&mut self.free_instances, instances);
        reserve_to(&mut self.finished, instances);
        reserve_to(&mut self.dead_lights, instances);
        reserve_to(&mut self.new_emitters, instances);
        // At most half full: a map whose tombstones use up its growth room then rehashes in
        // place instead of growing.
        if self.by_entity.capacity() < 2 * instances {
            self.by_entity.reserve(2 * instances - self.by_entity.len());
            self.track_by_entity();
        }
        reserve_to(&mut self.free_entries, entries);
        reserve_to(&mut self.entry_versions, entries);
        self.released_entries
            .reserve(entries.saturating_sub(self.released_entries.len()));
        self.pool.reserve(entries + 1);
        self.log.reserve_tick(instances, entries);
        reserve_to(&mut self.free_tracks, tracks);
        self.ribbon_pool.reserve(tracks + 1);
    }

    pub(super) fn capacities(&self) -> [usize; 9] {
        [
            self.instances.capacity() + self.paths.capacity(),
            self.free_instances.capacity(),
            self.entries.capacity() + self.entry_versions.capacity(),
            self.released_entries.capacity() + self.free_entries.capacity(),
            self.pool.capacity(),
            self.log.capacity(),
            self.finished.capacity(),
            self.tracks.capacity() + self.free_tracks.capacity() + self.points.capacity(),
            self.ribbon_pool.capacity() + self.dead_lights.capacity() + self.new_emitters.capacity(),
        ]
    }

    /// Particle budget of the pool: the pool grows to it, and a lower budget than the pool
    /// holds limits new reservations at once (live rings above it drain) and gives the free
    /// tail of the pool back (game#14).
    pub fn set_budget(&mut self, budget: u32) {
        self.pool.grow_to(budget);
        self.pool.shrink_to(budget);
        self.limit = Some(budget);
    }

    /// The pool capacity in force: the budget, within the pool's size.
    pub fn pool_capacity(&self) -> u32 {
        self.limit.map_or(self.pool.total(), |l| l.min(self.pool.total()))
    }

    /// Count a reallocation of `by_entity` (its capacity beyond any seen before).
    fn track_by_entity(&mut self) {
        let cap = self.by_entity.capacity();
        if cap > self.by_entity_cap {
            if self.by_entity_cap > 0 {
                self.reallocations += 1;
            }
            self.by_entity_cap = cap;
        }
    }

    /// Entries freed at ticks the log no longer holds become reusable.
    pub(super) fn release_entries(&mut self, first_unreplayed: u64) {
        while let Some(&(tick, e)) = self.released_entries.front() {
            if tick >= first_unreplayed {
                break;
            }
            self.released_entries.pop_front();
            self.free_entries.push(e);
        }
    }

    fn alloc_entry(&mut self, mut entry: Entry) -> u32 {
        entry.serial = self.next_serial;
        self.next_serial += 1;
        self.entries_version += 1;
        match self.free_entries.pop() {
            Some(i) => {
                self.entries[i as usize] = entry;
                self.entry_versions[i as usize] = self.entries_version;
                i
            }
            None => {
                self.entries.push(entry);
                self.entry_versions.push(self.entries_version);
                self.entries.len() as u32 - 1
            }
        }
    }

    /// Reserve a ring for `cap` slots under the budget and the priority's share of it, shrinking
    /// to 1/2, 1/4 and 1/8 before refusing (design-particles §5 step 1).
    pub(super) fn reserve(&mut self, cap: u32, priority: EffectPriority) -> Option<(u32, u32)> {
        let limit = (self.pool_capacity() as f32 * priority_limit(priority)) as u32;
        for shift in 0..4 {
            let c = (cap >> shift).max(1);
            if self.pool.reserved() + c > limit {
                continue;
            }
            if let Some(base) = self.pool.alloc(c) {
                return Some((base, c));
            }
            if c == 1 {
                break;
            }
        }
        None
    }

    /// Create the instance of `em` on `entity` (and its layer instances).
    #[allow(clippy::too_many_arguments)]
    pub(super) fn create(
        &mut self,
        entity: Entity,
        em: &ParticleEmitter,
        handle: EffectHandle,
        effect: &ParticleEffect,
        pos: Vec3,
        rot: Quat,
        settings: &ParticleSettings,
        ring: f32,
        ring_speed: f32,
    ) -> u32 {
        let seed = em.seed.unwrap_or_else(|| {
            let bits = entity.to_bits().get();
            rng::mix(
                rng::mix(bits as u32, (bits >> 32) as u32),
                rng::mix(self.tick as u32, settings.seed),
            )
        });
        let end_time = effect
            .layers
            .iter()
            .filter(|l| l.enabled)
            .flat_map(|l| {
                l.spawn
                    .bursts
                    .iter()
                    .filter(|b| b.cycles != 0)
                    .map(move |b| l.start + b.time + b.interval.max(0.0) * (b.cycles.saturating_sub(1)) as f32)
            })
            .fold(effect.duration, f32::max);
        let inst = Instance {
            live: true,
            entity,
            attached: true,
            orphaned: false,
            effect: handle,
            restart: em.restart,
            seed,
            time: 0.0,
            looping: effect.looping,
            duration: effect.duration,
            end_time,
            playing: em.playing,
            finished: false,
            finish: em.finish,
            on_remove: em.on_remove,
            entries: [u32::MAX; MAX_LAYERS_PER_EFFECT],
            n_entries: 0,
            tracks: [u32::MAX; MAX_LAYERS_PER_EFFECT],
            n_tracks: 0,
            flash_end: effect
                .light
                .as_ref()
                .map_or(0.0, |f| f.start.max(0.0) + f.duration.max(0.0)),
            light: None,
            prev_pos: pos,
            prev_rot: rot,
            pos,
            rot,
            raw_pos: pos,
            raw_rot: rot,
            frame_vel: Vec3::ZERO,
            frame_spin: Vec3::ZERO,
            measured_vel: Vec3::ZERO,
            measured_spin: Vec3::ZERO,
            velocity: em.velocity,
            inherit: em.velocity,
            distance: 0.0,
            quality: 1.0,
            smoothed: -1.0,
            smoothed_vel: Vec3::ZERO,
            pace: 1.0,
            ring_speed,
            fast_ticks: 0,
            dist_speed: None,
            ring,
            missing: false,
            lod_layers: false,
            tint: em.tint,
            scale: em.scale,
            rate_scale: em.rate_scale,
            hidden: false,
            created_tick: self.tick,
            last_spawn_tick: self.tick,
            seen_tick: self.tick,
        };
        let i = match self.free_instances.pop() {
            Some(i) => {
                self.instances[i as usize] = inst;
                self.paths[i as usize] = Path::default();
                i
            }
            None => {
                self.instances.push(inst);
                self.paths.push(Path::default());
                self.instances.len() as u32 - 1
            }
        };
        self.allocate_layers(i, handle, effect, false);
        self.by_entity.insert(entity, i);
        self.track_by_entity();
        i
    }

    /// Whether looping instance `i`, whose emitter moved `speed` units/s this tick, should
    /// restart with bigger `rate_per_distance` rings: it flew faster than they hold for three
    /// ticks in a row (a single jump, a teleport, does not count) and bigger rings exist.
    pub(super) fn distance_rings_outgrown(&mut self, i: u32, speed: f32) -> bool {
        let inst = &mut self.instances[i as usize];
        let Some(base) = inst.dist_speed else {
            return false;
        };
        if !inst.looping || !inst.attached || inst.finished || inst.orphaned || !speed.is_finite() {
            return false;
        }
        let held = inst.ring_speed.max(base);
        if speed <= held || ring_speed_for(base, speed) <= held {
            inst.fast_ticks = 0;
            return false;
        }
        inst.fast_ticks = inst.fast_ticks.saturating_add(1);
        inst.fast_ticks >= 3
    }

    /// Whether looping instance `i` should restart with rings for the quality × LOD multiplier
    /// `t`: its `lod` rings are too small for it (it came closer, or the quality rose), or four
    /// times too big (it went far away).
    pub(super) fn lod_rings_outgrown(&self, i: u32, t: f32) -> bool {
        let inst = &self.instances[i as usize];
        if !inst.looping || !inst.attached || inst.finished || inst.orphaned {
            return false;
        }
        let ring = inst.ring;
        inst.lod_layers && (t > ring * 1.0001 || (t <= ring * 0.25 && ring > 0.0))
    }

    /// Reserve the rings of `effect`'s enabled layers for instance `i` — all of them, or with
    /// `retry` those a budget refused before (kept in layer order; a failed retry is not counted
    /// again).
    pub(super) fn allocate_layers(&mut self, i: u32, handle: EffectHandle, effect: &ParticleEffect, retry: bool) {
        let seed = self.instances[i as usize].seed;
        let ring = self.instances[i as usize].ring;
        let ring_speed = self.instances[i as usize].ring_speed;
        let old = self.instances[i as usize];
        let held = if retry { old.n_entries as usize } else { 0 };
        let mut entries = [u32::MAX; MAX_LAYERS_PER_EFFECT];
        let (mut n, mut k) = (0usize, 0usize);
        let mut missing = false;
        for (li, layer) in effect.layers.iter().enumerate().take(MAX_LAYERS_PER_EFFECT) {
            if !layer.enabled {
                continue;
            }
            if k < held && self.entries[old.entries[k] as usize].layer as usize == li {
                entries[n] = old.entries[k];
                (n, k) = (n + 1, k + 1);
                continue;
            }
            // `lod` layers get rings for the instance's quality × LOD level (looping ones
            // restart with other rings when it moves past that level: `lod_rings_outgrown`);
            // none at level 0 (they would emit nothing: off screen with `offscreen_scale` 0),
            // nor below the layer's `min_quality` (a detail the level leaves out).
            if layer.lod && (ring <= 0.0 || ring < layer.min_quality) {
                continue;
            }
            let q = if layer.lod { ring } else { 1.0 };
            let cap = layer::capacity_for(layer, q, ring_speed);
            let Some((base, c)) = self.reserve(cap, layer.priority.unwrap_or(effect.priority)) else {
                missing = true;
                if retry {
                    continue;
                }
                self.refused += 1;
                if !self.warned_refused.contains(&handle) {
                    self.warned_refused.push(handle);
                    tracing::warn!(
                        effect = %effect.name,
                        layer = %layer.name,
                        "particle budget exhausted: layer instance refused (raise ParticleSettings::max_particles_cpu or lower quality)"
                    );
                }
                continue;
            };
            if c < cap {
                self.shrunk += 1;
            }
            let mut entry = Entry::new(
                i,
                handle,
                li as u16,
                base,
                c,
                rng::mix(seed, li as u32 + 1),
                LayerSim::new(layer),
                c as f32 / cap as f32,
            );
            entry.full_capacity = capacity(layer);
            entry.quality_cap = q;
            if retry {
                // A retried layer starts its emission from this tick.
                entry.last_spawn_tick = self.tick;
            }
            entries[n] = self.alloc_entry(entry);
            n += 1;
        }
        let inst = &mut self.instances[i as usize];
        inst.entries = entries;
        inst.n_entries = n as u8;
        inst.missing = missing;
        inst.lod_layers = effect.layers.iter().any(|l| l.enabled && l.lod);
        inst.dist_speed = effect
            .layers
            .iter()
            .filter(|l| l.enabled && l.capacity.is_none() && l.spawn.rate_per_distance > 0.0)
            .map(|l| {
                if l.spawn.max_speed > 0.0 && l.spawn.max_speed.is_finite() {
                    l.spawn.max_speed
                } else {
                    layer::V_REF
                }
            })
            .reduce(f32::min);
        if !retry {
            self.allocate_tracks(i, handle, effect);
        }
    }

    /// The ribbon tracks of instance `i` (rings in the point pool, under
    /// `ParticleSettings::max_ribbon_segments`).
    fn allocate_tracks(&mut self, i: u32, handle: EffectHandle, effect: &ParticleEffect) {
        let mut n = 0usize;
        let slots = MAX_LAYERS_PER_EFFECT - self.instances[i as usize].n_entries as usize;
        for (li, r) in effect.ribbons.iter().enumerate().take(slots) {
            let sim = ribbon::RibbonSim::new(r);
            let Some(base) = self.ribbon_pool.alloc(sim.max_points) else {
                self.refused += 1;
                if !self.warned_ribbons.contains(&handle) {
                    self.warned_ribbons.push(handle);
                    tracing::warn!(
                        effect = %effect.name,
                        ribbon = %r.name,
                        "ribbon budget exhausted: ribbon refused (raise ParticleSettings::max_ribbon_segments)"
                    );
                }
                continue;
            };
            let need = (base + sim.max_points) as usize;
            if self.points.len() < need {
                self.points.resize(need, RibbonPoint::default());
            }
            let track = Track {
                live: true,
                serial: self.next_serial,
                instance: i,
                effect: handle,
                layer: li as u16,
                base,
                cap: sim.max_points,
                head: 0,
                len: 0,
                last_tick: self.tick,
                sim,
            };
            self.next_serial += 1;
            let k = match self.free_tracks.pop() {
                Some(k) => {
                    self.tracks[k as usize] = track;
                    k
                }
                None => {
                    self.tracks.push(track);
                    self.tracks.len() as u32 - 1
                }
            };
            self.instances[i as usize].tracks[n] = k;
            n += 1;
        }
        self.instances[i as usize].n_tracks = n as u8;
    }

    /// Free the ribbon tracks of instance `i` and its light flash.
    pub(super) fn free_tracks(&mut self, i: u32) {
        let inst = &mut self.instances[i as usize];
        let n = inst.n_tracks as usize;
        inst.n_tracks = 0;
        let tracks = inst.tracks;
        if let Some(light) = inst.light.take() {
            self.dead_lights.push(light);
        }
        for &k in &tracks[..n] {
            let tr = &mut self.tracks[k as usize];
            if tr.live {
                tr.live = false;
                self.ribbon_pool.free(tr.base, tr.cap);
                self.free_tracks.push(k);
            }
        }
    }

    /// Free the layer instances of `i` (their rings now; the entry slots once the log no longer
    /// references this tick).
    pub(super) fn free_layers(&mut self, i: u32) {
        self.free_tracks(i);
        let inst = &mut self.instances[i as usize];
        let n = inst.n_entries as usize;
        inst.n_entries = 0;
        let entries = inst.entries;
        for &e in &entries[..n] {
            let entry = &mut self.entries[e as usize];
            if entry.live {
                entry.live = false;
                self.pool.free(entry.base, entry.capacity);
                // Liveness affects the draw jobs, never the static words. A pending
                // tick may still read those words until the slot is reused.
                self.released_entries.push_back((self.tick, e));
            }
        }
    }

    pub(super) fn free_instance(&mut self, i: u32) {
        self.free_layers(i);
        let inst = &mut self.instances[i as usize];
        if inst.attached && self.by_entity.get(&inst.entity) == Some(&i) {
            self.by_entity.remove(&inst.entity);
        }
        inst.live = false;
        inst.attached = false;
        self.free_instances.push(i);
    }

    /// The entity lost its emitter (or restarted / changed effect): stop emitting and drain, or
    /// clear the particles now.
    pub(super) fn detach(&mut self, i: u32, on_remove: OnRemove) {
        let inst = &mut self.instances[i as usize];
        if inst.attached && self.by_entity.get(&inst.entity) == Some(&i) {
            self.by_entity.remove(&inst.entity);
        }
        inst.attached = false;
        // A detached emitter's light flash goes at once (its entity may be gone).
        if let Some(light) = inst.light.take() {
            self.dead_lights.push(light);
        }
        if on_remove == OnRemove::Clear {
            let n = inst.n_entries as usize;
            let entries = inst.entries;
            for &e in &entries[..n] {
                let entry = self.entries[e as usize];
                self.log.clear_range(entry.base, entry.capacity);
            }
            self.free_instance(i);
        }
    }
}
