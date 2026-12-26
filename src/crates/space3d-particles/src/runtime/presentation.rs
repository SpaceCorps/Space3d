//! Render-time motion, ribbon recording and light flashes.

use super::{
    GlobalTransform, Mat4, Parent, ParticleEffects, PointLight, Quat, RibbonPoint, Runtime, Transform, Vec3, Vec4,
    World, ribbon, world_pose,
};

impl Runtime {
    /// The pose instance `i` emits from this tick, for the pose read (`raw_*`): extrapolated
    /// by the motion measured between frames ([`Self::observe_frame`]) to the end of the tick
    /// ([`Self::ahead`]). Gameplay that moves an emitter in `Stage::Update` sets one pose per
    /// frame; without this, every tick of a frame running two or more read that pose, the first
    /// laid the whole frame's motion and the others stacked their particles on one point (beads
    /// one frame of motion apart at 30 or 45 fps). An emitter moved on the tick (or still)
    /// measures no such motion and emits from exactly the pose read.
    pub(super) fn extrapolate(&mut self, i: u32, raw_pos: Vec3, raw_rot: Quat, broken: bool) -> (Vec3, Quat) {
        let ahead = self.ahead;
        let inst = &mut self.instances[i as usize];
        inst.raw_pos = raw_pos;
        inst.raw_rot = raw_rot;
        if broken || ahead <= 0.0 || !inst.attached || (inst.frame_vel == Vec3::ZERO && inst.frame_spin == Vec3::ZERO) {
            return (raw_pos, raw_rot);
        }
        (
            raw_pos + inst.frame_vel * ahead,
            (Quat::from_scaled_axis(inst.frame_spin * ahead) * raw_rot).normalize(),
        )
    }

    /// Measure the motion of every emitter since the last tick or frame observation, at the
    /// end of the frame (`frame_motion_system`, last in `Stage::PostUpdate`): motion gameplay
    /// gave it after the ticks, over this frame's `delta` (`Time::delta`), which the next
    /// frame's ticks extrapolate ([`Self::extrapolate`]). Allocates nothing.
    pub fn observe_frame(&mut self, world: &World, delta: f32) {
        let span = delta;
        for inst in &mut self.instances {
            if !inst.live || !inst.attached || inst.orphaned || inst.finished {
                continue;
            }
            let Ok(t) = world.get::<&Transform>(inst.entity) else {
                continue;
            };
            let parent = world.get::<&Parent>(inst.entity).ok();
            let (pos, rot, broken) = world_pose(world, &t, parent.as_deref());
            let (mut vel, mut spin) = (Vec3::ZERO, Vec3::ZERO);
            if !broken && span > 0.0 {
                vel = (pos - inst.raw_pos) / span;
                // The shorter way round.
                let d = rot * inst.raw_rot.inverse();
                let d = if d.w < 0.0 { -d } else { d };
                spin = d.to_scaled_axis() / span;
            }
            if !vel.is_finite() || !spin.is_finite() {
                (vel, spin) = (Vec3::ZERO, Vec3::ZERO);
            }
            // Extrapolate only steady motion: this frame's measurement agrees with the last one
            // (within a quarter). A teleport, a start or a stop is laid as it happened, never
            // projected a frame past it.
            let agrees = |a: Vec3, b: Vec3| (a - b).length() <= 0.25 * a.length().max(b.length());
            let steady = agrees(vel, inst.measured_vel) && agrees(spin, inst.measured_spin);
            (inst.frame_vel, inst.frame_spin) = if steady { (vel, spin) } else { (Vec3::ZERO, Vec3::ZERO) };
            (inst.measured_vel, inst.measured_spin) = (vel, spin);
            inst.raw_pos = pos;
            inst.raw_rot = rot;
        }
    }

