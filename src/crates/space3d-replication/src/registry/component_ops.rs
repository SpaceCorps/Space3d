//! Typed component codecs and the client-side application of deltas.

use super::{ComponentOps, TypedComponent};
#[cfg(feature = "client")]
use super::{DelayedQueue, InterpBuffer};
#[cfg(feature = "client")]
use crate::Tick;
use crate::mapping::{DecodeCtx, EncodeCtx};
use crate::wire::{DecodeError, Reader, Writer};
use space3d_core::hecs::Component;
use space3d_core::{Entity, World};

impl<T: Component + Clone> TypedComponent<T> {
    fn decode(&self, bytes: &[u8], ctx: &mut DecodeCtx<'_>) -> Result<T, DecodeError> {
        let mut r = Reader::new(bytes);
        let v = self.rule.codec.decode(&mut r, ctx)?;
        if ctx.has_unresolved() {
            return Err(DecodeError::Unresolved);
        }
        Ok(v)
    }
}

impl<T: Component + Clone> ComponentOps for TypedComponent<T> {
    fn contains(&self, world: &World, e: Entity) -> bool {
        world.satisfies::<&T>(e)
    }

    fn encode(&self, world: &World, e: Entity, w: &mut Writer, ctx: &EncodeCtx<'_>) -> bool {
        match world.get::<&T>(e) {
            Ok(v) => {
                self.rule.codec.encode(&v, w, ctx);
                true
            }
            Err(_) => false,
        }
    }

    fn apply(&self, world: &mut World, e: Entity, bytes: &[u8], ctx: &mut DecodeCtx<'_>) -> Result<(), DecodeError> {
        let v = self.decode(bytes, ctx)?;
        if let Ok(mut slot) = world.get::<&mut T>(e) {
            *slot = v;
            return Ok(());
        }
        world
            .insert_one(e, v)
            .map_err(|_| DecodeError::Invalid("entity despawned"))
    }

    fn check(&self, bytes: &[u8], ctx: &mut DecodeCtx<'_>) -> Result<(), DecodeError> {
        self.decode(bytes, ctx).map(|_| ())
    }

    fn remove(&self, world: &mut World, e: Entity) {
        let _ = world.remove_one::<T>(e);
        #[cfg(feature = "client")]
        self.clear_buffers(world, e);
    }

    fn quantize(
        &self,
        world: &mut World,
        e: Entity,
        enc: &EncodeCtx<'_>,
        dec: &mut DecodeCtx<'_>,
        out: &mut Writer,
    ) -> bool {
        let Ok(mut slot) = world.get::<&mut T>(e) else {
            return false;
        };
        out.clear();
        self.rule.codec.encode(&slot, out, enc);
        dec.reset();
        let mut r = Reader::new(out.as_slice());
        let Ok(v) = self.rule.codec.decode(&mut r, dec) else {
            return false;
        };
        if dec.has_unresolved() {
            return false;
        }
        out.clear();
        self.rule.codec.encode(&v, out, enc);
        *slot = v;
        true
    }

    fn differs(&self, a: &[u8], b: &[u8], ctx: &mut DecodeCtx<'_>) -> bool {
        match self.rule.rollback_when {
            None => a != b,
            Some(f) => {
                ctx.reset();
                let va = self.decode(a, ctx);
                ctx.reset();
                let vb = self.decode(b, ctx);
                match (va, vb) {
                    (Ok(va), Ok(vb)) => f(&va, &vb),
                    _ => a != b,
                }
            }
        }
    }

