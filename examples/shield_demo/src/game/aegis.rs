//! Group shield deployment, collision, wear, breakage and retraction.

use super::*;

impl Game {
    fn aegis_fatigue(&self) -> f32 {
        if self.s.aegis_cooldown == 5.0 {
            3.0
        } else {
            AEGIS_FATIGUE
        }
    }

    fn aegis_give_back(&mut self) {
        self.s.pct = if self.s.wear {
            self.aegis.reserve.min(100.0)
        } else {
            self.aegis.pct_before
        };
        self.aegis.reserve = 0.0;
        if self.s.pct > 0.0 {
            self.state = State::Restoring;
            self.state_t = self.sim;
        } else {
            self.state = State::Down;
            self.state_t = self.sim;
            self.last_hit = self.sim;
        }
    }

    fn aegis_reset(&mut self) {
        self.aegis.state = AegisState::Off;
        self.aegis.impacts.clear();
        self.aegis.brk = None;
    }

    pub(super) fn aegis_cancel(&mut self) {
        if self.aegis_up() {
            self.aegis_give_back();
        }
        self.aegis_reset();
    }

    /// Why the Aegis can't start now, if so.
    pub fn aegis_refusal(&self) -> Option<String> {
        let t = |fr: &str, en: &str| {
            Some(if self.s.lang == Lang::Fr {
                fr.to_string()
            } else {
                en.to_string()
            })
        };
        match self.aegis.state {
            AegisState::Deploy | AegisState::On => return t("L'Égide est déjà déployée.", "The Aegis is already up."),
            AegisState::Retract => return t("L'Égide se termine.", "The Aegis is ending."),
            AegisState::Break => return t("L'Égide vient d'éclater.", "The Aegis just burst."),
            AegisState::Off => {}
        }
        if !self.is_ship(self.main_hull()) {
            return t(
                "Un mob ne porte pas l'Égide : choisissez un vaisseau de joueur.",
                "A mob can't carry the Aegis: pick a player ship.",
            );
        }
        if !self.s.multi || self.ally_index().is_none() {
            return t(
                "Aucun allié à couvrir : passez la scène « À plusieurs ».",
                "No ally to cover: switch the scene to Multiplayer.",
            );
        }
        if self.sim < self.aegis.cd_end {
            let s = (self.aegis.cd_end - self.sim).ceil();
            return Some(match self.s.lang {
                Lang::Fr => format!("Recharge : encore {s:.0} s."),
                Lang::En => format!("Cooldown: {s:.0} s left."),
            });
        }
        if self.sim < self.aegis.fatigue_end {
            let s = (self.aegis.fatigue_end - self.sim).ceil();
            return Some(match self.s.lang {
                Lang::Fr => format!("Fatigue : encore {s:.0} s."),
                Lang::En => format!("Fatigue: {s:.0} s left."),
            });
        }
        if self.state != State::Up {
            return t(
                "Votre bouclier est tombé ou en train de revenir.",
                "Your shield is down or coming back.",
            );
        }
        if self.s.pct <= 0.0 {
            return t("Votre bouclier est vide.", "Your shield is empty.");
        }
        None
    }

    fn aegis_fit(&mut self) {
        let Some(ally) = self.ally_index() else { return };
        let (main, a) = (&self.units[0], &self.units[ally]);
        let ext = a.flat_radius();
        let rxz = (a.pos.length() + ext * 1.25).max(main.flat_radius() * 1.6);
        let ry = (rxz * 0.35)
            .max(a.asset.radii.y * a.s * MARGIN * 1.3)
            .max(main.asset.radii.y * main.s * MARGIN * 1.3);
        self.aegis.radii = Vec3::new(rxz, ry, rxz);
    }

    pub fn aegis_deploy(&mut self, ctx: &mut SystemCtx) {
        if self.units.is_empty() {
            return;
        }
        if let Some(why) = self.aegis_refusal() {
            self.aegis.message = format!("{} {why}", self.tr("Refusé :", "Refused:"));
            self.aegis.message_t = self.sim;
            return;
        }
        self.aegis_fit();
        let a = &mut self.aegis;
        a.pct_before = self.s.pct;
        a.full = self.s.pct;
        a.reserve = self.s.pct;
        a.state = AegisState::Deploy;
        a.t0 = self.sim;
        a.t_deploy = self.sim;
        a.cd_end = self.sim + self.s.aegis_cooldown;
        a.impacts.clear();
        a.brk = None;
        a.worn.clear();
        a.message.clear();
        let ally = self.ally_index();
        for b in &mut self.bolts {
            if !b.miss && !b.passed && !b.aegis_done && (b.unit == 0 || Some(b.unit) == ally) {
                b.pre_aegis = true;
            }
        }
        self.absorb_for_aegis();
        let p = self.units[0].pos;
        self.sfx(ctx, "shield_buff_on", p, 0.9);
    }

