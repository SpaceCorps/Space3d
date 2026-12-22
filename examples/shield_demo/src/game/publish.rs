//! Collect shield uniforms, particle writes and streaks for the renderer.

use super::*;

impl Game {
    fn base_uniform(&self, model: Mat4, color: [f32; 3], len: f32, look: [f32; 4]) -> [f32; UNIFORM_FLOATS] {
        let s = &self.s;
        let [intensity, rest, fresnel, back] = look;
        let mut u = [0.0f32; UNIFORM_FLOATS];
        u[..16].copy_from_slice(&model.to_cols_array());
        u[16..20].copy_from_slice(&[color[0], color[1], color[2], intensity]);
        u[20..24].copy_from_slice(&[rest, fresnel, back, self.render_t]);
        u[24..28].copy_from_slice(&[
            1.0,
            if s.hex { 1.0 } else { 0.0 },
            s.hex_scale / len,
            s.wave_speed * len,
        ]);
        u[28..32].copy_from_slice(&[s.wave_width * len, s.wave_life, s.flash, 1.0]);
        u[44..48].copy_from_slice(&[len * 0.08, 2.0, -1.0, 1.0]);
        u
    }

    fn write_impacts(u: &mut [f32; UNIFORM_FLOATS], list: &[Impact]) {
        for k in 0..MAX_IMPACTS {
            let (a, b) = (52 + k * 4, 116 + k * 4);
            match list.get(k) {
                Some(m) => {
                    u[a..a + 4].copy_from_slice(&[m.p.x, m.p.y, m.p.z, m.t]);
                    u[b..b + 4].copy_from_slice(&[m.s, m.leak, m.kind, m.w]);
                }
                None => u[a + 3] = -1.0,
            }
        }
        for k in MAX_IMPACTS..16 {
            u[52 + k * 4 + 3] = -1.0;
        }
        u[49] = list.len().min(MAX_IMPACTS) as f32;
    }

