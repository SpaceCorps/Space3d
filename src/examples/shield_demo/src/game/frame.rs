//! State updates, camera movement, controls and command dispatch.

use super::*;

impl Game {
    /// One line of numbers for the automated checks.
    pub fn debug_line(&self) -> String {
        format!(
            "sim={:.2} units={} hits={} state={:?} pct={:.1} aegis={:?} reserve={:.1} R={:.0} bolts={} packets={} particles={} impacts={:?} quality={:?} sounds={} played={} audio={:?} loading={:?}",
            self.sim,
            self.units.len(),
            self.hits,
            self.state,
            self.s.pct,
            self.aegis.state,
            self.aegis.reserve,
            self.aegis.radii.x,
            self.bolts.len(),
            self.packets.len(),
            self.particle_count,
            self.units.iter().map(|u| u.impacts.len()).collect::<Vec<_>>(),
            self.s.quality,
            self.sounds.len(),
            self.sfx_played,
            self.audio_state,
            self.loading_text(),
        )
    }

    /// The Aegis status line of the panel.
    pub fn aegis_text(&self) -> String {
        let fr = self.s.lang == Lang::Fr;
        match self.aegis.state {
            AegisState::Deploy | AegisState::On => {
                let left = (AEGIS_DUR - (self.sim - self.aegis.t_deploy)).max(0.0);
                let share = self.share_of(self.aegis.absorb, self.weapon());
                if fr {
                    format!(
                        "Égide active : votre bouclier étendu tient encore {:.1} % (sur {:.0} %), encore {left:.1} s.\nAbsorption {:.0} % : contre cette arme, la bulle prend {:.0} %.",
                        self.aegis.reserve,
                        self.aegis.full,
                        self.aegis.absorb,
                        share * 100.0
                    )
                } else {
                    format!(
                        "Aegis up: your stretched shield holds {:.1}% (of {:.0}%), {left:.1} s left.\nAbsorbance {:.0}%: against this weapon the bubble takes {:.0}%.",
                        self.aegis.reserve,
                        self.aegis.full,
                        self.aegis.absorb,
                        share * 100.0
                    )
                }
            }
            AegisState::Retract => self
                .tr(
                    "Égide terminée : votre bouclier se resserre autour de vous.",
                    "Aegis over: your shield tightens back around you.",
                )
                .into(),
            AegisState::Break => {
                if self.s.wear {
                    self.tr(
                        "Égide brisée : votre bouclier est tombé.",
                        "Aegis broken: your shield is down.",
                    )
                    .into()
                } else {
                    self.tr(
                        "Égide brisée : sans usure, votre bouclier revient à sa valeur d'avant.",
                        "Aegis broken: without wear, your shield returns to its previous value.",
                    )
                    .into()
                }
            }
            AegisState::Off => {
                if !self.aegis.message.is_empty() && self.sim - self.aegis.message_t < 4.0 {
                    self.aegis.message.clone()
                } else if let Some(why) = self.aegis_refusal() {
                    format!("{} {why}", self.tr("Pas encore :", "Not yet:"))
                } else {
                    self.tr("Prête (bouton ou touche F).", "Ready (button or F key).")
                        .into()
                }
            }
        }
    }

