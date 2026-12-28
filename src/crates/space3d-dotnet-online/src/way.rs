//! The way into a room: sign in, then quick play, the queue of a match or a lobby, join with the ticket, and quick
//! play again when that is worth it. A match or a lobby's room that is lost is over. One step a frame, nothing waits:
//! the calls are tasks, and a wait is a time to look at again. The saved data of the player and the end of the account
//! go by the same sign-in ([`crate::saves`]); while an account is being deleted, its way here waits.

use crate::account::TOO_MANY;
use crate::lobby::{Lobby, Turn};
use crate::saves::{Change, Key, Saves, What, Who};
use crate::signer::Signer;
use crate::{Account, Address, Trouble};
use space3d_replication::api::{Assignment, LobbyState, TicketId, TicketStatus};
use space3d_replication::client::{ConnectionState, FailReason};
use space3d_replication::protocol::handshake::{DisconnectCode, RejectCode};
use space3d_tasks::{Task, TaskState};
use std::time::Duration;
use web_time::Instant;

/// How long the first join is tried again, when the server says to ask later.
const FIRST_JOIN: Duration = Duration::from_secs(30);
/// How long the way back is tried after a link to a room was lost.
pub(crate) const LOST_LINK: Duration = Duration::from_secs(60);
/// The wait when the server names none: on the first join, and on the way back.
const AGAIN: Duration = Duration::from_secs(1);
pub(crate) const LOST_AGAIN: Duration = Duration::from_secs(2);
/// The shortest wait, whatever a server names.
pub(crate) const LEAST_WAIT: Duration = Duration::from_millis(500);
/// Two sign-ins start at least this far apart, however often the game asks; and two rooms are asked for this far
/// apart, however soon a server drops the player again.
const BETWEEN_STARTS: Duration = Duration::from_secs(2);

/// Where a sign-in leads.
#[derive(Clone, PartialEq, Eq)]
pub(crate) enum Goal {
    /// A room of the mode by quick play (`NET_SIGN_IN`).
    Play,
    /// A match from the queue of the mode (`NET_MATCH`).
    Match,
    /// A lobby of the player's own for the mode, of at most so many players (`NET_HOST`).
    Host(u16),
    /// The lobby that has this code (`NET_JOIN`).
    Join(String),
}

/// What C# asked for with `NET_SIGN_IN`, `NET_MATCH`, `NET_HOST` or `NET_JOIN`.
#[derive(Clone, PartialEq, Eq)]
pub(crate) struct Target {
    pub url: String,
    pub name: String,
    pub profile: String,
    pub folder: String,
    /// Empty for a join: the lobby says the mode.
    pub mode: String,
    pub goal: Goal,
}

enum Step {
    /// Signed out, or the engine's client has it from here on: it says where things stand.
    Out,
    /// Waits to start.
    Start(Instant),
    SigningIn(Task<Result<Account, Trouble>>),
    Asking(Task<Result<Assignment, Trouble>>),
    /// Asks for a place in the queue of a match: the ticket comes.
    Queueing(Task<Result<TicketId, Trouble>>),
    /// Asks where the search of the ticket stands; `None`: the service knows the ticket no more.
    Polling(TicketId, Task<Result<Option<TicketStatus>, Trouble>>),
    /// Asks again then.
    NextPoll(TicketId, Instant),
    /// Makes a lobby, or joins one by its code.
    Gathering(Task<Result<LobbyState, Trouble>>),
    /// Waits in a lobby for its host to start it.
    InLobby(Box<Lobby>),
    /// Waits to try again.
    Waiting(Instant),
    /// The engine's client joins the room at this address.
    Joining(String),
    /// In the room.
    Joined(String),
    /// Nothing more is tried.
    GaveUp,
}

/// The game and the build that plays it, for quick play.
pub(crate) struct Build {
    pub game: String,
    pub schema_hash: u64,
}