    fn absorb_for_aegis(&mut self) {
        self.aegis.absorb = self.absorb_main();
    }

    fn aegis_scale(&self) -> f32 {
        self.aegis_scale_at(self.sim)
    }

    pub(super) fn aegis_scale_at(&self, now: f32) -> f32 {
        let f0 = self.units[0].flat_radius() / self.aegis.radii.x.max(1e-3);
        let t = now - self.aegis.t0;
        match self.aegis.state {
            AegisState::Deploy => {
                let k = (t / AEGIS_DEPLOY).min(1.0);
                f0 + (1.0 - f0) * (1.0 - (1.0 - k) * (1.0 - k))
            }
            AegisState::Retract => {
                let k = (t / AEGIS_RETRACT).min(1.0);
                1.0 - (1.0 - f0) * k * k
            }
            _ => 1.0,
        }
    }

    pub(super) fn aegis_matrix(&self) -> Mat4 {
        self.aegis_matrix_at(self.sim)
    }

    pub(super) fn aegis_matrix_at(&self, now: f32) -> Mat4 {
        let f = self.aegis_scale_at(now);
        Mat4::from_scale_rotation_translation(Vec3::splat(f), Quat::from_rotation_y(self.spin), self.units[0].pos)
    }

    /// Does this bolt cross the Aegis wall from outside between `p0` and `p1`?
    pub(super) fn aegis_hit(&self, b: &Bolt, p0: Vec3, p1: Vec3) -> Option<Vec3> {
        if !self.aegis_up() || b.aegis_done {
            return None;
        }
        if b.unit != 0 && Some(b.unit) != self.ally_index() {
            return None;
        }
        let r = self.aegis.radii * self.aegis_scale();
        let c = self.units[0].pos;
        let delta = p1 - p0;
        let len = delta.length();
        if len < 1e-6 {
            return None;
        }
        let dir = delta / len;
        let (o, d) = ((p0 - c) / r, dir / r);
        let (qa, qb, qc) = (d.dot(d), 2.0 * o.dot(d), o.dot(o) - 1.0);
        if qc <= 0.0 {
            // started inside: not stopped; already in flight at deployment: the wall sweeps it
            return b.pre_aegis.then_some(p0);
        }
        let disc = qb * qb - 4.0 * qa * qc;
        if disc < 0.0 {
            return None;
        }
        let t = (-qb - disc.sqrt()) / (2.0 * qa);
        (t >= 0.0 && t <= len).then(|| p0 + dir * t)
    }

    pub(super) fn aegis_on_hit(&mut self, ctx: &mut SystemCtx, b: &mut Bolt, point: Vec3) -> AegisResult {
        let w = &WEAPONS[b.weapon];
        let local = self.aegis_matrix().inverse().transform_point3(point);
        b.aegis_done = true;
        if b.unit == 0 {
            self.last_hit = self.sim;
        }
        let color = self.main_color();
        self.hit_light(point, true, color, 1.0);
        let t = self.sim;
        let add = |g: &mut Game, s: f32, leak: f32, kind: f32, w: f32| {
            g.aegis.impacts.push(Impact {
                p: local,
                t,
                s,
                leak,
                kind,
                w,
                vid: 0,
            });
            while g.aegis.impacts.len() > MAX_IMPACTS {
                g.aegis.impacts.remove(0);
            }
        };
        if w.kind == WeaponKind::Siphon {
            let delay = 0.5 * self.s.wave_life;
            add(self, 0.9, 0.0, 1.0, delay);
            self.aegis_wear(b.vid, 1.0);
            self.sfx(ctx, "hit_shield", point, 0.55);
            self.siphon_packets(point, b.o, 0, delay, None);
            if self.aegis.reserve <= 0.0 {
                self.aegis_break(ctx, local);
            }
            return AegisResult::Stop;
        }
        let absorb = self.aegis.absorb;
        let share = if w.kind == WeaponKind::Blast {
            (absorb / 100.0).min(1.0)
        } else {
            self.share_of(absorb, w)
        };
        let over = self.aegis_wear(b.vid, share);
        let rem = (1.0 - share + over).min(1.0);
        if w.kind == WeaponKind::Blast {
            add(self, 1.5, 0.0, 2.0, 3.0);
            self.sparks(point, None, 160, BLAST_COL, 1.6, 1.4);
            ctx.spawn_effect(builtin::EXPLOSION, EffectSpawn::at(point).scale(0.35));
            self.sfx(ctx, "explosion_small", point, 0.85);
        } else {
            let rocket = w.kind == WeaponKind::Rocket;
            add(
                self,
                (0.2 + 0.8 * share) * if rocket { 1.4 } else { 1.0 },
                1.0 - share,
                0.0,
                if rocket { 1.3 } else { 1.0 },
            );
            self.sfx(ctx, "hit_shield", point, 0.7);
            if 1.0 - share > 0.02 {
                let k = if b.n > 1 { 1.0 / (b.n as f32).sqrt() } else { 1.0 };
                let normal = (point - self.units[0].pos) / (self.aegis.radii * self.aegis.radii);
                self.piercing(point, b.v, Some(normal), 1.0 - share, color, k);
            }
        }
        if self.aegis.reserve <= 0.0 {
            self.aegis_break(ctx, local);
        }
        if rem <= 0.02 {
            return AegisResult::Stop;
        }
        b.rem = Some(rem);
        let k = rem.sqrt();
        b.color *= 0.3 + 0.7 * k;
        b.half_width *= 0.45 + 0.55 * k;
        if w.kind == WeaponKind::Blast {
            AegisResult::Relay
        } else {
            AegisResult::Go
        }
    }

