//! [`ReplicationRegistry`]: which components, which input type and which messages travel over
//! the network, how they are encoded, and how clients treat them.
//!
//! The registry is built identically on server and client by the game's shared protocol
//! plugin, frozen at the first `Startup` (registering later panics), and hashed into the
//! schema hash carried by the handshake. [`ComponentKind`]s are assigned by **sorted name**
//! at freeze time, so plugin registration order never matters. At most [`MAX_COMPONENTS`]
//! components (one `u64` presence mask per entity on the wire).
//!
//! `space3d_scene::ComponentRegistry` is deliberately *not* used on the wire (it goes through
//! `serde_json::Value`); it is used for room checkpoints (see the server crate).

use crate::input::NetInput;
use crate::mapping::{DecodeCtx, EncodeCtx};
use crate::messages::NetMessage;
use crate::transport::Lane;
use crate::wire::{DecodeError, Reader, Writer};
use crate::{PlayerId, Tick};
use serde::Serialize;
use serde::de::DeserializeOwned;
use space3d_core::glam::{Quat, Vec3};
use space3d_core::hecs::Component;
use space3d_core::{Entity, Transform, World};
use std::any::TypeId;

/// Maximum number of replicated component types (bits of the presence mask).
pub const MAX_COMPONENTS: usize = 64;

/// Index of a registered component (assigned by sorted name at freeze; wire-visible).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ComponentKind(pub u16);

/// Binary codec for a component type. Implementations must be deterministic: encoding the
/// same value always yields the same bytes (change detection compares encoded bytes).
///
/// Component payloads are length-prefixed by the snapshot format, so `decode` receives a
/// [`Reader`] scoped to exactly this component's bytes and may consume all of it.
pub trait NetCodec<T>: Send + Sync + 'static {
    /// Append `value`. Entity references go through `ctx` (`Entity` → `NetId`).
    fn encode(&self, value: &T, w: &mut Writer, ctx: &EncodeCtx<'_>);
    /// Read a value. Unknown entity references → [`DecodeError::Unresolved`].
    fn decode(&self, r: &mut Reader<'_>, ctx: &mut DecodeCtx<'_>) -> Result<T, DecodeError>;
    /// Stable description folded into the schema hash (codec kind + parameters + version).
    fn schema_id(&self) -> String;
}

/// Postcard (serde) codec: works for any `Serialize + DeserializeOwned` type.
#[derive(Clone, Copy, Debug, Default)]
pub struct PostcardCodec;

impl<T: Serialize + DeserializeOwned + Send + Sync + 'static> NetCodec<T> for PostcardCodec {
    fn encode(&self, value: &T, w: &mut Writer, _ctx: &EncodeCtx<'_>) {
        // Serialization of plain data types does not fail; a failure is a programming error.
        let bytes = postcard::to_stdvec(value).expect("postcard encode");
        w.raw(&bytes);
    }

    fn decode(&self, r: &mut Reader<'_>, _ctx: &mut DecodeCtx<'_>) -> Result<T, DecodeError> {
        let rest = r.raw(r.remaining())?;
        crate::wire::postcard_exact(rest)
    }

    fn schema_id(&self) -> String {
        "postcard".into()
    }
}

