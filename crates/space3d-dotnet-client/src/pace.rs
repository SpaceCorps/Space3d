//! When the connects that the game asks for start. A game that connects whenever it is not online would else ask a
//! server that refuses it, or that has just dropped it, in every tick.

use space3d::core::{SystemCtx, Time};
use space3d_replication::client::ConnectTarget;
use std::time::Duration;

/// Two connects start at least this far apart.
const BETWEEN: Duration = Duration::from_secs(2);

/// The engine's time, which the waits are counted in.
pub(crate) fn now(ctx: &SystemCtx) -> Duration {
    ctx.resources.get::<Time>().map_or(Duration::ZERO, |time| time.elapsed)
}

#[derive(Default)]
pub(crate) struct Pace {
    /// The address and the name of the last connect that was asked.
    asked: Option<(String, String)>,
    /// When one last started.
    started: Option<Duration>,
    /// The last one asked waits for its turn.
    waiting: bool,
}

impl Pace {
    /// Whether this is what was asked last.
    pub fn is_again(&self, url: &str, name: &str) -> bool {
        self.asked.as_ref().is_some_and(|(u, n)| u == url && n == name)
    }

    /// The game asks for `url` as `name`: what to connect to now, or nothing when it has to wait.
    pub fn ask(&mut self, url: &str, name: &str, now: Duration) -> Option<ConnectTarget> {
        self.asked = Some((url.to_owned(), name.to_owned()));
        self.waiting = true;
        self.due(now)
    }

    /// The one that waits, once its turn has come.
    pub fn due(&mut self, now: Duration) -> Option<ConnectTarget> {
        if !self.waiting || self.started.is_some_and(|started| now < started + BETWEEN) {
            return None;
        }
        let (url, name) = self.asked.clone()?;
        self.waiting = false;
        self.started = Some(now);
        Some(ConnectTarget::Dev { url, name })
    }

    /// Whether a connect waits: the game is `Connecting`.
    pub fn is_waiting(&self) -> bool {
        self.waiting
    }

    /// The game left, or joins a room in another way.
    pub fn cancel(&mut self) {
        self.waiting = false;
    }
}
