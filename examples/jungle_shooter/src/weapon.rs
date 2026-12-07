//! The rifle in your hands (a model parented to the camera), its shots, tracers and the
//! grenades.

use crate::collide::{Solids, Surface};
use crate::materials::{Mat, Materials};
use crate::mesh::{Mesh, WHITE};
use crate::session::Session;
use crate::sound::Cue;
use crate::world::Level;
use space3d::particles::prelude::*;
use space3d::prelude::*;
use space3d::render::ShadowMode;

pub const MAGAZINE: u32 = 30;
pub const GRENADES: u32 = 4;
const RELOAD: f32 = 1.5;
const INTERVAL: f32 = 0.095;
const TRACERS: usize = 10;
const BLAST: f32 = 7.5;

const HIP: Vec3 = Vec3::new(0.19, -0.19, -0.40);
const AIMED: Vec3 = Vec3::new(0.0, -0.1085, -0.30);
/// The muzzle in the rifle's own space.
const MUZZLE: Vec3 = Vec3::new(0.0, 0.012, -0.66);

struct Grenade {
    entity: Entity,
    position: Vec3,
    velocity: Vec3,
    fuse: f32,
}

struct Tracer {
    entity: Entity,
    life: f32,
}

pub struct Weapon {
    pub ammo: u32,
    /// Seconds of reload left.
    pub reloading: f32,
    pub grenades: u32,
    cooldown: f32,
    /// Spread from firing, 0..1.
    pub heat: f32,
    /// 0 at the hip, 1 down the sights.
    pub aim: f32,
    kick: f32,
    /// The view's climb from recoil, radians.
    pub climb: f32,
    sway: Vec2,
    lowered: f32,
    rig: Entity,
    tracers: Vec<Tracer>,
    next_tracer: usize,
    thrown: Vec<Grenade>,
    grenade_mesh: MeshHandle,
    grenade_material: Material,
    /// Next grenade recharge.
    recharge: f32,
}

