//! The machines that still guard the place: hovering sentinels that circle and shoot, and
//! four-legged stalkers that walk you down. Their bolts, their wreckage and the waves they
//! come in.

use crate::collide::Solids;
use crate::materials::{Mat, Materials};
use crate::math::Rng;
use crate::mesh::{Mesh, WHITE};
use crate::session::Session;
use crate::sound::Cue;
use crate::terrain;
use crate::world::Level;
use space3d::particles::prelude::*;
use space3d::prelude::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Species {
    Sentinel,
    Stalker,
}

const BOLT_SPEED: f32 = 27.0;
/// Seconds of warning before a shot.
const CHARGE: f32 = 0.55;
const THIGH: f32 = 0.82;
const SHIN: f32 = 1.0;
/// Height of a stalker's body above its feet.
const STANCE: f32 = 1.12;

struct Leg {
    /// Where the leg leaves the body, and where it likes to stand, in body space.
    hip: Vec3,
    rest: Vec3,
    foot: Vec3,
    from: Vec3,
    to: Vec3,
    /// 1 while planted, below while swinging.
    swing: f32,
    thigh: Entity,
    shin: Entity,
}

pub struct Enemy {
    pub species: Species,
    /// Middle of the body.
    pub position: Vec3,
    last: Vec3,
    velocity: Vec3,
    yaw: f32,
    hp: f32,
    fire_in: f32,
    charge: f32,
    melee_in: f32,
    flash: f32,
    detour: f32,
    side: f32,
    age: f32,
    orbit: f32,
    range: f32,
    hover: f32,
    root: Entity,
    shell: Vec<(Entity, Material)>,
    eye: Entity,
    ring: Option<Entity>,
    legs: Vec<Leg>,
}

struct Bolt {
    position: Vec3,
    velocity: Vec3,
    damage: f32,
    life: f32,
    effect: Entity,
}

struct Wreck {
    entity: Entity,
    position: Vec3,
    velocity: Vec3,
    spin: Vec3,
    life: f32,
}

struct Models {
    sentinel: MeshHandle,
    ring: MeshHandle,
    sentinel_eye: MeshHandle,
    stalker: MeshHandle,
    stalker_eye: MeshHandle,
    thigh: MeshHandle,
    shin: MeshHandle,
    shard: MeshHandle,
    armor: Material,
    joint: Material,
    eye: Material,
    flash: Material,
}

pub struct Horde {
    pub enemies: Vec<Enemy>,
    bolts: Vec<Bolt>,
    wrecks: Vec<Wreck>,
    pub wave: u32,
    pending: Vec<Species>,
    spawn_in: f32,
    /// Seconds until the next wave.
    pub rest: f32,
    models: Models,
}

/// A rod along +Y from 0 to 1, thicker at the near end.
fn rod(near: f32, far: f32) -> MeshData {
    let mut m = Mesh::new();
    m.tube(
        &[Vec3::ZERO, Vec3::Y * 0.12, Vec3::Y * 0.88, Vec3::Y],
        &[near * 1.2, near, far, far * 1.3],
        8,
        2.0,
        0.5,
        |_, _| WHITE,
    );
    m.finish()
}

fn sentinel_body() -> MeshData {
    let mut m = Mesh::new();
    m.ellipsoid(Vec3::ZERO, Vec3::new(0.46, 0.36, 0.48), 20, 14, WHITE);
    m.ellipsoid(Vec3::new(0.0, 0.26, 0.04), Vec3::new(0.28, 0.17, 0.3), 14, 8, WHITE);
    // The eye's socket, and a keel underneath.
    m.tube(
        &[Vec3::new(0.0, 0.0, -0.38), Vec3::new(0.0, 0.0, -0.52)],
        &[0.19, 0.17],
        14,
        2.0,
        0.4,
        |_, _| WHITE,
    );
    m.cuboid(Vec3::new(0.0, -0.40, 0.05), Vec3::new(0.04, 0.12, 0.2), 0.5, WHITE);
    for side in [-1.0f32, 1.0] {
        m.oriented_box(
            Vec3::new(side * 0.56, 0.04, 0.1),
            Vec3::new(0.16, 0.025, 0.22),
            Quat::from_rotation_z(side * 0.22),
            0.5,
            WHITE,
        );
        m.cuboid(
            Vec3::new(side * 0.72, 0.08, 0.14),
            Vec3::new(0.035, 0.09, 0.26),
            0.5,
            WHITE,
        );
    }
    m.finish()
}