    pub(super) fn publish(&mut self, ctx: &mut SystemCtx) {
        let s = &self.s;
        let net = |a: f32| ((100.0 - a) / 55.0).clamp(0.0, 1.0);
        let mut draws = Vec::new();
        let aegis_up = self.aegis_up();
        for (i, unit) in self.units.iter().enumerate() {
            let main = i == 0;
            if main && (self.state == State::Down || aegis_up) {
                continue;
            }
            let a = &unit.asset;
            let mut u = self.base_uniform(
                unit.model,
                self.unit_color(i),
                a.len,
                [s.intensity, s.rest, s.fresnel, s.back],
            );
            let absorb = if self.immune(i) { 100.0 } else { self.absorb_of(i) };
            u[40..44].copy_from_slice(&[0.0, 0.0, 0.0, net(absorb)]);
            u[24] = if main { s.pct / 100.0 } else { 1.0 };
            u[36..40].copy_from_slice(&[0.0, 0.0, a.len * 0.05, 9.0 / a.len]);
            u[32..36].copy_from_slice(&[a.radii.x, a.radii.y, a.radii.z, a.len * 0.5]);
            let mut reveal = 2.0;
            if main {
                if self.state == State::Breaking
                    && let Some(b) = &self.brk
                {
                    let t = self.render_t - self.state_t;
                    u[36..40].copy_from_slice(&[1.0, t * b.speed - b.width, b.width, 9.0 / a.len]);
                    u[40..43].copy_from_slice(&b.pt.to_array());
                }
                if self.state == State::Restoring {
                    reveal = (self.render_t - self.state_t) / 0.8 * 1.05;
                }
            }
            u[44..48].copy_from_slice(&[a.len * 0.08, reveal, a.shell_z.0, a.shell_z.1]);
            Self::write_impacts(&mut u, &unit.impacts);
            draws.push(ShieldDraw {
                kind: DrawKind::Hull,
                mesh: a.shell_mesh,
                uniform: u,
            });
        }
        // the Aegis: the carrier's shield stretched into a bubble, its ground ring and gauge
        if self.aegis.state != AegisState::Off
            && !self.units.is_empty()
            && let (Some(sphere), Some(ring)) = (self.sphere, self.ring)
        {
            let w = self.world_len;
            let r = self.aegis.radii;
            let col = self.main_color();
            let model = self.aegis_matrix_at(self.render_t);
            let mut u = self.base_uniform(
                model,
                col,
                w,
                [s.intensity * 0.85, s.rest * 0.7, s.fresnel * 1.3, s.back * 0.6],
            );
            let on_t = self.render_t - self.aegis.t_deploy;
            let ending = self.aegis.state == AegisState::On && on_t > AEGIS_DUR - 2.0;
            u[24] = if ending { 0.2 } else { 1.0 };
            u[31] = 0.0;
            u[32..36].copy_from_slice(&[r.x, r.y, r.z, (2.0 * r.x + r.y) / 3.0]);
            u[36..40].copy_from_slice(&[0.0, 0.0, w * 0.05, 9.0 / w]);
            u[40..44].copy_from_slice(&[0.0, 0.0, 0.0, net(self.aegis.absorb)]);
            u[44..48].copy_from_slice(&[w * 0.08, 2.0, -r.x, r.x]);
            if self.aegis.state == AegisState::Break
                && let Some(b) = &self.aegis.brk
            {
                let t = self.render_t - self.aegis.t0;
                u[36..40].copy_from_slice(&[1.0, t * b.speed - b.width, b.width, 9.0 / w]);
                u[40..43].copy_from_slice(&b.pt.to_array());
            }
            Self::write_impacts(&mut u, &self.aegis.impacts);
            draws.push(ShieldDraw {
                kind: DrawKind::Aegis,
                mesh: sphere,
                uniform: u,
            });
            if self.aegis.state != AegisState::Break {
                let ratio = if self.aegis.full > 0.0 {
                    self.aegis.reserve / self.aegis.full
                } else {
                    0.0
                };
                let pulse = if ratio < 0.15 {
                    0.55 + 0.45 * (self.render_t * 14.0).sin()
                } else {
                    1.0
                };
                let m = col[0].max(col[1]).max(col[2]).max(1e-6);
                let gauge = if ratio < 0.15 {
                    [0.95, 0.12, 0.1]
                } else if ratio < 0.5 {
                    [0.95, 0.55, 0.1]
                } else {
                    col.map(|v| 0.25 + 0.65 * v / m)
                }
                .map(|v| v * pulse);
                let f = self.aegis_scale_at(self.render_t) * r.x;
                let pos = self.units[0].pos - Vec3::Y * (r.y * 0.15);
                let ring_model =
                    Mat4::from_scale_rotation_translation(Vec3::splat(f), Quat::from_rotation_y(self.spin), pos);
                let mut u = self.base_uniform(ring_model, gauge, 1.0, [1.0, 0.0, 1.0, 1.0]);
                u[50] = ratio.clamp(0.0, 1.0);
                draws.push(ShieldDraw {
                    kind: DrawKind::Ring,
                    mesh: ring,
                    uniform: u,
                });
            }
        }
        // bolts and siphon packets
        let mut streaks: Vec<f32> = Vec::with_capacity(self.bolts.len() * STREAK_FLOATS);
        for b in &self.bolts {
            if !b.started {
                continue;
            }
            // drawn where it is at the displayed time, between two fixed steps
            let ahead = if b.life > 0.0 {
                b.speed * (self.render_t - self.sim).max(0.0)
            } else {
                0.0
            };
            let tail = b.p + b.v * (ahead - b.length * 0.5);
            streaks.extend_from_slice(&[
                tail.x,
                tail.y,
                tail.z,
                0.0,
                b.v.x,
                b.v.y,
                b.v.z,
                b.length,
                b.color.x,
                b.color.y,
                b.color.z,
                b.half_width,
            ]);
        }
        let w = self.world_len;
        let sim = self.render_t;
        let mut packets = std::mem::take(&mut self.packets);
        for p in &mut packets {
            let t = (sim - p.t0) / p.dur;
            if !(0.0..1.0).contains(&t) {
                continue;
            }
            let Some(unit) = self.units.get(p.unit) else { continue };
            let from = *p.from.get_or_insert_with(|| unit.model.transform_point3(p.loc));
            let to = p.home.map_or(p.to, |h| self.home_world(h, sim));
            let k = t * t * (3.0 - 2.0 * t);
            let at = from.lerp(to, k);
            let d = norm_or(to - from, Vec3::X);
            let tail = at - d * (w * 0.012);
            streaks.extend_from_slice(&[
                tail.x,
                tail.y,
                tail.z,
                0.0,
                d.x,
                d.y,
                d.z,
                w * 0.024,
                0.25,
                2.6,
                2.2,
                w * 0.018,
            ]);
        }
        self.packets = packets;
        for e in &mut self.writes {
            e.3 += 1;
        }
        while self.writes.front().is_some_and(|e| e.3 > 8) {
            self.writes.pop_front();
        }
        let mut global = [0.0; UNIFORM_FLOATS];
        global[19] = 1.0; // the fragments carry the intensity in their colour
        global[23] = self.render_t;
        let frame = ctx.resources.init::<ShieldFrame>();
        frame.global = global;
        frame.draws = draws;
        frame.particle_writes = self.writes.iter().map(|e| (e.0, e.1, e.2.clone())).collect();
        frame.particle_count = self.particle_count;
        frame.streaks = Arc::new(streaks);
    }
}
