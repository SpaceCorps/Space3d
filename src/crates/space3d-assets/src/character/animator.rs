//! Deterministic presentation-only clip transitions driven by the caller's committed tick.
use super::{CharacterModelData, CharacterPose, PlayMode, Result, invalid};
use std::sync::Arc;

#[derive(Clone, Copy, Debug)]
struct Playing {
    clip: usize,
    mode: PlayMode,
    start: u64,
}

#[derive(Debug)]
enum FromPose {
    Playing(Playing),
    // On interruption, preserve exact current blended pose instead of jumping to either endpoint.
    Frozen(CharacterPose),
}

#[derive(Debug)]
struct Transition {
    from: FromPose,
    ticks: u32,
}

/// Visual clip player, with fixed-tick starts and smooth transitions between any imported clips.
/// No implicit clock, root-motion simulation, damage/event dispatch, gameplay state or replication.
/// Host-selected state/clip and committed tick remain authoritative in the game. A game supplies
/// a new target for idle, movement, attack, fall/get-up etc. only when those clips exist.
#[derive(Debug)]
pub struct CharacterAnimator {
    identity: Arc<()>,
    tick_rate: u32,
    current: Playing,
    transition: Option<Transition>,
}

impl CharacterAnimator {
    /// Start a real imported clip at a committed tick, at the caller's simulation rate.
    pub fn new(
        model: &CharacterModelData,
        clip: usize,
        mode: PlayMode,
        start_tick: u64,
        tick_rate: u32,
    ) -> Result<Self> {
        if tick_rate == 0 || model.clips().get(clip).is_none() {
            return Err(invalid("invalid animator clip or tick rate"));
        }
        Ok(Self {
            identity: model.rig_identity.clone(),
            tick_rate,
            current: Playing {
                clip,
                mode,
                start: start_tick,
            },
            transition: None,
        })
    }

    fn validate_model(&self, model: &CharacterModelData) -> Result<()> {
        if !Arc::ptr_eq(&self.identity, &model.rig_identity) {
            return Err(invalid("animator belongs to a different rig"));
        }
        Ok(())
    }

    fn sample_playing(
        &self,
        model: &CharacterModelData,
        playing: Playing,
        tick: u64,
        alpha: f32,
    ) -> Result<CharacterPose> {
        let elapsed = tick
            .checked_sub(playing.start)
            .ok_or_else(|| invalid("sample before clip start"))?;
        model.sample_fixed(playing.clip, elapsed, self.tick_rate, alpha, playing.mode)
    }

    /// Sample without updating time. Rendering at alpha 0..1 interpolates only visual pose;
    /// repeating or skipping render frames never changes simulation or subsequent animation times.
    pub fn sample(&self, model: &CharacterModelData, tick: u64, alpha: f32) -> Result<CharacterPose> {
        self.validate_model(model)?;
        let current = self.sample_playing(model, self.current, tick, alpha)?;
        let Some(transition) = &self.transition else {
            return Ok(current);
        };
        let elapsed = (tick - self.current.start) as f64 + f64::from(alpha);
        let t = (elapsed / f64::from(transition.ticks)).clamp(0., 1.) as f32;
        if t >= 1. {
            return Ok(current);
        }
        let previous = match &transition.from {
            FromPose::Playing(p) => self.sample_playing(model, *p, tick, alpha)?,
            FromPose::Frozen(p) => p.clone(),
        };
        if t <= 0. {
            return Ok(previous);
        }
        model.blend(&previous, &current, t * t * (3. - 2. * t))
    }

    /// Switch at the supplied committed tick. A zero-duration transition is an explicit cut.
    /// Otherwise the old clip keeps playing through the blend; interrupting a still-active blend
    /// starts from its exact pose at this tick, not an abrupt jump to either clip. Same active
    /// clip/mode requests are idempotent (do not reset gait every simulation tick).
    pub fn transition_to(
        &mut self,
        model: &CharacterModelData,
        clip: usize,
        mode: PlayMode,
        tick: u64,
        blend_ticks: u32,
    ) -> Result<()> {
        self.validate_model(model)?;
        if tick < self.current.start || model.clips().get(clip).is_none() {
            return Err(invalid("invalid clip transition"));
        }
        if self.current.clip == clip && self.current.mode == mode {
            return Ok(());
        }
        self.switch(model, clip, mode, tick, blend_ticks)
    }

    /// Restart the current clip only for an explicit new authoritative action/event, not a
    /// repeated state observation. For example, a second attack uses a new action start tick.
    pub fn restart_at(&mut self, model: &CharacterModelData, tick: u64, blend_ticks: u32) -> Result<()> {
        self.validate_model(model)?;
        if tick < self.current.start {
            return Err(invalid("restart before current clip"));
        }
        self.switch(model, self.current.clip, self.current.mode, tick, blend_ticks)
    }

    fn switch(
        &mut self,
        model: &CharacterModelData,
        clip: usize,
        mode: PlayMode,
        tick: u64,
        blend_ticks: u32,
    ) -> Result<()> {
        let next = if blend_ticks == 0 {
            None
        } else {
            let interrupted = self
                .transition
                .as_ref()
                .is_some_and(|t| tick - self.current.start < u64::from(t.ticks));
            let from = if interrupted {
                FromPose::Frozen(self.sample(model, tick, 0.)?)
            } else {
                FromPose::Playing(self.current)
            };
            Some(Transition {
                from,
                ticks: blend_ticks,
            })
        };
        self.current = Playing {
            clip,
            mode,
            start: tick,
        };
        self.transition = next;
        Ok(())
    }
}