    #[cfg(feature = "client")]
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
    ) -> Result<(), DecodeError> {
        let v = self.decode(bytes, ctx)?;
        if let Ok(mut buf) = world.get::<&mut InterpBuffer<T>>(e) {
            buf.0.push_sample(tick, v, send_interval, deferred, received_before);
            return Ok(());
        }
        let mut buf = crate::client::interpolation::SnapshotBuffer::default();
        buf.push_sample(tick, v.clone(), send_interval, deferred, received_before);
        let has_value = world.satisfies::<&T>(e);
        let res = if has_value {
            world.insert_one(e, InterpBuffer(buf))
        } else {
            world.insert(e, (InterpBuffer(buf), v))
        };
        res.map_err(|_| DecodeError::Invalid("entity despawned"))
    }

    #[cfg(feature = "client")]
    fn interpolate_all(&self, world: &mut World, render_tick: f64, max_extrapolate_ticks: f64, newest_snapshot: Tick) {
        let Some(lerp) = self.rule.interpolate else {
            return;
        };
        let extrapolate = self.rule.extrapolate;
        for (buf, value) in world
            .query_mut::<(&mut InterpBuffer<T>, &mut T)>()
            .without::<&crate::Predicted>()
        {
            let current = buf.0.newest().is_some_and(|(t, _)| *t >= newest_snapshot);
            let max_ext = if current { max_extrapolate_ticks } else { 0.0 };
            // Entities the budget updates less often than every snapshot are drawn further
            // in the past (their own observed update gap), so they stay between two samples.
            let render = render_tick - buf.0.lag();
            if let Some(v) = buf.0.sample_with(render, lerp, extrapolate, max_ext) {
                *value = v;
            }
            // Keep one sample before the render tick for the next lerp.
            buf.0.prune(Tick(render.max(0.0).floor() as u32));
        }
    }

    /// Newest buffered (interpolated / delayed) value, encoded (harness convergence checks).
    #[cfg(feature = "harness")]
    fn newest_sample(&self, world: &World, e: Entity, w: &mut Writer, ctx: &EncodeCtx<'_>) -> Option<Tick> {
        if let Ok(buf) = world.get::<&InterpBuffer<T>>(e)
            && let Some((tick, v)) = buf.0.newest()
        {
            self.rule.codec.encode(v, w, ctx);
            return Some(*tick);
        }
        if let Ok(q) = world.get::<&DelayedQueue<T>>(e)
            && let Some((tick, v)) = q.0.back()
        {
            self.rule.codec.encode(v, w, ctx);
            return Some(*tick);
        }
        None
    }

    #[cfg(feature = "client")]
    fn push_delayed(
        &self,
        world: &mut World,
        e: Entity,
        tick: Tick,
        bytes: &[u8],
        ctx: &mut DecodeCtx<'_>,
    ) -> Result<(), DecodeError> {
        let v = self.decode(bytes, ctx)?;
        if let Ok(mut q) = world.get::<&mut DelayedQueue<T>>(e) {
            if q.0.back().is_none_or(|(t, _)| *t < tick) {
                q.0.push_back((tick, v));
                while q.0.len() > 64 {
                    q.0.pop_front();
                }
            }
            return Ok(());
        }
        let has_value = world.satisfies::<&T>(e);
        let q = DelayedQueue(std::collections::VecDeque::from([(tick, v.clone())]));
        let res = if has_value {
            world.insert_one(e, q)
        } else {
            // First value: show it immediately (the entity would be incomplete otherwise).
            world.insert(e, (q, v))
        };
        res.map_err(|_| DecodeError::Invalid("entity despawned"))
    }

    #[cfg(feature = "client")]
    fn release_delayed_all(&self, world: &mut World, render_tick: f64) {
        for (q, value) in world.query_mut::<(&mut DelayedQueue<T>, &mut T)>() {
            while let Some((tick, _)) = q.0.front() {
                if f64::from(tick.0) > render_tick {
                    break;
                }
                let (_, v) = q.0.pop_front().expect("front");
                *value = v;
            }
        }
    }

    #[cfg(feature = "client")]
    fn clear_buffers(&self, world: &mut World, e: Entity) {
        let _ = world.remove_one::<InterpBuffer<T>>(e);
        let _ = world.remove_one::<DelayedQueue<T>>(e);
    }
}
