//! Timestamped component history used for interpolation and bounded extrapolation.

use crate::Tick;
use std::collections::VecDeque;

/// Time-ordered samples of one component (capacity 32).
#[derive(Clone, Debug)]
pub struct SnapshotBuffer<T> {
    samples: VecDeque<(Tick, T)>,
    /// Extra render delay (ticks) of this entity: how far its budget-deferred updates trail
    /// the nominal send interval.
    lag: f64,
}

impl<T> Default for SnapshotBuffer<T> {
    fn default() -> Self {
        Self {
            samples: VecDeque::new(),
            lag: 0.0,
        }
    }
}

impl<T: Clone> SnapshotBuffer<T> {
    /// Maximum samples kept.
    pub const CAPACITY: usize = 32;

    /// Insert a sample (ignores duplicates / out-of-order older than the oldest kept), every
    /// snapshot received (`send_interval` apart). A sample arriving more than `send_interval`
    /// ticks after the newest one gets a copy of the newest value inserted at
    /// `tick − send_interval` first (rest → move gap fix).
    pub fn push(&mut self, tick: Tick, value: T, send_interval: u8) {
        let before = Tick(tick.0.saturating_sub(u32::from(send_interval.max(1))));
        self.push_sample(tick, value, send_interval, false, before);
    }

    /// Like [`Self::push`]. `received_before`: the newest other snapshot the client received
    /// before this one. Only when it lies inside the gap since the newest sample did the
    /// entity provably rest (that snapshot did not carry it): the newest value is held until
    /// `received_before`. Otherwise the snapshots in between were lost or skipped and the entity
    /// interpolates across the gap. `deferred` (the record's `DEFERRED` op bit): the server's
    /// budget held the entity's changes back, so the gap was motion, not rest: no hold sample is
    /// inserted, and the entity's render [`Self::lag`] grows to cover such gaps (it shrinks
    /// again, slowly, once updates arrive at the nominal rate).
    pub fn push_sample(&mut self, tick: Tick, value: T, send_interval: u8, deferred: bool, received_before: Tick) {
        let interval = u32::from(send_interval.max(1));
        match self.samples.back() {
            None => self.samples.push_back((tick, value)),
            Some((newest, newest_value)) if tick > *newest => {
                let gap = tick.0 - newest.0;
                if deferred {
                    let behind = f64::from(gap.saturating_sub(interval));
                    self.lag = behind.max(self.lag * 0.95);
                } else {
                    if gap > interval && received_before > *newest && received_before < tick {
                        let hold = (received_before, newest_value.clone());
                        self.samples.push_back(hold);
                    }
                    self.lag = (self.lag - 0.5).max(0.0);
                }
                self.samples.push_back((tick, value));
            }
            Some(_) => {
                // Out of order (datagram reordering): insert in place unless duplicate / too old.
                let Some(front) = self.samples.front() else { return };
                if tick < front.0 {
                    return;
                }
                match self.samples.binary_search_by_key(&tick, |(t, _)| *t) {
                    Ok(_) => {}
                    Err(pos) => self.samples.insert(pos, (tick, value)),
                }
            }
        }
        while self.samples.len() > Self::CAPACITY {
            self.samples.pop_front();
        }
    }

    /// Value at fractional `render_tick` using `lerp`; `None` if empty. Past the newest sample
    /// the value holds.
    pub fn sample(&self, render_tick: f64, lerp: fn(&T, &T, f32) -> T, max_extrapolate_ticks: f64) -> Option<T> {
        self.sample_with(render_tick, lerp, None, max_extrapolate_ticks)
    }