fn ring_mesh() -> MeshData {
    let mut m = Mesh::new();
    let points: Vec<Vec3> = (0..=28)
        .map(|k| {
            let a = k as f32 / 28.0 * std::f32::consts::TAU;
            Vec3::new(a.cos() * 0.74, 0.0, a.sin() * 0.74)
        })
        .collect();
    let radii = vec![0.035; points.len()];
    m.tube(&points, &radii, 6, 1.0, 0.5, |_, _| WHITE);
    for k in 0..3 {
        let a = k as f32 / 3.0 * std::f32::consts::TAU;
        let q = Quat::from_rotation_y(a);
        m.oriented_box(
            q * Vec3::new(0.74, 0.0, 0.0),
            Vec3::new(0.09, 0.075, 0.06),
            q,
            0.5,
            WHITE,
        );
    }
    m.finish()
}

fn stalker_body() -> MeshData {
    let mut m = Mesh::new();
    m.ellipsoid(Vec3::ZERO, Vec3::new(0.52, 0.36, 0.82), 18, 12, WHITE);
    m.ellipsoid(Vec3::new(0.0, 0.2, 0.18), Vec3::new(0.38, 0.28, 0.46), 14, 10, WHITE);
    m.ellipsoid(Vec3::new(0.0, 0.1, -0.88), Vec3::new(0.27, 0.23, 0.34), 14, 10, WHITE);
    for side in [-1.0f32, 1.0] {
        // Mandibles.
        m.tube(
            &[
                Vec3::new(side * 0.17, 0.0, -1.0),
                Vec3::new(side * 0.25, -0.1, -1.24),
                Vec3::new(side * 0.1, -0.16, -1.4),
            ],
            &[0.06, 0.04, 0.008],
            6,
            1.0,
            0.5,
            |_, _| WHITE,
        );
        for z in [-0.45f32, 0.45] {
            m.ellipsoid(Vec3::new(side * 0.48, -0.04, z), Vec3::splat(0.17), 10, 8, WHITE);
        }
    }
    for k in 0..5 {
        let z = -0.35 + 0.22 * k as f32;
        m.tube(
            &[
                Vec3::new(0.0, 0.32, z),
                Vec3::new(0.0, 0.66 - 0.04 * k as f32, z + 0.22),
            ],
            &[0.055, 0.006],
            6,
            1.0,
            0.5,
            |_, _| WHITE,
        );
    }
    m.finish()
}

fn models(assets: &mut RenderAssets, materials: &Materials) -> Models {
    let mut eye_one = Mesh::new();
    eye_one.ellipsoid(Vec3::ZERO, Vec3::splat(0.125), 14, 10, WHITE);
    let mut eye_many = Mesh::new();
    eye_many.ellipsoid(Vec3::ZERO, Vec3::splat(0.095), 12, 8, WHITE);
    for side in [-1.0, 1.0] {
        eye_many.ellipsoid(Vec3::new(side * 0.15, 0.07, 0.05), Vec3::splat(0.045), 8, 6, WHITE);
    }
    let mut shard = Mesh::new();
    shard.rock(Vec3::ZERO, Vec3::new(0.17, 0.08, 0.13), 2, 4, |_| WHITE);
    let mut armor = materials.get(Mat::Metal);
    armor.base_color = Vec4::new(0.32, 0.30, 0.24, 1.0);
    let mut joint = materials.get(Mat::Metal);
    joint.base_color = Vec4::new(0.09, 0.09, 0.10, 1.0);
    Models {
        sentinel: assets.add_mesh(sentinel_body()),
        ring: assets.add_mesh(ring_mesh()),
        sentinel_eye: assets.add_mesh(eye_one.finish()),
        stalker: assets.add_mesh(stalker_body()),
        stalker_eye: assets.add_mesh(eye_many.finish()),
        thigh: assets.add_mesh(rod(0.095, 0.065)),
        shin: assets.add_mesh(rod(0.07, 0.022)),
        shard: assets.add_mesh(shard.finish()),
        armor,
        joint,
        eye: Material::unlit(Vec4::new(11.0, 0.9, 0.35, 1.0)),
        flash: Material::unlit(Vec4::new(2.4, 2.2, 1.9, 1.0)),
    }
}