/// What C# is told of it.
pub(crate) struct View<'a> {
    /// The sign-in says where things stand, not the engine's client.
    pub owns: bool,
    /// The player was in a room, and is on the way back.
    pub returning: bool,
    /// A match is looked for, for `waited` seconds now.
    pub searching: bool,
    pub waited: f32,
    /// The player is in a lobby: a number that changes whenever what C# is told of it does.
    pub lobby: Option<u32>,
    /// Nothing more is tried.
    pub gave_up: bool,
    pub why: &'a str,
    pub name: &'a str,
}

/// The sign-in of a game and its way into a room, an engine resource.
pub(crate) struct Way {
    /// Filled in the first frame of a sign-in: nothing is registered after that.
    pub build: Option<Build>,
    target: Option<(Target, Address)>,
    step: Step,
    account: Option<Account>,
    signer: Signer,
    /// The loads and saves of the player's data, with a sign-in into a room or without one.
    pub saves: Saves,
    /// When trying ends: the first join, or the way back.
    until: Instant,
    /// The player was in a room, and is on the way back.
    lost: bool,
    /// A search got its ticket: the service is reached, so that one which fails now is worth asking again.
    queued: bool,
    /// When the match that is looked for was asked for.
    since: Option<Instant>,
    /// Changes with what C# is told of the lobby.
    seen: u32,
    why: String,
    /// The last reason to wait that was not being asked too often.
    told: Option<String>,
    started: Option<Instant>,
    /// When a room was last joined.
    joined: Option<Instant>,
    /// The account of this sign-in is to be deleted: it ends with it.
    leaving: bool,
}

impl Default for Way {
    fn default() -> Self {
        Self {
            build: None,
            target: None,
            step: Step::Out,
            account: None,
            signer: Signer::default(),
            saves: Saves::default(),
            until: Instant::now(),
            lost: false,
            queued: false,
            since: None,
            seen: 0,
            why: String::new(),
            told: None,
            started: None,
            joined: None,
            leaving: false,
        }
    }
}

impl Way {
    /// Whether this is being done already, so that asking again changes nothing.
    pub fn is_going(&self, target: &Target) -> bool {
        // A way whose account is being deleted goes nowhere: asked again, it starts anew.
        !self.leaving
            && self.target.as_ref().is_some_and(|(going, _)| going == target)
            && !matches!(self.step, Step::Out | Step::GaveUp)
    }

    /// Whether a sign-in was asked and not taken back.
    pub fn is_asked(&self) -> bool {
        self.target.is_some()
    }

    /// Sign in at `server`, as soon as the last start is long enough ago.
    pub fn start(&mut self, target: Target, server: Address) {
        // Trying the same again: what went wrong stays said until this try ends.
        let same = self.target.as_ref().is_some_and(|(before, _)| *before == target);
        let why = if same {
            std::mem::take(&mut self.why)
        } else {
            String::new()
        };
        self.stop();
        self.why = why;
        let now = Instant::now();
        let at = self.started.map_or(now, |started| now.max(started + BETWEEN_STARTS));
        self.since = (target.goal == Goal::Match).then_some(now);
        self.target = Some((target, server));
        self.step = Step::Start(at);
    }

    /// Forget what was asked, and drop what is under way: its answer is never looked at. A search is given up at the
    /// service too, so that it does not match this player with others, and a lobby is left.
    pub fn stop(&mut self) {
        if let Some(account) = &self.account {
            match std::mem::replace(&mut self.step, Step::Out) {
                Step::Queueing(ticket) => account.cancel_queued(ticket),
                Step::Polling(ticket, _) | Step::NextPoll(ticket, _) => account.cancel_ticket(&ticket),
                Step::Gathering(lobby) => account.leave_once_there(lobby),
                Step::InLobby(lobby) => account.leave_lobby(lobby.id()),
                _ => {}
            }
        }
        self.target = None;
        self.step = Step::Out;
        self.account = None;
        self.lost = false;
        self.queued = false;
        self.since = None;
        self.why.clear();
        self.told = None;
        self.leaving = false;
    }

    /// Ask for something that cannot be done. Gives whether this is news: a game may ask the same in every tick.
    pub fn refuse(&mut self, why: String) -> bool {
        let news = !(matches!(self.step, Step::GaveUp) && self.why == why);
        self.stop();
        self.why = why;
        self.step = Step::GaveUp;
        news
    }

