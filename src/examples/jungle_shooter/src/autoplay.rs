//! A stand-in player for pictures and tests (`JUNGLE_AUTOPLAY=1`): walks to the plaza, turns
//! on whatever it can see and shoots.

use crate::session::{Intent, Session};
use crate::world::Level;
use space3d::prelude::*;

/// Where it likes to fight.
const POST: Vec3 = Vec3::new(0.0, 0.0, -4.0);

pub fn drive(s: &mut Session, level: &Level, time: f32, dt: f32) {
    let eye = s.player.eye();
    let target = s
        .horde
        .enemies
        .iter()
        .map(|e| (e.eye(), e.position.distance(eye)))
        .filter(|&(at, d)| d < 55.0 && level.solids.sees(eye, at))
        .min_by(|a, b| a.1.total_cmp(&b.1));

    let look = target.map_or(Vec3::new(0.0, 7.0, -48.0), |t| t.0);
    let to = look - eye;
    let yaw = (-to.x).atan2(-to.z);
    let pitch = (to.y / to.length().max(0.01)).asin() - s.weapon.climb;
    let turn = (yaw - s.player.yaw + std::f32::consts::PI).rem_euclid(std::f32::consts::TAU) - std::f32::consts::PI;
    let k = (dt * 7.0).min(1.0);
    s.player.yaw += turn * k;
    s.player.pitch += (pitch - s.player.pitch) * k;

    let mut intent = Intent::default();
    let post = (POST - s.player.feet).with_y(0.0);
    if let Some((_, distance)) = target {
        intent.fire = turn.abs() < 0.05 && (pitch - s.player.pitch).abs() < 0.05;
        intent.aim = distance > 18.0;
        intent.movement = Vec2::new((time * 0.9).sin() * 0.7, 0.0);
        intent.grenade = distance > 9.0 && distance < 24.0 && s.rng.chance(dt * 0.12);
    } else {
        if post.length() > 3.0 {
            // Toward the post whatever the view looks at.
            let local = Quat::from_rotation_y(-s.player.yaw) * post.normalize();
            intent.movement = Vec2::new(local.x, -local.z);
        }
        intent.reload = s.weapon.ammo < 20;
    }
    // For pictures down the sights.
    intent.aim |= crate::knob("JUNGLE_AIM", 0.0) > 0.5;
    s.intent = intent;
}
