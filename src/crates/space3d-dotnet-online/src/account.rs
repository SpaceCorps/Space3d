//! The guest account at a server: signing in with the device's secret, the name, quick play, the queues of matches,
//! lobbies, saved data, the leaderboards and its deletion.

use crate::saves::{DELETING, MOST_VALUE};
use crate::{Address, Secret, clean_name};
use space3d_net::{Http, NetError};
use space3d_replication::api::{
    Assignment, CreateLobbyRequest, LeaderboardRow, LobbyState, MatchmakeRequest, PutPlayerDataRequest,
    QuickPlayRequest, TicketId, TicketStatus, UpdateProfileRequest,
};
use space3d_replication::services::{DeviceCredentials, OnlineError, PlayerServiceClient};
use space3d_tasks::{Task, spawn};
use std::time::Duration;

pub(crate) const TOO_MANY: &str = "too many tries, wait a moment";
/// How long the service holds back its answer while a match is looked for: the most that it does.
const POLL_SECONDS: u8 = 20;
/// The same for a lobby: short, since it sees a change between two questions only at the next change, or when that
/// time is up.
const LOBBY_SECONDS: u8 = 1;
/// The service's answer to a sign-in with the secret of an account that was deleted a short while ago.
const ACCOUNT_DELETED: &str = "account_deleted";

/// Why the way into a room failed, and whether asking again may help.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Trouble {
    /// The server says to ask again, maybe after a while that it names.
    Later { after: Option<Duration>, why: String },
    /// The server was not reached, or it failed: worth asking again after a lost link.
    Network(String),
    /// Asking again would not help.
    Final(String),
}

impl Trouble {
    /// What happened, for a person.
    pub fn why(&self) -> &str {
        match self {
            Trouble::Later { why, .. } | Trouble::Network(why) | Trouble::Final(why) => why,
        }
    }
}

/// A row of a leaderboard.
#[derive(Debug)]
pub(crate) struct Score {
    /// 1 is the best; players with one score share a rank.
    pub rank: u64,
    pub score: i64,
    /// Whether the row is this player's.
    pub me: bool,
    pub name: String,
}

impl Score {
    fn new(row: LeaderboardRow, me: u64) -> Self {
        Self {
            rank: row.rank,
            score: row.score,
            me: row.player_id.0 == me,
            name: clean_name(&row.display_name),
        }
    }
}

/// The player's account at one server, and the session there. Clones share the session.
#[derive(Clone)]
pub struct Account {
    api: PlayerServiceClient,
    secret: DeviceCredentials,
    /// Where the device keeps that secret.
    place: Secret,
    /// This way to the account is deleting it: it may sign in while the account goes.
    deletes: bool,
    /// The last sign-in was answered that the account of the secret is deleted.
    gone: bool,
    /// The server's address, for what is said when it cannot be reached.
    server: String,
    name: String,
}

/// Sign the player in at `server` with the secret that the device keeps at `place` ([`crate::Device::secret`]). A
/// `name` that is not empty becomes the account's. `game` and `schema_hash` say which build plays: quick play finds only
/// rooms of the same.
pub fn sign_in(
    http: &Http,
    server: &Address,
    place: Secret,
    name: &str,
    game: &str,
    schema_hash: u64,
) -> Task<Result<Account, Trouble>> {
    let api = PlayerServiceClient::new(http, server.origin()).with_build(game, schema_hash);
    let (server, name) = (server.origin().to_owned(), clean_name(name));
    spawn(async move {
        let Some(secret) = place.read().await? else {
            // Only a sign-in to delete the account makes none.
            return Err(Trouble::Final(format!(
                "this device has no account at {server}: nothing was deleted"
            )));
        };
        let mut account = Account {
            api,
            secret,
            place,
            deletes: false,
            gone: false,
            server,
            name: String::new(),
        };
        let given = (!name.is_empty()).then_some(name.as_str());
        if let Err(trouble) = account.log_in(given).await {
            // Deleted already: a sign-in to delete it goes on, since the device's secret is left to forget.
            return if account.gone && !account.place.makes() {
                Ok(account)
            } else {
                Err(trouble)
            };
        }
        // A login names only a new account.
        if given.is_some_and(|given| given != account.name) {
            let update = UpdateProfileRequest {
                display_name: Some(name),
            };
            let profile = answered(account.api.update_profile(&update)).await;
            account.name = clean_name(&profile.map_err(|err| account.trouble(&err, ""))?.display_name);
        }
        Ok(account)
    })
}

impl Account {
    /// The player's name as the server has it.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// The account's number.
    pub fn player(&self) -> u64 {
        self.api.session().map_or(0, |session| session.profile.player_id.0)
    }