/// Codec for components that hold entity references: convert to a wire form `R` (with
/// `NetId`s via [`EncodeCtx::net_id`]) and back (via [`DecodeCtx::entity`]). Mirrors
/// `space3d_scene::ComponentRegistry::register_mapped`.
pub struct MappedCodec<T, R> {
    /// Component → wire form.
    pub to_wire: fn(&T, &EncodeCtx<'_>) -> R,
    /// Wire form → component; `None` while a referenced entity is unknown (retried later).
    pub from_wire: fn(R, &mut DecodeCtx<'_>) -> Option<T>,
}

impl<T, R> NetCodec<T> for MappedCodec<T, R>
where
    T: Send + Sync + 'static,
    R: Serialize + DeserializeOwned + Send + Sync + 'static,
{
    fn encode(&self, value: &T, w: &mut Writer, ctx: &EncodeCtx<'_>) {
        let wire = (self.to_wire)(value, ctx);
        let bytes = postcard::to_stdvec(&wire).expect("postcard encode");
        w.raw(&bytes);
    }

    fn decode(&self, r: &mut Reader<'_>, ctx: &mut DecodeCtx<'_>) -> Result<T, DecodeError> {
        let rest = r.raw(r.remaining())?;
        let wire: R = crate::wire::postcard_exact(rest)?;
        (self.from_wire)(wire, ctx).ok_or(DecodeError::Unresolved)
    }

    fn schema_id(&self) -> String {
        format!("mapped:{}", short_type_name::<R>())
    }
}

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

/// Per-component replication rule (builder).
pub struct ComponentRule<T> {
    pub(crate) codec: Box<dyn NetCodec<T>>,
    pub(crate) mode: ClientMode,
    pub(crate) interpolate: Option<fn(&T, &T, f32) -> T>,
    pub(crate) extrapolate: Option<ExtrapolateFn<T>>,
    pub(crate) audience: Audience,
    pub(crate) send: SendRule,
    pub(crate) priority: f32,
    pub(crate) quantize_authoritative: bool,
    pub(crate) rollback_when: Option<fn(&T, &T) -> bool>,
}

impl<T: Component + Clone> ComponentRule<T> {
    /// Rule with an explicit codec; defaults: [`ClientMode::Apply`], [`Audience::All`],
    /// [`SendRule::OnChange`], priority 1, no authoritative quantization.
    pub fn new(codec: impl NetCodec<T>) -> Self {
        Self {
            codec: Box::new(codec),
            mode: ClientMode::Apply,
            interpolate: None,
            extrapolate: None,
            audience: Audience::All,
            send: SendRule::OnChange,
            priority: 1.0,
            quantize_authoritative: false,
            rollback_when: None,
        }
    }

    /// Postcard codec.
    pub fn serde() -> Self
    where
        T: Serialize + DeserializeOwned,
    {
        Self::new(PostcardCodec)
    }

    /// Entity-reference mapping codec (see [`MappedCodec`]).
    pub fn mapped<R>(to_wire: fn(&T, &EncodeCtx<'_>) -> R, from_wire: fn(R, &mut DecodeCtx<'_>) -> Option<T>) -> Self
    where
        R: Serialize + DeserializeOwned + Send + Sync + 'static,
    {
        Self::new(MappedCodec { to_wire, from_wire })
    }

    /// [`ClientMode::Delayed`].
    pub fn delayed(mut self) -> Self {
        self.mode = ClientMode::Delayed;
        self
    }

    /// [`ClientMode::Interpolate`].
    pub fn interpolate(mut self) -> Self
    where
        T: Interpolate,
    {
        self.mode = ClientMode::Interpolate;
        self.interpolate = Some(T::interpolate);
        self.extrapolate = Some(T::extrapolate);
        self
    }

    /// [`ClientMode::Predict`]; also turns on `quantize_authoritative`.
    pub fn predict(mut self) -> Self
    where
        T: PartialEq,
    {
        self.mode = ClientMode::Predict;
        self.quantize_authoritative = true;
        self
    }

    /// [`ClientMode::PredictAndInterpolate`]; also turns on `quantize_authoritative`.
    pub fn predict_and_interpolate(mut self) -> Self
    where
        T: Interpolate + PartialEq,
    {
        self.mode = ClientMode::PredictAndInterpolate;
        self.interpolate = Some(T::interpolate);
        self.extrapolate = Some(T::extrapolate);
        self.quantize_authoritative = true;
        self
    }

    /// Who receives it.
    pub fn audience(mut self, audience: Audience) -> Self {
        self.audience = audience;
        self
    }

    /// When it is sent.
    pub fn send(mut self, rule: SendRule) -> Self {
        self.send = rule;
        self
    }

    /// Priority weight for bandwidth budgeting (default 1).
    pub fn priority(mut self, weight: f32) -> Self {
        self.priority = weight;
        self
    }

    /// Server (and predicting client) round their own value through the codec every tick, so
    /// both sides simulate from identical quantized values.
    pub fn quantize_authoritative(mut self, yes: bool) -> Self {
        self.quantize_authoritative = yes;
        self
    }

    /// Misprediction test (default: encoded bytes differ).
    pub fn rollback_when(mut self, differs: fn(&T, &T) -> bool) -> Self {
        self.rollback_when = Some(differs);
        self
    }
}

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

impl Audience {
    fn schema_str(&self) -> &'static str {
        match self {
            Audience::All => "all",
            Audience::Owner => "owner",
            Audience::ExceptOwner => "except_owner",
            Audience::Team => "team",
            Audience::Custom(_) => "custom",
        }
    }
}

/// Short, stable-enough type name for schema ids (path segments stripped).
fn short_type_name<T: ?Sized>() -> String {
    let full = std::any::type_name::<T>();
    let mut out = String::with_capacity(full.len());
    let mut seg = String::new();
    for c in full.chars() {
        if c.is_alphanumeric() || c == '_' || c == ':' {
            seg.push(c);
        } else {
            out.push_str(seg.rsplit("::").next().unwrap_or(""));
            seg.clear();
            out.push(c);
        }
    }
    out.push_str(seg.rsplit("::").next().unwrap_or(""));
    out
}

/// Client-side interpolation buffer of component `T` (lives on the entity).
#[cfg(feature = "client")]
pub(crate) struct InterpBuffer<T: Clone>(pub crate::client::interpolation::SnapshotBuffer<T>);

/// Client-side queue of `Delayed` values of component `T` (lives on the entity).
#[cfg(feature = "client")]
pub(crate) struct DelayedQueue<T>(pub std::collections::VecDeque<(Tick, T)>);

/// Type-erased operations of one registered component.
pub(crate) trait ComponentOps: Send + Sync + 'static {
    fn contains(&self, world: &World, e: Entity) -> bool;
    /// Encode the entity's value (`false` if the entity lacks the component).
    fn encode(&self, world: &World, e: Entity, w: &mut Writer, ctx: &EncodeCtx<'_>) -> bool;
    /// Decode `bytes` (all of them) and insert / overwrite the component.
    fn apply(&self, world: &mut World, e: Entity, bytes: &[u8], ctx: &mut DecodeCtx<'_>) -> Result<(), DecodeError>;
    /// Decode only (validation, comparisons).
    #[cfg_attr(not(feature = "client"), allow(dead_code))]
    fn check(&self, bytes: &[u8], ctx: &mut DecodeCtx<'_>) -> Result<(), DecodeError>;
    /// Remove the component (and any client buffers).
    #[cfg_attr(not(feature = "client"), allow(dead_code))]
    fn remove(&self, world: &mut World, e: Entity);
    /// Round the value through the codec and write it back; the encoding of the written-back
    /// value is left in `out`. `false` if absent or not decodable (value untouched).
    fn quantize(
        &self,
        world: &mut World,
        e: Entity,
        enc: &EncodeCtx<'_>,
        dec: &mut DecodeCtx<'_>,
        out: &mut Writer,
    ) -> bool;
    /// Misprediction test between two encodings (`rollback_when` or byte inequality).
    #[cfg_attr(not(feature = "client"), allow(dead_code))]
    fn differs(&self, a: &[u8], b: &[u8], ctx: &mut DecodeCtx<'_>) -> bool;
    /// Buffer an interpolation sample. `deferred`: the server's budget held this entity back
    /// (the gap since the previous sample is not rest); `received_before`: the newest other
    /// snapshot the client received before this one (see `SnapshotBuffer::push_sample`).
    #[cfg(feature = "client")]
    #[allow(clippy::too_many_arguments)]
    fn push_sample(
        &self,
        world: &mut World,
        e: Entity,
        tick: Tick,
        bytes: &[u8],
        ctx: &mut DecodeCtx<'_>,
        send_interval: u8,
        deferred: bool,
        received_before: Tick,
    ) -> Result<(), DecodeError>;
    #[cfg(feature = "client")]
    /// Write interpolated values at `render_tick`. Extrapolation past the newest sample (at most
    /// `max_extrapolate_ticks`) only happens for entities present in the newest snapshot
    /// (`newest_snapshot`): an entity missing from newer snapshots did not change (or was
    /// deferred by the budget), so it holds its last value instead of overshooting.
    fn interpolate_all(&self, world: &mut World, render_tick: f64, max_extrapolate_ticks: f64, newest_snapshot: Tick);
    /// Newest buffered (interpolated / delayed) value, encoded (harness convergence checks).
    #[cfg(feature = "harness")]
    fn newest_sample(&self, world: &World, e: Entity, w: &mut Writer, ctx: &EncodeCtx<'_>) -> Option<Tick>;
    #[cfg(feature = "client")]
    fn push_delayed(
        &self,
        world: &mut World,
        e: Entity,
        tick: Tick,
        bytes: &[u8],
        ctx: &mut DecodeCtx<'_>,
    ) -> Result<(), DecodeError>;
    #[cfg(feature = "client")]
    fn release_delayed_all(&self, world: &mut World, render_tick: f64);
    #[cfg(feature = "client")]
    fn clear_buffers(&self, world: &mut World, e: Entity);
}

struct TypedComponent<T: Component + Clone> {
    rule: ComponentRule<T>,
}

mod component_ops;

/// Type-erased registered component.
pub(crate) struct ComponentEntry {
    pub(crate) name: &'static str,
    pub(crate) type_id: TypeId,
    pub(crate) kind: Option<ComponentKind>,
    pub(crate) mode: ClientMode,
    pub(crate) audience: Audience,
    pub(crate) send: SendRule,
    pub(crate) priority: f32,
    pub(crate) quantize_authoritative: bool,
    pub(crate) schema_id: String,
    pub(crate) ops: Box<dyn ComponentOps>,
}

impl ComponentEntry {
    /// Kind bit in presence masks (after freeze).
    pub(crate) fn bit(&self) -> u64 {
        1u64 << self.kind.expect("registry frozen").0
    }
}

/// Type-erased decoded input value.
pub(crate) type InputValue = Box<dyn std::any::Any + Send + Sync>;

/// Type-erased operations on the registered input type.
pub(crate) trait InputOps: Send + Sync + 'static {
    /// Decode (exact) and sanitize. `Ok((value, true))` when sanitize passed; `Ok((neutral, false))`
    /// when sanitize rejected it (strike).
    #[cfg_attr(not(feature = "server"), allow(dead_code))]
    fn decode(&self, bytes: &[u8]) -> Result<(InputValue, bool), DecodeError>;
    fn neutral(&self) -> InputValue;
    #[cfg_attr(not(any(feature = "server", feature = "client")), allow(dead_code))]
    fn repeat(&self, v: &InputValue) -> InputValue;
    fn clone_value(&self, v: &InputValue) -> InputValue;
    #[cfg_attr(not(feature = "client"), allow(dead_code))]
    fn encode(&self, v: &InputValue) -> Vec<u8>;
    /// Insert/overwrite `PlayerInput<I>` on `e`.
    fn write(&self, world: &mut World, e: Entity, v: &InputValue);
    /// Client: sample the next input (`InputSampler<I>` resource, or `Default`).
    #[cfg(feature = "client")]
    fn sample(&self, ctx: &mut space3d_core::SystemCtx) -> InputValue;
}

struct TypedInput<I>(std::marker::PhantomData<fn() -> I>);

impl<I: NetInput> InputOps for TypedInput<I> {
    fn decode(&self, bytes: &[u8]) -> Result<(InputValue, bool), DecodeError> {
        let mut v: I = crate::wire::postcard_exact(bytes)?;
        match v.sanitize() {
            Ok(()) => Ok((Box::new(v), true)),
            Err(_) => Ok((Box::new(I::neutral()), false)),
        }
    }

    fn neutral(&self) -> InputValue {
        Box::new(I::neutral())
    }

    fn repeat(&self, v: &InputValue) -> InputValue {
        match v.downcast_ref::<I>() {
            Some(i) => Box::new(i.repeat()),
            None => self.neutral(),
        }
    }

    fn clone_value(&self, v: &InputValue) -> InputValue {
        match v.downcast_ref::<I>() {
            Some(i) => Box::new(i.clone()),
            None => self.neutral(),
        }
    }

    fn encode(&self, v: &InputValue) -> Vec<u8> {
        let i = v.downcast_ref::<I>().cloned().unwrap_or_default();
        postcard::to_stdvec(&i).expect("postcard encode")
    }

    fn write(&self, world: &mut World, e: Entity, v: &InputValue) {
        let i = v.downcast_ref::<I>().cloned().unwrap_or_else(I::neutral);
        if let Ok(mut slot) = world.get::<&mut crate::PlayerInput<I>>(e) {
            slot.0 = i;
            return;
        }
        let _ = world.insert_one(e, crate::PlayerInput(i));
    }

    #[cfg(feature = "client")]
    fn sample(&self, ctx: &mut space3d_core::SystemCtx) -> InputValue {
        if !ctx.resources.contains::<crate::InputSampler<I>>() {
            return Box::new(I::default());
        }
        let world = &mut *ctx.world;
        let mut i = ctx.resources.scope::<crate::InputSampler<I>, _>(|res, sampler| {
            let mut inner = space3d_core::SystemCtx { world, resources: res };
            sampler.sample(&mut inner)
        });
        // The server sanitizes too; doing it here keeps prediction identical.
        if i.sanitize().is_err() {
            i = I::neutral();
        }
        Box::new(i)
    }
}

/// Registered input type.
pub(crate) struct InputEntry {
    pub(crate) name: &'static str,
    pub(crate) type_id: TypeId,
    pub(crate) ops: Box<dyn InputOps>,
}

/// Why an inbound message was refused (strike).
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(not(feature = "server"), allow(dead_code))]
pub(crate) enum MessageReject {
    Decode(DecodeError),
    Invalid(&'static str),
}

/// Type-erased operations of one message type.
pub(crate) trait MessageOps: Send + Sync + 'static {
    /// Server: decode, validate, push `Events<FromClient<M>>`.
    #[cfg_attr(not(feature = "server"), allow(dead_code))]
    fn deliver_from_client(
        &self,
        resources: &mut space3d_core::Resources,
        bytes: &[u8],
        client: crate::NetClientId,
        player: PlayerId,
        tick: Tick,
    ) -> Result<(), MessageReject>;
    /// Client: decode, push `Events<FromServer<M>>`.
    #[cfg_attr(not(feature = "client"), allow(dead_code))]
    fn deliver_from_server(
        &self,
        resources: &mut space3d_core::Resources,
        bytes: &[u8],
        tick: Tick,
    ) -> Result<(), DecodeError>;
}

struct TypedMessage<M>(std::marker::PhantomData<fn() -> M>);

impl<M: NetMessage> MessageOps for TypedMessage<M> {
    fn deliver_from_client(
        &self,
        resources: &mut space3d_core::Resources,
        bytes: &[u8],
        client: crate::NetClientId,
        player: PlayerId,
        tick: Tick,
    ) -> Result<(), MessageReject> {
        let message: M = crate::wire::postcard_exact(bytes).map_err(MessageReject::Decode)?;
        message.validate().map_err(|e| MessageReject::Invalid(e.0))?;
        resources
            .init::<space3d_core::Events<crate::FromClient<M>>>()
            .send(crate::FromClient {
                client,
                player,
                tick,
                message,
            });
        Ok(())
    }

    fn deliver_from_server(
        &self,
        resources: &mut space3d_core::Resources,
        bytes: &[u8],
        tick: Tick,
    ) -> Result<(), DecodeError> {
        let message: M = crate::wire::postcard_exact(bytes)?;
        resources
            .init::<space3d_core::Events<crate::FromServer<M>>>()
            .send(crate::FromServer { tick, message });
        Ok(())
    }
}

/// Registered message type.
pub(crate) struct MessageEntry {
    pub(crate) name: &'static str,
    pub(crate) type_id: TypeId,
    pub(crate) config: MessageConfig,
    pub(crate) kind: u16,
    pub(crate) ops: Box<dyn MessageOps>,
}

impl MessageEntry {
    /// Whether clients may send it.
    #[cfg_attr(not(feature = "server"), allow(dead_code))]
    pub(crate) fn client_may_send(&self) -> bool {
        matches!(self.config.direction, Direction::ClientToServer | Direction::Both)
    }

    /// Whether the server may send it.
    #[cfg_attr(not(feature = "server"), allow(dead_code))]
    pub(crate) fn server_may_send(&self) -> bool {
        matches!(self.config.direction, Direction::ServerToClient | Direction::Both)
    }
}

/// The network schema (resource). See the module docs.
#[derive(Default)]
pub struct ReplicationRegistry {
    components: Vec<ComponentEntry>,
    input: Option<InputEntry>,
    messages: Vec<MessageEntry>,
    frozen: bool,
    schema_hash: u64,
}

impl std::fmt::Debug for ReplicationRegistry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ReplicationRegistry")
            .field(
                "components",
                &self.components.iter().map(|c| c.name).collect::<Vec<_>>(),
            )
            .field("input", &self.input_name())
            .field("messages", &self.messages.iter().map(|m| m.name).collect::<Vec<_>>())
            .field("frozen", &self.frozen)
            .finish()
    }
}

const FNV_OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
const FNV_PRIME: u64 = 0x0000_0100_0000_01b3;

/// FNV-1a 64 over `bytes`, continuing from `h`.
pub(crate) fn fnv1a(mut h: u64, bytes: &[u8]) -> u64 {
    for b in bytes {
        h ^= u64::from(*b);
        h = h.wrapping_mul(FNV_PRIME);
    }
    h
}

mod registration;

#[cfg(test)]
mod tests;