/// Builds the rifle and the hands as children of `camera`.
pub fn spawn(ctx: &mut SystemCtx, camera: Entity, materials: &Materials) -> Weapon {
    let mut steel = materials.get(Mat::Metal);
    steel.base_color = Vec4::new(0.16, 0.17, 0.18, 1.0);
    steel.shadows = ShadowMode::ReceiveOnly;
    let mut body = materials.get(Mat::Metal);
    body.base_color = Vec4::new(0.24, 0.30, 0.17, 1.0);
    body.shadows = ShadowMode::ReceiveOnly;
    let glove = Material::color(Vec4::new(0.022, 0.026, 0.018, 1.0))
        .with_metallic_roughness(0.0, 0.8)
        .with_shadows(ShadowMode::ReceiveOnly);
    let sleeve = Material::color(Vec4::new(0.045, 0.062, 0.028, 1.0))
        .with_metallic_roughness(0.0, 0.92)
        .with_shadows(ShadowMode::ReceiveOnly);
    let dot = Material::unlit(Vec4::new(9.0, 0.5, 0.25, 1.0));
    let strip = Material::unlit(Vec4::new(0.2, 2.6, 3.0, 1.0));

    let mut dark = Mesh::new();
    let mut green = Mesh::new();
    let mut black = Mesh::new();
    let mut cloth = Mesh::new();
    let mut red = Mesh::new();
    let mut cyan = Mesh::new();
    let block = |m: &mut Mesh, c: [f32; 3], h: [f32; 3], tilt: f32| {
        m.oriented_box(Vec3::from(c), Vec3::from(h), Quat::from_rotation_x(tilt), 0.4, WHITE);
    };
    // Receiver, handguard and stock.
    block(&mut green, [0.0, 0.0, -0.12], [0.028, 0.040, 0.15], 0.0);
    block(&mut dark, [0.0, 0.044, -0.14], [0.017, 0.007, 0.17], 0.0);
    block(&mut green, [0.0, -0.004, -0.38], [0.025, 0.029, 0.11], 0.0);
    for k in 0..5 {
        block(
            &mut dark,
            [0.0, -0.004, -0.30 - 0.04 * k as f32],
            [0.027, 0.012, 0.006],
            0.0,
        );
    }
    block(&mut green, [0.0, -0.016, 0.10], [0.022, 0.035, 0.075], 0.0);
    block(&mut dark, [0.0, -0.028, 0.185], [0.024, 0.055, 0.013], 0.0);
    // Grip, magazine, trigger guard.
    block(&mut dark, [0.0, -0.079, -0.01], [0.016, 0.045, 0.021], 0.35);
    block(&mut dark, [0.0, -0.095, -0.15], [0.017, 0.066, 0.033], -0.2);
    block(&mut dark, [0.0, -0.050, -0.065], [0.006, 0.004, 0.034], 0.0);
    // Barrel and muzzle brake.
    dark.tube(
        &[Vec3::new(0.0, 0.012, -0.46), Vec3::new(0.0, 0.012, -0.64)],
        &[0.011, 0.011],
        10,
        1.0,
        0.2,
        |_, _| WHITE,
    );
    dark.tube(
        &[Vec3::new(0.0, 0.012, -0.61), Vec3::new(0.0, 0.012, -0.66)],
        &[0.017, 0.017],
        10,
        1.0,
        0.2,
        |_, _| WHITE,
    );
    // The sight: a squared ring with a dot in it, and a front post.
    for (c, h) in [
        ([0.0, 0.088, -0.07], [0.028, 0.003, 0.006]),
        ([-0.026, 0.070, -0.07], [0.003, 0.019, 0.006]),
        ([0.026, 0.070, -0.07], [0.003, 0.019, 0.006]),
        ([0.0, 0.055, -0.07], [0.018, 0.006, 0.022]),
    ] {
        block(&mut dark, c, h, 0.0);
    }
    red.ellipsoid(Vec3::new(0.0, 0.1085 - 0.035, -0.07), Vec3::splat(0.0014), 8, 4, WHITE);
    for side in [-1.0, 1.0] {
        block(&mut cyan, [side * 0.0292, 0.008, -0.11], [0.0008, 0.004, 0.085], 0.0);
    }
    // Hands and forearms.
    for (hand, elbow) in [
        (Vec3::new(0.012, -0.085, 0.0), Vec3::new(0.13, -0.24, 0.30)),
        (Vec3::new(-0.008, -0.048, -0.36), Vec3::new(-0.22, -0.23, 0.12)),
    ] {
        black.ellipsoid(hand, Vec3::new(0.038, 0.033, 0.050), 12, 8, WHITE);
        for k in 0..3 {
            black.ellipsoid(
                hand + Vec3::new(-0.024, 0.014 - 0.017 * k as f32, -0.022),
                Vec3::new(0.016, 0.0095, 0.028),
                8,
                6,
                WHITE,
            );
        }
        let wrist = hand.lerp(elbow, 0.16);
        black.tube(&[hand, wrist], &[0.030, 0.034], 10, 1.0, 0.2, |_, _| WHITE);
        cloth.tube(&[wrist, elbow], &[0.040, 0.060], 12, 1.0, 0.3, |_, _| WHITE);
    }

    let rig = ctx
        .world
        .spawn((Name("rifle".into()), Transform::from_translation(HIP), Parent(camera)));
    for (mesh, material) in [
        (dark, steel),
        (green, body),
        (black, glove),
        (cloth, sleeve),
        (red, dot),
        (cyan, strip),
    ] {
        let mesh = ctx.resources.expect_mut::<RenderAssets>().add_mesh(mesh.finish());
        ctx.world
            .spawn((Transform::IDENTITY, Mesh3d(mesh), material, Parent(rig)));
    }

    // Tracers: a thin spear, one metre long, reused.
    let mut spear = Mesh::new();
    spear.tube(
        &[Vec3::ZERO, Vec3::new(0.0, 0.0, -0.5), Vec3::new(0.0, 0.0, -1.0)],
        &[0.001, 0.011, 0.001],
        5,
        1.0,
        1.0,
        |_, _| WHITE,
    );
    let spear = ctx.resources.expect_mut::<RenderAssets>().add_mesh(spear.finish());
    let glow = Material::additive(Vec4::new(7.0, 4.2, 1.6, 1.0));
    let hidden = Transform::from_xyz(0.0, -80.0, 0.0).with_scale(Vec3::ZERO);
    let tracers = (0..TRACERS)
        .map(|_| Tracer {
            entity: ctx.world.spawn((hidden, Mesh3d(spear), glow.clone())),
            life: 0.0,
        })
        .collect();

    let mut shell = Mesh::new();
    shell.ellipsoid(Vec3::ZERO, Vec3::new(0.07, 0.09, 0.07), 12, 8, WHITE);
    shell.cuboid(Vec3::new(0.0, 0.095, 0.0), Vec3::new(0.025, 0.02, 0.025), 0.2, WHITE);
    let grenade_mesh = ctx.resources.expect_mut::<RenderAssets>().add_mesh(shell.finish());
    let grenade_material = Material::color(Vec4::new(0.06, 0.12, 0.05, 1.0))
        .with_metallic_roughness(0.4, 0.4)
        .with_emissive(Vec3::new(0.12, 0.45, 0.1));

    Weapon {
        ammo: MAGAZINE,
        reloading: 0.0,
        grenades: GRENADES,
        cooldown: 0.0,
        heat: 0.0,
        aim: 0.0,
        kick: 0.0,
        climb: 0.0,
        sway: Vec2::ZERO,
        lowered: 0.0,
        rig,
        tracers,
        next_tracer: 0,
        thrown: Vec::new(),
        grenade_mesh,
        grenade_material,
        recharge: 0.0,
    }
}