/// Where a ray enters a ball, if it does within `max`.
fn ball(origin: Vec3, dir: Vec3, center: Vec3, radius: f32, max: f32) -> Option<f32> {
    let o = origin - center;
    let b = o.dot(dir);
    let c = o.length_squared() - radius * radius;
    let d = b * b - c;
    if d < 0.0 {
        return None;
    }
    let t = (-b - d.sqrt()).max(0.0);
    (-b + d.sqrt() >= 0.0 && t <= max).then_some(t)
}

/// Distance between the segment `a`..`b` and the upright segment of a body.
fn near_body(a: Vec3, b: Vec3, feet: Vec3, head: f32) -> f32 {
    (0..=8)
        .map(|k| {
            let p = a.lerp(b, k as f32 / 8.0);
            let y = p.y.clamp(feet.y + 0.2, head);
            p.distance(Vec3::new(feet.x, y, feet.z))
        })
        .fold(f32::MAX, f32::min)
}

impl Enemy {
    fn facing(&self) -> Quat {
        Quat::from_rotation_y(self.yaw)
    }

    /// The eye: the weak point, and where the bolts come from.
    pub fn eye(&self) -> Vec3 {
        let local = match self.species {
            Species::Sentinel => Vec3::new(0.0, 0.0, -0.52),
            Species::Stalker => Vec3::new(0.0, 0.14, -1.19),
        };
        self.position + self.facing() * local
    }

    /// The balls that can be shot.
    fn body(&self) -> [(Vec3, f32); 2] {
        match self.species {
            Species::Sentinel => [(self.position, 0.56), (self.position, 0.0)],
            Species::Stalker => [
                (self.position + self.facing() * Vec3::new(0.0, 0.05, 0.25), 0.6),
                (self.position + self.facing() * Vec3::new(0.0, 0.06, -0.6), 0.48),
            ],
        }
    }
}

/// Number of sentinels and stalkers of a wave.
pub fn wave_of(wave: u32) -> (u32, u32) {
    ((2 + wave).min(9), wave.saturating_sub(1).min(6))
}

impl Horde {
    pub fn new(assets: &mut RenderAssets, materials: &Materials) -> Self {
        Self {
            enemies: Vec::new(),
            bolts: Vec::new(),
            wrecks: Vec::new(),
            wave: 0,
            pending: Vec::new(),
            spawn_in: 0.0,
            rest: 4.0,
            models: models(assets, materials),
        }
    }

    pub fn clear(&mut self, world: &mut World) {
        for e in self.enemies.drain(..) {
            despawn(world, e);
        }
        for b in self.bolts.drain(..) {
            let _ = world.despawn(b.effect);
        }
        for w in self.wrecks.drain(..) {
            let _ = world.despawn(w.entity);
        }
        self.pending.clear();
        self.wave = 0;
        self.rest = 4.0;
    }

    /// Machines still to fight in this wave.
    pub fn left(&self) -> usize {
        self.enemies.iter().filter(|e| e.hp > 0.0).count() + self.pending.len()
    }

    /// The first enemy a shot meets within `max`: its index, the distance, and whether it
    /// was the eye.
    pub fn hit(&self, origin: Vec3, dir: Vec3, max: f32) -> Option<(usize, f32, bool)> {
        let mut best: Option<(usize, f32, bool)> = None;
        for (i, e) in self.enemies.iter().enumerate() {
            if e.hp <= 0.0 {
                continue;
            }
            let eye = ball(origin, dir, e.eye(), 0.17, max);
            let body = e
                .body()
                .iter()
                .filter(|(_, r)| *r > 0.0)
                .filter_map(|&(c, r)| ball(origin, dir, c, r, max))
                .min_by(f32::total_cmp);
            // The eye sits in the body's surface: it counts if the ray meets it about first.
            let found = match (eye, body) {
                (Some(t), Some(b)) if t <= b + 0.25 => Some((t, true)),
                (Some(t), None) => Some((t, true)),
                (_, Some(b)) => Some((b, false)),
                (None, None) => None,
            };
            if let Some((t, was_eye)) = found
                && best.is_none_or(|b| t < b.1)
            {
                best = Some((i, t, was_eye));
            }
        }
        best
    }