    /// A seat in a room of `mode`, and the ticket for it.
    pub fn quick_play(&self, mode: &str) -> Task<Result<Assignment, Trouble>> {
        let (mut account, mode) = (self.clone(), mode.to_owned());
        spawn(async move {
            let request = QuickPlayRequest {
                mode: mode.clone(),
                ..Default::default()
            };
            let answer = account.ask(|api| api.quick_play(&request)).await?;
            answer.map_err(|err| account.trouble(&err, &mode))
        })
    }

    /// A ticket in the queue of the matches of `mode`.
    pub(crate) fn matchmake(&self, mode: &str) -> Task<Result<TicketId, Trouble>> {
        let (mut account, mode) = (self.clone(), mode.to_owned());
        spawn(async move {
            let request = MatchmakeRequest {
                queue: mode.clone(),
                ..Default::default()
            };
            let answer = account.ask(|api| api.matchmake(&request)).await?;
            answer
                .map(|queued| queued.ticket_id)
                .map_err(|err| account.trouble(&err, &mode))
        })
    }

    /// Where the search of `ticket` stands, once it ends or after some seconds; `None` when the service knows the
    /// ticket no more.
    pub(crate) fn poll_ticket(&self, ticket: &TicketId) -> Task<Result<Option<TicketStatus>, Trouble>> {
        let (mut account, ticket) = (self.clone(), ticket.clone());
        spawn(async move {
            match account.ask(|api| api.poll_ticket(&ticket, POLL_SECONDS)).await? {
                Ok(status) => Ok(Some(status)),
                Err(OnlineError::Api { status: 404, error }) if error.code == "not_found" => Ok(None),
                Err(err) => Err(account.trouble(&err, "")),
            }
        })
    }

    /// Give a search up. Nobody waits for the answer: a ticket that stays runs out by itself.
    pub(crate) fn cancel_ticket(&self, ticket: &TicketId) {
        drop(self.api.cancel_ticket(ticket));
    }

    /// Give up a search whose ticket is still on the way: cancel it once it is there.
    pub(crate) fn cancel_queued(&self, queued: Task<Result<TicketId, Trouble>>) {
        let api = self.api.clone();
        drop(spawn(async move {
            if let Some(Ok(ticket)) = queued.wait().await {
                let _ = answered(api.cancel_ticket(&ticket)).await;
            }
        }));
    }

    /// A lobby of this player's own for `mode`, of at most `most` players, with a code for friends.
    pub(crate) fn host(&self, mode: &str, most: u16) -> Task<Result<LobbyState, Trouble>> {
        let (mut account, mode) = (self.clone(), mode.to_owned());
        spawn(async move {
            let request = CreateLobbyRequest {
                mode: mode.clone(),
                max_players: most,
                ..Default::default()
            };
            let answer = account.ask(|api| api.create_lobby(&request)).await?;
            answer.map_err(|err| account.trouble(&err, &mode))
        })
    }

    /// Join the lobby that has `code`.
    pub(crate) fn join_lobby(&self, code: &str) -> Task<Result<LobbyState, Trouble>> {
        let (mut account, code) = (self.clone(), code.to_owned());
        spawn(async move {
            let answer = account.ask(|api| api.join_lobby(&code)).await?;
            answer.map_err(|err| account.trouble(&err, ""))
        })
    }

    /// Where the lobby stands, after a change or a second; `None` when the service knows it no more.
    pub(crate) fn lobby(&self, id: &str) -> Task<Result<Option<LobbyState>, Trouble>> {
        let (mut account, id) = (self.clone(), id.to_owned());
        spawn(async move {
            match account.ask(|api| api.poll_lobby(&id, LOBBY_SECONDS)).await? {
                Ok(state) => Ok(Some(state)),
                Err(OnlineError::Api { status: 404, error }) if error.code == "not_found" => Ok(None),
                Err(err) => Err(account.trouble(&err, "")),
            }
        })
    }

    /// Say whether this player is ready in the lobby.
    pub(crate) fn ready(&self, id: &str, ready: bool) -> Task<Result<LobbyState, Trouble>> {
        let (mut account, id) = (self.clone(), id.to_owned());
        spawn(async move {
            let answer = account.ask(|api| api.lobby_ready(&id, ready)).await?;
            answer.map_err(|err| account.trouble(&err, ""))
        })
    }

    /// Start the lobby, which its host may.
    pub(crate) fn start_lobby(&self, id: &str) -> Task<Result<LobbyState, Trouble>> {
        let (mut account, id) = (self.clone(), id.to_owned());
        spawn(async move {
            let answer = account.ask(|api| api.lobby_action(&id, "start")).await?;
            answer.map_err(|err| account.trouble(&err, ""))
        })
    }