impl Weapon {
    pub fn reset(&mut self, world: &mut World) {
        self.ammo = MAGAZINE;
        self.reloading = 0.0;
        self.grenades = GRENADES;
        self.heat = 0.0;
        self.climb = 0.0;
        for g in self.thrown.drain(..) {
            let _ = world.despawn(g.entity);
        }
    }

    /// Puts the rifle away (for pictures and the cards).
    pub fn show(&self, world: &mut World, visible: bool) {
        if let Ok(mut t) = world.get::<&mut Transform>(self.rig) {
            t.scale = if visible { Vec3::ONE } else { Vec3::ZERO };
        }
    }

    /// The cone a shot may leave in, radians.
    pub fn spread(&self, moving: f32) -> f32 {
        let base = 0.017 + (0.0016 - 0.017) * self.aim;
        base + self.heat * 0.03 * (1.0 - self.aim * 0.7) + moving * 0.012 * (1.0 - self.aim * 0.6)
    }

    /// The rifle's place this frame; `mouse` is this frame's movement.
    pub fn present(&mut self, world: &mut World, dt: f32, mouse: Vec2, gait: f32, stride: f32, sprinting: bool) {
        let k = (dt * 12.0).min(1.0);
        self.sway += (-mouse.clamp_length_max(60.0) * 0.00022 - self.sway) * k;
        let down = if self.reloading > 0.0 {
            (self.reloading / RELOAD * std::f32::consts::PI)
                .sin()
                .max(0.0)
                .powf(0.5)
        } else {
            0.0
        };
        let run = if sprinting { 1.0 } else { 0.0 };
        self.lowered += (run - self.lowered) * (dt * 9.0).min(1.0);
        let phase = stride * std::f32::consts::PI;
        let steady = 1.0 - self.aim * 0.85;
        let bob = Vec3::new(phase.sin() * 0.008, -(phase.cos().abs()) * 0.007, 0.0) * gait * steady;
        let position = HIP.lerp(AIMED, self.aim)
            + bob
            + Vec3::new(self.sway.x, -self.sway.y, 0.0) * steady
            + Vec3::new(0.0, -down * 0.11, self.kick * 0.055)
            + Vec3::new(-0.05, -0.04, 0.05) * self.lowered;
        let rotation = Quat::from_euler(
            EulerRot::YXZ,
            self.sway.x * 1.4 * steady + 0.55 * self.lowered + 0.025 * steady,
            self.kick * 0.075 - down * 0.55 - self.sway.y * steady - 0.25 * self.lowered,
            down * 0.5 + self.sway.x * steady,
        );
        if let Ok(mut t) = world.get::<&mut Transform>(self.rig) {
            t.translation = position;
            t.rotation = rotation;
        }
    }

    fn muzzle(&self, world: &World, view: &Transform) -> Vec3 {
        let local = world
            .get::<&Transform>(self.rig)
            .map_or(HIP, |t| t.translation + t.rotation * MUZZLE);
        view.translation + view.rotation * local
    }

