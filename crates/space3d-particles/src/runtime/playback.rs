//! Scheduling, prewarming and finishing particle instances.

use super::{
    Finished, NewEmitter, ParticleEffect, ParticleEffects, ParticleSettings, RETRY_TICKS, Runtime, Vec3, ring_level,
    smooth_motion, spawn,
};

impl Runtime {
    /// Create the instance of a new emitter (its rings for its LOD level) and prewarm it.
    pub(super) fn start(
        &mut self,
        n: &NewEmitter,
        settings: &ParticleSettings,
        effects: &ParticleEffects,
        dt: f32,
        nothing: &ParticleEffect,
    ) -> u32 {
        let em = &n.em;
        let effect = match effects.get(em.effect) {
            Some(effect) => effect,
            None => {
                // A stale handle, one never issued, or a built-in whose data was not registered:
                // play nothing and finish this tick, so the event is sent and the `FinishAction`
                // runs (a `spawn_effect` entity despawns instead of staying forever).
                if !self.warned_unknown.contains(&em.effect) {
                    self.warned_unknown.push(em.effect);
                    tracing::warn!(
                        handle = em.effect.index(),
                        "particle emitter with an unknown effect handle: it plays nothing and finishes"
                    );
                }
                nothing
            }
        };
        let ring = ring_level(settings.quality, n.quality);
        let i = self.create(
            n.entity,
            em,
            em.effect,
            effect,
            n.pos,
            n.rot,
            settings,
            ring,
            n.ring_speed,
        );
        let inst = &mut self.instances[i as usize];
        (inst.raw_pos, inst.raw_rot) = n.raw;
        if em.prewarm > 0.0 && dt > 0.0 {
            self.prewarm(i, effect, em.prewarm, dt, settings);
        }
        i
    }

    /// One tick of instance `i` for its emitter `n`: follow it, restart a finished one played
    /// again, retry refused layers, schedule the emission and record the ribbons.
    pub(super) fn play(&mut self, i: u32, n: &NewEmitter, effects: &ParticleEffects, dt: f32) {
        let (t, em) = (self.tick, &n.em);
        let inst = &mut self.instances[i as usize];
        inst.seen_tick = t;
        inst.tint = em.tint;
        inst.scale = em.scale;
        inst.rate_scale = em.rate_scale;
        inst.finish = em.finish;
        inst.on_remove = em.on_remove;
        inst.hidden = n.hidden;
        if inst.finished
            && em.playing
            && !inst.playing
            && let Some(effect) = effects.get(em.effect)
        {
            // Played again after it finished (stopped, then restarted by `playing`).
            inst.finished = false;
            inst.time = 0.0;
            inst.created_tick = t;
            inst.last_spawn_tick = t;
            self.allocate_layers(i, em.effect, effect, false);
        }
        let inst = &mut self.instances[i as usize];
        inst.playing = em.playing;
        inst.orphaned |= n.broken;
        inst.prev_pos = inst.pos;
        inst.prev_rot = inst.rot;
        let (distance, measured) = if inst.orphaned {
            (0.0, Vec3::ZERO)
        } else {
            inst.pos = n.pos;
            inst.rot = n.rot;
            let moved = n.pos - inst.prev_pos;
            (moved.length(), if dt > 0.0 { moved / dt } else { Vec3::ZERO })
        };
        let effect = effects.get(em.effect);
        let tau = em
            .velocity_smoothing
            .unwrap_or_else(|| effect.map_or(0.0, |e| e.velocity_smoothing));
        let (pace, inherit) = smooth_motion(inst, tau, distance, measured, dt);
        let extra = if inst.orphaned { Vec3::ZERO } else { em.velocity };
        inst.velocity = measured + extra;
        inst.inherit = inherit + extra;
        inst.distance = distance;
        inst.quality = n.quality;
        inst.pace = pace;
        let Some(effect) = effect else {
            return;
        };
        // A looping instance whose budget refused a layer retries it now and then (spread over
        // the ticks by instance).
        let inst = &self.instances[i as usize];
        if inst.missing && inst.looping && inst.attached && !inst.finished && (t + i as u64).is_multiple_of(RETRY_TICKS)
        {
            self.allocate_layers(i, em.effect, effect, true);
        }
        self.schedule(i, effect, dt, n.quality, distance, 0.0);
        self.record_ribbons(i, dt);
    }

    /// Emission of instance `i` this tick (records into the log).
    fn schedule(&mut self, i: u32, effect: &ParticleEffect, dt: f32, quality: f32, distance: f32, extra_age: f32) {
        let inst = self.instances[i as usize];
        let emitting = inst.emitting();
        let mut spawned = 0u32;
        for &e in inst.entries() {
            let entry = &mut self.entries[e as usize];
            let layer = &effect.layers[entry.layer as usize];
            let mul = if layer.lod { quality.min(entry.quality_cap) } else { 1.0 } * entry.rate_mul;
            let n = spawn::spawn_tick(
                entry,
                layer,
                &spawn::SpawnTick {
                    entry: e,
                    time: inst.time,
                    dt,
                    emitting,
                    looping: inst.looping,
                    duration: inst.duration,
                    rate_scale: inst.rate_scale,
                    mul,
                    distance,
                    extra_age,
                    pace: if layer.space == crate::effect::SimulationSpace::World {
                        inst.pace
                    } else {
                        1.0
                    },
                },
                &mut self.log,
            );
            if n > 0 {
                entry.last_spawn_tick = self.tick;
            }
            spawned += n;
        }
        if spawned > 0 {
            self.spawned += spawned as u64;
            self.instances[i as usize].last_spawn_tick = self.tick;
        }
    }

    /// Synthesize the emission of the `secs` before now (records with extra age, emitted this
    /// tick; forces other than gravity and drag are skipped for the synthesized past).
    fn prewarm(&mut self, i: u32, effect: &ParticleEffect, secs: f32, dt: f32, settings: &ParticleSettings) {
        let n = ((secs / dt).round() as u32).min(settings.max_catchup_ticks);
        for v in 0..n {
            self.instances[i as usize].time = v as f64 * dt as f64;
            let quality = settings.quality.clamp(0.0, 1.0);
            self.schedule(i, effect, dt, quality, 0.0, (n - v) as f32 * dt);
        }
        self.instances[i as usize].time = n as f64 * dt as f64;
    }

    pub(super) fn finish(&mut self, i: u32) {
        let inst = self.instances[i as usize];
        self.free_layers(i);
        if inst.attached {
            self.finished.push(Finished {
                entity: inst.entity,
                effect: inst.effect,
                action: inst.finish,
            });
            let inst = &mut self.instances[i as usize];
            inst.finished = true;
            inst.velocity = Vec3::ZERO;
            inst.inherit = Vec3::ZERO;
        } else {
            self.free_instance(i);
        }
    }
}
