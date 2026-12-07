//! One run of the game: the player, the rifle, the machines and what the screen has to say
//! about it. The systems take it out of the resources while they work on it.

use crate::enemies::Horde;
use crate::fx::Fx;
use crate::math::Rng;
use crate::player::Player;
use crate::sound::{Cue, Sounds};
use crate::weapon::Weapon;
use space3d::audio::Audio;
use space3d::prelude::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// The title card over the jungle.
    Title,
    Playing,
    Paused,
    Dead,
}

/// What the player wants, gathered each frame and acted on by the fixed steps.
#[derive(Clone, Copy, Debug, Default)]
pub struct Intent {
    /// x right, y forward.
    pub movement: Vec2,
    pub sprint: bool,
    pub crouch: bool,
    pub jump: bool,
    pub fire: bool,
    pub aim: bool,
    pub reload: bool,
    pub grenade: bool,
}

/// Short-lived marks on the screen.
#[derive(Default)]
pub struct Feedback {
    pub hit: f32,
    pub kill: f32,
    pub hurt: f32,
    pub hurt_from: Option<Vec3>,
    pub message: String,
    pub message_for: f32,
}

impl Feedback {
    pub fn say(&mut self, message: impl Into<String>, secs: f32) {
        self.message = message.into();
        self.message_for = secs;
    }

    pub fn fade(&mut self, dt: f32) {
        for v in [&mut self.hit, &mut self.kill, &mut self.hurt, &mut self.message_for] {
            *v = (*v - dt).max(0.0);
        }
    }
}

pub struct Session {
    pub mode: Mode,
    pub intent: Intent,
    pub player: Player,
    pub weapon: Weapon,
    pub horde: Horde,
    pub feedback: Feedback,
    pub fx: Fx,
    pub sounds: Sounds,
    pub rng: Rng,
    /// Radians per count of mouse movement.
    pub sensitivity: f32,
    pub score: u32,
    pub kills: u32,
    pub hud: bool,
    /// Plays by itself (for tests and pictures).
    pub autoplay: bool,
    /// Particle emitters that travel with the viewer.
    pub air: [Entity; 2],
}

impl Session {
    pub fn sound(&mut self, ctx: &mut SystemCtx, cue: Cue, volume: f32) {
        if let Some(audio) = ctx.resources.get_mut::<Audio>() {
            self.sounds.play(audio, cue, volume);
        }
    }

    pub fn sound_at(&mut self, ctx: &mut SystemCtx, cue: Cue, volume: f32, at: Vec3) {
        if let Some(audio) = ctx.resources.get_mut::<Audio>() {
            self.sounds.at(audio, cue, volume, at);
        }
    }

    /// The player takes a hit from the direction of `from`.
    pub fn hurt(&mut self, ctx: &mut SystemCtx, amount: f32, from: Vec3) {
        if self.mode != Mode::Playing {
            return;
        }
        self.player.health -= amount;
        self.player.since_hurt = 0.0;
        self.player.shake = (self.player.shake + amount * 0.012).min(0.7);
        self.feedback.hurt = 0.8;
        self.feedback.hurt_from = Some(from);
        self.sound(ctx, Cue::Hurt, 0.7);
        if self.autoplay {
            self.player.health = self.player.health.max(35.0);
        }
        if self.player.health <= 0.0 {
            self.player.health = 0.0;
            self.mode = Mode::Dead;
        }
    }

    /// Back to the landing site.
    pub fn restart(&mut self, ctx: &mut SystemCtx) {
        self.horde.clear(ctx.world);
        self.weapon.reset(ctx.world);
        self.player = Player::new();
        self.feedback = Feedback::default();
        self.score = 0;
        self.kills = 0;
        self.mode = Mode::Playing;
    }
}