    /// Leave a lobby. Nobody waits for the answer: it is 404 once the player is no member, which is what was wanted.
    pub(crate) fn leave_lobby(&self, id: &str) {
        drop(self.api.lobby_action(id, "leave"));
    }

    /// Leave a lobby that is still being made or joined, once it is there.
    pub(crate) fn leave_once_there(&self, lobby: Task<Result<LobbyState, Trouble>>) {
        let api = self.api.clone();
        drop(spawn(async move {
            if let Some(Ok(state)) = lobby.wait().await {
                let _ = answered(api.lobby_action(&state.lobby_id, "leave")).await;
            }
        }));
    }

    /// What is saved under `key`, `None` when nothing is; a value that is no string as its JSON. An error says why
    /// it was not read, which is not the same as nothing saved.
    pub(crate) async fn load(&mut self, key: &str) -> Result<Option<String>, String> {
        let answer = self.ask(|api| api.get_data(key)).await;
        let value = match answer.map_err(|trouble| trouble.why().to_owned())? {
            Ok(entry) => entry.value,
            // The service's answer for a key with nothing saved; another 404 is not that.
            Err(OnlineError::Api { status: 404, error }) if error.code == "not_found" => return Ok(None),
            Err(err) => return Err(self.trouble(&err, "").why().to_owned()),
        };
        let value = value.as_str().map_or_else(|| value.to_string(), str::to_owned);
        if value.len() > MOST_VALUE {
            return Err(format!("what is saved under '{key}' is longer than 16 KiB"));
        }
        Ok(Some(value))
    }

    /// Keep `value` under `key`, in place of what was there.
    pub(crate) async fn save(&mut self, key: &str, value: String) -> Result<(), String> {
        let request = PutPlayerDataRequest {
            value: value.into(),
            expected_version: None,
        };
        let answer = self.ask(|api| api.put_data(key, &request)).await;
        match answer.map_err(|trouble| trouble.why().to_owned())? {
            Ok(_) => Ok(()),
            Err(OnlineError::Api { status: 403, error }) if error.code == "read_only" => {
                Err("only the server writes this key".into())
            }
            Err(err) => Err(self.trouble(&err, "").why().to_owned()),
        }
    }

    /// The best `top` players of a leaderboard, this player's row marked.
    pub(crate) async fn leaderboard(&mut self, board: &str, top: u16) -> Result<Vec<Score>, String> {
        // Anyone may read a board, so no session is needed for it.
        let rows = answered(self.api.leaderboard(board, top)).await;
        let rows = rows.map_err(|err| self.trouble(&err, "").why().to_owned())?;
        let me = self.player();
        Ok(rows
            .into_iter()
            .take(top.into())
            .map(|row| Score::new(row, me))
            .collect())
    }

    /// This player's row of a leaderboard, `None` while they are not on it.
    pub(crate) async fn my_score(&mut self, board: &str) -> Result<Option<Score>, String> {
        let answer = self.ask(|api| api.leaderboard_me(board)).await;
        match answer.map_err(|trouble| trouble.why().to_owned())? {
            Ok(row) => {
                let me = self.player();
                Ok(row.map(|row| Score::new(row, me)))
            }
            Err(err) => Err(self.trouble(&err, "").why().to_owned()),
        }
    }

    /// The account takes `name`, when it has another.
    pub(crate) async fn rename(&mut self, name: &str) -> Result<(), String> {
        let name = clean_name(name);
        if name.is_empty() || name == self.name {
            return Ok(());
        }
        let update = UpdateProfileRequest {
            display_name: Some(name),
        };
        let answer = self.ask(|api| api.update_profile(&update)).await;
        match answer.map_err(|trouble| trouble.why().to_owned())? {
            Ok(profile) => {
                self.name = clean_name(&profile.display_name);
                Ok(())
            }
            Err(err) => Err(self.trouble(&err, "").why().to_owned()),
        }
    }

    /// Delete the account at the server, and forget the secret that the device keeps for it. While it goes, nothing
    /// else signs in to it.
    pub(crate) async fn delete(&mut self) -> Result<(), String> {
        self.place.set_going(true);
        (self.deletes, self.gone) = (true, false);
        // The secret is forgotten here and not by the client: also when the service says that the account is gone.
        let answer = self.ask(|api| api.delete_account(None)).await;
        let deleted = match answer {
            // Deleted: the answer of an earlier try was lost, or somebody else deleted it.
            _ if self.gone => Ok(()),
            Ok(Ok(())) => Ok(()),
            Ok(Err(err)) => Err(self.trouble(&err, "").why().to_owned()),
            Err(trouble) => Err(trouble.why().to_owned()),
        };
        if deleted.is_ok() {
            self.place.forget(&self.secret).await;
        }
        self.deletes = false;
        self.place.set_going(false);
        deleted
    }