    pub(super) fn step(&mut self, ctx: &mut SystemCtx, dt: f32) {
        self.sim += dt;
        if self.units.is_empty() {
            return;
        }
        if self.s.spin {
            self.spin += dt * 0.18;
        }
        self.update_transforms(ctx);
        if self.s.auto && dt > 0.0 {
            self.next_shot -= dt;
            if self.next_shot <= 0.0 {
                let count = self.units.len();
                let kind = self.weapon().kind;
                let per = if matches!(kind, WeaponKind::Rocket | WeaponKind::Blast) {
                    3.0
                } else {
                    1.0
                };
                let all = self.s.target == Target::All || !self.target_ok();
                let unit = if all {
                    (self.rnd(0.0, count as f32) as usize).min(count - 1)
                } else {
                    self.target_unit()
                };
                self.fire(None, Some(unit));
                let n = if all { count as f32 } else { 1.0 };
                self.next_shot = per / (self.s.rate.max(0.05) * n) * self.rnd(0.7, 1.3);
            }
        }
        self.step_bolts(ctx, dt);
        let sim = self.sim;
        let mut packets = std::mem::take(&mut self.packets);
        // the Aegis went up or down since the drain: your packets go to the shield you have now
        let aegis_up = self.aegis_up();
        for p in &mut packets {
            if let Some(home) = p.home
                && matches!(home, Home::Aegis(_)) != aegis_up
                && let Some(u) = self.units.get(p.unit)
            {
                p.home = Some(self.siphon_home(u.model.transform_point3(p.loc)));
            }
        }
        let mut gains = Vec::new();
        packets.retain(|p| {
            let flying = sim < p.t0 + p.dur;
            if !flying && let (Some(home), Some(n)) = (p.home, p.gain) {
                gains.push((home, n, p.t0 + p.dur));
            }
            flying
        });
        self.packets = packets;
        for (home, n, t) in gains {
            self.siphon_gain(ctx, home, n, t);
        }
        self.aegis_step(ctx);
        if self.state == State::Breaking && self.brk.as_ref().is_none_or(|b| sim - self.state_t > b.dur + 0.1) {
            self.state = State::Down;
            self.state_t = sim;
        }
        if self.s.wear {
            if self.state == State::Down && sim - self.state_t.max(self.last_hit) > self.s.regen {
                self.restore_shield(false);
                let p = self.units[0].pos;
                self.sfx(ctx, "shield_buff_on", p, 0.8);
            }
            if self.state == State::Up && !self.aegis_up() && sim - self.last_hit > self.s.regen && self.s.pct < 100.0 {
                self.s.pct = (self.s.pct + dt * 25.0).min(100.0);
            }
        }
        if self.state == State::Restoring && sim - self.state_t > 0.8 {
            self.state = State::Up;
        }
        self.floats.retain(|f| sim - f.t < 0.95);
    }

    pub(super) fn update_light(&mut self, ctx: &mut SystemCtx) {
        let light = *self.light.get_or_insert_with(|| {
            ctx.world.spawn((
                Transform::IDENTITY,
                PointLight {
                    color: Vec3::ONE,
                    intensity: 0.0,
                    range: 1.0,
                },
            ))
        });
        let age = self.render_t - self.light_t;
        let base = if self.light_shield { 2.5 } else { 4.0 };
        let intensity = if age < 0.4 {
            base * self.light_k * (-age * 10.0).exp()
        } else {
            0.0
        };
        let c = self.light_col;
        let m = c[0].max(c[1]).max(c[2]);
        let color = if !self.light_shield {
            Vec3::new(1.0, 0.5, 0.2)
        } else if m > 1e-6 {
            Vec3::from_array(c) / m
        } else {
            Vec3::ONE
        };
        let range = self.world_len * if self.light_k == 2.0 { 1.8 } else { 1.1 };
        let pos = self.light_pos;
        if let Ok(mut t) = ctx.world.get::<&mut Transform>(light) {
            t.translation = pos;
        }
        if let Ok(mut l) = ctx.world.get::<&mut PointLight>(light) {
            l.color = color;
            l.intensity = intensity * 40.0;
            l.range = range;
        }
    }

