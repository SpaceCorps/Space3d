//! Map ECS values into a length-delimited component payload.

use crate::mapping::{DecodeCtx, EncodeCtx};
use crate::wire::{DecodeError, Reader, Writer};
use serde::Serialize;
use serde::de::DeserializeOwned;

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