    /// Like [`Self::sample`], extrapolating past the newest sample with `extrapolate` for at most
    /// `max_extrapolate_ticks`, then freezing.
    pub fn sample_with(
        &self,
        render_tick: f64,
        lerp: fn(&T, &T, f32) -> T,
        extrapolate: Option<crate::ExtrapolateFn<T>>,
        max_extrapolate_ticks: f64,
    ) -> Option<T> {
        let (first_tick, first) = self.samples.front()?;
        if render_tick <= f64::from(first_tick.0) {
            return Some(first.clone());
        }
        let (last_tick, last) = self.samples.back()?;
        let last_t = f64::from(last_tick.0);
        if render_tick >= last_t {
            let over = (render_tick - last_t).min(max_extrapolate_ticks.max(0.0));
            if over > 0.0
                && let Some(f) = extrapolate
                && self.samples.len() >= 2
            {
                let (prev_tick, prev) = &self.samples[self.samples.len() - 2];
                let span = last_t - f64::from(prev_tick.0);
                if span > 0.0
                    && let Some(v) = f(prev, last, (over / span) as f32)
                {
                    return Some(v);
                }
            }
            return Some(last.clone());
        }
        // First sample strictly after the render tick.
        let idx = self.samples.partition_point(|(t, _)| f64::from(t.0) <= render_tick);
        let (bt, b) = &self.samples[idx];
        let (at, a) = &self.samples[idx - 1];
        let span = f64::from(bt.0 - at.0);
        let frac = ((render_tick - f64::from(at.0)) / span).clamp(0.0, 1.0) as f32;
        Some(lerp(a, b, frac))
    }

    /// Drop samples older than `tick`, keeping one at or before it (the lerp origin) and never
    /// fewer than two (extrapolation needs the last two).
    pub fn prune(&mut self, tick: Tick) {
        while self.samples.len() > 2 && self.samples[1].0 <= tick {
            self.samples.pop_front();
        }
    }

    /// Extra render delay of this entity in ticks (0 for entities updated every snapshot).
    pub fn lag(&self) -> f64 {
        self.lag
    }

    /// Newest sample.
    pub fn newest(&self) -> Option<&(Tick, T)> {
        self.samples.back()
    }

    /// Oldest sample.
    pub fn oldest(&self) -> Option<&(Tick, T)> {
        self.samples.front()
    }

    /// Drop everything.
    pub fn clear(&mut self) {
        self.samples.clear();
        self.lag = 0.0;
    }

    /// Number of samples.
    pub fn len(&self) -> usize {
        self.samples.len()
    }

