//! A lobby that the player waits in: where the service says it stands, asked again and again, what the player does
//! there, and the ticket for its room once its host has started it.

use crate::way::{LEAST_WAIT, LOST_AGAIN, LOST_LINK, answer};
use crate::{Account, Trouble};
use space3d_replication::PlayerId;
use space3d_replication::api::{Assignment, LobbyPhase, LobbyState};
use space3d_tasks::Task;
use std::time::Duration;
use web_time::Instant;

/// The wait between two questions of where the lobby stands, each of which the service answers after a change or a
/// second.
const BETWEEN_ASKS: Duration = Duration::from_millis(250);
/// What the player does waits this long after the service refused it, or had no room for a start: a game may ask in
/// every tick.
const AFTER_REFUSAL: Duration = Duration::from_secs(2);
/// A ticket taken up longer than this after it was asked for is asked for again: the program ran no frames meanwhile, as
/// a hidden browser tab does, and the ticket may have run out. The service makes a new one then.
const STALE_TICKET: Duration = Duration::from_secs(20);

/// What a turn of the lobby found.
pub(crate) enum Turn {
    /// Nothing changed in who is in it.
    Same,
    /// Who is in it, or how it stands, changed.
    Changed,
    /// It started: join this room.
    Start(Assignment),
    /// It is over, and why.
    Over(String),
}

pub(crate) struct Lobby {
    state: LobbyState,
    me: PlayerId,
    /// The question where it stands that is under way, and when to ask the next one.
    asking: Option<Task<Result<Option<LobbyState>, Trouble>>>,
    next: Instant,
    /// What the player does there that is under way: its answer says where the lobby stands too.
    doing: Option<Task<Result<LobbyState, Trouble>>>,
    /// When the question or what the player did was sent.
    asked: Instant,
    /// Whether the player wants to be ready, and whether to start it, until the service is asked.
    ready: Option<bool>,
    start: bool,
    /// Until then, what the player wants waits.
    hold: Instant,
    /// Something was refused, and the service has not said since where the lobby stands: what the player wants waits
    /// for that too, as doing it drops the question.
    unsure: bool,
    /// When the service last answered.
    heard: Instant,
    /// Why what the player did last was refused, until something of theirs goes through or the lobby changes.
    refused: String,
    /// Why the service is not heard, until it is.
    unheard: String,
}

impl Lobby {
    pub fn new(state: LobbyState, me: u64, now: Instant) -> Self {
        Self {
            state,
            me: PlayerId(me),
            asking: None,
            next: now,
            doing: None,
            asked: now,
            ready: None,
            start: false,
            hold: now,
            unsure: false,
            heard: now,
            refused: String::new(),
            unheard: String::new(),
        }
    }

    pub fn id(&self) -> &str {
        &self.state.lobby_id
    }

    pub fn state(&self) -> &LobbyState {
        &self.state
    }

    /// The account's number.
    pub fn me(&self) -> PlayerId {
        self.me
    }

    /// What to tell the player: that the service is not heard, or that what they did was refused.
    pub fn why(&self) -> &str {
        if self.unheard.is_empty() {
            &self.refused
        } else {
            &self.unheard
        }
    }

    pub fn set_ready(&mut self, ready: bool) {
        self.ready = Some(ready);
    }

    pub fn ask_start(&mut self) {
        self.start = self.state.host == self.me;
    }

    /// One step: at most one question and one thing that the player does are under way.
    pub fn advance(&mut self, account: &Account, now: Instant) -> Turn {
        // The answer to what the player did comes first: it is newer than that of a question from before it.
        if let Some(task) = &mut self.doing {
            let Some(result) = answer(task) else {
                return Turn::Same;
            };
            self.doing = None;
            self.next = now + BETWEEN_ASKS;
            return match result {
                Ok(state) => {
                    self.refused.clear();
                    self.take(state, true, now)
                }
                Err(trouble) => {
                    self.refused = trouble.why().to_owned();
                    self.hold = now + AFTER_REFUSAL;
                    self.unsure = true;
                    Turn::Same
                }
            };
        }
        if !self.unsure && now >= self.hold {
            let open = self.state.phase == LobbyPhase::Open;
            let mine = self.state.members.iter().find(|member| member.player_id == self.me);
            let is_ready = mine.map(|member| member.ready);
            if let Some(ready) = self.ready.take()
                && open
                && is_ready != Some(ready)
            {
                self.act(account.ready(self.id(), ready), now);
                return Turn::Same;
            }
            if std::mem::take(&mut self.start) && open {
                self.act(account.start_lobby(self.id()), now);
                return Turn::Same;
            }
        }
        if let Some(task) = &mut self.asking {
            let Some(result) = answer(task) else {
                return Turn::Same;
            };
            self.asking = None;
            return match result {
                Ok(Some(state)) => {
                    self.next = now + BETWEEN_ASKS;
                    self.unsure = false;
                    self.take(state, false, now)
                }
                Ok(None) => Turn::Over("the lobby is gone, or this player was away from it too long".into()),
                Err(trouble) => self.not_heard(trouble, now),
            };
        }
        if now >= self.next {
            self.asking = Some(account.lobby(self.id()));
            self.asked = now;
        }
        Turn::Same
    }

    /// Do something there. The question under way is dropped: its answer may be from before.
    fn act(&mut self, doing: Task<Result<LobbyState, Trouble>>, now: Instant) {
        self.doing = Some(doing);
        self.asking = None;
        self.asked = now;
    }

    /// Where the service says the lobby stands now. `done`: it answers what the player did.
    fn take(&mut self, state: LobbyState, done: bool, now: Instant) -> Turn {
        self.heard = now;
        self.unheard.clear();
        if state.assignment.is_some() && now.saturating_duration_since(self.asked) > STALE_TICKET {
            self.next = now;
            return Turn::Same;
        }
        match state.phase {
            LobbyPhase::Closed => return Turn::Over("the lobby was closed".into()),
            LobbyPhase::InGame => {
                return match state.assignment {
                    Some(assignment) => Turn::Start(assignment),
                    // Only a question's answer is sure to name the room.
                    None if done => {
                        self.next = now;
                        Turn::Same
                    }
                    None => Turn::Over("the lobby started without this player".into()),
                };
            }
            LobbyPhase::Open | LobbyPhase::Starting => {}
        }
        if self.state == state {
            return Turn::Same;
        }
        // Back to waiting: the service had no room for it.
        let failed = self.state.phase == LobbyPhase::Starting && state.phase == LobbyPhase::Open;
        self.state = state;
        self.refused.clear();
        if failed {
            self.refused =
                "no room on the server for the lobby: it may be full, or run another version of the game".into();
            self.hold = now + AFTER_REFUSAL;
        }
        Turn::Changed
    }

    /// The service did not say where it stands: ask again, unless it has not answered for long.
    fn not_heard(&mut self, trouble: Trouble, now: Instant) -> Turn {
        let wait = match &trouble {
            Trouble::Later { after, .. } => after.map_or(LOST_AGAIN, |after| after.max(LEAST_WAIT)),
            Trouble::Network(_) => LOST_AGAIN,
            Trouble::Final(why) => return Turn::Over(why.clone()),
        };
        if now + wait > self.heard + LOST_LINK {
            return Turn::Over(trouble.why().to_owned());
        }
        self.unheard = trouble.why().to_owned();
        self.next = now + wait;
        Turn::Same
    }
}
