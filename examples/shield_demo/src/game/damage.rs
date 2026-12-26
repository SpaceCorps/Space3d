//! Siphon packets, hit resolution, damage and shield recovery.

use super::*;

impl Game {
    /// The drained shield streams back to the shooter: to `to` (a shooter out of view), or to
    /// `home` on your shield when the drain is yours.
    pub(super) fn siphon_packets(&mut self, from: Vec3, to: Vec3, unit: usize, delay: f32, home: Option<Home>) {
        let n = 3 + (self.fx_rnd(0.0, 8.0) as usize).min(7);
        let loc = self.units[unit].model.inverse().transform_point3(from);
        for i in 0..n {
            self.packets.push(Packet {
                loc,
                unit,
                from: None,
                to,
                home,
                gain: (home.is_some() && i == 0).then_some(n),
                t0: self.sim + delay + i as f32 * SIPHON_SPREAD / (n as f32 - 1.0),
                dur: SIPHON_FLIGHT,
            });
        }
    }

    /// Where your Siphon's packets enter your shield: on the line from the drained point to your
    /// ship, so on the side that faces the target. While the Aegis is up, your shield is the
    /// bubble: on the bubble, towards the target.
    pub(super) fn siphon_home(&self, from: Vec3) -> Home {
        let u = &self.units[0];
        if self.aegis_up() {
            let r = self.aegis.radii;
            let l = self.aegis_matrix().inverse().transform_point3(from);
            let k = (l / r).length();
            return Home::Aegis(if k > 1e-6 { l / k } else { Vec3::new(r.x, 0.0, 0.0) });
        }
        // the shield's own space is centred on the ship: towards the origin is towards the ship
        let o = u.model.inverse().transform_point3(from);
        match ray_tris(o, -o, &u.asset.shell_tris) {
            Some((t, _)) => Home::Hull(o - o * t),
            None => {
                let r = u.asset.radii * MARGIN;
                let k = (o / r).length();
                Home::Hull(if k > 1e-6 { o / k } else { Vec3::new(r.x, 0.0, 0.0) })
            }
        }
    }

    /// A point of your shield in the world at `now`.
    pub(super) fn home_world(&self, home: Home, now: f32) -> Vec3 {
        match home {
            Home::Hull(p) => self.units.first().map_or(p, |u| u.model.transform_point3(p)),
            Home::Aegis(p) => {
                if self.units.is_empty() {
                    p
                } else {
                    self.aegis_matrix_at(now).transform_point3(p)
                }
            }
        }
    }

    /// Your Siphon's first packet reaches your shield. It takes in what the drain took (x1: the
    /// 7 % a drain takes from your shield with wear), up to its maximum, and the regeneration is
    /// not delayed. Each packet then sends a teal wave from where it enters over the whole
    /// shield (one impact from `t`, its landing time: the shader draws one wave per packet).
    pub(super) fn siphon_gain(&mut self, ctx: &mut SystemCtx, home: Home, n: usize, t: f32) {
        if self.units.is_empty() {
            return;
        }
        let wave = |p: Vec3| Impact {
            p,
            t,
            s: 0.9,
            leak: n as f32,
            kind: 3.0,
            w: SIPHON_SPREAD / (n.max(2) - 1) as f32,
            vid: 0,
        };
        match home {
            Home::Hull(p) => self.add_impact(0, wave(p)),
            Home::Aegis(p) => {
                if self.aegis_up() {
                    self.aegis.impacts.push(wave(p));
                    while self.aegis.impacts.len() > MAX_IMPACTS {
                        self.aegis.impacts.remove(0);
                    }
                }
            }
        }
        let point = self.home_world(home, self.sim);
        self.hit_light(point, true, SIPHON_COL, 0.6);
        if self.aegis_up() {
            self.aegis.reserve = (self.aegis.reserve + SIPHON_GAIN).min(100.0);
            self.aegis.full = self.aegis.full.max(self.aegis.reserve);
            self.s.pct = self.aegis.reserve;
        } else if self.s.wear {
            if matches!(self.state, State::Down | State::Breaking) {
                // a shield at 0 comes back with what was taken in
                self.s.pct = SIPHON_GAIN;
                self.restore_shield(false);
                self.sfx(ctx, "shield_buff_on", point, 0.8);
            } else {
                self.s.pct = (self.s.pct + SIPHON_GAIN).min(100.0);
            }
        }
    }