    /// Hurts enemy `i`; true if that destroyed it.
    pub fn damage(&mut self, i: usize, amount: f32, push: Vec3) -> bool {
        let e = &mut self.enemies[i];
        if e.hp <= 0.0 {
            return false;
        }
        e.hp -= amount;
        e.flash = 0.07;
        if e.species == Species::Sentinel {
            e.velocity += push * (0.7 * amount).min(7.0);
        }
        e.hp <= 0.0
    }

    fn spawn(&mut self, world: &mut World, species: Species, at: Vec3, rng: &mut Rng) {
        let m = &self.models;
        let root = world.spawn((Transform::from_translation(at),));
        let part = |world: &mut World, mesh: MeshHandle, material: &Material, offset: Vec3| {
            world.spawn((
                Transform::from_translation(offset),
                Mesh3d(mesh),
                material.clone(),
                Parent(root),
            ))
        };
        let mut shell = Vec::new();
        let mut legs = Vec::new();
        let (eye, ring, hp) = match species {
            Species::Sentinel => {
                shell.push((part(world, m.sentinel, &m.armor, Vec3::ZERO), m.armor.clone()));
                let ring = part(world, m.ring, &m.joint, Vec3::ZERO);
                shell.push((ring, m.joint.clone()));
                let eye = part(world, m.sentinel_eye, &m.eye, Vec3::new(0.0, 0.0, -0.49));
                (eye, Some(ring), 4.0)
            }
            Species::Stalker => {
                shell.push((part(world, m.stalker, &m.armor, Vec3::ZERO), m.armor.clone()));
                let eye = part(world, m.stalker_eye, &m.eye, Vec3::new(0.0, 0.14, -1.17));
                for (x, z) in [(-1.0, -1.0), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)] {
                    let hip = Vec3::new(x * 0.48, -0.04, z * 0.45);
                    let rest = Vec3::new(x * 1.08, -STANCE, z * 0.92);
                    let foot = at + rest;
                    let thigh = world.spawn((Transform::from_translation(at), Mesh3d(m.thigh), m.armor.clone()));
                    let shin = world.spawn((Transform::from_translation(at), Mesh3d(m.shin), m.joint.clone()));
                    legs.push(Leg {
                        hip,
                        rest,
                        foot,
                        from: foot,
                        to: foot,
                        swing: 1.0,
                        thigh,
                        shin,
                    });
                }
                (eye, None, 11.0)
            }
        };
        self.enemies.push(Enemy {
            species,
            position: at,
            last: at,
            velocity: Vec3::ZERO,
            yaw: rng.angle(),
            hp,
            fire_in: rng.range(1.6, 3.2),
            charge: 0.0,
            melee_in: 0.0,
            flash: 0.0,
            detour: 0.0,
            side: 1.0,
            age: rng.range(0.0, 10.0),
            orbit: if rng.chance(0.5) { 1.0 } else { -1.0 },
            range: rng.range(8.0, 15.0),
            hover: rng.range(2.2, 4.4),
            root,
            shell,
            eye,
            ring,
            legs,
        });
    }

    /// Poses every machine for this frame, `alpha` between the last two steps.
    pub fn present(&mut self, world: &mut World, alpha: f32, dt: f32) {
        for e in &mut self.enemies {
            let position = e.last.lerp(e.position, alpha);
            let facing = e.facing();
            let tilt = match e.species {
                Species::Sentinel => {
                    let local = facing.inverse() * e.velocity;
                    Quat::from_rotation_x(local.z * 0.035) * Quat::from_rotation_z(-local.x * 0.05)
                }
                Species::Stalker => Quat::from_rotation_x((e.age * 9.0).sin() * 0.025),
            };
            if let Ok(mut t) = world.get::<&mut Transform>(e.root) {
                t.translation = position;
                t.rotation = facing * tilt;
            }
            if let Some(ring) = e.ring
                && let Ok(mut t) = world.get::<&mut Transform>(ring)
            {
                t.rotation = Quat::from_rotation_z((e.age * 0.9).sin() * 0.35) * Quat::from_rotation_y(e.age * 3.4);
            }
            if let Ok(mut t) = world.get::<&mut Transform>(e.eye) {
                // The eye swells while it charges: the cue to move.
                let swell = if e.charge > 0.0 {
                    1.0 + (1.0 - e.charge / CHARGE) * 1.1 + (e.age * 40.0).sin() * 0.12
                } else {
                    1.0
                };
                t.scale = Vec3::splat(swell);
            }
            let flashing = e.flash > 0.0;
            e.flash -= dt;
            for (part, material) in &e.shell {
                if let Ok(mut m) = world.get::<&mut Material>(*part) {
                    let want = if flashing { &self.models.flash } else { material };
                    if *m != *want {
                        *m = want.clone();
                    }
                }
            }
            for leg in &e.legs {
                let hip = position + facing * leg.hip;
                let reach = leg.foot - hip;
                let d = reach.length().clamp(SHIN - THIGH + 0.05, THIGH + SHIN - 0.02);
                let dir = reach.normalize_or(Vec3::NEG_Y);
                let along = (THIGH * THIGH - SHIN * SHIN + d * d) / (2.0 * d);
                let out = facing * Vec3::new(leg.hip.x.signum(), 1.6, 0.0);
                let up = (out - dir * out.dot(dir)).normalize_or(Vec3::Y);
                let knee = hip + dir * along + up * (THIGH * THIGH - along * along).max(0.0).sqrt();
                for (entity, a, b) in [(leg.thigh, hip, knee), (leg.shin, knee, hip + dir * d)] {
                    if let Ok(mut t) = world.get::<&mut Transform>(entity) {
                        let v = b - a;
                        let l = v.length().max(0.01);
                        t.translation = a;
                        t.rotation = Quat::from_rotation_arc(Vec3::Y, v / l);
                        t.scale = Vec3::new(1.0, l, 1.0);
                    }
                }
            }
        }
    }
}