    /// Append this tick's ribbon points of instance `i` (its pose at the end of the tick).
    pub(super) fn record_ribbons(&mut self, i: u32, dt: f32) {
        let inst = self.instances[i as usize];
        if inst.n_tracks == 0 || dt <= 0.0 {
            return;
        }
        let now = self.time + dt as f64;
        for &k in inst.tracks() {
            let tr = self.tracks[k as usize];
            if !tr.live || !inst.emitting_at(tr.sim.start, dt) {
                continue;
            }
            let pos = inst.pos + inst.rot * (tr.sim.offset * inst.scale);
            let newest = tr.newest().map(|s| &self.points[s]);
            let Some(dist) = ribbon::due(&tr.sim, newest, pos, now, inst.scale) else {
                continue;
            };
            let tint = if tr.sim.tinted { inst.tint } else { Vec4::ONE };
            let slot = (tr.base + tr.head) as usize;
            self.points[slot] = RibbonPoint {
                pos,
                time: now,
                dist,
                tint,
            };
            let tr = &mut self.tracks[k as usize];
            tr.head = (tr.head + 1) % tr.cap;
            tr.len = (tr.len + 1).min(tr.cap);
            tr.last_tick = self.tick;
        }
    }

    /// Play the light flashes: a `PointLight` child entity of each emitter whose flash is on
    /// (spawned when it starts, updated every tick, despawned when it ends), and despawn the
    /// lights of instances that ended. Called by the tick system after [`Self::tick`].
    pub fn update_lights(&mut self, world: &mut World, effects: &ParticleEffects) {
        let before = self.dead_lights.capacity();
        for e in self.dead_lights.drain(..) {
            let _ = world.despawn(e);
        }
        for i in 0..self.instances.len() {
            let inst = self.instances[i];
            if !inst.live || inst.flash_end <= 0.0 && inst.light.is_none() {
                continue;
            }
            let flash = effects.get(inst.effect).and_then(|e| e.light.as_ref());
            let tau = inst.time as f32 - flash.map_or(0.0, |f| f.start);
            let active =
                flash.filter(|f| inst.attached && !inst.orphaned && !inst.finished && tau >= 0.0 && tau < f.duration);
            match active {
                Some(f) => {
                    let k = f.intensity.eval((tau / f.duration.max(1e-6)).clamp(0.0, 1.0));
                    let color = if f.tinted {
                        f.color * inst.tint.truncate()
                    } else {
                        f.color
                    };
                    let light = PointLight {
                        color,
                        // × scale²: the same light at the same distance relative to the effect.
                        intensity: if inst.hidden {
                            0.0
                        } else {
                            f.peak * k.max(0.0) * inst.scale * inst.scale
                        },
                        range: f.range * inst.scale.abs(),
                    };
                    let o = f.offset * inst.scale;
                    let local = Transform::from_xyz(o.x, o.y, o.z);
                    let alive = inst.light.filter(|&e| world.contains(e));
                    match alive {
                        Some(e) => {
                            if let Ok(mut l) = world.get::<&mut PointLight>(e) {
                                *l = light;
                            }
                            if let Ok(mut t) = world.get::<&mut Transform>(e) {
                                *t = local;
                            }
                        }
                        None => {
                            let global = Mat4::from_rotation_translation(inst.rot, inst.pos) * local.matrix();
                            let e = world.spawn((local, GlobalTransform(global), light, Parent(inst.entity)));
                            self.instances[i].light = Some(e);
                        }
                    }
                }
                None => {
                    if let Some(e) = self.instances[i].light.take() {
                        let _ = world.despawn(e);
                    }
                }
            }
        }
        if self.dead_lights.capacity() != before {
            self.reallocations += 1;
        }
    }

    /// Despawn every light flash entity (the particles are disabled).
    pub fn remove_lights(&mut self, world: &mut World) {
        for e in self.dead_lights.drain(..) {
            let _ = world.despawn(e);
        }
        for inst in &mut self.instances {
            if let Some(e) = inst.light.take() {
                let _ = world.despawn(e);
            }
        }
    }
}
