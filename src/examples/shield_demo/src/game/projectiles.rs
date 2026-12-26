//! Target selection, firing, projectile trajectories and impact detection.

use super::*;

impl Game {
    pub fn target_unit(&self) -> usize {
        match self.s.target {
            Target::Player => self.ally_index().unwrap_or(0),
            Target::Mob => self.foe_index().unwrap_or(0),
            _ => 0,
        }
    }

    pub(super) fn target_ok(&self) -> bool {
        match self.s.target {
            Target::You => true,
            Target::Player => self.ally_index().is_some(),
            Target::Mob => self.foe_index().is_some(),
            Target::All => false,
        }
    }

    /// One volley at `unit`, from `angle` (world XZ) or from a side that doesn't cross the
    /// neighbours. Lasers leave from the guns of the shooter's ship, one after the other.
    pub fn fire(&mut self, angle: Option<f32>, unit: Option<usize>) {
        if self.units.is_empty() {
            return;
        }
        let unit = unit.unwrap_or_else(|| self.target_unit()).min(self.units.len() - 1);
        let w = self.world_len;
        let side = self.units[unit].side;
        let many = self.units.len() > 1;
        let a = match angle {
            Some(a) => a,
            None if unit != 0 => (if side < 0.0 { PI } else { 0.0 }) + self.rnd(-1.1, 1.1),
            None if many => (if self.rnd(0.0, 1.0) < 0.5 { 1.0 } else { -1.0 }) * PI / 2.0 + self.rnd(-0.8, 0.8),
            None => {
                self.base_angle += self.rnd(-0.8, 0.8);
                self.base_angle
            }
        };
        let aegis_on = self.aegis.state != AegisState::Off;
        let r = (w * 3.2).max(if aegis_on { self.aegis.radii.x * 2.0 } else { 0.0 });
        let mut dir = Vec3::new(a.cos(), 0.0, a.sin());
        let c0 = self.units[unit].pos;
        let mut origin = dir * r + c0;
        origin.y = self.rnd(-0.04, 0.08) * w;
        let weapon = self.s.weapon.min(WEAPONS.len() - 1);
        let wk = WEAPONS[weapon].kind;
        // your Siphon at a neighbour leaves from your ship, so the shield it takes comes back to
        // a shield you can see; every other shot comes from a shooter out of view
        let from_you = wk == WeaponKind::Siphon && self.s.view_self && unit != 0;
        if from_you {
            origin = self.units[0].pos;
            dir = norm_or(Vec3::new(origin.x - c0.x, 0.0, origin.z - c0.z), Vec3::X);
        } else if aegis_on {
            // the shooter is always outside, far from the wall
            for _ in 0..20 {
                if Vec2::new(origin.x, origin.z).length() >= self.aegis.radii.x * 1.8 {
                    break;
                }
                origin += dir * (self.aegis.radii.x * 0.2);
            }
        }
        let size = self.units[unit].asset.size * self.units[unit].s;
        let mut target = c0
            + Vec3::new(
                self.rnd(-0.16, 0.16) * size.x,
                self.rnd(-0.08, 0.08) * size.y,
                self.rnd(-0.16, 0.16) * size.z,
            );
        // a laser volley hits 80 % of the time at Laser tech level 1
        let miss = self.s.miss && matches!(wk, WeaponKind::Laser | WeaponKind::Siphon) && self.rnd(0.0, 1.0) < 0.2;
        if miss {
            let big = self.units[unit].flat_radius();
            let sign = if self.rnd(0.0, 1.0) < 0.5 { -1.0 } else { 1.0 };
            target += Vec3::new(-dir.z, 0.0, dir.x) * (sign * big * self.rnd(1.25, 1.45));
        }
        let (radius, length, speed, base): (f32, f32, f32, [f32; 3]) = match wk {
            WeaponKind::Rocket | WeaponKind::Blast => (0.016, 0.07, 4.0, [3.4, 1.6, 0.5]),
            WeaponKind::Siphon => (0.004, 0.16, 7.0, [0.08, 0.9, 0.8]),
            WeaponKind::Laser => (0.008, 0.12, 7.0, [3.2, 0.35, 0.12]),
        };
        let n = if wk == WeaponKind::Laser {
            self.volley_count()
        } else {
            1
        };
        self.volley_seq += 1;
        let vid = self.volley_seq;
        let g = self.guns();
        let sc = w / g.l * 100.0 / 110.0;
        let fwd = norm_or(Vec3::new(target.x - origin.x, 0.0, target.z - origin.z), -dir);
        let right = norm_or(Vec3::Y.cross(fwd), Vec3::X);
        let guns: Vec<Option<([f32; 3], f32)>> = match n {
            2 => vec![Some((g.a, 1.0)), Some((g.a, -1.0))],
            3 => vec![Some((g.a, 1.0)), Some((g.a, -1.0)), Some((g.c, 0.0))],
            4 => vec![Some((g.a, 1.0)), Some((g.a, -1.0)), Some((g.b, 1.0)), Some((g.b, -1.0))],
            _ => vec![None],
        };
        // spread over the volley period (0.6–1.6 s), squeezed into 0.9 s minus the flight time
        let period = (1.0 / self.s.rate.max(0.01)).clamp(0.6, 1.6);
        let gap = if n > 1 {
            (period / n as f32).min((0.9f32 - 0.16) / (n as f32 - 1.0))
        } else {
            0.0
        };
        let dim = if wk == WeaponKind::Laser && n > 1 {
            1.0 / (n as f32).sqrt()
        } else {
            1.0
        };
        let centre = c0;
        for (k, gun) in guns.iter().enumerate() {
            let mut o = origin;
            if let Some((p, s)) = gun {
                o += right * (p[0] * s * sc) + Vec3::Y * (p[1] * sc) + fwd * (p[2] * sc);
            }
            let mut t = target;
            if n > 1 {
                t += Vec3::new(self.rnd(-1.0, 1.0), self.rnd(-0.5, 0.5), self.rnd(-1.0, 1.0)) * (w * 0.04);
            }
            let v = norm_or(t - o, fwd);
            self.bolts.push(Bolt {
                p: o,
                o,
                v,
                speed: w * speed,
                life: 3.0,
                unit,
                weapon,
                miss,
                centre,
                best: f32::MAX,
                shown: false,
                vid,
                n,
                quiet: k > 0,
                t0: self.sim + gap * k as f32,
                started: false,
                passed: false,
                leak: 0.0,
                rem: None,
                // fired from inside the Aegis: the bubble lets it out
                aegis_done: from_you,
                pre_aegis: false,
                from_you,
                travel: 0.0,
                cast: None,
                color: Vec3::from_array(base) * dim,
                half_width: w * radius * 2.0,
                length: w * length,
                trail: None,
            });
        }
    }

