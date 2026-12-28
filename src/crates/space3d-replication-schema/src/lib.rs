//! Game-facing ECS contracts shared by both sides of replication.
//!
//! The packet format lives in `space3d-replication-protocol`. This layer maps entity
//! references and encodes component values before the runtime builds snapshots.
//! It needs neither a network connection nor a running replication plugin.
#![warn(missing_docs)]

mod codec;
pub mod components;
pub mod input;
pub mod mapping;
pub mod messages;
pub mod quant;
mod rules;
pub mod sim;
pub mod snapshot;

pub use codec::{MappedCodec, NetCodec, PostcardCodec};
pub use rules::{
    Audience, ClientMode, ComponentInfo, ComponentKind, Direction, EventTiming, ExtrapolateFn, Interpolate,
    MessageConfig, SendRule,
};
use space3d_replication_protocol::{NetClientId, NetId, PlayerId, Tick, wire};

/// Deterministic fast hash map (fixed-key aHash: iteration order is reproducible across runs,
/// which the harness' byte-level determinism relies on). Keys are server-assigned ids, so
/// HashDoS is not a concern.
pub type FastMap<K, V> = std::collections::HashMap<K, V, std::hash::BuildHasherDefault<ahash::AHasher>>;
