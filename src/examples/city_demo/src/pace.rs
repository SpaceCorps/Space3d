//! Steps the tier down when the demo runs slowly: an adapter's name and type do not tell how
//! fast it is, and an integrated GPU starts at Medium.

/// How long nothing is judged after the city appears or the tier changes, in seconds.
const SETTLE: f32 = 1.5;
/// How long the frames are watched before they are judged, in seconds.
const WINDOW: f32 = 3.0;
/// A frame longer than this is slow, in seconds (20 frames a second).
const SLOW: f32 = 1.0 / 20.0;

/// Watches the frame times. [`Pace::default`] is off.
#[derive(Default)]
pub struct Pace {
    /// Off when the tier was asked for (`SPACE3D_QUALITY`, the Q key) and for pictures.
    pub on: bool,
    secs: f32,
    frames: u32,
    slow: u32,
}

impl Pace {
    pub fn new() -> Self {
        Self {
            on: true,
            ..Self::default()
        }
    }

    /// Add a frame of `dt` seconds. True when most frames of a window were slow: one long frame
    /// (a load, a tab that was hidden) does not count for more than a short one.
    pub fn frame(&mut self, dt: f32) -> bool {
        if !self.on {
            return false;
        }
        self.secs += dt;
        if self.secs <= SETTLE {
            return false;
        }
        self.frames += 1;
        self.slow += u32::from(dt > SLOW);
        if self.secs < SETTLE + WINDOW || self.frames < 8 {
            return false;
        }
        let slow = self.slow * 2 > self.frames;
        *self = Self::new();
        slow
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Whether `secs` of frames of `dt` ask for a lower tier.
    fn steps_down(pace: &mut Pace, dt: f32, secs: f32) -> bool {
        (0..(secs / dt) as u32).any(|_| pace.frame(dt))
    }

    #[test]
    fn slow_frames_step_down_and_fast_ones_do_not() {
        assert!(steps_down(&mut Pace::new(), 1.0 / 12.0, 6.0));
        assert!(!steps_down(&mut Pace::new(), 1.0 / 30.0, 60.0));
    }

    #[test]
    fn it_waits_for_the_start_to_settle() {
        assert!(!steps_down(&mut Pace::new(), 0.1, SETTLE + WINDOW - 0.5));
    }

    #[test]
    fn a_stall_is_not_a_slow_demo() {
        let mut pace = Pace::new();
        assert!(!steps_down(&mut pace, 1.0 / 60.0, 2.0));
        assert!(!pace.frame(30.0));
        assert!(!steps_down(&mut pace, 1.0 / 60.0, 10.0));
    }

    #[test]
    fn a_tier_that_was_asked_for_stays() {
        assert!(!steps_down(&mut Pace::default(), 0.2, 30.0));
    }
}
