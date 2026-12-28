//! Weapon selection, hull properties, colors and gameplay parameters.

use super::*;

impl Game {
    pub fn tr(&self, fr: &'static str, en: &'static str) -> &'static str {
        if self.s.lang == Lang::Fr { fr } else { en }
    }

    /// Random numbers of the effects (particles, sounds), apart from the rules' `rnd`.
    pub(super) fn fx_rnd(&mut self, a: f32, b: f32) -> f32 {
        self.fx_rng ^= self.fx_rng << 13;
        self.fx_rng ^= self.fx_rng >> 17;
        self.fx_rng ^= self.fx_rng << 5;
        a + (b - a) * (self.fx_rng as f32 / u32::MAX as f32)
    }

    pub(super) fn rnd(&mut self, a: f32, b: f32) -> f32 {
        self.rng ^= self.rng << 13;
        self.rng ^= self.rng >> 17;
        self.rng ^= self.rng << 5;
        a + (b - a) * (self.rng as f32 / u32::MAX as f32)
    }

    pub fn weapon(&self) -> &'static Weapon {
        &WEAPONS[self.s.weapon.min(WEAPONS.len() - 1)]
    }

    pub fn pen_of(&self, w: &Weapon) -> f32 {
        match w.kind {
            WeaponKind::Blast | WeaponKind::Siphon => 0.0,
            _ => w.pen.unwrap_or(self.s.pen),
        }
    }

    pub fn share_of(&self, absorb: f32, w: &Weapon) -> f32 {
        if w.kind == WeaponKind::Siphon {
            1.0
        } else {
            ((absorb - self.pen_of(w)) / 100.0).clamp(0.0, 1.0)
        }
    }

    pub fn is_ship(&self, hull: usize) -> bool {
        HULLS[hull].kind == HullKind::Ship
    }

    pub fn color_of_hull(&self, hull: usize) -> [f32; 3] {
        self.s.mob_colors.get(&hull).copied().unwrap_or(HULLS[hull].color)
    }

    /// The hull on screen (the selection may still be loading).
    pub(super) fn main_hull(&self) -> usize {
        self.units
            .iter()
            .find(|u| u.role == Role::Main)
            .map_or(self.s.main, |u| u.hull)
    }

    pub fn main_color(&self) -> [f32; 3] {
        if self.is_ship(self.main_hull()) {
            self.s.skin
        } else {
            self.color_of_hull(self.main_hull())
        }
    }

    pub fn unit_color(&self, i: usize) -> [f32; 3] {
        let u = &self.units[i];
        match u.role {
            Role::Main => self.main_color(),
            Role::Ally => PALETTES[self.s.ally_skin].2,
            Role::Foe => self.color_of_hull(u.hull),
        }
    }

    pub fn absorb_main(&self) -> f32 {
        if self.is_ship(self.main_hull()) {
            self.s.absorb
        } else {
            ALIEN_ABSORB
        }
    }

    pub fn absorb_of(&self, i: usize) -> f32 {
        match self.units[i].role {
            Role::Main => self.absorb_main(),
            Role::Ally => self.s.ally_absorb,
            Role::Foe => ALIEN_ABSORB,
        }
    }

    pub fn immune(&self, i: usize) -> bool {
        HULLS[self.units[i].hull].immune
    }

    pub fn aegis_up(&self) -> bool {
        matches!(self.aegis.state, AegisState::Deploy | AegisState::On)
    }

    pub fn ally_index(&self) -> Option<usize> {
        self.units.iter().position(|u| u.role == Role::Ally)
    }

    pub(super) fn foe_index(&self) -> Option<usize> {
        self.units.iter().position(|u| u.role == Role::Foe)
    }

    pub fn guns(&self) -> &'static Guns {
        &GUNS[self.s.shooter.min(GUNS.len() - 1)]
    }

    pub fn volley_count(&self) -> usize {
        if !self.s.view_self {
            2
        } else if self.s.shots == 0 {
            observed_shots(self.guns())
        } else {
            self.s.shots
        }
    }

    pub(super) fn part_n(&self, n: usize) -> usize {
        if self.s.quality == GraphicsQuality::Low {
            ((n as f32 * 0.25).round() as usize).max(1)
        } else {
            n
        }
    }
}
