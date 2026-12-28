//! Admission helpers shared by the replication server and the dedicated server.
//!
//! The caller owns the clock and decides what to do when a request is refused.
//! The replication server keeps buckets per link. The gateway keeps them per key.
//!
//! ```
//! use space3d_server_admission::TokenBucket;
//! use std::time::Duration;
//!
//! let mut requests = TokenBucket::new(2.0, 1.0);
//! assert!(requests.take(Duration::ZERO, 1.0));
//! assert!(!requests.take(Duration::ZERO, 1.0));
//! assert!(requests.take(Duration::from_millis(500), 1.0));
//! ```
#![warn(missing_docs)]

use std::time::Duration;

/// Constant-time byte comparison (no early exit), for resume secrets.
pub fn ct_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

/// Deterministic token bucket (time injected by the caller).
#[derive(Clone, Debug)]
pub struct TokenBucket {
    rate: f64,
    burst: f64,
    tokens: f64,
    last: Duration,
}

impl TokenBucket {
    /// `rate` per second with `burst` capacity (starts full).
    pub fn new(rate: f64, burst: f64) -> Self {
        Self {
            rate,
            burst,
            tokens: burst,
            last: Duration::ZERO,
        }
    }

    /// Start counting at `now` (avoids a refill burst from time zero).
    pub fn starting_at(mut self, now: Duration) -> Self {
        self.last = now;
        self
    }

    /// Take `n` tokens at `now`; `false` if not enough.
    pub fn take(&mut self, now: Duration, n: f64) -> bool {
        let dt = now.saturating_sub(self.last).as_secs_f64();
        self.last = now.max(self.last);
        // Only time that passed caps at the burst: see `refill_waited`.
        if dt > 0.0 {
            self.tokens = (self.tokens + dt * self.rate).min(self.burst);
        }
        if self.tokens >= n {
            self.tokens -= n;
            true
        } else {
            false
        }
    }

    /// Refill at `now` when what is taken next may have waited `waited` for a late tick: the
    /// refill of that time goes on top of the burst, until time passes again.
    pub fn refill_waited(&mut self, now: Duration, waited: Duration) {
        let dt = now.saturating_sub(self.last).as_secs_f64();
        self.last = now.max(self.last);
        let cap = self.burst + waited.as_secs_f64() * self.rate;
        self.tokens = (self.tokens + dt * self.rate).min(cap);
    }

    /// Tokens currently available (without refilling).
    pub fn tokens(&self) -> f64 {
        self.tokens
    }

    /// Give back `n` tokens taken for an attempt that turned out not to count (capped at the
    /// burst).
    pub fn refund(&mut self, n: f64) {
        self.tokens = (self.tokens + n).min(self.burst);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn token_bucket_refills() {
        let mut b = TokenBucket::new(10.0, 2.0);
        assert!(b.take(Duration::ZERO, 1.0));
        assert!(b.take(Duration::ZERO, 1.0));
        assert!(!b.take(Duration::ZERO, 1.0));
        assert!(b.take(Duration::from_millis(100), 1.0));
        assert!(!b.take(Duration::from_millis(100), 1.0));
        // Never exceeds the burst.
        assert!(b.take(Duration::from_secs(100), 2.0));
        assert!(!b.take(Duration::from_secs(100), 1.0));
    }

    #[test]
    fn only_a_late_batch_can_spend_more_than_the_burst() {
        let start = Duration::from_secs(10);
        let mut bucket = TokenBucket::new(2.0, 1.0).starting_at(start);
        let late = start + Duration::from_secs(1);
        bucket.refill_waited(late, Duration::from_millis(500));
        assert_eq!(bucket.tokens(), 2.0);
        assert!(bucket.take(late, 2.0));
        assert!(!bucket.take(start, 1.0));
        assert!(!bucket.take(late, 1.0));
        assert!(bucket.take(late + Duration::from_millis(500), 1.0));
        bucket.refund(2.0);
        assert_eq!(bucket.tokens(), 1.0);
    }

    #[test]
    fn equality_handles_empty_and_different_length_inputs() {
        assert!(ct_eq(&[], &[]));
        assert!(ct_eq(&[7; 16], &[7; 16]));
        assert!(!ct_eq(&[7; 15], &[7; 16]));
        assert!(!ct_eq(&[1, 2], &[1, 3]));
    }
}