    fn tracer(&mut self, world: &mut World, from: Vec3, to: Vec3) {
        let n = self.next_tracer % self.tracers.len();
        self.next_tracer += 1;
        let tracer = &mut self.tracers[n];
        tracer.life = 0.045;
        let d = to - from;
        let length = d.length();
        let dir = d / length.max(0.001);
        // A streak part of the way there reads as speed.
        let streak = length.min(9.0);
        if let Ok(mut t) = world.get::<&mut Transform>(tracer.entity) {
            t.translation = from + dir * (length - streak).max(0.0) * 0.35;
            t.rotation = Quat::from_rotation_arc(Vec3::NEG_Z, dir);
            t.scale = Vec3::new(1.0, 1.0, streak);
        }
    }
}

/// One shot along the view.
fn fire(s: &mut Session, solids: &Solids, ctx: &mut SystemCtx, view: &Transform) {
    s.weapon.ammo -= 1;
    s.weapon.cooldown = INTERVAL;
    let moving = (Vec2::new(s.player.velocity.x, s.player.velocity.z).length() / 6.0).min(1.0);
    let spread = s.weapon.spread(moving);
    let look = view.rotation * Vec3::NEG_Z;
    let side = view.rotation * Vec3::X;
    let up = view.rotation * Vec3::Y;
    let (a, r) = (s.rng.angle(), s.rng.f().sqrt() * spread);
    let dir = (look + side * (a.cos() * r) + up * (a.sin() * r)).normalize();
    let origin = view.translation;
    let wall = solids.cast(origin, dir, 160.0);
    let reach = wall.map_or(160.0, |h| h.t);
    let muzzle = s.weapon.muzzle(ctx.world, view);

    let end = if let Some((index, t, eye)) = s.horde.hit(origin, dir, reach) {
        let point = origin + dir * t;
        let damage = if eye { 2.5 } else { 1.0 };
        let killed = s.horde.damage(index, damage, dir);
        s.feedback.hit = if eye { 0.2 } else { 0.13 };
        if killed {
            s.feedback.kill = 0.35;
        }
        let effect = s.fx.impact(Surface::Metal);
        ctx.spawn_effect(effect, EffectSpawn::at(point).facing(-dir));
        s.sound(ctx, Cue::Tick, if eye { 0.8 } else { 0.45 });
        point
    } else if let Some(hit) = wall {
        let effect = s.fx.impact(hit.surface);
        let at = hit.point + hit.normal * 0.03;
        ctx.spawn_effect(effect, EffectSpawn::at(at).facing(hit.normal));
        hit.point
    } else {
        origin + dir * reach
    };

    let flash = s.fx.muzzle;
    ctx.spawn_effect(flash, EffectSpawn::at(muzzle).facing(dir));
    s.weapon.tracer(ctx.world, muzzle, end);
    s.sound(ctx, Cue::Shot, 0.5);
    s.weapon.kick = (s.weapon.kick + 0.55).min(1.0);
    s.weapon.heat = (s.weapon.heat + 0.14).min(1.0);
    let climb = 0.0095 * (1.0 - s.weapon.aim * 0.45);
    s.weapon.climb += climb;
    s.player.yaw += s.rng.range(-0.0035, 0.0035);
}

/// What a grenade does where it lies.
fn explode(s: &mut Session, solids: &Solids, ctx: &mut SystemCtx, at: Vec3) {
    let effect = s.fx.blast;
    ctx.spawn_effect(effect, EffectSpawn::at(at));
    s.sound_at(ctx, Cue::Blast, 2.6, at);
    s.blast_horde(solids, at, BLAST);
    let eye = s.player.eye();
    let d = eye.distance(at);
    s.player.shake = (s.player.shake + (1.0 - d / 30.0).max(0.0) * 0.6).min(0.8);
    if d < 5.5 && solids.sees(at + Vec3::Y * 0.3, eye) {
        s.hurt(ctx, 45.0 * (1.0 - d / 5.5), at);
    }
}

impl Session {
    /// Everything of the horde within a blast that it can see is hurt by it.
    fn blast_horde(&mut self, solids: &Solids, at: Vec3, radius: f32) {
        let mut hits = Vec::new();
        for (i, e) in self.horde.enemies.iter().enumerate() {
            let d = e.position.distance(at);
            if d < radius && solids.sees(at + Vec3::Y * 0.4, e.position) {
                hits.push((
                    i,
                    14.0 * (1.0 - d / radius * 0.75),
                    (e.position - at).normalize_or(Vec3::Y),
                ));
            }
        }
        for (i, damage, dir) in hits {
            if self.horde.damage(i, damage, dir) {
                self.feedback.kill = 0.35;
            }
            self.feedback.hit = 0.2;
        }
    }
}

