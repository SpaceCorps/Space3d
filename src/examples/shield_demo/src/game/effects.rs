//! Impact lights, particle emission, text and spatial sound.

use super::*;

impl Game {
    fn emit(&mut self, data: Vec<f32>) {
        let total = (data.len() / PARTICLE_FLOATS) as u32;
        if total == 0 {
            return;
        }
        let mut offset = 0u32;
        let mut left = total.min(PARTICLE_CAP);
        while left > 0 {
            let room = PARTICLE_CAP - self.next_particle;
            let n = left.min(room);
            let a = offset as usize * PARTICLE_FLOATS;
            let b = (offset + n) as usize * PARTICLE_FLOATS;
            self.write_seq += 1;
            self.writes
                .push_back((self.write_seq, self.next_particle, Arc::new(data[a..b].to_vec()), 0));
            self.next_particle = (self.next_particle + n) % PARTICLE_CAP;
            self.particle_count = if self.next_particle == 0 {
                PARTICLE_CAP
            } else {
                self.particle_count.max(self.next_particle)
            };
            offset += n;
            left -= n;
        }
    }

    pub(super) fn sparks(&mut self, point: Vec3, dir: Option<Vec3>, n: usize, col: [f32; 3], speed: f32, life_k: f32) {
        let n = self.part_n(n);
        let w = self.world_len;
        let mut data = Vec::with_capacity(n * PARTICLE_FLOATS);
        for _ in 0..n {
            let r = norm_or(
                Vec3::new(self.fx_rnd(-1.0, 1.0), self.fx_rnd(-1.0, 1.0), self.fx_rnd(-1.0, 1.0)),
                Vec3::Y,
            );
            let d = match dir {
                Some(d) => norm_or(-d * 0.6 + r, r),
                None => r,
            };
            let v = d * w * self.fx_rnd(0.4, 1.4) * speed;
            let birth = self.sim + self.fx_rnd(0.0, 0.03);
            let life = self.fx_rnd(0.15, 0.45) * life_k;
            let size = w * self.fx_rnd(0.004, 0.011) * if dir.is_some() { 1.0 } else { 1.4 };
            data.extend_from_slice(&[
                point.x, point.y, point.z, birth, v.x, v.y, v.z, life, col[0], col[1], col[2], size,
            ]);
        }
        self.emit(data);
    }

    pub(super) fn hull_sparks(&mut self, point: Vec3, dir: Vec3, leak: f32, k: f32) {
        let n = (((30.0 + 170.0 * (leak / 0.7).min(1.0)) * k).round() as usize).max(8);
        self.sparks(point, Some(dir), n, HULL_SPARK_COL, 1.0, 1.0);
    }

    fn cone(&mut self, axis: Vec3, spread: f32) -> Vec3 {
        let a = self.fx_rnd(0.0, TAU);
        let c = (spread * self.fx_rnd(0.0, 1.0).sqrt()).cos();
        let s = (1.0 - c * c).max(0.0).sqrt();
        let up = if axis.y.abs() < 0.9 { Vec3::Y } else { Vec3::X };
        let b1 = norm_or(axis.cross(up), Vec3::X);
        let b2 = axis.cross(b1);
        axis * c + b1 * (s * a.cos()) + b2 * (s * a.sin())
    }

    /// Shield fragments where a shot pierces: the torn rim of the hole, and a splash back toward
    /// the shooter. The envelope hugs the hull: nothing goes inward.
    pub(super) fn piercing(&mut self, point: Vec3, dir: Vec3, normal: Option<Vec3>, leak: f32, col: [f32; 3], k: f32) {
        if !self.s.piercing_fx {
            return;
        }
        let l = self.world_len;
        let count = (((24.0 + 96.0 * leak.min(1.0)) * k).round() as usize).max(8);
        let n_part = self.part_n(count);
        let d = norm_or(dir, Vec3::Z);
        let mut n = normal.and_then(|v| v.try_normalize()).unwrap_or(-d);
        if n.dot(d) > 0.0 {
            n = -n;
        }
        let up = if n.y.abs() < 0.9 { Vec3::Y } else { Vec3::X };
        let t1 = norm_or(n.cross(up), Vec3::X);
        let t2 = n.cross(t1);
        let r0 = l * 0.08 * leak.min(1.0).sqrt() * 0.7;
        let refl = d - n * (2.0 * d.dot(n));
        let intensity = self.s.intensity;
        let mut data = Vec::with_capacity(n_part * PARTICLE_FLOATS);
        for i in 0..n_part {
            let (p, v, life, size);
            if (i as f32) < n_part as f32 * 0.55 {
                let a = self.fx_rnd(0.0, TAU);
                let radial = t1 * a.cos() + t2 * a.sin();
                p = point + radial * (r0 * self.fx_rnd(0.6, 1.0)) + n * (l * 0.004);
                v = radial * (l * self.fx_rnd(0.3, 0.8)) + n * (l * self.fx_rnd(0.05, 0.25));
                life = self.fx_rnd(0.3, 0.6);
                size = l * self.fx_rnd(0.006, 0.012);
            } else {
                p = point + n * (l * 0.004);
                let mut c = self.cone(norm_or(refl + n, n), 0.8);
                if c.dot(n) < 0.1 {
                    c = norm_or(c + n * (0.1 - c.dot(n)), n);
                }
                v = c * (l * self.fx_rnd(0.3, 0.8));
                life = self.fx_rnd(0.2, 0.45);
                size = l * self.fx_rnd(0.004, 0.009);
            }
            let birth = self.sim + self.fx_rnd(0.0, 0.02);
            data.extend_from_slice(&[
                p.x,
                p.y,
                p.z,
                birth,
                v.x,
                v.y,
                v.z,
                life,
                col[0] * intensity,
                col[1] * intensity,
                col[2] * intensity,
                size,
            ]);
        }
        self.emit(data);
    }