    pub(super) fn update_camera(&mut self, ctx: &mut SystemCtx) {
        let window = ctx
            .resources
            .get::<Input>()
            .map_or(Vec2::new(16.0, 9.0), Input::window_size)
            .max(Vec2::ONE);
        let aspect = window.x / window.y;
        let fov = FOV_Y.to_radians();
        let half_v = fov * 0.5;
        let half_h = (half_v.tan() * aspect).atan();
        let w = self.world_len;
        let mut d = w * 3.4;
        if self.units.len() > 1 {
            let span = self.units[1..]
                .iter()
                .map(|u| u.pos.x.abs() + u.flat_radius())
                .fold(0.0, f32::max);
            d = d.max(span * 1.12 / half_h.tan());
        }
        if self.aegis.state != AegisState::Off {
            d = d
                .max(self.aegis.radii.x * 1.1 / half_h.tan())
                .max(self.aegis.radii.x * 1.35 / half_v.tan());
        }
        if self.orbit_dist <= 0.0 {
            self.orbit_dist = d;
        }
        let (yaw, pitch, dist) = if self.s.orbit {
            (self.yaw, self.pitch, self.orbit_dist)
        } else {
            self.orbit_dist = d;
            (0.0, 62f32.to_radians(), d)
        };
        let eye = Vec3::new(yaw.sin() * pitch.cos(), pitch.sin(), yaw.cos() * pitch.cos()) * dist;
        for (t, cam, post) in ctx
            .world
            .query_mut::<(&mut Transform, &mut Camera3d, &mut PostProcess)>()
        {
            *t = Transform::from_xyz(eye.x, eye.y, eye.z).looking_at(Vec3::ZERO, Vec3::Y);
            cam.projection = Projection::Perspective {
                fov_y: fov,
                near: w * 0.05,
                far: w * 200.0,
            };
            post.bloom.intensity = self.s.bloom;
            post.exposure = self.s.exposure;
        }
    }

    /// World-to-clip of the current camera, for the labels.
    pub fn view_proj(&self, ctx: &SystemCtx, aspect: f32) -> Option<Mat4> {
        let mut q = ctx.world.query::<(&Transform, &Camera3d)>();
        let (t, c) = q.iter().next()?;
        Some(c.projection.matrix(aspect) * t.matrix().inverse())
    }

    /// A click in the view fires from that side. Called by the panel, once this frame's
    /// `ui_busy` is known (the pointer can jump from the panel to the view between two frames).
    pub fn pointer(&mut self, ctx: &mut SystemCtx) {
        let Some(input) = ctx.resources.get::<Input>() else {
            return;
        };
        let mouse = input.mouse_position();
        let down = input.mouse_just_pressed(MouseButton::Left);
        let up = input.mouse_just_released(MouseButton::Left);
        if down {
            self.press = mouse;
            self.pressed_on_ui = self.ui_busy;
        }
        if up {
            if let (Some(a), Some(b), false, false) = (self.press, mouse, self.pressed_on_ui, self.ui_busy)
                && a.distance(b) < 6.0
                && !self.units.is_empty()
            {
                let unit = self.target_unit();
                if let Some(angle) = self.click_angle(ctx, b, unit) {
                    self.pending.push(Cmd::Fire(Some(angle), Some(unit)));
                }
            }
            self.press = None;
        }
    }

    fn click_angle(&self, ctx: &SystemCtx, at: Vec2, unit: usize) -> Option<f32> {
        let window = ctx.resources.get::<Input>()?.window_size().max(Vec2::ONE);
        let mut q = ctx.world.query::<(&Transform, &Camera3d)>();
        let (t, c) = q.iter().next()?;
        let ndc = Vec2::new(2.0 * at.x / window.x - 1.0, 1.0 - 2.0 * at.y / window.y);
        let (o, d) =
            space3d::render::unproject_ray(t.matrix().inverse(), c.projection.matrix(window.x / window.y), ndc);
        if d.y.abs() < 1e-5 {
            return None;
        }
        let k = -o.y / d.y;
        if k <= 0.0 {
            return None;
        }
        let p = o + d * k - self.units[unit].pos;
        (p.x * p.x + p.z * p.z > 1e-3).then(|| p.z.atan2(p.x))
    }

