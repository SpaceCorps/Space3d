//! The types the engine sees: a numbered slot for each replicated struct and message of the game, its input, and
//! what a thing is drawn as.

use crate::description::MAX_INPUT_BYTES;
use crate::layout::{Kind, Layout};
use serde::de::{self, Visitor};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use space3d_core::{Entity, World};
use space3d_replication::mapping::{DecodeCtx, EncodeCtx};
use space3d_replication::wire::{DecodeError, Reader, Writer};
use space3d_replication::{Interpolate, NetCodec, NetId, NetInput, NetMessage, PlayerInput};
use std::sync::Arc;

/// The most replicated structs of a game.
pub const STATE_SLOTS: usize = 24;
/// The most messages of a game.
pub const MESSAGE_SLOTS: usize = 32;

#[doc(hidden)]
#[macro_export]
macro_rules! slot_of {
    ($index:expr, $name:ident => $body:expr; $($number:literal)*) => {
        match $index {
            $($number => {
                const $name: usize = $number;
                ::core::option::Option::Some($body)
            })*
            _ => ::core::option::Option::None,
        }
    };
}

/// `state_slot!(index, I => an expression with StateSlot<I>)`: `None` if there is no such slot.
#[macro_export]
macro_rules! state_slot {
    ($index:expr, $name:ident => $body:expr) => {
        $crate::slot_of!($index, $name => $body;
            0 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18 19 20 21 22 23)
    };
}

/// `message_slot!(index, I => an expression with MessageSlot<I>)`: `None` if there is no such slot.
#[macro_export]
macro_rules! message_slot {
    ($index:expr, $name:ident => $body:expr) => {
        $crate::slot_of!($index, $name => $body;
            0 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18 19 20 21 22 23 24 25 26 27 28 29 30 31)
    };
}

// The two macros above count to these.
const _: () = assert!(STATE_SLOTS == 24 && MESSAGE_SLOTS == 32);

/// The replicated struct number `I` of the game, on one thing. In memory an entity is this side's `Entity` bits.
#[derive(Clone, Debug)]
pub struct StateSlot<const I: usize> {
    layout: Arc<Layout>,
    bytes: Vec<u8>,
}

impl<const I: usize> StateSlot<I> {
    pub fn new(layout: Arc<Layout>, bytes: Vec<u8>) -> Self {
        Self { layout, bytes }
    }

    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }

    pub(crate) fn replace(&mut self, bytes: Vec<u8>) {
        self.bytes = bytes;
    }

    /// Whether a prediction was wrong.
    pub(crate) fn differs(a: &Self, b: &Self) -> bool {
        a.layout.differ(&a.bytes, &b.bytes)
    }
}

impl<const I: usize> PartialEq for StateSlot<I> {
    fn eq(&self, other: &Self) -> bool {
        self.bytes == other.bytes
    }
}

impl<const I: usize> Interpolate for StateSlot<I> {
    fn interpolate(a: &Self, b: &Self, t: f32) -> Self {
        Self::new(a.layout.clone(), a.layout.blend(&a.bytes, &b.bytes, t))
    }
}

/// Bytes on the wire: those of the value, with each entity as its `NetId`.
pub(crate) struct StateCodec<const I: usize> {
    pub(crate) layout: Arc<Layout>,
    pub(crate) hash: u64,
}

impl<const I: usize> NetCodec<StateSlot<I>> for StateCodec<I> {
    fn encode(&self, value: &StateSlot<I>, w: &mut Writer, ctx: &EncodeCtx<'_>) {
        for (at, field) in self.layout.places(value.bytes.len()) {
            let bytes = &value.bytes[at];
            if field.kind == Kind::Entity {
                let mut bits = [0; 8];
                bits.copy_from_slice(bytes);
                let id = Entity::from_bits(u64::from_le_bytes(bits)).and_then(|e| ctx.net_id(e));
                w.varu32(id.map_or(0, |id| id.0));
            } else {
                w.raw(bytes);
            }
        }
    }

