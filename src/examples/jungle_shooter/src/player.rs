//! The legs and eyes: walking, sprinting, crouching and jumping over the level's collisions,
//! and the camera that bobs, leans, dips on landing and shakes when things go off.

use crate::collide::{Solids, Surface};
use crate::math::moved_to;
use crate::session::Intent;
use crate::terrain;
use space3d::prelude::*;

pub const RADIUS: f32 = 0.36;
const STAND: f32 = 1.82;
const CROUCHED: f32 = 1.15;
/// A change of ground height in one step that is a ledge, not a slope.
const LEDGE: f32 = 0.15;

pub struct Player {
    pub feet: Vec3,
    pub last_feet: Vec3,
    pub velocity: Vec3,
    /// Heading: 0 looks north (-Z), positive turns left.
    pub yaw: f32,
    pub pitch: f32,
    pub health: f32,
    pub since_hurt: f32,
    pub grounded: bool,
    /// 0 standing, 1 crouched.
    pub crouch: f32,
    pub sprinting: bool,
    /// Phase of the walk, in steps.
    pub stride: f32,
    last_stride: f32,
    /// How much the walk shows, 0..1.
    pub gait: f32,
    dip: f32,
    roll: f32,
    last_roll: f32,
    pub shake: f32,
    /// How far the camera still trails behind a sudden change of height (a ledge).
    lag: f32,
    /// How high the camera sat at the last two steps; the picture is drawn between them.
    view_y: f32,
    last_view_y: f32,
    /// How steeply the walk climbs, smoothed (rise over run).
    incline: f32,
    pub surface: Surface,
}

/// What happened during one step.
#[derive(Default)]
pub struct Steps {
    pub footfall: bool,
    pub landed: bool,
}

impl Player {
    pub fn new() -> Self {
        let feet = Vec3::new(0.0, terrain::height(0.0, 51.0), 51.0);
        Self {
            feet,
            last_feet: feet,
            velocity: Vec3::ZERO,
            yaw: 0.0,
            pitch: 0.09,
            health: 100.0,
            since_hurt: 100.0,
            grounded: true,
            crouch: 0.0,
            sprinting: false,
            stride: 0.0,
            last_stride: 0.0,
            gait: 0.0,
            dip: 0.0,
            roll: 0.0,
            last_roll: 0.0,
            shake: 0.0,
            lag: 0.0,
            view_y: feet.y + STAND - 0.12,
            last_view_y: feet.y + STAND - 0.12,
            incline: 0.0,
            surface: Surface::Ground,
        }
    }

    pub fn forward(&self) -> Vec3 {
        Quat::from_rotation_y(self.yaw) * Vec3::NEG_Z
    }

    pub fn height(&self) -> f32 {
        STAND + (CROUCHED - STAND) * self.crouch
    }

    fn eye_height(&self) -> f32 {
        self.height() - 0.12
    }

    /// The eye of the simulation (shots and enemy aim use it).
    pub fn eye(&self) -> Vec3 {
        self.feet + Vec3::Y * self.eye_height()
    }

    pub fn step(&mut self, dt: f32, intent: &Intent, solids: &Solids) -> Steps {
        let mut out = Steps::default();
        self.last_feet = self.feet;
        self.since_hurt += dt;
        if self.since_hurt > 5.0 && self.health > 0.0 {
            self.health = (self.health + 18.0 * dt).min(100.0);
        }

        // Crouch, but only stand where there is room.
        let p = Vec2::new(self.feet.x, self.feet.z);
        let room = solids.ceiling(p, RADIUS, self.feet.y + CROUCHED) - self.feet.y;
        let low = intent.crouch || room < STAND;
        let target = if low { 1.0 } else { 0.0 };
        self.crouch += (target - self.crouch) * (dt * 11.0).min(1.0);

        let wish = intent.movement.clamp_length_max(1.0);
        self.sprinting = intent.sprint && wish.y > 0.5 && !low && !intent.aim;
        let wading = self.surface == Surface::Water && self.feet.y < terrain::WATER - 0.2;
        let mut speed = if low {
            2.4
        } else if self.sprinting {
            7.8
        } else if intent.aim {
            3.0
        } else {
            4.9
        };
        if wading {
            speed *= 0.62;
        }
        // Uphill the pace is that along the slope, so a stair is climbed, not flown up.
        speed /= (1.0 + self.incline * self.incline).sqrt();
        let right = Quat::from_rotation_y(self.yaw) * Vec3::X;
        let target = (self.forward() * wish.y + right * wish.x) * speed;
        let grip = if self.grounded { 13.0 } else { 2.5 };
        let k = (grip * dt).min(1.0);
        self.velocity.x += (target.x - self.velocity.x) * k;
        self.velocity.z += (target.z - self.velocity.z) * k;

        if intent.jump && self.grounded && !low {
            self.velocity.y = 6.4;
            self.grounded = false;
        }
        self.velocity.y -= 18.0 * dt;

        let before = Vec2::new(self.feet.x, self.feet.z);
        let delta = Vec2::new(self.velocity.x, self.velocity.z) * dt;
        let mut feet = solids.walk(self.feet, delta, RADIUS, self.height());
        let flat = Vec2::new(feet.x, feet.z);
        if flat.length() > terrain::PLAY_RADIUS {
            let inside = flat.normalize() * terrain::PLAY_RADIUS;
            feet.x = inside.x;
            feet.z = inside.y;
        }
        let moved = Vec2::new(feet.x, feet.z).distance(before);

        let was = self.feet.y;
        let was_grounded = self.grounded;
        feet.y += self.velocity.y * dt;
        let q = Vec2::new(feet.x, feet.z);
        let (floor, surface) = solids.floor(q, RADIUS, was);
        // Stay on the ground going down stairs and slopes.
        let snap = self.grounded && self.velocity.y <= 0.0 && feet.y - floor < 0.45;
        if feet.y <= floor || snap {
            if !self.grounded && self.velocity.y < -5.0 {
                self.dip = (-self.velocity.y * 0.018).min(0.32);
                out.landed = true;
            }
            feet.y = floor;
            self.velocity.y = 0.0;
            self.grounded = true;
            self.surface = surface;
        } else {
            self.grounded = false;
            let head = solids.ceiling(q, RADIUS, was + self.height());
            if feet.y + self.height() > head {
                feet.y = head - self.height();
                self.velocity.y = self.velocity.y.min(0.0);
            }
        }
        self.feet = feet;

        let walking = self.grounded && moved > dt * 0.8;
        self.gait += (if walking { 1.0 } else { 0.0 } - self.gait) * (dt * 8.0).min(1.0);
        self.last_stride = self.stride;
        if walking {
            self.stride += moved / if self.sprinting { 2.3 } else { 1.75 };
            out.footfall = self.stride.floor() > self.last_stride.floor();
        }
        self.dip *= 1.0 - (dt * 7.0).min(1.0);
        self.shake *= 1.0 - (dt * 4.5).min(1.0);
        let lean = -wish.x * 0.022;
        self.last_roll = self.roll;
        self.roll += (lean - self.roll) * (dt * 8.0).min(1.0);

        let rose = self.feet.y - was;
        let climbing = self.grounded && moved > dt * 0.5;
        let slope = if climbing { (rose / moved).clamp(0.0, 1.0) } else { 0.0 };
        self.incline += (slope - self.incline) * (dt * 10.0).min(1.0);
        // A slope is smooth already and the camera rides it; a ledge it takes up gently.
        if was_grounded && self.grounded && rose.abs() > LEDGE {
            self.lag -= rose;
        }
        self.lag = (self.lag * (1.0 - (dt * 12.0).min(1.0))).clamp(-0.6, 0.6);
        self.last_view_y = self.view_y;
        self.view_y = self.feet.y + self.lag + self.eye_height() - self.dip;
        out
    }