    /// A bolt hits: true when it goes on (a pierced shield).
    pub(super) fn on_hit(
        &mut self,
        ctx: &mut SystemCtx,
        b: &mut Bolt,
        point: Vec3,
        shield: bool,
        normal: Option<Vec3>,
    ) -> bool {
        let unit = b.unit;
        let w = &WEAPONS[b.weapon];
        let absorb = self.absorb_of(unit);
        let col = self.unit_color(unit);
        self.hits += 1;
        // any damage, to the shield or the hull, delays the regeneration (as in game)
        if !self.immune(unit) && (shield || w.kind != WeaponKind::Siphon) {
            self.last_hit_update(unit);
        }
        if self.immune(unit) {
            self.sfx(ctx, "immune_hit", point, 0.7);
            self.hit_light(point, shield, col, 0.25);
            if shield {
                self.impact(ctx, unit, point, -0.5, 0.0, 0.0, 1.0, 0.0, b.vid);
            }
            if !b.quiet && HULLS[self.units[unit].hull].file == "unwakened" {
                self.float_text("Immune", unit);
            }
            return false;
        }
        let k_n = if b.n > 1 {
            (1.0 / (b.n as f32).sqrt()).max(0.35)
        } else {
            1.0
        };
        if shield {
            let (name, vol) = match w.kind {
                WeaponKind::Blast => ("explosion_small", 0.85),
                WeaponKind::Siphon => ("hit_shield", 0.55),
                _ => ("hit_shield", 0.75),
            };
            self.sfx(ctx, name, point, vol);
            if w.kind == WeaponKind::Siphon {
                let t = 0.5 * self.s.wave_life;
                self.hit_light(point, true, SIPHON_COL, 1.0);
                self.impact(ctx, unit, point, 0.9, 0.0, 1.0, t, 1.0, b.vid);
                if unit != 0 || self.state != State::Breaking {
                    let home = b.from_you.then(|| self.siphon_home(point));
                    self.siphon_packets(point, b.o, unit, t, home);
                }
                return false;
            }
            let share = self.share_of(absorb, w);
            let leak = 1.0 - share;
            let rem = b.rem.unwrap_or(1.0);
            self.hit_light(point, true, col, if w.kind == WeaponKind::Blast { 2.0 } else { 1.0 });
            if w.kind == WeaponKind::Blast {
                let through = self.impact(
                    ctx,
                    unit,
                    point,
                    (1.5 * rem).max(0.3),
                    leak * rem,
                    2.0,
                    3.0,
                    share * rem,
                    b.vid,
                );
                self.sparks(point, None, 160, BLAST_COL, 1.6, 1.4);
                ctx.spawn_effect(builtin::EXPLOSION, EffectSpawn::at(point).scale(0.35));
                if through > 0.02 {
                    let dir = norm_or(self.units[unit].pos - point, b.v);
                    let mut probe = Bolt {
                        p: point,
                        v: dir,
                        travel: 0.0,
                        ..b.clone_shallow()
                    };
                    probe.unit = unit;
                    if let Some(t) = self.cast_ship(&probe) {
                        self.hull_sparks(point + dir * t, dir, through, 1.0);
                    }
                }
                return false;
            }
            let rocket = w.kind == WeaponKind::Rocket;
            let strength = ((0.2 + 0.8 * share) * if rocket { 1.4 } else { 1.0 } * rem).max(0.15);
            let through = self.impact(
                ctx,
                unit,
                point,
                strength,
                leak * rem,
                0.0,
                if rocket { 1.3 } else { 1.0 },
                share * rem,
                b.vid,
            );
            if through > 0.02 {
                if unit != 0 || self.state != State::Breaking {
                    self.piercing(point, b.v, normal, through, col, k_n);
                }
                b.passed = true;
                b.leak = through;
                let k = through.sqrt();
                b.color *= 0.3 + 0.7 * k;
                b.half_width *= 0.45 + 0.55 * k;
                return true;
            }
            return false;
        }
        // the hull: shield down, or the share that went through
        if w.kind == WeaponKind::Siphon {
            self.hit_light(point, false, col, 0.25);
            return false;
        }
        let blast = w.kind == WeaponKind::Blast;
        let vol = if b.passed { 0.5 + 0.4 * b.leak.min(1.0) } else { 0.8 };
        self.sfx(
            ctx,
            if blast && !b.passed {
                "explosion_small"
            } else {
                "hit_hull"
            },
            point,
            vol,
        );
        self.hit_light(point, false, col, 1.0);
        if blast {
            self.sparks(point, None, 160, BLAST_COL, 1.6, 1.4);
            ctx.spawn_effect(builtin::EXPLOSION, EffectSpawn::at(point).scale(0.35));
        }
        let amount = if b.passed { b.leak } else { b.rem.unwrap_or(1.0) };
        self.hull_sparks(point, b.v, amount, k_n);
        false
    }