/// One fixed step of the rifle and the grenades. `view` is the camera.
pub fn step(s: &mut Session, level: &Level, ctx: &mut SystemCtx, view: &Transform, dt: f32) {
    let w = &mut s.weapon;
    w.cooldown -= dt;
    w.heat = (w.heat - dt * 1.8).max(0.0);
    w.kick *= 1.0 - (dt * 14.0).min(1.0);
    let settle = w.climb * (dt * 7.0).min(1.0);
    w.climb -= settle;
    // Part of the climb stays: the muzzle has to be pulled down.
    s.player.pitch = (s.player.pitch + settle * 0.25).min(1.5);
    let target = if s.intent.aim && w.reloading <= 0.0 && !s.player.sprinting {
        1.0
    } else {
        0.0
    };
    w.aim += (target - w.aim) * (dt * 13.0).min(1.0);

    if w.reloading > 0.0 {
        w.reloading -= dt;
        if w.reloading <= 0.0 {
            w.ammo = MAGAZINE;
        }
    } else if s.intent.reload && w.ammo < MAGAZINE {
        w.reloading = RELOAD;
        s.sound(ctx, Cue::Reload, 0.6);
    }
    if s.intent.fire && s.weapon.cooldown <= 0.0 && s.weapon.reloading <= 0.0 && !s.player.sprinting {
        if s.weapon.ammo == 0 {
            s.sound(ctx, Cue::Empty, 0.6);
            s.weapon.reloading = RELOAD;
            s.sound(ctx, Cue::Reload, 0.6);
        } else {
            fire(s, &level.solids, ctx, view);
        }
    }

    // Grenades come back slowly.
    if s.weapon.grenades < GRENADES {
        s.weapon.recharge += dt;
        if s.weapon.recharge > 14.0 {
            s.weapon.recharge = 0.0;
            s.weapon.grenades += 1;
        }
    }
    if s.intent.grenade && s.weapon.grenades > 0 {
        s.weapon.grenades -= 1;
        let look = view.rotation * Vec3::NEG_Z;
        let position = view.translation + look * 0.5 - Vec3::Y * 0.15;
        let entity = ctx.world.spawn((
            Transform::from_translation(position),
            Mesh3d(s.weapon.grenade_mesh),
            s.weapon.grenade_material.clone(),
        ));
        s.weapon.thrown.push(Grenade {
            entity,
            position,
            velocity: look * 17.0 + Vec3::Y * 3.2 + s.player.velocity * 0.6,
            fuse: 1.7,
        });
    }

    let mut burst = Vec::new();
    for g in &mut s.weapon.thrown {
        g.fuse -= dt;
        g.velocity.y -= 16.0 * dt;
        let step = g.velocity * dt;
        let length = step.length();
        if let Some(hit) = level.solids.cast(g.position, step, length + 0.09) {
            let into = g.velocity.dot(hit.normal);
            if into < 0.0 {
                g.velocity -= hit.normal * into * 1.45;
                g.velocity *= if hit.surface == Surface::Water { 0.2 } else { 0.68 };
            }
            g.position = hit.point + hit.normal * 0.09;
        } else {
            g.position += step;
        }
        if let Ok(mut t) = ctx.world.get::<&mut Transform>(g.entity) {
            t.translation = g.position;
            t.rotation *= Quat::from_rotation_x(g.velocity.length() * dt * 1.3);
        }
        if g.fuse <= 0.0 {
            burst.push(g.position);
        }
    }
    let mut gone = Vec::new();
    s.weapon.thrown.retain(|g| {
        if g.fuse <= 0.0 {
            gone.push(g.entity);
        }
        g.fuse > 0.0
    });
    for e in gone {
        let _ = ctx.world.despawn(e);
    }
    for at in burst {
        explode(s, &level.solids, ctx, at);
    }

    for t in &mut s.weapon.tracers {
        if t.life > 0.0 {
            t.life -= dt;
            if t.life <= 0.0
                && let Ok(mut transform) = ctx.world.get::<&mut Transform>(t.entity)
            {
                transform.scale = Vec3::ZERO;
            }
        }
    }
}