    /// Where the camera is this frame: `alpha` between the last two steps, `time` for shake.
    pub fn camera(&self, alpha: f32, time: f32, recoil: f32) -> Transform {
        let mut at = self.last_feet.lerp(self.feet, alpha);
        at.y = self.last_view_y + (self.view_y - self.last_view_y) * alpha;
        let phase = (self.last_stride + (self.stride - self.last_stride) * alpha) * std::f32::consts::PI;
        let strength = self.gait * if self.sprinting { 1.6 } else { 1.0 };
        let right = Quat::from_rotation_y(self.yaw) * Vec3::X;
        at += right * (phase.sin() * 0.032 * strength);
        at.y += -(phase.sin().abs()) * 0.05 * strength + 0.025 * strength;
        let shake = self.shake * self.shake;
        let jolt = Vec3::new((time * 61.0).sin(), (time * 73.0).sin(), (time * 49.0).sin()) * shake * 0.09;
        let rotation = Quat::from_euler(
            EulerRot::YXZ,
            self.yaw + jolt.x,
            (self.pitch + recoil + jolt.y).clamp(-1.54, 1.54),
            self.last_roll + (self.roll - self.last_roll) * alpha + jolt.z,
        );
        moved_to(at).with_rotation(rotation)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn walking_forward_moves_north_and_stays_on_the_ground() {
        let solids = Solids::default();
        let mut p = Player::new();
        let start = p.feet;
        let intent = Intent {
            movement: Vec2::Y,
            ..Intent::default()
        };
        for _ in 0..120 {
            p.step(1.0 / 60.0, &intent, &solids);
        }
        assert!(p.feet.z < start.z - 7.0, "{}", p.feet);
        assert!((p.feet.y - terrain::height(p.feet.x, p.feet.z)).abs() < 0.05);
        assert!(p.grounded);
    }

    #[test]
    fn a_jump_goes_up_and_comes_down() {
        let solids = Solids::default();
        let mut p = Player::new();
        let jump = Intent {
            jump: true,
            ..Intent::default()
        };
        p.step(1.0 / 60.0, &jump, &solids);
        let mut highest = p.feet.y;
        for _ in 0..90 {
            p.step(1.0 / 60.0, &Intent::default(), &solids);
            highest = highest.max(p.feet.y);
        }
        assert!(highest - p.feet.y > 0.8, "{highest}");
        assert!(p.grounded);
    }

    #[test]
    fn the_camera_climbs_the_temple_stair_evenly() {
        let mut solids = Solids::default();
        for s in &crate::ruins::build().solids {
            solids.add(*s);
        }
        let mut p = Player::new();
        p.feet = Vec3::new(0.0, 0.0, -14.0);
        p.last_feet = p.feet;
        let intent = Intent {
            movement: Vec2::Y,
            ..Intent::default()
        };
        // Steps at 60 Hz, pictures at 144 Hz, as the engine draws them.
        let (step, frame) = (1.0 / 60.0, 1.0 / 144.0);
        let (mut owed, mut last) = (0.0, 0.0);
        for f in 0..600 {
            owed += frame;
            while owed >= step {
                p.step(step, &intent, &solids);
                owed -= step;
            }
            let y = p.camera(owed / step, 0.0, 0.0).translation.y;
            // Two seconds in the middle of the climb: every picture a little higher.
            if f > 300 {
                let rose = y - last;
                assert!((0.017..0.032).contains(&rose), "frame {f}: {rose}");
            }
            last = y;
        }
        assert!(p.feet.y > 8.0 && p.grounded, "{}", p.feet);
    }
}