    /// The lobby that the player is in.
    pub fn lobby(&self) -> Option<&Lobby> {
        match &self.step {
            Step::InLobby(lobby) => Some(lobby),
            _ => None,
        }
    }

    /// Say whether the player is ready, when they are in a lobby.
    pub fn ready(&mut self, ready: bool) {
        if let Step::InLobby(lobby) = &mut self.step {
            lobby.set_ready(ready);
        }
    }

    /// Start the lobby, when the player hosts one.
    pub fn start_lobby(&mut self) {
        if let Step::InLobby(lobby) = &mut self.step {
            lobby.ask_start();
        }
    }

    pub fn view(&self) -> View<'_> {
        let searching =
            self.matching() && !matches!(self.step, Step::Out | Step::Joining(_) | Step::Joined(_) | Step::GaveUp);
        View {
            owns: !matches!(self.step, Step::Out | Step::Joined(_)),
            returning: self.lost,
            searching,
            waited: self
                .since
                .filter(|_| searching)
                .map_or(0.0, |since| since.elapsed().as_secs_f32()),
            lobby: self.lobby().map(|_| self.seen),
            gave_up: matches!(self.step, Step::GaveUp),
            why: &self.why,
            // Without a sign-in into a room, that of the loads and saves.
            name: self.account.as_ref().map_or_else(|| self.saves.name(), Account::name),
        }
    }

    /// One step, given where the engine's client stands. An assignment to join now is given back.
    pub fn advance(&mut self, link: &ConnectionState) -> Option<Assignment> {
        let now = Instant::now();
        let mut join = None;
        // Nothing is asked for an account that is being deleted.
        let deleting = self.deleting();
        // A load or a save signs in to the same account: that goes first, so that one secret is made for this device.
        let taken = deleting || self.key().is_some_and(|key| self.saves.signs_in(&key));
        self.step = match std::mem::replace(&mut self.step, Step::Out) {
            Step::Start(at) if now >= at && !taken => {
                self.started = Some(now);
                self.until = now + FIRST_JOIN;
                self.sign_in(now)
            }
            Step::SigningIn(mut task) => match answer(&mut task) {
                None => Step::SigningIn(task),
                Some(Ok(account)) => {
                    if let Some(key) = self.key() {
                        self.saves.remember(key, account.clone());
                    }
                    self.account = Some(account);
                    if deleting { Step::Waiting(now) } else { self.ask(now) }
                }
                Some(Err(trouble)) => self.after(trouble, now),
            },
            Step::Asking(mut task) => match answer(&mut task) {
                None => Step::Asking(task),
                Some(Ok(assignment)) => self.enter(assignment, now, &mut join),
                Some(Err(trouble)) => self.after(trouble, now),
            },
            Step::Queueing(mut task) => match answer(&mut task) {
                None => Step::Queueing(task),
                Some(Ok(ticket)) => {
                    self.queued = true;
                    self.until = now + LOST_LINK;
                    self.why.clear();
                    self.told = None;
                    self.poll(ticket)
                }
                Some(Err(trouble)) => self.after(trouble, now),
            },
            Step::Polling(ticket, mut task) => match answer(&mut task) {
                None => Step::Polling(ticket, task),
                Some(Ok(Some(status))) => self.found(ticket, status, now, &mut join),
                // The service started again and forgot its tickets: a new one.
                Some(Ok(None)) => {
                    self.until = now + LOST_LINK;
                    Step::Waiting(now + LEAST_WAIT)
                }
                Some(Err(trouble)) => self.unanswered(ticket, trouble, now),
            },
            Step::NextPoll(ticket, at) if now >= at && !deleting => self.poll(ticket),
            Step::Gathering(mut task) => match answer(&mut task) {
                None => Step::Gathering(task),
                Some(Ok(state)) => {
                    self.why.clear();
                    self.told = None;
                    self.changed();
                    let me = self.account.as_ref().map_or(0, Account::player);
                    Step::InLobby(Box::new(Lobby::new(state, me, now)))
                }
                Some(Err(trouble)) => self.after(trouble, now),
            },
            // A lobby of an account that is being deleted is not asked about.
            Step::InLobby(mut lobby) if !deleting => {
                let turn = match &self.account {
                    Some(account) => lobby.advance(account, now),
                    None => Turn::Over("there is no account".into()),
                };
                self.why.clear();
                self.why.push_str(lobby.why());
                match turn {
                    Turn::Same => Step::InLobby(lobby),
                    Turn::Changed => {
                        self.changed();
                        Step::InLobby(lobby)
                    }
                    Turn::Start(assignment) => self.enter(assignment, now, &mut join),
                    Turn::Over(why) => self.give_up(why),
                }
            }
            Step::Waiting(at) if now >= at && !deleting && (self.account.is_some() || !taken) => match self.account {
                Some(_) => self.ask(now),
                None => self.sign_in(now),
            },
            Step::Joining(room) => match link {
                ConnectionState::Connected => {
                    self.lost = false;
                    self.why.clear();
                    Step::Joined(room)
                }
                // A match or a lobby's room that is lost is over: what the engine's client says stays.
                ConnectionState::Failed(reason) => match again(reason, &room, self.lost).filter(|_| !self.own_room()) {
                    Some(trouble) => self.after(trouble, now),
                    None => Step::Out,
                },
                // Left by something else.
                ConnectionState::Idle => Step::Out,
                _ => Step::Joining(room),
            },
            Step::Joined(room) => match link {
                ConnectionState::Failed(reason) => self.lose(reason, &room, now),
                ConnectionState::Idle => Step::Out,
                _ => Step::Joined(room),
            },
            step => step,
        };
        join
    }

    fn sign_in(&mut self, now: Instant) -> Step {
        let (Some((target, server)), Some(build)) = (&self.target, &self.build) else {
            return Step::Out;
        };
        match self
            .signer
            .sign_in(build, server, &target.folder, &target.profile, &target.name)
        {
            Ok(task) => Step::SigningIn(task),
            Err(trouble) => self.after(trouble, now),
        }
    }

    /// Join the room that the service gave, when the player may go there.
    fn enter(&mut self, assignment: Assignment, now: Instant, join: &mut Option<Assignment>) -> Step {
        match self
            .target
            .as_ref()
            .map(|(_, server)| server.room(&assignment.server_url))
        {
            Some(Ok(())) => {
                let room = assignment.server_url.clone();
                *join = Some(assignment);
                self.joined = Some(now);
                Step::Joining(room)
            }
            Some(Err(why)) => self.give_up(why),
            None => Step::Out,
        }
    }

    /// Whether what was asked for is a match.
    fn matching(&self) -> bool {
        self.target
            .as_ref()
            .is_some_and(|(target, _)| target.goal == Goal::Match)
    }

    /// Whether the room that was asked for is the match's or the lobby's alone, so that there is no other one like it.
    fn own_room(&self) -> bool {
        self.target
            .as_ref()
            .is_some_and(|(target, _)| target.goal != Goal::Play)
    }

    /// What C# is told of the lobby is new.
    fn changed(&mut self) {
        self.seen = self.seen.wrapping_add(1).max(1);
    }

    /// Ask where the search of `ticket` stands.
    fn poll(&mut self, ticket: TicketId) -> Step {
        match &self.account {
            Some(account) => {
                let answer = account.poll_ticket(&ticket);
                Step::Polling(ticket, answer)
            }
            None => Step::Out,
        }
    }

    /// What the service said of the search.
    fn found(&mut self, ticket: TicketId, status: TicketStatus, now: Instant, join: &mut Option<Assignment>) -> Step {
        self.why.clear();
        match status {
            TicketStatus::Searching { .. } => {
                self.until = now + LOST_LINK;
                Step::NextPoll(ticket, now + LEAST_WAIT)
            }
            TicketStatus::Found { assignment } => self.enter(assignment, now, join),
            TicketStatus::Expired => self.give_up("no match found".into()),
            TicketStatus::Cancelled => self.give_up("the search was cancelled".into()),
        }
    }

    /// The service did not say where the search stands: ask again while that may help and there is time.
    fn unanswered(&mut self, ticket: TicketId, trouble: Trouble, now: Instant) -> Step {
        let wait = match &trouble {
            Trouble::Later { after, .. } => after.map_or(LOST_AGAIN, |after| after.max(LEAST_WAIT)),
            Trouble::Network(_) => LOST_AGAIN,
            Trouble::Final(why) => return self.give_up(why.clone()),
        };
        if now + wait > self.until {
            return self.give_up(trouble.why().to_owned());
        }
        self.why = trouble.why().to_owned();
        Step::NextPoll(ticket, now + wait)
    }

    /// The account that the sign-in asked for is of.
    fn key(&self) -> Option<Key> {
        let (target, server) = self.target.as_ref()?;
        Some(Key::new(server, &target.profile, &target.folder))
    }

    /// Whether the account of this way is being deleted.
    fn deleting(&self) -> bool {
        self.key().is_some_and(|key| self.saves.deletes(&key))
    }

    /// Delete the account of `who`, after the calls asked before. The sign-in into a room of that account ends once it
    /// is deleted, unless another one is asked for meanwhile.
    pub fn delete(&mut self, id: u32, who: Who) {
        if Key::of(&who).is_some_and(|theirs| self.key() == Some(theirs)) {
            self.leaving = true;
        }
        self.saves.ask(id, who, What::Delete);
    }

    /// The account of `who` is to take the name of `who`.
    pub fn rename(&mut self, who: Who) {
        // The sign-in into a room takes it too, when it signs in again or has yet to.
        if let Ok(server) = Address::parse(&who.url)
            && self.key() == Some(Key::new(&server, &who.profile, &who.folder))
            && let Some((target, _)) = &mut self.target
        {
            target.name.clone_from(&who.name);
        }
        self.saves.ask(0, who, What::Rename);
    }

    /// One step of what is asked of the saved data. Gives true once the account of the sign-in into a room is deleted:
    /// the sign-in is over, and the room is to be left.
    pub fn advance_saves(&mut self) -> bool {
        let (key, deleting) = (self.key(), self.deleting());
        // Whether the way into a room signs in now, or as soon as it can. A deletion goes before a sign-in that has
        // not started, and after a room, a place in a queue or a lobby that is being asked for.
        let due = match self.step {
            Step::SigningIn(_) => true,
            Step::Asking(_) | Step::Queueing(_) | Step::Gathering(_) => deleting,
            Step::Start(_) => !deleting,
            Step::Waiting(at) => !deleting && self.account.is_none() && Instant::now() >= at,
            _ => false,
        };
        let signing_in = key.as_ref().filter(|_| due);
        let change = self.saves.advance(&mut self.signer, self.build.as_ref(), signing_in);
        match change {
            // A room asked for from now on knows the player by the new name.
            Some(Change::Renamed(of, account)) if key.as_ref() == Some(&of) && self.account.is_some() => {
                self.account = Some(*account);
            }
            Some(Change::Deleted(of)) if self.leaving && key.as_ref() == Some(&of) => {
                self.stop();
                return true;
            }
            _ => {}
        }
        // A deletion that did not work leaves the way as it was.
        if self.leaving && !self.deleting() {
            self.leaving = false;
        }
        false
    }

    fn ask(&mut self, now: Instant) -> Step {
        let (Some(account), Some((target, _))) = (&self.account, &self.target) else {
            return self.after(Trouble::Final("there is no account".into()), now);
        };
        match &target.goal {
            Goal::Play => Step::Asking(account.quick_play(&target.mode)),
            Goal::Match => Step::Queueing(account.matchmake(&target.mode)),
            Goal::Host(most) => Step::Gathering(account.host(&target.mode, *most)),
            Goal::Join(code) => Step::Gathering(account.join_lobby(code)),
        }
    }

    /// The link to a room that the player was in is gone for good: ask for a place again when that may help. Not for
    /// a match or a lobby: its room was theirs alone.
    fn lose(&mut self, reason: &FailReason, room: &str, now: Instant) -> Step {
        let Some(trouble) = again(reason, room, true).filter(|_| !self.own_room()) else {
            return Step::Out;
        };
        self.lost = true;
        self.told = None;
        self.until = now + LOST_LINK;
        self.why = trouble.why().to_owned();
        let wait = match trouble {
            Trouble::Later { after: Some(after), .. } => after,
            _ => Duration::ZERO,
        };
        // At once, unless the server says to wait, or has just given a room that it then took away.
        let at = self
            .joined
            .map_or(now, |joined| now.max(joined + BETWEEN_STARTS))
            .max(now + wait);
        if at > self.until {
            return self.give_up(self.why.clone());
        }
        Step::Waiting(at)
    }

    /// Try again while that may help and there is time, else give up.
    fn after(&mut self, trouble: Trouble, now: Instant) -> Step {
        let wait = match &trouble {
            Trouble::Later { after, .. } => Some(after.map_or(if self.lost { LOST_AGAIN } else { AGAIN }, |after| {
                after.max(LEAST_WAIT)
            })),
            Trouble::Network(_) if self.lost || self.queued => Some(LOST_AGAIN),
            Trouble::Network(_) | Trouble::Final(_) => None,
        };
        match wait {
            Some(wait) if now + wait <= self.until => {
                if trouble.why() != TOO_MANY {
                    self.told = Some(trouble.why().to_owned());
                }
                Step::Waiting(now + wait)
            }
            // Being asked too often mostly comes of trying again: what came before says more.
            _ => match (trouble.why(), self.told.take()) {
                (TOO_MANY, Some(told)) => self.give_up(told),
                (why, _) => self.give_up(why.to_owned()),
            },
        }
    }

    fn give_up(&mut self, why: String) -> Step {
        tracing::warn!(%why, "not in a room");
        self.why = why;
        Step::GaveUp
    }
}