    fn cast_shield(&self, b: &Bolt) -> Option<(f32, Vec3)> {
        let u = &self.units[b.unit];
        let inv = u.model.inverse();
        let (o, d) = (inv.transform_point3(b.p), inv.transform_vector3(b.v));
        ray_tris(o, d, &u.asset.shell_tris).map(|(t, n)| (b.travel + t, norm_or(u.model.transform_vector3(n), -b.v)))
    }

    pub(super) fn cast_ship(&self, b: &Bolt) -> Option<f32> {
        let u = &self.units[b.unit];
        let inv = u.model.inverse();
        let (o, d) = (inv.transform_point3(b.p), inv.transform_vector3(b.v));
        ray_tris(o, d, &u.asset.ship_tris).map(|(t, _)| b.travel + t)
    }

    fn shield_active(&self, b: &Bolt) -> bool {
        if b.passed {
            return false;
        }
        if b.unit == 0 {
            !(self.aegis_up() || b.aegis_done || matches!(self.state, State::Down | State::Breaking))
        } else {
            true
        }
    }

    pub(super) fn step_bolts(&mut self, ctx: &mut SystemCtx, dt: f32) {
        let mut bolts = std::mem::take(&mut self.bolts);
        let mut keep = Vec::with_capacity(bolts.len());
        for mut b in bolts.drain(..) {
            if self.sim < b.t0 {
                keep.push(b);
                continue;
            }
            if !b.started {
                if dt <= 0.0 {
                    keep.push(b);
                    continue;
                }
                b.started = true;
                self.launch(ctx, &mut b);
            }
            if self.step_bolt(ctx, &mut b, dt) {
                keep.push(b);
            } else if let Some(e) = b.trail.take() {
                let _ = ctx.world.despawn(e);
            }
        }
        // shots fired while stepping (none today) stay queued
        keep.append(&mut self.bolts);
        self.bolts = keep;
    }

    fn launch(&mut self, ctx: &mut SystemCtx, b: &mut Bolt) {
        let w = &WEAPONS[b.weapon];
        let volume = match w.kind {
            WeaponKind::Siphon => 0.4,
            WeaponKind::Laser => {
                if self.s.view_self {
                    0.4
                } else {
                    0.3
                }
            }
            _ => 0.45,
        };
        self.sfx(ctx, w.sound, b.o, volume);
        if matches!(w.kind, WeaponKind::Rocket | WeaponKind::Blast) {
            let e = ctx.world.spawn((Transform::from_xyz(b.p.x, b.p.y, b.p.z),));
            ctx.spawn_effect(builtin::MISSILE_TRAIL, EffectSpawn::at(Vec3::ZERO).follow(e));
            b.trail = Some(e);
        }
    }