fn despawn(world: &mut World, e: Enemy) {
    for leg in &e.legs {
        let _ = world.despawn(leg.thigh);
        let _ = world.despawn(leg.shin);
    }
    for (part, _) in &e.shell {
        let _ = world.despawn(*part);
    }
    let _ = world.despawn(e.eye);
    let _ = world.despawn(e.root);
}

/// Somewhere out of the way but not too far, on open ground.
fn landing_spot(solids: &Solids, player: Vec3, rng: &mut Rng) -> Vec3 {
    let mut fallback = Vec3::new(0.0, 0.0, -8.0);
    for _ in 0..60 {
        let a = rng.angle();
        let d = rng.range(22.0, 44.0);
        let p = Vec2::new(player.x + a.cos() * d, player.z + a.sin() * d);
        if p.length() > terrain::PLAY_RADIUS - 6.0 {
            continue;
        }
        let ground = terrain::height(p.x, p.y);
        let at = Vec3::new(p.x, ground, p.y);
        let clear = solids.walk(at, Vec2::ZERO, 0.9, 2.0).distance(at) < 0.01;
        let open = solids.floor(p, 0.9, ground + 0.4).0 - ground < 0.05;
        if clear && open && ground > terrain::WATER {
            fallback = at;
            // Better where it can be seen soon.
            if solids.sees(at + Vec3::Y * 2.0, player + Vec3::Y * 1.6) || rng.chance(0.25) {
                return at;
            }
        }
    }
    fallback.with_y(terrain::height(fallback.x, fallback.z))
}

fn turn(yaw: f32, toward: Vec3, most: f32) -> f32 {
    let want = (-toward.x).atan2(-toward.z);
    let d = (want - yaw + std::f32::consts::PI).rem_euclid(std::f32::consts::TAU) - std::f32::consts::PI;
    yaw + d.clamp(-most, most)
}

fn fly(e: &mut Enemy, solids: &Solids, player: Vec3, dt: f32) {
    let from_player = e.position - player;
    let mut angle = from_player.z.atan2(from_player.x);
    angle += e.orbit * 0.42;
    let mut target = player + Vec3::new(angle.cos(), 0.0, angle.sin()) * e.range;
    let ground = terrain::height(target.x, target.z);
    target.y = ground.max(player.y) + e.hover + (e.age * 1.7).sin() * 0.5;
    let wish = (target - e.position).clamp_length_max(6.5);
    e.velocity += (wish - e.velocity) * (dt * 2.2).min(1.0);
    let delta = e.velocity * dt;
    let feet = e.position - Vec3::Y * 0.55;
    let moved = solids.walk(feet, Vec2::new(delta.x, delta.z), 0.75, 1.1);
    // Something in the way: go over it, or the other way round.
    if Vec2::new(moved.x - feet.x - delta.x, moved.z - feet.z - delta.z).length() > 0.004 {
        e.velocity.y += 9.0 * dt;
        e.detour += dt;
        if e.detour > 1.2 {
            e.orbit = -e.orbit;
            e.detour = 0.0;
        }
    }
    let floor = solids.floor(Vec2::new(moved.x, moved.z), 0.6, e.position.y - 0.6).0;
    e.position = Vec3::new(moved.x, (e.position.y + delta.y).max(floor + 1.1), moved.z);
    e.yaw = turn(e.yaw, player - e.position, dt * 4.5);
}