    fn decode(&self, r: &mut Reader<'_>, ctx: &mut DecodeCtx<'_>) -> Result<StateSlot<I>, DecodeError> {
        let mut bytes = Vec::with_capacity(self.layout.size().unwrap_or(0));
        for field in &self.layout.fields {
            if field.kind == Kind::Entity {
                let id = r.varu32()?;
                // An entity that is not there yet makes the engine try again later.
                let entity = (id != 0).then(|| ctx.entity(NetId(id))).flatten();
                bytes.extend_from_slice(&entity.map_or(0, |e| e.to_bits().get()).to_le_bytes());
            } else {
                let size = field.kind.size().ok_or(DecodeError::Invalid("a state of no size"))?;
                bytes.extend_from_slice(r.raw(size)?);
            }
        }
        Ok(StateSlot::new(self.layout.clone(), bytes))
    }

    fn schema_id(&self) -> String {
        format!("cs-state:{:016x}", self.hash)
    }
}

/// The message number `I` of the game: its bytes, with entities as `NetId`s.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct MessageSlot<const I: usize>(pub Vec<u8>);

impl<const I: usize> NetMessage for MessageSlot<I> {}

/// The input of the game, as bytes. No bytes mean that nothing is pressed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CsInput {
    bytes: [u8; MAX_INPUT_BYTES],
    len: u8,
}

impl Default for CsInput {
    fn default() -> Self {
        Self {
            bytes: [0; MAX_INPUT_BYTES],
            len: 0,
        }
    }
}

impl CsInput {
    /// An input from packed bytes; what is beyond [`MAX_INPUT_BYTES`] is cut off.
    pub fn new(bytes: &[u8]) -> Self {
        let mut input = Self::default();
        let n = bytes.len().min(MAX_INPUT_BYTES);
        input.bytes[..n].copy_from_slice(&bytes[..n]);
        input.len = n as u8;
        input
    }

    pub fn bytes(&self) -> &[u8] {
        &self.bytes[..usize::from(self.len)]
    }

    /// Write the input as a value of `layout` into `to`, which has its size: safe to use, and all zero if these
    /// bytes are not such a value.
    pub fn value(&self, layout: &Layout, to: &mut [u8]) {
        if to.len() == self.bytes().len() {
            to.copy_from_slice(self.bytes());
            layout.sanitize(to);
        } else {
            to.fill(0);
        }
    }
}

impl Serialize for CsInput {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_bytes(self.bytes())
    }
}

impl<'de> Deserialize<'de> for CsInput {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Bytes;
        impl Visitor<'_> for Bytes {
            type Value = CsInput;

            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                write!(f, "at most {MAX_INPUT_BYTES} bytes of input")
            }

            fn visit_bytes<E: de::Error>(self, v: &[u8]) -> Result<CsInput, E> {
                if v.len() > MAX_INPUT_BYTES {
                    return Err(E::invalid_length(v.len(), &self));
                }
                Ok(CsInput::new(v))
            }
        }
        deserializer.deserialize_bytes(Bytes)
    }
}

impl NetInput for CsInput {}

/// What a thing is drawn as: a scene file of the game.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Look(pub String);

/// The bytes of the replicated struct number `index` on a thing, if it has it.
pub fn state_of(world: &World, entity: Entity, index: usize) -> Option<Vec<u8>> {
    state_slot!(index, I => world.get::<&StateSlot<I>>(entity).ok().map(|s| s.bytes.clone())).flatten()
}

/// Put the replicated struct number `index` on a thing, or change it. `false` without the thing or the slot.
pub fn set_state(world: &mut World, entity: Entity, index: usize, layout: &Arc<Layout>, bytes: Vec<u8>) -> bool {
    state_slot!(index, I => {
        if world.satisfies::<&StateSlot<I>>(entity) {
            world.get::<&mut StateSlot<I>>(entity).map(|mut s| s.replace(bytes)).is_ok()
        } else {
            world.insert_one(entity, StateSlot::<I>::new(layout.clone(), bytes)).is_ok()
        }
    })
    .unwrap_or(false)
}

/// Take the replicated struct number `index` off a thing.
pub fn remove_state(world: &mut World, entity: Entity, index: usize) -> bool {
    state_slot!(index, I => world.remove_one::<StateSlot<I>>(entity).is_ok()).unwrap_or(false)
}

/// The input that drives a thing in this tick, if a player controls it.
pub fn input_of(world: &World, entity: Entity) -> Option<CsInput> {
    world.get::<&PlayerInput<CsInput>>(entity).ok().map(|i| i.0.clone())
}