    /// Advance one bolt; false when it is finished.
    fn step_bolt(&mut self, ctx: &mut SystemCtx, b: &mut Bolt, dt: f32) -> bool {
        let step = b.speed * dt;
        let p1 = b.p + b.v * step;
        let unit = b.unit;
        if b.miss {
            if self.aegis_up()
                && !b.aegis_done
                && let Some(mp) = self.aegis_hit(b, b.p, p1)
            {
                if !b.quiet {
                    self.sfx(ctx, "dodge", mp, 0.5);
                    self.float_text("Miss", unit);
                }
                return false;
            }
            let d = p1.distance(b.centre);
            if !b.shown && d > b.best {
                b.shown = true;
                b.life = b.life.min(0.1);
                if !b.quiet {
                    self.sfx(ctx, "dodge", b.p, 0.5);
                    self.float_text("Miss", unit);
                }
            }
            b.best = b.best.min(d);
            b.p = p1;
            b.travel += step;
            b.life -= dt;
            return b.life > 0.0;
        }
        if let Some(ap) = self.aegis_hit(b, b.p, p1) {
            match self.aegis_on_hit(ctx, b, ap) {
                AegisResult::Stop => return false,
                AegisResult::Relay => {
                    b.p = ap;
                    b.travel = 0.0;
                    b.v = norm_or(self.units[unit].pos - ap, b.v);
                    let shield = self.cast_shield(b).filter(|_| self.shield_active(b));
                    match shield {
                        Some((t, n)) => {
                            let point = ap + b.v * t;
                            self.on_hit(ctx, b, point, true, Some(n));
                        }
                        None => {
                            if let Some(t) = self.cast_ship(b) {
                                let point = ap + b.v * t;
                                self.on_hit(ctx, b, point, false, None);
                            }
                        }
                    }
                    return false;
                }
                AegisResult::Go => {
                    b.travel += ap.distance(b.p) + self.world_len * 0.003;
                    b.p = ap + b.v * (self.world_len * 0.003);
                    b.cast = None;
                    return true;
                }
            }
        }
        // near the target: one ray against its envelope, then against the hull when needed
        let u = &self.units[unit];
        let near = p1.distance(u.pos) < u.bound() * 1.3 + step;
        if near && b.cast.is_none() {
            b.cast = Some(Cast {
                shield: self.cast_shield(b),
                hull: None,
            });
        }
        let end = b.travel + step;
        if let Some(mut cast) = b.cast {
            let active = self.shield_active(b);
            if active
                && let Some((t, n)) = cast.shield
                && t >= b.travel - 1e-3
                && t <= end
            {
                let point = b.o_at(t);
                let go_on = self.on_hit(ctx, b, point, true, Some(n));
                if !go_on {
                    return false;
                }
                let skip = self.world_len * 0.003;
                b.p = point + b.v * skip;
                b.travel = t + skip;
                b.cast = Some(Cast {
                    shield: None,
                    hull: None,
                });
                self.move_trail(ctx, b);
                return true;
            }
            if !active {
                if cast.hull.is_none() {
                    cast.hull = Some(self.cast_ship(b));
                    b.cast = Some(cast);
                }
                if let Some(Some(t)) = cast.hull
                    && t <= end
                {
                    let point = b.o_at(t);
                    self.on_hit(ctx, b, point, false, None);
                    return false;
                }
            }
        }
        b.p = p1;
        b.travel = end;
        b.life -= dt;
        self.move_trail(ctx, b);
        b.life > 0.0
    }

    fn move_trail(&self, ctx: &mut SystemCtx, b: &Bolt) {
        if let Some(e) = b.trail
            && let Ok(mut t) = ctx.world.get::<&mut Transform>(e)
        {
            t.translation = b.p;
        }
    }

    pub(super) fn add_impact(&mut self, unit: usize, it: Impact) {
        let list = &mut self.units[unit].impacts;
        list.push(it);
        while list.len() > MAX_IMPACTS {
            list.remove(0);
        }
    }

    /// A shield impact on `unit`; the share of the hit that reaches the hull.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn impact(
        &mut self,
        ctx: &mut SystemCtx,
        unit: usize,
        point: Vec3,
        s: f32,
        leak: f32,
        kind: f32,
        w: f32,
        share: f32,
        vid: u64,
    ) -> f32 {
        let local = self.units[unit].model.inverse().transform_point3(point);
        let t = self.sim;
        self.add_impact(
            unit,
            Impact {
                p: local,
                t,
                s,
                leak,
                kind,
                w,
                vid,
            },
        );
        if unit != 0 {
            return leak;
        }
        // a volley is one hit: it wears the shield once
        let first = vid == 0 || !self.worn.contains(&vid);
        if vid != 0 && first {
            self.worn.push_back(vid);
            if self.worn.len() > 64 {
                self.worn.pop_front();
            }
        }
        let mut through = leak;
        if self.s.wear && self.state == State::Up && share > 0.0 && first {
            let want = 7.0 * share;
            let took = self.s.pct.min(want);
            self.s.pct = (self.s.pct - want).max(0.0);
            if kind != 1.0 {
                through = (through + share * (want - took) / want).min(1.0);
                if let Some(last) = self.units[0].impacts.last_mut() {
                    last.leak = last.leak.max(through);
                }
            }
            if self.s.pct <= 0.0 {
                for m in &mut self.units[0].impacts {
                    if m.vid == vid || m.t == t {
                        m.s = -m.s.abs();
                    }
                }
                self.sfx(ctx, "shield_buff_off", point, 0.9);
                self.break_shield(Some(local));
            }
        }
        through
    }
}
