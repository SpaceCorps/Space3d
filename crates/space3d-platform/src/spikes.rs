//! A browser under pointer lock can report one huge movement that the mouse never made (Chrome
//! on Windows does, most with fast mice and just after the lock). A game that turns its camera
//! by it jumps, sometimes half a turn. This drops those.

use glam::Vec2;

/// A movement longer than this, in pixels, can be a spike...
const FAR: f32 = 200.0;
/// ...if it is also this many times longer than the one before it.
const SUDDEN: f32 = 5.0;

#[derive(Default)]
pub(crate) struct SpikeGuard {
    /// Whether a movement has been seen since the pointer was locked.
    settled: bool,
    /// Length of the one before.
    last: f32,
}

impl SpikeGuard {
    /// What of a movement to use: all of it, or nothing.
    pub(crate) fn filter(&mut self, delta: Vec2, locked: bool) -> Vec2 {
        if !locked {
            *self = Self::default();
            return delta;
        }
        // Browsers pad a batch of movements with empty ones, which say nothing about speed.
        let length = delta.length();
        if length == 0.0 {
            return delta;
        }
        let first = !std::mem::replace(&mut self.settled, true);
        let before = std::mem::replace(&mut self.last, length);
        let spike = length > FAR && length > before * SUDDEN;
        if spike && !first {
            tracing::info!("dropped a jump of the locked pointer: {length:.0} px after {before:.0} px");
        }
        if first || spike { Vec2::ZERO } else { delta }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What gets through of movements to the right under a locked pointer.
    fn through(moves: &[f32]) -> Vec<f32> {
        let mut guard = SpikeGuard::default();
        guard.filter(Vec2::X, true);
        moves.iter().map(|&x| guard.filter(Vec2::new(x, 0.0), true).x).collect()
    }

    #[test]
    fn a_lone_jump_is_dropped() {
        assert_eq!(through(&[4.0, -900.0, 5.0, 1400.0, 6.0]), [4.0, 0.0, 5.0, 0.0, 6.0]);
    }

    #[test]
    fn a_fast_turn_gets_through() {
        // Speeding up, as a hand does.
        assert_eq!(through(&[20.0, 90.0, 300.0, 600.0]), [20.0, 90.0, 300.0, 600.0]);
        // Faster than a hand starts: one sample is lost, no more.
        assert_eq!(through(&[5.0, 300.0, 320.0, 340.0]), [5.0, 0.0, 320.0, 340.0]);
        // Empty movements between full ones (Firefox) do not make each full one look sudden.
        assert_eq!(
            through(&[150.0, 0.0, 0.0, 260.0, 0.0, 270.0]),
            [150.0, 0.0, 0.0, 260.0, 0.0, 270.0]
        );
    }

    #[test]
    fn the_first_movement_after_locking_is_dropped() {
        let mut guard = SpikeGuard::default();
        let jump = Vec2::new(500.0, -300.0);
        // An unlocked pointer is left alone.
        assert_eq!(guard.filter(jump, false), jump);
        assert_eq!(guard.filter(Vec2::ZERO, true), Vec2::ZERO);
        assert_eq!(guard.filter(Vec2::ONE, true), Vec2::ZERO);
        assert_eq!(guard.filter(Vec2::ONE, true), Vec2::ONE);
        // And again after the next lock.
        assert_eq!(guard.filter(jump, false), jump);
        assert_eq!(guard.filter(Vec2::ONE, true), Vec2::ZERO);
    }
}