    pub(super) fn controls(&mut self, ctx: &mut SystemCtx) {
        let Some(input) = ctx.resources.get::<Input>() else {
            return;
        };
        let (typing, popup_open) = ctx
            .resources
            .get::<space3d::ui::EguiContext>()
            .map_or((false, false), |e| {
                (e.wants_keyboard_input(), egui::Popup::is_any_open(e.ctx()))
            });
        let keys = [
            KeyCode::Space,
            KeyCode::KeyB,
            KeyCode::KeyR,
            KeyCode::KeyF,
            KeyCode::KeyP,
            KeyCode::Digit1,
            KeyCode::Digit2,
            KeyCode::Digit3,
            KeyCode::Digit4,
            KeyCode::Escape,
        ]
        .map(|k| !typing && input.just_pressed(k));
        let held = input.mouse_pressed(MouseButton::Left);
        let delta = input.mouse_delta();
        let wheel = input.wheel_delta().y;
        if self.s.orbit && held && !self.pressed_on_ui {
            self.yaw -= delta.x * 0.006;
            self.pitch = (self.pitch + delta.y * 0.006).clamp(0.1, 1.5);
        }
        if self.s.orbit && !self.ui_busy && wheel != 0.0 {
            self.orbit_dist =
                (self.orbit_dist * (1.0 - wheel * 0.08).clamp(0.5, 1.5)).clamp(self.world_len, self.world_len * 40.0);
        }
        if self.units.is_empty() {
            return;
        }
        for (pressed, cmd) in [
            (keys[0], Cmd::Fire(None, None)),
            (keys[1], Cmd::Break),
            (keys[2], Cmd::Restore),
            (keys[3], Cmd::Aegis),
        ] {
            if pressed {
                self.pending.push(cmd);
            }
        }
        if keys[4] {
            self.s.paused = !self.s.paused;
        }
        for (k, q) in [
            GraphicsQuality::Low,
            GraphicsQuality::Medium,
            GraphicsQuality::High,
            GraphicsQuality::Ultra,
        ]
        .into_iter()
        .enumerate()
        {
            if keys[5 + k] {
                self.s.quality = q;
                self.quality_auto = false;
            }
        }
        // Esc closes an open list first; on the web there is nothing to quit to
        if keys[9] && !popup_open && cfg!(not(target_arch = "wasm32")) {
            ctx.send(AppExit);
        }
    }

    /// Queue a command for the next fixed tick.
    pub fn queue(&mut self, cmd: Cmd) {
        self.pending.push(cmd);
    }

    /// At the start of a fixed tick: the scripted options due at this tick, then the commands.
    pub(super) fn apply_commands(&mut self, ctx: &mut SystemCtx) {
        let tick = self.scene_frames;
        let due = |at: &mut Option<u64>| {
            let hit = at.is_some_and(|f| tick >= f);
            if hit {
                *at = None;
            }
            hit
        };
        if due(&mut self.switch_at)
            && let Some(hull) = config("SHIELD_SWITCH_TO").and_then(|n| hull_index(&n))
        {
            self.s.main = hull;
        }
        if due(&mut self.fire_at) {
            self.pending.push(Cmd::Fire(None, None));
        }
        if due(&mut self.break_at) {
            self.pending.push(Cmd::Break);
        }
        if due(&mut self.aegis_at) {
            self.pending.push(Cmd::Aegis);
        }
        for cmd in std::mem::take(&mut self.pending) {
            match cmd {
                Cmd::Fire(angle, unit) => self.fire(angle, unit),
                Cmd::Break => self.break_button(ctx),
                Cmd::Restore => self.restore_button(ctx),
                Cmd::Aegis => self.aegis_deploy(ctx),
                Cmd::Pct => self.pct_changed(ctx),
            }
        }
    }

    pub fn set_quality(&mut self, q: GraphicsQuality) {
        self.s.quality = q;
        self.quality_auto = false;
    }

    pub(super) fn apply_quality(&mut self, ctx: &mut SystemCtx) {
        let Some(recommended) = ctx.resources.get::<Renderer>().map(GraphicsQuality::recommended_for) else {
            return;
        };
        if self.quality_auto {
            self.quality_auto = false;
            self.s.quality = recommended;
        }
        let q = self.s.quality;
        if self.quality_applied != Some(q) {
            q.apply(ctx.world, ctx.resources);
            ctx.resources.insert(ParticleSettings::for_quality(q));
            self.quality_applied = Some(q);
        }
    }
}