    /// Whether empty.
    pub fn is_empty(&self) -> bool {
        self.samples.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Interpolate;

    fn lerp(a: &f32, b: &f32, t: f32) -> f32 {
        a + (b - a) * t
    }

    #[test]
    fn interpolates_between_samples() {
        let mut b = SnapshotBuffer::default();
        b.push(Tick(10), 0.0f32, 2);
        b.push(Tick(12), 2.0, 2);
        b.push(Tick(14), 6.0, 2);
        assert_eq!(b.sample(9.0, lerp, 6.0), Some(0.0));
        assert_eq!(b.sample(11.0, lerp, 6.0), Some(1.0));
        assert_eq!(b.sample(13.5, lerp, 6.0), Some(5.0));
        // Holds past the end without an extrapolator.
        assert_eq!(b.sample(20.0, lerp, 6.0), Some(6.0));
    }

    #[test]
    fn extrapolation_is_capped() {
        let mut b = SnapshotBuffer::default();
        b.push(Tick(10), 0.0f32, 2);
        b.push(Tick(12), 2.0, 2);
        let ex = Some(<f32 as Interpolate>::extrapolate as fn(&f32, &f32, f32) -> Option<f32>);
        assert_eq!(b.sample_with(13.0, lerp, ex, 6.0), Some(3.0));
        // Frozen after 6 ticks of extrapolation.
        assert_eq!(b.sample_with(30.0, lerp, ex, 6.0), Some(8.0));
    }

    #[test]
    fn gap_fix_prevents_sliding_from_rest() {
        let mut b = SnapshotBuffer::default();
        // At rest at 0 since tick 10 (unchanged values are not re-sent), then moves at tick 40.
        b.push(Tick(10), 0.0f32, 2);
        b.push(Tick(40), 4.0, 2);
        // Without the fix the entity would slide from tick 10 to 40; with it, it stays until 38.
        assert_eq!(b.sample(30.0, lerp, 6.0), Some(0.0));
        assert_eq!(b.sample(38.0, lerp, 6.0), Some(0.0));
        assert_eq!(b.sample(39.0, lerp, 6.0), Some(2.0));
    }

    /// Regression: on a datagram link a lost snapshot leaves the same gap as rest, and the gap
    /// fix held the previous value there: every lost snapshot stepped a moving remote entity
    /// back. A hold is only inserted when a snapshot received inside the gap did not carry the
    /// entity.
    #[test]
    fn a_lost_snapshot_is_not_taken_for_rest() {
        let mut b = SnapshotBuffer::default();
        // A mover at 1 unit/tick, snapshots every 2 ticks; the one for tick 14 is lost.
        b.push_sample(Tick(10), 10.0f32, 2, false, Tick(8));
        b.push_sample(Tick(12), 12.0, 2, false, Tick(10));
        b.push_sample(Tick(16), 16.0, 2, false, Tick(12));
        assert_eq!(b.len(), 3, "no hold sample");
        assert_eq!(b.sample(13.0, lerp, 0.0), Some(13.0));
        assert_eq!(
            b.sample(14.5, lerp, 0.0),
            Some(14.5),
            "keeps moving across the lost snapshot"
        );
        // At rest: the snapshots for 18 .. 24 arrived without it, then it moves again.
        b.push_sample(Tick(26), 20.0, 2, false, Tick(24));
        assert_eq!(b.sample(24.0, lerp, 0.0), Some(16.0), "held while observed at rest");
        assert_eq!(b.sample(25.0, lerp, 0.0), Some(18.0));
        // No snapshot known to have arrived inside the gap (an older, reordered one): no hold.
        b.push_sample(Tick(32), 26.0, 2, false, Tick(32));
        assert_eq!(b.sample(29.0, lerp, 0.0), Some(23.0));
    }

    #[test]
    fn deferred_updates_interpolate_across_the_gap_with_a_lag() {
        let mut b = SnapshotBuffer::default();
        // A mover at 1 unit/tick updated every 10 ticks because the budget defers it.
        b.push_sample(Tick(10), 10.0f32, 2, false, Tick(8));
        b.push_sample(Tick(20), 20.0, 2, true, Tick(18));
        assert_eq!(b.len(), 2, "no hold sample for a deferred gap");
        assert_eq!(b.lag(), 8.0);
        assert_eq!(b.sample(15.0, lerp, 0.0), Some(15.0), "moves across the gap");
        b.push_sample(Tick(30), 30.0, 2, true, Tick(28));
        assert!(b.lag() >= 8.0);
        // Back to the nominal rate: the lag decays.
        for t in 0..40 {
            b.push_sample(Tick(32 + t * 2), 32.0 + t as f32 * 2.0, 2, false, Tick(30 + t * 2));
        }
        assert_eq!(b.lag(), 0.0);
        b.clear();
        assert_eq!(b.lag(), 0.0);
    }

    #[test]
    fn out_of_order_and_duplicates() {
        let mut b = SnapshotBuffer::default();
        b.push(Tick(10), 1.0f32, 2);
        b.push(Tick(14), 3.0, 4);
        b.push(Tick(12), 2.0, 2);
        b.push(Tick(12), 9.0, 2);
        b.push(Tick(2), 9.0, 2);
        let ticks: Vec<u32> = b.samples.iter().map(|(t, _)| t.0).collect();
        assert_eq!(ticks, vec![10, 12, 14]);
        b.prune(Tick(13));
        assert_eq!(b.len(), 2);
        for i in 0..40 {
            b.push(Tick(20 + i), i as f32, 1);
        }
        assert_eq!(b.len(), SnapshotBuffer::<f32>::CAPACITY);
    }
}