fn walk(e: &mut Enemy, solids: &Solids, player: Vec3, rng: &mut Rng, dt: f32) {
    let feet = e.position - Vec3::Y * STANCE;
    let to = (player - feet).with_y(0.0);
    let distance = to.length();
    let mut dir = to.normalize_or(Vec3::Z);
    if e.detour > 0.0 {
        e.detour -= dt;
        dir = Quat::from_rotation_y(e.side * 1.35) * dir;
    }
    let speed = if distance < 2.0 || e.charge > 0.0 { 0.0 } else { 4.6 };
    let delta = Vec2::new(dir.x, dir.z) * speed * dt;
    let mut next = solids.walk(feet, delta, 0.7, 1.6);
    let moved = Vec2::new(next.x - feet.x, next.z - feet.z);
    if speed > 0.0 && e.detour <= 0.0 && moved.dot(delta) < 0.45 * delta.length_squared() {
        e.detour = rng.range(0.6, 1.5);
        e.side = if rng.chance(0.5) { 1.0 } else { -1.0 };
    }
    let floor = solids.floor(Vec2::new(next.x, next.z), 0.6, feet.y + 0.2).0;
    next.y = feet.y + (floor - feet.y) * (dt * 10.0).min(1.0);
    e.velocity = (next - feet) / dt.max(1e-4);
    e.position = next + Vec3::Y * STANCE;
    let look = if distance < 14.0 || speed == 0.0 { to } else { dir };
    e.yaw = turn(e.yaw, look, dt * 4.0);

    // Step a leg when it has been left behind, never two of a diagonal pair apart.
    let facing = Quat::from_rotation_y(e.yaw);
    let swinging: [bool; 4] = std::array::from_fn(|i| e.legs.get(i).is_some_and(|l| l.swing < 1.0));
    for (i, leg) in e.legs.iter_mut().enumerate() {
        if leg.swing < 1.0 {
            leg.swing = (leg.swing + dt / 0.16).min(1.0);
            let arc = (leg.swing * std::f32::consts::PI).sin() * 0.36;
            leg.foot = leg.from.lerp(leg.to, leg.swing) + Vec3::Y * arc;
            continue;
        }
        let mut home = next + facing * leg.rest.with_y(0.0) + e.velocity * 0.14;
        home.y = solids.floor(Vec2::new(home.x, home.z), 0.1, next.y + 0.5).0;
        // Legs 0 and 3 step together, then 1 and 2.
        let other = if i == 0 || i == 3 { [1, 2] } else { [0, 3] };
        if leg.foot.distance(home) > 0.55 && !other.iter().any(|&j| swinging[j]) {
            leg.from = leg.foot;
            leg.to = home;
            leg.swing = 0.0;
        }
    }
}

