//! The rifle in your hands (a model parented to the camera), its shots, tracers and the
//! grenades.

use crate::collide::{Solids, Surface};
use crate::materials::{Mat, Materials};
use crate::math::{moved_to, noise3};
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
/// The sight's dot in the rifle's own space.
const SIGHT: Vec3 = Vec3::new(0.0, 0.083, -0.07);
/// Aiming brings the dot onto the view's axis, where the shots go.
const AIMED: Vec3 = Vec3::new(-SIGHT.x, -SIGHT.y, -0.30);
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

/// A rectangle with its corners cut, from `bottom` to `top`, `half` wide either way.
fn chamfered(half: f32, bottom: f32, top: f32, cut: f32) -> [Vec2; 8] {
    [
        Vec2::new(half, bottom + cut),
        Vec2::new(half, top - cut),
        Vec2::new(half - cut, top),
        Vec2::new(cut - half, top),
        Vec2::new(-half, top - cut),
        Vec2::new(-half, bottom + cut),
        Vec2::new(cut - half, bottom),
        Vec2::new(half - cut, bottom),
    ]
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
    let sleeve = Material::color(Vec4::new(0.075, 0.095, 0.045, 1.0))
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
    let at = |y: f32, z: f32| Vec3::new(0.0, y, z);
    // The upper receiver runs level to behind the sight, then drops away under the eye, so
    // that aiming shows no end of it.
    let upper = chamfered(0.022, -0.012, 0.029, 0.009);
    green.prism(&upper, [(at(0.0, 0.02), 1.0), (at(0.0, -0.27), 1.0)], 0.3, WHITE);
    green.prism(&upper, [(at(-0.018, 0.17), 0.78), (at(0.0, 0.02), 1.0)], 0.3, WHITE);
    let lower = chamfered(0.019, -0.046, -0.012, 0.006);
    dark.prism(&lower, [(at(0.0, 0.03), 1.0), (at(0.0, -0.19), 1.0)], 0.3, WHITE);
    // A toothed rail along the top.
    block(&mut dark, [0.0, 0.0315, -0.12], [0.008, 0.003, 0.150], 0.0);
    for k in 0..13 {
        block(
            &mut dark,
            [0.0, 0.0360, 0.018 - 0.023 * k as f32],
            [0.011, 0.0020, 0.0062],
            0.0,
        );
    }
    // The same strip carries on down the drop, so no bare top catches the sky there.
    let comb = [
        Vec2::new(0.010, 0.027),
        Vec2::new(0.010, 0.033),
        Vec2::new(-0.010, 0.033),
        Vec2::new(-0.010, 0.027),
    ];
    dark.prism(&comb, [(at(-0.024, 0.17), 1.0), (at(0.0, 0.02), 1.0)], 0.2, WHITE);
    // The ejection port and the charging handle.
    block(&mut dark, [0.0224, 0.005, -0.12], [0.001, 0.009, 0.034], 0.0);
    block(&mut dark, [0.028, 0.012, -0.045], [0.007, 0.004, 0.006], 0.0);
    // Barrel nut, then an eight-sided handguard with vents and its own short rail.
    let collar = chamfered(0.025, -0.026, 0.031, 0.013);
    dark.prism(&collar, [(at(0.0, -0.27), 1.0), (at(0.0, -0.288), 1.0)], 0.2, WHITE);
    let guard = chamfered(0.021, -0.022, 0.026, 0.012);
    green.prism(&guard, [(at(0.0, -0.288), 1.0), (at(0.002, -0.49), 0.86)], 0.3, WHITE);
    block(&mut dark, [0.0, 0.0275, -0.385], [0.006, 0.0025, 0.09], 0.0);
    for k in 0..4 {
        for side in [-1.0f32, 1.0] {
            block(
                &mut dark,
                [side * 0.0196, 0.001, -0.316 - 0.044 * k as f32],
                [0.002, 0.007, 0.013],
                0.0,
            );
        }
    }
    // The stock sits low, out of the sight picture.
    block(&mut green, [0.0, -0.040, 0.10], [0.015, 0.020, 0.078], 0.0);
    block(&mut dark, [0.0, -0.052, 0.185], [0.019, 0.042, 0.012], 0.0);
    // Grip, curved magazine, trigger guard and trigger.
    block(&mut dark, [0.0, -0.079, -0.002], [0.015, 0.043, 0.019], 0.35);
    block(&mut dark, [0.0, -0.072, -0.143], [0.014, 0.030, 0.029], -0.12);
    block(&mut dark, [0.0, -0.121, -0.157], [0.014, 0.027, 0.029], -0.34);
    block(&mut green, [0.0, -0.148, -0.167], [0.016, 0.004, 0.032], -0.34);
    block(&mut dark, [0.0, -0.075, -0.062], [0.005, 0.003, 0.037], 0.0);
    block(&mut dark, [0.0, -0.057, -0.060], [0.003, 0.012, 0.004], 0.3);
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
    // The sight: a round window on a riser, with the dot in its middle.
    let rim: Vec<Vec3> = (0..=32)
        .map(|k| {
            let a = k as f32 / 32.0 * std::f32::consts::TAU;
            SIGHT + Vec3::new(a.cos(), a.sin(), 0.0) * 0.023
        })
        .collect();
    dark.tube(&rim, &[0.0028; 33], 8, 1.0, 0.2, |_, _| WHITE);
    let riser = [
        Vec2::new(0.013, 0.036),
        Vec2::new(0.007, SIGHT.y - 0.022),
        Vec2::new(-0.007, SIGHT.y - 0.022),
        Vec2::new(-0.013, 0.036),
    ];
    black.prism(&riser, [(at(0.0, -0.058), 1.0), (at(0.0, -0.084), 1.0)], 0.2, WHITE);
    red.ellipsoid(SIGHT, Vec3::splat(0.0011), 10, 6, WHITE);
    // Light strips on the upper corners, which both the hip and the sights can see.
    for side in [-1.0f32, 1.0] {
        cyan.oriented_box(
            Vec3::new(side * 0.0178, 0.0248, -0.15),
            Vec3::new(0.0022, 0.0007, 0.075),
            Quat::from_rotation_z(-side * std::f32::consts::FRAC_PI_4),
            0.4,
            WHITE,
        );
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
        let cuff = hand.lerp(elbow, 0.21);
        black.tube(&[wrist, cuff], &[0.043, 0.044], 14, 1.0, 0.2, |_, _| WHITE);
        // A camouflaged sleeve with creases along it.
        let points: Vec<Vec3> = (0..=10).map(|k| cuff.lerp(elbow, k as f32 / 10.0)).collect();
        let radii: Vec<f32> = (0..=10)
            .map(|k| 0.040 + 0.002 * k as f32 + if k % 2 == 1 { 0.004 } else { 0.0 })
            .collect();
        cloth.tube(&points, &radii, 18, 1.0, 0.3, |ring, around| {
            let patch = noise3(Vec3::new(ring as f32 * 0.7, around.cos() * 1.6, around.sin() * 1.6), 7);
            let tone = if patch > 0.58 {
                Vec3::new(1.0, 0.96, 0.78)
            } else if patch > 0.42 {
                Vec3::new(0.72, 0.80, 0.62)
            } else {
                Vec3::new(0.42, 0.46, 0.40)
            };
            tone.extend(1.0)
        });
    }

    let rig = ctx.world.spawn((Name("rifle".into()), moved_to(HIP), Parent(camera)));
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
        let steady = 1.0 - self.aim * 0.94;
        let bob = Vec3::new(phase.sin() * 0.008, -(phase.cos().abs()) * 0.007, 0.0) * gait * steady;
        let position = HIP.lerp(AIMED, self.aim)
            + bob
            + Vec3::new(self.sway.x, -self.sway.y, 0.0) * steady
            + Vec3::new(0.0, -down * 0.11, self.kick * 0.055)
            + Vec3::new(-0.05, -0.04, 0.05) * self.lowered;
        let rotation = Quat::from_euler(
            EulerRot::YXZ,
            self.sway.x * 1.4 * steady + 0.55 * self.lowered + 0.025 * (1.0 - self.aim),
            self.kick * 0.075 * (1.0 - self.aim * 0.8) - down * 0.55 - self.sway.y * steady - 0.25 * self.lowered,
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
    // Smaller down the sights, so it does not cover the target.
    let size = 1.0 - s.weapon.aim * 0.6;
    ctx.spawn_effect(flash, EffectSpawn::at(muzzle).facing(dir).scale(size));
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
            moved_to(position),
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_aimed_sight_sits_on_the_view_axis() {
        let dot = AIMED + SIGHT;
        assert_eq!((dot.x, dot.y), (0.0, 0.0), "shots leave along the axis");
        assert!(dot.z < -0.2, "and the sight is in front of the eye");
    }
}