    /// A volley wears the reserve once; what the reserve couldn't take goes on to the target.
    fn aegis_wear(&mut self, vid: u64, share: f32) -> f32 {
        if vid != 0 && self.aegis.worn.contains(&vid) {
            return 0.0;
        }
        if vid != 0 {
            self.aegis.worn.push_back(vid);
        }
        let want = 7.0 * share;
        let took = self.aegis.reserve.min(want);
        self.aegis.reserve = (self.aegis.reserve - want).max(0.0);
        self.s.pct = self.aegis.reserve;
        if want > 0.0 {
            self.last_hit = self.sim;
            share * (want - took) / want
        } else {
            0.0
        }
    }

    pub fn aegis_break(&mut self, ctx: &mut SystemCtx, local: Vec3) {
        if matches!(self.aegis.state, AegisState::Off | AegisState::Break) {
            return;
        }
        let matrix = self.aegis_matrix();
        self.aegis.state = AegisState::Break;
        self.aegis.t0 = self.sim;
        self.aegis.fatigue_end = self.sim + self.aegis_fatigue();
        self.aegis.reserve = 0.0;
        if self.s.wear || self.aegis.pct_before <= 0.0 {
            self.s.pct = 0.0;
            self.state = State::Down;
            self.last_hit = self.sim;
        } else {
            self.s.pct = self.aegis.pct_before;
            self.state = State::Restoring;
        }
        self.state_t = self.sim;
        let r = self.aegis.radii;
        let w = self.world_len;
        let speed = (self.s.wave_speed * w * 1.5).max(PI * r.x / BREAK_MAX);
        self.aegis.brk = Some(BreakFx {
            pt: local,
            speed,
            width: w * 0.05,
            dur: PI * r.x / speed,
        });
        let pts: Vec<(Vec3, Vec3)> = (0..2600)
            .map(|k| {
                let u = ((k as f32 * 0.618_034) % 1.0) * 2.0 - 1.0;
                let a = k as f32 * 2.399_963;
                let s = (1.0 - u * u).max(0.0).sqrt();
                let n = Vec3::new(s * a.cos(), u * 0.999, s * a.sin());
                (n * r, norm_or(n / r, n))
            })
            .collect();
        let mean = (r.x + r.y + r.z) / 3.0;
        self.surface_debris(&pts, matrix, local, speed, Some((r, mean)));
        let at = matrix.transform_point3(local);
        self.sfx(ctx, "shield_buff_off", at, 0.9);
    }

    pub(super) fn aegis_step(&mut self, ctx: &mut SystemCtx) {
        let t = self.sim - self.aegis.t0;
        match self.aegis.state {
            AegisState::Deploy if t >= AEGIS_DEPLOY => self.aegis.state = AegisState::On,
            AegisState::On if self.sim - self.aegis.t_deploy >= AEGIS_DUR => {
                self.aegis_give_back();
                self.aegis.state = AegisState::Retract;
                self.aegis.t0 = self.sim;
                self.aegis.fatigue_end = self.sim + self.aegis_fatigue();
                let p = self.units[0].pos;
                self.sfx(ctx, "shield_buff_off", p, 0.4);
            }
            AegisState::Retract if t >= AEGIS_RETRACT => self.aegis_reset(),
            AegisState::Break => {
                let done = self.aegis.brk.as_ref().is_none_or(|b| t >= b.dur + 0.1);
                if done {
                    self.aegis_reset();
                }
            }
            _ => {}
        }
    }
}
