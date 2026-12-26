//! When the room falls behind the clock: a busy or small host stalls, and ticks it cannot catch
//! up are never simulated (`space3d-server` drops the backlog beyond `max_catchup_ticks`).
//! Clients cannot know before it is over — they keep predicting at the nominal rate — and what
//! they sent meanwhile is read in one burst. None of that is held against them:
//!
//! * [`StallWatch::behind`] widens the "input too far ahead" violation by the ticks lost lately;
//! * [`StallWatch::waited`] lets the queued burst through the rate limits, also what a host that
//!   stalled the whole process reads from its sockets only over the ticks after.

use crate::Tick;
use std::time::Duration;

/// A tick this long after the one before is late: more than scheduling jitter, and well under
/// the half second of packets that the rate limit's burst takes anyway.
const LATE: Duration = Duration::from_millis(100);
/// No link has more queued than this: a client gives up on a silent server well before.
const MOST_WAITED: Duration = Duration::from_secs(10);
/// How long after a late tick its allowance is kept: a stall of the whole process leaves
/// packets in the sockets, which reach the inbox only after the first tick back. It is the
/// same allowance, not another one each tick.
const LATE_READS: Duration = Duration::from_millis(500);
/// Room ticks per bucket of the window over which lost ticks are remembered...
const BUCKET_TICKS: u32 = 60;
/// ...and its buckets: 10 s of room ticks at 60 Hz, far longer than a client needs to follow.
/// Counted in ticks, not time, so that a long stall does not forget what came before it.
const BUCKETS: usize = 10;

/// Watches the room's tick against its clock.
#[derive(Clone, Debug, Default)]
pub(crate) struct StallWatch {
    last: Option<Duration>,
    /// Least clock lead (`now × hz − tick`) seen in each bucket of room ticks.
    least: [Option<(u32, f64)>; BUCKETS],
    behind: u32,
    waited: Duration,
    /// [`LATE_READS`] after the late tick that `waited` is of.
    late_until: Duration,
    /// The last tick left packets in the inbox (more than `max_inbound_per_tick`).
    queued: bool,
}

impl StallWatch {
    /// Call once per tick, before the inbox is read.
    pub(crate) fn observe(&mut self, now: Duration, tick: Tick, hz: f64) {
        let gap = self.last.map_or(Duration::ZERO, |last| now.saturating_sub(last));
        self.last = Some(now);
        // An allowance ends with its reading time, however late the ticks since: a room that is
        // late on every tick must not keep the allowance of its worst stall.
        if !self.queued && now >= self.late_until {
            self.waited = Duration::ZERO;
        }
        let gap = gap.min(MOST_WAITED);
        if gap >= LATE.max(Duration::from_secs_f64(2.0 / hz.max(1.0))) && gap >= self.waited {
            self.waited = gap;
            self.late_until = now + LATE_READS;
        }
        let lead = now.as_secs_f64() * hz - f64::from(tick.0);
        let bucket = tick.0 / BUCKET_TICKS;
        let slot = &mut self.least[bucket as usize % BUCKETS];
        *slot = match *slot {
            Some((b, least)) if b == bucket => Some((b, least.min(lead))),
            _ => Some((bucket, lead)),
        };
        let least = self
            .least
            .iter()
            .flatten()
            .filter(|(b, _)| bucket.wrapping_sub(*b) < BUCKETS as u32)
            .fold(lead, |least, (_, l)| least.min(*l));
        self.behind = (lead - least) as u32;
    }

    /// Call after the inbox is read: whether packets are still in it.
    pub(crate) fn read(&mut self, queued: bool) {
        self.queued = queued;
    }

    /// Ticks the room has lost against the clock lately.
    pub(crate) fn behind(&self) -> u32 {
        self.behind
    }

    /// How long the packets read now may have waited for a late tick: zero again
    /// [`LATE_READS`] after it, unless a tick since was as late or packets are still queued.
    pub(crate) fn waited(&self) -> Duration {
        self.waited
    }
}
