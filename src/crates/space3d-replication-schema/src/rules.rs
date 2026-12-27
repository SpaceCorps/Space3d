//! Component application, visibility, interpolation and message delivery policies.

use space3d_core::glam::{Quat, Vec3};
use space3d_core::{Entity, Transform, World};
use space3d_replication_protocol::{Lane, PlayerId};

/// Index of a registered component (assigned by sorted name at freeze; wire-visible).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ComponentKind(pub u16);

/// How the client applies a replicated component on **remote** (and, for the `Predict*`
/// modes, locally controlled) entities.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClientMode {
    /// Write as soon as the snapshot arrives.
    Apply,
    /// Write when the client's render clock reaches the snapshot tick (stays in sync with
    /// interpolated poses, e.g. health bars, animation state).
    Delayed,
    /// Buffer and interpolate at the render clock ([`Interpolate`] required). On a predicted entity
    /// the newest value is written as it comes.
    Interpolate,
    /// Predicted on the controlling client (rollback + replay on mismatch), `Apply` elsewhere.
    Predict,
    /// Predicted on the controlling client, interpolated on everyone else (typical `Transform`).
    PredictAndInterpolate,
}

/// Who receives a component.
#[derive(Clone, Copy, Debug)]
pub enum Audience {
    /// Everyone who sees the entity.
    All,
    /// Only the owner (`Owner`/`ControlledBy` player), e.g. ammo, inventory.
    Owner,
    /// Everyone except the owner (e.g. state the owner predicts differently).
    ExceptOwner,
    /// Only players on the entity's `NetTeam`.
    Team,
    /// Game rule: `(world, entity, viewer) -> visible`.
    Custom(fn(&World, Entity, PlayerId) -> bool),
}

/// When a changed component is sent.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SendRule {
    /// Whenever its encoded bytes change (default).
    OnChange,
    /// Every send tick while the entity is in scope (rarely needed).
    Always,
    /// At most every `n` ticks (cheap for slow-changing state).
    Interval(u16),
}

/// Values that can be interpolated between two snapshots.
pub trait Interpolate: Clone + Send + Sync + 'static {
    /// Value at fraction `t` (0..=1) between `a` and `b`.
    fn interpolate(a: &Self, b: &Self, t: f32) -> Self;
    /// Value `t` intervals past `last` (continuing from `prev`), if extrapolation makes sense.
    fn extrapolate(prev: &Self, last: &Self, t: f32) -> Option<Self> {
        let _ = (prev, last, t);
        None
    }
}

impl Interpolate for f32 {
    fn interpolate(a: &Self, b: &Self, t: f32) -> Self {
        a + (b - a) * t
    }
    fn extrapolate(prev: &Self, last: &Self, t: f32) -> Option<Self> {
        Some(last + (last - prev) * t)
    }
}

impl Interpolate for Vec3 {
    fn interpolate(a: &Self, b: &Self, t: f32) -> Self {
        a.lerp(*b, t)
    }
    fn extrapolate(prev: &Self, last: &Self, t: f32) -> Option<Self> {
        Some(*last + (*last - *prev) * t)
    }
}

impl Interpolate for Quat {
    fn interpolate(a: &Self, b: &Self, t: f32) -> Self {
        a.slerp(*b, t)
    }
}

impl Interpolate for Transform {
    fn interpolate(a: &Self, b: &Self, t: f32) -> Self {
        Transform {
            translation: a.translation.lerp(b.translation, t),
            rotation: a.rotation.slerp(b.rotation, t),
            scale: a.scale.lerp(b.scale, t),
        }
    }
    /// Continues the translation linearly; rotation and scale hold.
    fn extrapolate(prev: &Self, last: &Self, t: f32) -> Option<Self> {
        Some(Transform {
            translation: last.translation + (last.translation - prev.translation) * t,
            ..*last
        })
    }
}

/// Extrapolation function (`prev`, `last`, intervals past `last`).
pub type ExtrapolateFn<T> = fn(&T, &T, f32) -> Option<T>;

/// Message direction.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction {
    /// Server events (`NetServer::send` → `Events<FromServer<M>>`).
    ServerToClient,
    /// Client commands (`NetClient::send` → `Events<FromClient<M>>`).
    ClientToServer,
    /// Both.
    Both,
}

/// When a client releases a received server message.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EventTiming {
    /// As soon as it arrives.
    Immediate,
    /// When the render clock reaches the message tick (effects line up with interpolation).
    Interpolated,
}

/// Per-message-type settings.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MessageConfig {
    /// Delivery lane.
    pub lane: Lane,
    /// Direction(s).
    pub direction: Direction,
    /// Largest accepted encoded size (default 1 KiB); larger inbound → strike.
    pub max_bytes: u32,
    /// Inbound rate limit per client (messages/s; 0 = unlimited) and burst.
    pub rate_per_sec: u32,
    /// Token-bucket burst.
    pub burst: u32,
    /// Client release timing for server messages.
    pub timing: EventTiming,
}

impl MessageConfig {
    /// Reliable-ordered lane.
    pub fn reliable(direction: Direction) -> Self {
        Self {
            lane: Lane::Reliable,
            direction,
            max_bytes: 1024,
            rate_per_sec: 30,
            burst: 60,
            timing: EventTiming::Immediate,
        }
    }

    /// Unreliable (sequenced, latest-wins) lane.
    pub fn unreliable(direction: Direction) -> Self {
        Self {
            lane: Lane::Unreliable,
            ..Self::reliable(direction)
        }
    }

    /// Set the size cap.
    pub fn max_bytes(mut self, bytes: u32) -> Self {
        self.max_bytes = bytes;
        self
    }

    /// Set the inbound rate limit.
    pub fn rate_limit(mut self, per_sec: u32, burst: u32) -> Self {
        self.rate_per_sec = per_sec;
        self.burst = burst;
        self
    }

    /// Set release timing.
    pub fn timing(mut self, timing: EventTiming) -> Self {
        self.timing = timing;
        self
    }
}

/// Read-only description of a registered component.
#[derive(Clone, Debug)]
pub struct ComponentInfo {
    /// Registered name.
    pub name: &'static str,
    /// Assigned kind (after freeze).
    pub kind: ComponentKind,
    /// Client mode.
    pub mode: ClientMode,
    /// Audience.
    pub audience: Audience,
    /// Send rule.
    pub send: SendRule,
    /// Priority weight.
    pub priority: f32,
    /// Codec schema id.
    pub schema_id: String,
}

impl ClientMode {
    /// Predicted on the controlling client.
    pub fn is_predicted(self) -> bool {
        matches!(self, ClientMode::Predict | ClientMode::PredictAndInterpolate)
    }

    /// Interpolated on non-predicting clients.
    pub fn is_interpolated(self) -> bool {
        matches!(self, ClientMode::Interpolate | ClientMode::PredictAndInterpolate)
    }
}