/// The answer of a task, once it is there.
pub(crate) fn answer<T>(task: &mut Task<Result<T, Trouble>>) -> Option<Result<T, Trouble>> {
    if task.state() == TaskState::Cancelled {
        return Some(Err(Trouble::Final("the sign-in stopped".into())));
    }
    task.poll()
}

/// Whether a new place from the player service may help after the engine's client gave up on the room at `room`,
/// and what to say if none is found in time. `None` leaves it to the engine's client, which says why. `lost`: the
/// player was in a room before.
fn again(reason: &FailReason, room: &str, lost: bool) -> Option<Trouble> {
    match reason {
        FailReason::Rejected(reject) => {
            let again = match reject.code {
                RejectCode::Banned
                | RejectCode::BadTicket
                | RejectCode::VersionMismatch
                | RejectCode::SchemaMismatch
                | RejectCode::WrongGame
                | RejectCode::DevAuthDisabled
                | RejectCode::Malformed => false,
                RejectCode::RoomFull
                | RejectCode::RoomNotFound
                | RejectCode::RoomClosed
                | RejectCode::ServerDraining
                | RejectCode::RateLimited
                | RejectCode::TicketExpired
                | RejectCode::TicketReused => true,
                // A resume that came too late, or a failure of the server.
                _ => lost,
            };
            again.then(|| Trouble::Later {
                after: reject.retry_after_ms.map(|ms| Duration::from_millis(ms.into())),
                why: match reject.code {
                    RejectCode::RateLimited => TOO_MANY.into(),
                    _ => reject.message.clone(),
                },
            })
        }
        FailReason::Disconnected(code, message) => match code {
            // Meant: asking for another place would undo it.
            DisconnectCode::Leave
            | DisconnectCode::Kicked
            | DisconnectCode::Banned
            | DisconnectCode::ProtocolViolation
            | DisconnectCode::RateLimited
            | DisconnectCode::Superseded
            | DisconnectCode::RoomClosed => None,
            DisconnectCode::SlowConsumer
            | DisconnectCode::Timeout
            | DisconnectCode::RoomCrashed
            | DisconnectCode::ServerShutdown => Some(Trouble::Later {
                after: None,
                why: format!("{code:?}: {message}"),
            }),
        },
        FailReason::Unreachable(_) => Some(Trouble::Network(format!("cannot reach {room}"))),
    }
}