/// One fixed step of the machines, their bolts and the waves.
pub fn step(s: &mut Session, level: &Level, ctx: &mut SystemCtx, dt: f32) {
    let solids = &level.solids;
    let player = s.player.feet;
    let eye = s.player.eye();

    // Waves.
    if s.horde.enemies.is_empty() && s.horde.pending.is_empty() {
        s.horde.rest -= dt;
        if s.horde.rest <= 0.0 {
            s.horde.wave += 1;
            let (sentinels, stalkers) = wave_of(s.horde.wave);
            s.horde.pending = std::iter::repeat_n(Species::Sentinel, sentinels as usize)
                .chain(std::iter::repeat_n(Species::Stalker, stalkers as usize))
                .collect();
            s.feedback.say(format!("WAVE {}", s.horde.wave), 2.5);
            s.sound(ctx, Cue::Wave, 0.7);
            s.horde.rest = 7.0;
        }
    }
    s.horde.spawn_in -= dt;
    if s.horde.spawn_in <= 0.0
        && let Some(species) = s.horde.pending.pop()
    {
        s.horde.spawn_in = 0.55;
        let mut at = landing_spot(solids, player, &mut s.rng);
        at.y += match species {
            Species::Sentinel => 4.0,
            Species::Stalker => STANCE,
        };
        s.horde.spawn(ctx.world, species, at, &mut s.rng);
        ctx.spawn_effect(
            builtin::WARP_IN,
            EffectSpawn::at(at).scale(0.028).tint(Vec4::new(1.0, 0.35, 0.2, 1.0)),
        );
    }

    let mut shots = Vec::new();
    let mut bites = Vec::new();
    for e in &mut s.horde.enemies {
        if e.hp <= 0.0 {
            continue;
        }
        e.last = e.position;
        e.age += dt;
        e.melee_in -= dt;
        match e.species {
            Species::Sentinel => fly(e, solids, player, dt),
            Species::Stalker => walk(e, solids, player, &mut s.rng, dt),
        }
        let from = e.eye();
        let distance = from.distance(eye);
        if e.charge > 0.0 {
            e.charge -= dt;
            if e.charge <= 0.0 {
                // Aim a little ahead of a moving target.
                let lead = s.player.velocity.with_y(0.0) * (distance / BOLT_SPEED) * 0.55;
                let aim = eye - Vec3::Y * 0.25 + lead + s.rng.unit() * (0.18 + distance * 0.008);
                let damage = if e.species == Species::Stalker { 11.0 } else { 8.0 };
                shots.push((from, (aim - from).normalize_or(Vec3::Y) * BOLT_SPEED, damage));
            }
        } else {
            e.fire_in -= dt;
            let reach = if e.species == Species::Stalker { 17.0 } else { 38.0 };
            if e.fire_in <= 0.0 && distance < reach && distance > 3.5 && solids.sees(from, eye) {
                e.charge = CHARGE;
                e.fire_in = s.rng.range(2.1, 3.8);
            }
        }
        if e.species == Species::Stalker && e.melee_in <= 0.0 && e.position.distance(player + Vec3::Y) < 2.7 {
            e.melee_in = 1.15;
            bites.push(e.position);
        }
    }
    // Keep them apart.
    let n = s.horde.enemies.len();
    for i in 0..n {
        for j in i + 1..n {
            let d = s.horde.enemies[j].position - s.horde.enemies[i].position;
            let l = d.length();
            if l < 2.0 && l > 0.001 {
                let push = d / l * (2.0 - l) * dt * 1.8;
                let push = push.with_y(if s.horde.enemies[i].species == Species::Sentinel {
                    push.y
                } else {
                    0.0
                });
                s.horde.enemies[i].position -= push;
                s.horde.enemies[j].position += push.with_y(if s.horde.enemies[j].species == Species::Sentinel {
                    push.y
                } else {
                    0.0
                });
            }
        }
    }

    for from in bites {
        s.hurt(ctx, 18.0, from);
    }
    for (from, velocity, damage) in shots {
        let effect = ctx.spawn_effect(s.fx.plasma, EffectSpawn::at(from));
        s.horde.bolts.push(Bolt {
            position: from,
            velocity,
            damage,
            life: 3.0,
            effect,
        });
        s.sound_at(ctx, Cue::EnemyFire, 1.4, from);
    }

    // Bolts.
    let mut struck = Vec::new();
    let mut ended = Vec::new();
    let head = s.player.feet.y + s.player.height();
    let feet = s.player.feet;
    s.horde.bolts.retain_mut(|b| {
        b.life -= dt;
        let next = b.position + b.velocity * dt;
        let step = next - b.position;
        if near_body(b.position, next, feet, head) < 0.46 {
            struck.push((b.damage, b.position - b.velocity));
            ended.push((b.effect, None));
            return false;
        }
        if let Some(hit) = solids.cast(b.position, step, step.length()) {
            ended.push((b.effect, Some(hit)));
            return false;
        }
        b.position = next;
        if let Ok(mut t) = ctx.world.get::<&mut Transform>(b.effect) {
            t.translation = next;
        }
        if b.life <= 0.0 {
            ended.push((b.effect, None));
        }
        b.life > 0.0
    });
    for (effect, hit) in ended {
        let _ = ctx.world.despawn(effect);
        if let Some(hit) = hit {
            let impact = s.fx.impact(hit.surface);
            ctx.spawn_effect(
                impact,
                EffectSpawn::at(hit.point + hit.normal * 0.05)
                    .facing(hit.normal)
                    .tint(Vec4::new(1.0, 0.4, 0.3, 1.0)),
            );
        }
    }
    for (damage, from) in struck {
        s.hurt(ctx, damage, from);
    }

    // The destroyed come apart.
    let mut i = 0;
    while i < s.horde.enemies.len() {
        if s.horde.enemies[i].hp > 0.0 {
            i += 1;
            continue;
        }
        let e = s.horde.enemies.swap_remove(i);
        let at = e.position;
        let stalker = e.species == Species::Stalker;
        s.score += if stalker { 250 } else { 100 } * s.horde.wave.max(1);
        s.kills += 1;
        let blast = s.fx.blast;
        ctx.spawn_effect(blast, EffectSpawn::at(at).scale(if stalker { 0.55 } else { 0.4 }));
        for _ in 0..if stalker { 16 } else { 10 } {
            let velocity = s.rng.unit() * s.rng.range(2.0, 8.0) + Vec3::Y * s.rng.range(1.0, 5.0);
            let material = if s.rng.chance(0.65) {
                s.horde.models.armor.clone()
            } else {
                s.horde.models.joint.clone()
            };
            let entity = ctx.world.spawn((
                Transform::from_translation(at).with_scale(Vec3::splat(s.rng.range(0.5, 1.5))),
                Mesh3d(s.horde.models.shard),
                material,
            ));
            let spin = s.rng.unit() * s.rng.range(3.0, 12.0);
            s.horde.wrecks.push(Wreck {
                entity,
                position: at,
                velocity,
                spin,
                life: s.rng.range(2.5, 4.5),
            });
        }
        despawn(ctx.world, e);
        s.sound_at(ctx, Cue::Blast, 1.7, at);
        s.sound(ctx, Cue::Kill, 0.4);
        if s.horde.left() == 0 {
            if s.horde.wave == 5 {
                s.feedback.say("SECTOR CLEARED  -  they keep coming", 5.0);
            } else {
                s.feedback.say("WAVE CLEARED", 2.5);
            }
        }
    }

    let mut dead = Vec::new();
    s.horde.wrecks.retain_mut(|w| {
        w.life -= dt;
        w.velocity.y -= 14.0 * dt;
        let mut next = w.position + w.velocity * dt;
        let ground = solids.floor(Vec2::new(next.x, next.z), 0.05, w.position.y).0 + 0.05;
        if next.y < ground {
            next.y = ground;
            w.velocity = Vec3::new(w.velocity.x * 0.55, w.velocity.y.abs() * 0.3, w.velocity.z * 0.55);
            w.spin *= 0.6;
        }
        w.position = next;
        if let Ok(mut t) = ctx.world.get::<&mut Transform>(w.entity) {
            t.translation = next;
            let turn = w.spin * dt;
            t.rotation = Quat::from_scaled_axis(turn) * t.rotation;
        }
        if w.life <= 0.0 {
            dead.push(w.entity);
        }
        w.life > 0.0
    });
    for e in dead {
        let _ = ctx.world.despawn(e);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn waves_grow_and_are_capped() {
        assert_eq!(wave_of(1), (3, 0));
        assert_eq!(wave_of(3), (5, 2));
        assert_eq!(wave_of(40), (9, 6));
    }

    #[test]
    fn rays_meet_balls_in_front_only() {
        let c = Vec3::new(0.0, 0.0, -5.0);
        assert!((ball(Vec3::ZERO, Vec3::NEG_Z, c, 1.0, 50.0).unwrap() - 4.0).abs() < 1e-4);
        assert!(ball(Vec3::ZERO, Vec3::Z, c, 1.0, 50.0).is_none());
        assert!(ball(Vec3::ZERO, Vec3::NEG_Z, c, 1.0, 3.0).is_none());
        assert!(near_body(Vec3::new(-1.0, 1.0, 0.0), Vec3::new(1.0, 1.0, 0.0), Vec3::ZERO, 1.8) < 0.01);
    }
}