    fn last_hit_update(&mut self, unit: usize) {
        if unit == 0 {
            self.last_hit = self.sim;
        }
    }

    pub fn break_shield(&mut self, pt: Option<Vec3>) {
        if matches!(self.state, State::Down | State::Breaking) || self.units.is_empty() {
            return;
        }
        let asset = self.units[0].asset.clone();
        let model = self.units[0].model;
        let pt = pt.unwrap_or_else(|| {
            // no shot: from the side the camera sees
            let (yaw, pitch) = if self.s.orbit {
                (self.yaw, self.pitch)
            } else {
                (0.0, 62f32.to_radians())
            };
            let eye =
                Vec3::new(yaw.sin() * pitch.cos(), pitch.sin(), yaw.cos() * pitch.cos()) * self.orbit_dist.max(1.0);
            let dir = norm_or(model.inverse().transform_point3(eye), Vec3::Z);
            let t = ray_tris(dir * asset.len * 3.0, -dir, &asset.shell_tris).map_or(asset.len * 2.5, |h| h.0);
            let at = dir * (asset.len * 3.0 - t);
            let now = self.sim;
            self.add_impact(
                0,
                Impact {
                    p: at,
                    t: now,
                    s: -1.4,
                    leak: 0.0,
                    kind: 0.0,
                    w: 1.0,
                    vid: 0,
                },
            );
            at
        });
        self.state = State::Breaking;
        self.state_t = self.sim;
        self.s.pct = 0.0;
        let max_d = asset
            .shell_pts
            .iter()
            .step_by(7)
            .map(|p| p.0.distance(pt))
            .fold(0.0, f32::max);
        let speed = (self.s.wave_speed * asset.len).max(max_d / BREAK_MAX);
        self.brk = Some(BreakFx {
            pt,
            speed,
            width: asset.len * 0.05,
            dur: max_d / speed,
        });
        self.surface_debris(&asset.shell_pts, model, pt, speed, None);
    }

    pub fn restore_shield(&mut self, full: bool) {
        if full {
            self.s.pct = 100.0;
        } else if self.s.pct <= 0.0 {
            self.s.pct = 2.0;
        }
        if matches!(self.state, State::Down | State::Breaking) {
            self.state = State::Restoring;
            self.state_t = self.sim;
            self.brk = None;
        }
    }

    pub fn break_button(&mut self, ctx: &mut SystemCtx) {
        if self.aegis_up() {
            let p = Vec3::new(self.aegis.radii.x, 0.0, 0.0);
            self.aegis_break(ctx, p);
        } else {
            if !matches!(self.state, State::Down | State::Breaking) && !self.units.is_empty() {
                let p = self.units[0].pos;
                self.sfx(ctx, "shield_buff_off", p, 0.9);
            }
            self.break_shield(None);
        }
    }

    pub fn restore_button(&mut self, ctx: &mut SystemCtx) {
        if self.aegis_up() {
            self.aegis.reserve = 100.0;
            self.aegis.full = self.aegis.full.max(100.0);
            self.aegis.pct_before = 100.0;
            self.s.pct = 100.0;
        } else {
            if matches!(self.state, State::Down | State::Breaking) && !self.units.is_empty() {
                let p = self.units[0].pos;
                self.sfx(ctx, "shield_buff_on", p, 0.8);
            }
            self.restore_shield(true);
        }
    }

    pub fn pct_changed(&mut self, ctx: &mut SystemCtx) {
        if self.aegis_up() {
            self.aegis.reserve = self.s.pct;
            self.aegis.full = self.aegis.full.max(self.s.pct);
            self.aegis.pct_before = self.s.pct;
            if self.s.pct <= 0.0 {
                let p = Vec3::new(self.aegis.radii.x, 0.0, 0.0);
                self.aegis_break(ctx, p);
            }
        } else if self.s.pct <= 0.0 {
            self.break_button(ctx);
        } else if matches!(self.state, State::Down | State::Breaking) {
            self.restore_shield(false);
            if let Some(p) = self.units.first().map(|u| u.pos) {
                self.sfx(ctx, "shield_buff_on", p, 0.8);
            }
        }
    }
}