    /// The surface scatters as the dissolve front passes.
    pub(super) fn surface_debris(
        &mut self,
        pts: &[(Vec3, Vec3)],
        model: Mat4,
        pt: Vec3,
        speed: f32,
        bubble: Option<(Vec3, f32)>,
    ) {
        if pts.is_empty() {
            return;
        }
        let n = self.part_n(pts.len().min(2600));
        let w = self.world_len;
        let col = self.main_color();
        let intensity = self.s.intensity;
        let normal_m = model.inverse().transpose();
        let mut data = Vec::with_capacity(n * PARTICLE_FLOATS);
        for _ in 0..n {
            let j = (self.fx_rnd(0.0, pts.len() as f32) as usize).min(pts.len() - 1);
            let (p, nl) = pts[j];
            let d = match bubble {
                Some((r, mean)) => {
                    let (a, b) = (norm_or(p / r, Vec3::Z), norm_or(pt / r, Vec3::Z));
                    a.dot(b).clamp(-1.0, 1.0).acos() * mean
                }
                None => p.distance(pt),
            };
            let birth = self.sim + d / speed.max(1e-4) + self.fx_rnd(-0.02, 0.04);
            let life = self.fx_rnd(0.7, 1.5);
            let size = w * self.fx_rnd(0.006, 0.016);
            let wp = model.transform_point3(p);
            let nw = norm_or(normal_m.transform_vector3(nl), Vec3::Y);
            let away = norm_or(model.transform_vector3(p - pt), nw);
            let rv = norm_or(
                Vec3::new(self.fx_rnd(-1.0, 1.0), self.fx_rnd(-1.0, 1.0), self.fx_rnd(-1.0, 1.0)),
                Vec3::Y,
            );
            let v = norm_or(nw * self.fx_rnd(0.35, 0.9) + rv * 0.35 + away * 0.35, nw) * (w * self.fx_rnd(0.5, 1.3));
            data.extend_from_slice(&[
                wp.x,
                wp.y,
                wp.z,
                birth,
                v.x,
                v.y,
                v.z,
                life,
                col[0] * intensity,
                col[1] * intensity,
                col[2] * intensity,
                size,
            ]);
        }
        self.emit(data);
    }

    pub(super) fn hit_light(&mut self, point: Vec3, shield: bool, col: [f32; 3], k: f32) {
        self.light_pos = point;
        self.light_t = self.sim;
        self.light_shield = shield;
        self.light_col = col;
        self.light_k = k;
    }

    pub(super) fn float_text(&mut self, text: &'static str, unit: usize) {
        let u = &self.units[unit];
        let pos = u.pos + Vec3::Y * u.bound() * 0.6;
        let t = self.sim;
        self.floats.push(FloatText { text, pos, t });
    }

    pub(super) fn sfx(&mut self, ctx: &mut SystemCtx, name: &'static str, pos: Vec3, volume: f32) {
        if !self.s.sound || self.s.paused {
            return;
        }
        let now = self.sim;
        if self.sound_last.get(name).is_some_and(|t| (now - *t).abs() < 0.03) {
            return;
        }
        let count = self.sounds.get(name).map_or(0, Vec::len);
        if count == 0 {
            return;
        }
        self.sound_last.insert(name, now);
        let pick = (self.fx_rnd(0.0, count as f32) as usize).min(count - 1);
        let pan = (pos.x / (self.world_len * 4.0)).clamp(-0.6, 0.6);
        let params = PlayParams::sfx().volume(volume * self.s.volume).pan(pan);
        if let (Some(audio), Some(sound)) = (
            ctx.resources.get_mut::<Audio>(),
            self.sounds.get(name).and_then(|v| v.get(pick)),
        ) {
            audio.play(sound, params);
            self.sfx_played += 1;
        }
    }
}