    /// A call of the service as this player. The client renews a session that runs out; one that is gone, or that
    /// the service no longer takes, is signed in anew with the device's secret, while the device still keeps it.
    async fn ask<T>(
        &mut self,
        call: impl Fn(&PlayerServiceClient) -> Task<Result<T, OnlineError>>,
    ) -> Result<Result<T, OnlineError>, Trouble> {
        if !self.api.is_logged_in() {
            self.log_in_again().await?;
        }
        let mut answer = answered(call(&self.api)).await;
        let refused = |err: &OnlineError| matches!(err, OnlineError::NotLoggedIn) || err.status() == Some(401);
        if answer.as_ref().is_err_and(refused) {
            self.log_in_again().await?;
            answer = answered(call(&self.api)).await;
        }
        Ok(answer)
    }

    /// Sign in anew, after a session ended. Never while the account is being deleted, nor with a secret that the device
    /// keeps no more (another copy of the game deleted the account): either would make the account anew, with a secret
    /// that no one keeps.
    async fn log_in_again(&mut self) -> Result<(), Trouble> {
        if !self.deletes && self.place.is_going() {
            return Err(Trouble::Final(DELETING.into()));
        }
        if self.place.kept().await?.as_ref() != Some(&self.secret) {
            return Err(Trouble::Final("the account was deleted on this device".into()));
        }
        self.log_in(None).await
    }

    async fn log_in(&mut self, name: Option<&str>) -> Result<(), Trouble> {
        let tokens = answered(self.api.login_guest(&self.secret, name)).await;
        self.gone = matches!(&tokens, Err(OnlineError::Api { error, .. }) if error.code == ACCOUNT_DELETED);
        // Whatever a server answers: a name as a server takes it, so it has room where it goes.
        self.name = clean_name(&tokens.map_err(|err| self.trouble(&err, ""))?.profile.display_name);
        Ok(())
    }

    /// What an error of the service means for the way into a room.
    fn trouble(&self, error: &OnlineError, mode: &str) -> Trouble {
        match error {
            OnlineError::Api { status, error } => {
                let after = error.retry_after_ms.map(|ms| Duration::from_millis(ms.into()));
                let later = |why: &str| Trouble::Later {
                    after,
                    why: why.to_owned(),
                };
                match error.code.as_str() {
                    "rate_limited" => later(TOO_MANY),
                    "no_capacity" => later("no room on the server: it may be full, or run another version of the game"),
                    "room_moving" => later(&error.message),
                    "unknown_mode" | "unknown_queue" => Trouble::Final(format!("the server has no mode '{mode}'")),
                    // The search that was given up may not be gone yet.
                    "already_queued" => Trouble::Later {
                        after: Some(Duration::from_secs(2)),
                        why: "this account is already looking for a match: is the game open twice?".into(),
                    },
                    _ if *status >= 500 => Trouble::Network(error.message.clone()),
                    _ => Trouble::Final(error.message.clone()),
                }
            }
            // A proxy that limits.
            OnlineError::Net(NetError::Status { status: 429, .. }) => Trouble::Later {
                after: None,
                why: TOO_MANY.into(),
            },
            // Not followed: the secret goes where the player said, and nowhere else.
            OnlineError::Net(NetError::Status {
                status: status @ 300..=399,
                ..
            }) => Trouble::Final(format!(
                "{} redirects elsewhere (HTTP {status}): write the address of the server itself",
                self.server
            )),
            // Something answers that is no player service.
            OnlineError::Net(NetError::Status {
                status: status @ 400..=499,
                ..
            }) => Trouble::Network(format!(
                "{} answered HTTP {status}: is it the address of a Space3d server with accounts?",
                self.server
            )),
            OnlineError::Net(_) => {
                let mut why = format!("cannot reach {}", self.server);
                if cfg!(target_arch = "wasm32") {
                    why.push_str(" (a page that the server does not serve has to be in its CORS origins)");
                }
                Trouble::Network(why)
            }
            _ => Trouble::Final(error.to_string()),
        }
    }
}

/// The answer of a call; a call that was dropped counts as a broken link.
async fn answered<T>(call: Task<Result<T, OnlineError>>) -> Result<T, OnlineError> {
    call.wait().await.unwrap_or(Err(OnlineError::Net(NetError::Closed)))
}
