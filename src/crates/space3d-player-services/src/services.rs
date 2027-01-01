//! Player-service HTTP client (native + web, on `space3d_net::Http`). Every call returns a
//! pollable [`Task`]; nothing blocks the frame.
//!
//! **Owner: the `server` builder** (it owns the routes in `crate::api`).
//!
//! ```ignore
//! let ps = PlayerServiceClient::new(&http, "https://api.arena.example");
//! let device = DeviceCredentials::load_or_create(&db.kv("space3d.device"));   // Task
//! let tokens = ps.login_guest(&device, Some("alice"));                          // Task
//! let ticket = ps.matchmake(&MatchmakeRequest { queue: "duel".into(), ..Default::default() });
//! // poll_ticket(...) until Found { assignment } → NetClient::connect(ConnectTarget::Ticket { .. })
//! ```
//!
//! Session handling: a successful login / refresh stores the [`SessionTokens`] inside the
//! client (clones share them). Authenticated calls send `Authorization: Bearer <access>`.
//! The tokens are rotated before a call when the access token expires within
//! [`REFRESH_MARGIN_MS`] (by the device's clock, which may be wrong: at most once a minute),
//! and when the service refuses one (`401`): then the call is sent once more. One refresh runs
//! at a time, as a refresh token that is used twice ends the session: the calls that were under
//! way meanwhile take what it brought, new tokens or an error, and the HTTP client's retries do
//! not apply to it. After an error that is no refusal the session keeps its token, and the next
//! refresh sends it again: whether the service took it is not known here. A call belongs to the
//! player who is signed in when it is made, and is never sent with another player's token.
//! Error bodies ([`ApiError`]) surface as [`OnlineError::Api`].

use crate::api::{
    ApiError, Assignment, CreateLobbyRequest, GuestLoginRequest, JoinLobbyRequest, LeaderboardRow, LobbyState,
    MatchmakeRequest, MatchmakeResponse, PasswordLoginRequest, PlayerDataEntry, Profile, PutPlayerDataRequest,
    QuickPlayRequest, RefreshRequest, RegisterRequest, ServiceStatus, SessionTokens, TicketId, TicketStatus,
    UpdateProfileRequest,
};
use parking_lot::Mutex;
use serde::Serialize;
use serde::de::DeserializeOwned;
use space3d_net::{Http, HttpRequest, HttpResponse, Method, NetError, RetryPolicy};
use space3d_replication_protocol::PlayerId;
use space3d_tasks::{MaybeSend, Task, spawn};
use std::sync::Arc;
use std::time::Duration;
use web_time::Instant;

/// Access tokens expiring within this many milliseconds are refreshed before a call.
pub const REFRESH_MARGIN_MS: i64 = 30_000;

/// A refresh before a call happens at most once in this time: it compares the service's expiry with the device's
/// clock. (A token that the service refuses is refreshed whatever the clock says.)
const REFRESH_AHEAD_EVERY: Duration = Duration::from_secs(60);

/// How long a refresh is waited for when the HTTP client has no timeout: other calls wait for it.
const REFRESH_TIMEOUT: Duration = Duration::from_secs(30);

/// Player-service call failure.
#[derive(Clone, Debug, PartialEq, thiserror::Error)]
pub enum OnlineError {
    /// Transport / HTTP failure.
    #[error(transparent)]
    Net(#[from] NetError),
    /// The service answered with an error body.
    #[error("{status}: {} ({})", error.message, error.code)]
    Api {
        /// HTTP status.
        status: u16,
        /// Body.
        error: ApiError,
    },
    /// No session (call a login first), or none any more of the player for whom the call was made.
    #[error("not logged in")]
    NotLoggedIn,
    /// Local storage failure (device credentials).
    #[error("storage: {0}")]
    Storage(String),
}

impl OnlineError {
    /// HTTP status of a non-2xx answer.
    pub fn status(&self) -> Option<u16> {
        match self {
            OnlineError::Api { status, .. } | OnlineError::Net(NetError::Status { status, .. }) => Some(*status),
            _ => None,
        }
    }

    /// Machine-readable API error code (`"rate_limited"`, `"banned"`, ...).
    pub fn code(&self) -> Option<&str> {
        match self {
            OnlineError::Api { error, .. } => Some(&error.code),
            _ => None,
        }
    }

    /// Server-suggested retry delay.
    pub fn retry_after_ms(&self) -> Option<u32> {
        match self {
            OnlineError::Api { error, .. } => error.retry_after_ms,
            _ => None,
        }
    }

    /// Whether retrying later may succeed (transport failures, 429, 5xx).
    pub fn is_retryable(&self) -> bool {
        match self {
            OnlineError::Net(NetError::Status { status, .. }) | OnlineError::Api { status, .. } => {
                *status == 429 || *status >= 500
            }
            OnlineError::Net(e) => e.is_retryable(),
            _ => false,
        }
    }
}

/// Device-bound guest credentials, persisted with `space3d_db::KvStore` (SQLite natively,
/// `localStorage` on the web).
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct DeviceCredentials {
    /// uuid v4.
    pub device_id: String,
    /// 256-bit secret, hex (two uuid v4s).
    pub device_secret: String,
}

impl DeviceCredentials {
    /// KV key used by [`Self::load_or_create`].
    pub const KEY: &'static str = "device_credentials";

    /// Fresh random credentials (OS CSPRNG through `uuid`'s v4 generator).
    pub fn generate() -> Self {
        let (a, b) = (uuid::Uuid::new_v4(), uuid::Uuid::new_v4());
        Self {
            device_id: uuid::Uuid::new_v4().to_string(),
            device_secret: format!("{}{}", a.simple(), b.simple()),
        }
    }

    /// Whether the fields look like credentials [`Self::generate`] made.
    pub fn is_well_formed(&self) -> bool {
        uuid::Uuid::parse_str(&self.device_id).is_ok()
            && self.device_secret.len() == 64
            && self.device_secret.bytes().all(|b| b.is_ascii_hexdigit())
    }

    /// Load from `kv`, or generate and store new ones. A value that is read and is not a
    /// credential is replaced. A value that cannot be read is an error and is never replaced:
    /// that would lose the account. A store that another connection holds is asked again. A new secret is kept only
    /// where there is none: of two copies of a game that make one at once, one keeps its own and the other takes that.
    pub fn load_or_create(kv: &space3d_db::KvStore) -> Task<Result<Self, OnlineError>> {
        let kv = kv.clone();
        spawn(async move {
            let lost = || OnlineError::Storage("storage task lost".into());
            let mut tries = 1;
            loop {
                let damaged = match kv.get::<DeviceCredentials>(Self::KEY).wait().await.ok_or_else(lost)? {
                    Ok(Some(creds)) if creds.is_well_formed() => return Ok(creds),
                    Ok(found) => found.is_some(),
                    Err(space3d_db::DbError::Serde(e)) => {
                        tracing::warn!(target: "space3d_replication::services", error = %e, "damaged device credentials; generating new ones");
                        true
                    }
                    Err(e) if e.is_busy() && tries < BUSY_TRIES => {
                        tries += 1;
                        continue;
                    }
                    Err(e) => return Err(OnlineError::Storage(e.to_string())),
                };
                let creds = Self::generate();
                // A damaged one is replaced. A new one goes only where there is still none: another copy of the game
                // may be keeping one just now, and writing over that would lose its account.
                let written = if damaged {
                    let replaced = kv.set(Self::KEY, &creds).wait().await;
                    replaced.map(|set| set.map(|()| true))
                } else {
                    kv.set_if_absent(Self::KEY, &creds).wait().await
                };
                match written.ok_or_else(lost)? {
                    Ok(true) => return Ok(creds),
                    // The other copy's is there: it is read in the next turn.
                    Ok(false) => {}
                    Err(e) if e.is_busy() && tries < BUSY_TRIES => tries += 1,
                    Err(e) => return Err(OnlineError::Storage(e.to_string())),
                }
            }
        })
    }
}

/// How often the credentials' store is asked while another connection holds it, which it can do for longer than one
/// busy timeout: another copy of the game that writes to a new store holds it for as long as its disk takes. Each try
/// waits the store's busy timeout.
const BUSY_TRIES: u32 = 6;

/// HTTP client for the player service (clone = shared session).
#[derive(Clone)]
pub struct PlayerServiceClient {
    http: Http,
    base_url: String,
    session: Arc<Mutex<Option<SessionTokens>>>,
    /// Held while a refresh runs.
    refreshing: Turn,
    /// When the last refresh started.
    refreshed: Arc<Mutex<Option<Instant>>>,
    /// The refreshes that have ended, for the calls that waited.
    ended: Arc<Mutex<Ended>>,
    /// `(game_id, schema_hash)` filled into allocation requests that leave them empty.
    build: Option<(String, u64)>,
}

/// The refreshes that have ended.
#[derive(Default)]
struct Ended {
    /// How many.
    count: u64,
    /// When the last one brought no tokens: the refresh token that it sent, and why.
    failed: Option<(String, OnlineError)>,
}

/// What a call notes when it is made.
#[derive(Clone, Copy)]
struct Call {
    /// Whose it is: it is sent with no other player's token.
    player: PlayerId,
    /// [`Ended::count`] then: a refresh that ends later may be this call's answer.
    since: u64,
}

/// A lock that is waited for without blocking: a channel with room for one.
#[derive(Clone)]
struct Turn(async_channel::Sender<()>, async_channel::Receiver<()>);

impl Turn {
    fn new() -> Self {
        let (take, give) = async_channel::bounded(1);
        Self(take, give)
    }

    /// Wait for the turn. It is held as long as what is returned lives.
    async fn take(&self) -> Held<'_> {
        // The receiver is here as well, so the channel is open.
        let _ = self.0.send(()).await;
        Held(&self.1)
    }
}

struct Held<'a>(&'a async_channel::Receiver<()>);

impl Drop for Held<'_> {
    fn drop(&mut self) {
        let _ = self.0.try_recv();
    }
}

impl PlayerServiceClient {
    /// Client for `base_url` (e.g. `https://api.example.com`).
    pub fn new(http: &Http, base_url: &str) -> Self {
        Self {
            http: http.clone(),
            base_url: base_url.trim_end_matches('/').to_owned(),
            session: Arc::new(Mutex::new(None)),
            refreshing: Turn::new(),
            refreshed: Arc::new(Mutex::new(None)),
            ended: Arc::default(),
            build: None,
        }
    }

    /// Base URL (no trailing slash).
    pub fn base_url(&self) -> &str {
        &self.base_url
    }

    /// Current session, if logged in.
    pub fn session(&self) -> Option<SessionTokens> {
        self.session.lock().clone()
    }

    /// Adopt a session obtained elsewhere (e.g. restored from storage), or forget it. Calls that are under way go on
    /// with it only if it is the same player's (`profile.player_id`).
    pub fn set_session(&self, tokens: Option<SessionTokens>) {
        *self.session.lock() = tokens;
    }

    /// Whether a session is held.
    pub fn is_logged_in(&self) -> bool {
        self.session.lock().is_some()
    }

    /// `GET /v1/status` (no auth).
    pub fn status(&self) -> Task<Result<ServiceStatus, OnlineError>> {
        self.public(HttpRequest::get(self.url("/v1/status")))
    }

    /// Guest login (stores the session on success).
    pub fn login_guest(
        &self,
        device: &DeviceCredentials,
        display_name: Option<&str>,
    ) -> Task<Result<SessionTokens, OnlineError>> {
        let body = GuestLoginRequest {
            device_id: device.device_id.clone(),
            device_secret: device.device_secret.clone(),
            display_name: display_name.map(str::to_owned),
        };
        self.login(self.url("/v1/auth/guest"), &body)
    }

    /// Password login.
    pub fn login_password(&self, username: &str, password: &str) -> Task<Result<SessionTokens, OnlineError>> {
        let body = PasswordLoginRequest {
            username: username.to_owned(),
            password: password.to_owned(),
        };
        self.login(self.url("/v1/auth/login"), &body)
    }

    /// Create a password account, or upgrade the current guest session to one. An upgrade's tokens take the session's
    /// place only if it is still there and the same player's.
    pub fn register(&self, req: &RegisterRequest) -> Task<Result<SessionTokens, OnlineError>> {
        if !self.is_logged_in() {
            return self.login(self.url("/v1/auth/register"), req);
        }
        // A call of the session like any other: a token that has run out is renewed for it.
        let call: Task<Result<SessionTokens, OnlineError>> =
            self.authed(Method::POST, "/v1/auth/register".into(), Some(req));
        let session = self.session.clone();
        spawn(async move {
            let tokens = call.wait().await.unwrap_or(Err(OnlineError::Net(NetError::Closed)))?;
            // An upgrade keeps the player. A logout or another player's login that came meanwhile stays.
            let mut session = session.lock();
            if session
                .as_ref()
                .is_some_and(|s| s.profile.player_id == tokens.profile.player_id)
            {
                *session = Some(tokens.clone());
            }
            Ok(tokens)
        })
    }

    /// Rotate tokens. When another call is doing that, what it brings is the answer.
    pub fn refresh(&self) -> Task<Result<SessionTokens, OnlineError>> {
        let (Some(seen), Some(call)) = (self.session(), self.new_call()) else {
            return ready(Err(OnlineError::NotLoggedIn));
        };
        let this = self.clone();
        spawn(async move { this.renew(call, |now| now.refresh_token == seen.refresh_token).await })
    }

    /// Revoke the refresh token and forget the session.
    pub fn logout(&self) -> Task<Result<(), OnlineError>> {
        let Some(refresh_token) = self.session.lock().take().map(|s| s.refresh_token) else {
            return ready(Ok(()));
        };
        let req = match json_request(
            Method::POST,
            self.url("/v1/auth/logout"),
            &RefreshRequest { refresh_token },
        ) {
            Ok(r) => r,
            Err(e) => return ready(Err(e)),
        };
        let fut = self.http.fetch(req);
        spawn(async move { check(fut.await?).map(drop) })
    }

    /// Own profile.
    pub fn me(&self) -> Task<Result<Profile, OnlineError>> {
        self.authed(Method::GET, "/v1/me".into(), None::<&()>)
    }

    /// Change the display name.
    pub fn update_profile(&self, req: &UpdateProfileRequest) -> Task<Result<Profile, OnlineError>> {
        self.authed(Method::PATCH, "/v1/me".into(), Some(req))
    }

    /// Delete the signed-in player's account, for good (`DELETE /v1/me`): their name, saved data, leaderboard rows and
    /// match history. There is no undo: asking the player first is the game's job. On success the session is forgotten,
    /// and the guest credentials kept in `device` (the store given to [`DeviceCredentials::load_or_create`]) are
    /// removed: the next guest login makes a new account. Pass `None` when what that store holds is the key to another
    /// account (a player who signed in with a password on a device that had played as a different guest). Drop the
    /// [`DeviceCredentials`] that you hold as well, and take [`DeviceCredentials::load_or_create`] again before the
    /// next guest login: a login with the deleted account's secret is refused for as long as the account's access tokens
    /// would count (`account_deleted`), and after that makes an account that this device keeps no way into.
    ///
    /// An answer that is lost on the way (a timeout, a broken link, a 5xx) is asked for once more, with the same token,
    /// even if the session is gone by then. When this still fails, the account may be deleted all the same: asking again
    /// is safe.
    pub fn delete_account(&self, device: Option<&space3d_db::KvStore>) -> Task<Result<(), OnlineError>> {
        let Some(call) = self.new_call() else {
            return ready(Err(OnlineError::NotLoggedIn));
        };
        let request = HttpRequest::new(Method::DELETE, self.url("/v1/me"));
        let (this, device) = (self.clone(), device.cloned());
        spawn(async move {
            // The token that went with the request, while its answer is not there.
            let mut sent = None;
            let mut answer = this.send_authed(request.clone(), call, &mut sent).await;
            // The service may have done it and the answer got lost: asked again with the same token, it answers as
            // before, also when the session is gone by now (another call of this player found its token refused).
            if answer
                .as_ref()
                .is_err_and(|e| e.is_retryable() && e.status() != Some(429))
            {
                answer = match sent {
                    Some(token) => {
                        let again = this.send_with(request, &token).await.and_then(check);
                        // The token has run out since: it tells nothing, and the first answer stands.
                        match again.as_ref().err().and_then(OnlineError::status) {
                            Some(401) => answer,
                            _ => again,
                        }
                    }
                    // Not sent at all: the refresh before it got no answer.
                    None => this.send_authed(request, call, &mut None).await,
                };
            }
            answer?;
            // Only what was deleted is forgotten: another player may have signed in meanwhile.
            {
                let mut session = this.session.lock();
                if session.as_ref().is_some_and(|s| s.profile.player_id == call.player) {
                    *session = None;
                }
            }
            if let Some(device) = device {
                // The account is gone either way: credentials that stay here open nothing of it.
                if let Some(Err(e)) = device.delete(DeviceCredentials::KEY).wait().await {
                    tracing::warn!(target: "space3d_replication::services", error = %e, "device credentials not removed");
                }
            }
            Ok(())
        })
    }

    /// Read one of the player's data keys.
    pub fn get_data(&self, key: &str) -> Task<Result<PlayerDataEntry, OnlineError>> {
        self.authed(Method::GET, format!("/v1/me/data/{}", encode(key)), None::<&()>)
    }

    /// Write a client-writable data key (optimistic concurrency via `expected_version`).
    pub fn put_data(&self, key: &str, req: &PutPlayerDataRequest) -> Task<Result<PlayerDataEntry, OnlineError>> {
        self.authed(Method::PUT, format!("/v1/me/data/{}", encode(key)), Some(req))
    }

    /// Declare this client's build (`game_id`, `ReplicationRegistry::schema_hash`): quick
    /// play, matchmaking and lobby requests that leave those fields empty carry them, so the
    /// player service only places the player on compatible game servers.
    pub fn with_build(mut self, game_id: &str, schema_hash: u64) -> Self {
        self.build = Some((game_id.to_owned(), schema_hash));
        self
    }

    fn fill_build(&self, game_id: &mut String, schema_hash: &mut u64) {
        if let Some((g, h)) = &self.build {
            if game_id.is_empty() {
                game_id.clone_from(g);
            }
            if *schema_hash == 0 {
                *schema_hash = *h;
            }
        }
    }

    /// Enter a matchmaking queue.
    pub fn matchmake(&self, req: &MatchmakeRequest) -> Task<Result<MatchmakeResponse, OnlineError>> {
        let mut req = req.clone();
        self.fill_build(&mut req.game_id, &mut req.schema_hash);
        self.authed(Method::POST, "/v1/matchmaking/tickets".into(), Some(&req))
    }

    /// Long-poll a ticket (`wait_s` ≤ 20).
    pub fn poll_ticket(&self, id: &TicketId, wait_s: u8) -> Task<Result<TicketStatus, OnlineError>> {
        let path = format!("/v1/matchmaking/tickets/{}?wait={}", encode(&id.0), wait_s.min(20));
        self.authed(Method::GET, path, None::<&()>)
    }

    /// Cancel a ticket.
    pub fn cancel_ticket(&self, id: &TicketId) -> Task<Result<(), OnlineError>> {
        self.authed_empty(Method::DELETE, format!("/v1/matchmaking/tickets/{}", encode(&id.0)))
    }

    /// Drop into the best open room.
    pub fn quick_play(&self, req: &QuickPlayRequest) -> Task<Result<Assignment, OnlineError>> {
        let mut req = req.clone();
        self.fill_build(&mut req.game_id, &mut req.schema_hash);
        self.authed(Method::POST, "/v1/play/quick".into(), Some(&req))
    }

    /// After a server loss: a new ticket for the (restored) room, if any.
    pub fn rejoin(&self) -> Task<Result<Option<Assignment>, OnlineError>> {
        let call: Task<Result<Assignment, OnlineError>> =
            self.authed(Method::POST, "/v1/sessions/rejoin".into(), None::<&()>);
        spawn(async move {
            match call.wait().await.unwrap_or(Err(OnlineError::Net(NetError::Closed))) {
                Ok(a) => Ok(Some(a)),
                Err(e) if e.status() == Some(404) => Ok(None),
                Err(e) => Err(e),
            }
        })
    }

    /// Create a lobby.
    pub fn create_lobby(&self, req: &CreateLobbyRequest) -> Task<Result<LobbyState, OnlineError>> {
        let mut req = req.clone();
        self.fill_build(&mut req.game_id, &mut req.schema_hash);
        self.authed(Method::POST, "/v1/lobbies".into(), Some(&req))
    }

    /// Join a lobby by code.
    pub fn join_lobby(&self, code: &str) -> Task<Result<LobbyState, OnlineError>> {
        let req = JoinLobbyRequest { code: code.to_owned() };
        self.authed(Method::POST, "/v1/lobbies/join".into(), Some(&req))
    }

    /// Long-poll a lobby (`wait_s` ≤ 20; returns early on any change).
    pub fn poll_lobby(&self, lobby_id: &str, wait_s: u8) -> Task<Result<LobbyState, OnlineError>> {
        let path = format!("/v1/lobbies/{}?wait={}", encode(lobby_id), wait_s.min(20));
        self.authed(Method::GET, path, None::<&()>)
    }

    /// Lobby action: `"ready"`, `"start"` (host) or `"leave"`.
    pub fn lobby_action(&self, lobby_id: &str, action: &str) -> Task<Result<LobbyState, OnlineError>> {
        let path = format!("/v1/lobbies/{}/{}", encode(lobby_id), encode(action));
        self.authed(Method::POST, path, None::<&()>)
    }

    /// Say whether this player is ready in the lobby; [`Self::lobby_action`] can only say that they are.
    pub fn lobby_ready(&self, lobby_id: &str, ready: bool) -> Task<Result<LobbyState, OnlineError>> {
        let path = format!("/v1/lobbies/{}/ready", encode(lobby_id));
        self.authed(Method::POST, path, Some(&serde_json::json!({ "ready": ready })))
    }

    /// Leaderboard top N (no auth).
    pub fn leaderboard(&self, board: &str, top: u16) -> Task<Result<Vec<LeaderboardRow>, OnlineError>> {
        let path = format!("/v1/leaderboards/{}?top={}", encode(board), top.max(1));
        self.public(HttpRequest::get(self.url(&path)))
    }

    /// Own leaderboard row, if ranked.
    pub fn leaderboard_me(&self, board: &str) -> Task<Result<Option<LeaderboardRow>, OnlineError>> {
        self.authed(
            Method::GET,
            format!("/v1/leaderboards/{}/me", encode(board)),
            None::<&()>,
        )
    }

    // ---- plumbing ------------------------------------------------------------------------------

    fn url(&self, path: &str) -> String {
        format!("{}{path}", self.base_url)
    }

    fn public<T: DeserializeOwned + MaybeSend + 'static>(&self, req: HttpRequest) -> Task<Result<T, OnlineError>> {
        let fut = self.http.fetch(req);
        spawn(async move { decode(check(fut.await?)?) })
    }

    fn login<B: Serialize + ?Sized>(&self, url: String, body: &B) -> Task<Result<SessionTokens, OnlineError>> {
        let req = match json_request(Method::POST, url, body) {
            Ok(r) => r,
            Err(e) => return ready(Err(e)),
        };
        let fut = self.http.fetch(req);
        let session = self.session.clone();
        spawn(async move {
            let tokens: SessionTokens = decode(check(fut.await?)?)?;
            *session.lock() = Some(tokens.clone());
            Ok(tokens)
        })
    }

    /// What a call that is made now notes. `None` without a session.
    fn new_call(&self) -> Option<Call> {
        let player = self.session.lock().as_ref()?.profile.player_id;
        Some(Call {
            player,
            since: self.ended.lock().count,
        })
    }

    /// The session while it is `player`'s: a call is not sent with another player's token.
    fn session_of(&self, player: PlayerId) -> Result<SessionTokens, OnlineError> {
        self.session()
            .filter(|s| s.profile.player_id == player)
            .ok_or(OnlineError::NotLoggedIn)
    }

    /// The session with new tokens, unless `stale` says that the ones there will do: another call may have
    /// refreshed meanwhile. One refresh at a time: a refresh token that is used twice ends the session.
    /// An error when the session is no longer the one of `call`'s player.
    async fn renew(&self, call: Call, stale: impl Fn(&SessionTokens) -> bool) -> Result<SessionTokens, OnlineError> {
        let _turn = self.refreshing.take().await;
        let current = self.session_of(call.player)?;
        if !stale(&current) {
            return Ok(current);
        }
        // A refresh that ran while this call was under way and brought nothing is this call's answer too: the
        // service may have taken the token, and to send it again would end the session.
        {
            let ended = self.ended.lock();
            if ended.count != call.since
                && let Some((sent, error)) = &ended.failed
                && *sent == current.refresh_token
            {
                return Err(error.clone());
            }
        }
        let answer = self.refresh_with(current.refresh_token.clone()).await;
        let mut ended = self.ended.lock();
        ended.count += 1;
        ended.failed = answer.as_ref().err().map(|e| (current.refresh_token, e.clone()));
        answer
    }

    async fn refresh_with(&self, refresh_token: String) -> Result<SessionTokens, OnlineError> {
        *self.refreshed.lock() = Some(Instant::now());
        let req = json_request(
            Method::POST,
            self.url("/v1/auth/refresh"),
            &RefreshRequest {
                refresh_token: refresh_token.clone(),
            },
        )?
        // Sent once, and not waited for without end.
        .retry(RetryPolicy::none())
        .timeout(self.http.config().timeout.unwrap_or(REFRESH_TIMEOUT));
        let res = self.http.fetch(req).await?;
        let answer = check(res).and_then(decode::<SessionTokens>);
        let mut session = self.session.lock();
        // Only the session that this was asked for: a logout or a login may have come meanwhile.
        if session.as_ref().is_some_and(|s| s.refresh_token == refresh_token) {
            match &answer {
                Ok(tokens) => *session = Some(tokens.clone()),
                // A rejected refresh token (expired, revoked, reused) ends the session.
                Err(e) if matches!(e.status(), Some(400 | 401 | 403)) => *session = None,
                Err(_) => {}
            }
        }
        answer
    }

    /// Whether to refresh before a call: the access token ends within [`REFRESH_MARGIN_MS`] by the device's clock,
    /// and no refresh was made in the last minute.
    fn ends_soon(&self, tokens: &SessionTokens) -> bool {
        // Saturating: what a server claims is not to overflow.
        tokens.access_expires_ms.saturating_sub(now_ms()) <= REFRESH_MARGIN_MS
            && self
                .refreshed
                .lock()
                .is_none_or(|at| at.elapsed() >= REFRESH_AHEAD_EVERY)
    }

    /// Bearer token for a call, refreshing first when it is about to expire.
    async fn bearer(&self, call: Call) -> Result<String, OnlineError> {
        let current = self.session_of(call.player)?;
        if !self.ends_soon(&current) {
            return Ok(current.access_token);
        }
        match self.renew(call, |now| self.ends_soon(now)).await {
            Ok(tokens) => Ok(tokens.access_token),
            // Not reached: the token that is there may still do. A refusal has ended the session.
            Err(e) => self.session_of(call.player).map(|s| s.access_token).map_err(|_| e),
        }
    }

    fn authed<T, B>(&self, method: Method, path: String, body: Option<&B>) -> Task<Result<T, OnlineError>>
    where
        T: DeserializeOwned + MaybeSend + 'static,
        B: Serialize + ?Sized,
    {
        let url = self.url(&path);
        let req = match body {
            Some(b) => json_request(method, url, b),
            None => Ok(HttpRequest::new(method, url)),
        };
        let req = match req {
            Ok(r) => r,
            Err(e) => return ready(Err(e)),
        };
        let Some(call) = self.new_call() else {
            return ready(Err(OnlineError::NotLoggedIn));
        };
        let this = self.clone();
        spawn(async move { decode(this.send_authed(req, call, &mut None).await?) })
    }

    fn authed_empty(&self, method: Method, path: String) -> Task<Result<(), OnlineError>> {
        let req = HttpRequest::new(method, self.url(&path));
        let Some(call) = self.new_call() else {
            return ready(Err(OnlineError::NotLoggedIn));
        };
        let this = self.clone();
        spawn(async move { this.send_authed(req, call, &mut None).await.map(drop) })
    }

    /// Send `req` as the player of `call`. `sent` is left with the token of a request whose answer is still to be
    /// trusted: none when it was not sent, and none when the service did not take the token.
    async fn send_authed(
        &self,
        req: HttpRequest,
        call: Call,
        sent: &mut Option<String>,
    ) -> Result<HttpResponse, OnlineError> {
        let token = self.bearer(call).await?;
        *sent = Some(token.clone());
        let res = self.send_with(req.clone(), &token).await?;
        if res.status != 401 {
            return check(res);
        }
        // Not taken: it ran out by the service's clock, or the service no longer knows it. One refresh, unless
        // another call has made it, and the call once more.
        *sent = None;
        let tokens = self.renew(call, |now| now.access_token == token).await?;
        *sent = Some(tokens.access_token.clone());
        check(self.send_with(req, &tokens.access_token).await?)
    }

    async fn send_with(&self, req: HttpRequest, token: &str) -> Result<HttpResponse, OnlineError> {
        let req = req.header("authorization", format!("Bearer {token}"));
        Ok(self.http.fetch(req).await?)
    }
}

fn ready<T: MaybeSend + 'static>(value: T) -> Task<T> {
    spawn(async move { value })
}

fn json_request<B: Serialize + ?Sized>(method: Method, url: String, body: &B) -> Result<HttpRequest, OnlineError> {
    Ok(HttpRequest::new(method, url).json(body)?)
}

/// 2xx → the response; otherwise [`OnlineError::Api`] when the body is an [`ApiError`], else
/// [`NetError::Status`].
fn check(res: HttpResponse) -> Result<HttpResponse, OnlineError> {
    if res.is_success() {
        return Ok(res);
    }
    match serde_json::from_slice::<ApiError>(&res.body) {
        Ok(error) => Err(OnlineError::Api {
            status: res.status,
            error,
        }),
        Err(_) => Err(OnlineError::Net(
            res.error_for_status().err().unwrap_or(NetError::Closed),
        )),
    }
}

fn decode<T: DeserializeOwned>(res: HttpResponse) -> Result<T, OnlineError> {
    Ok(res.json::<T>()?)
}

fn now_ms() -> i64 {
    web_time::SystemTime::now()
        .duration_since(web_time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64)
}

/// Percent-encode a path segment (RFC 3986 unreserved characters pass through).
fn encode(segment: &str) -> String {
    use std::fmt::Write;
    let mut out = String::with_capacity(segment.len());
    for b in segment.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(char::from(b));
        } else {
            let _ = write!(out, "%{b:02X}");
        }
    }
    out
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use super::*;

    #[test]
    fn generated_credentials_are_unique_and_well_formed() {
        let a = DeviceCredentials::generate();
        let b = DeviceCredentials::generate();
        assert!(a.is_well_formed() && b.is_well_formed());
        assert_ne!(a, b);
        assert!(
            !DeviceCredentials {
                device_id: "nope".into(),
                device_secret: a.device_secret.clone()
            }
            .is_well_formed()
        );
    }

    #[test]
    fn path_segments_are_encoded() {
        assert_eq!(encode("abc-DEF_1.2~"), "abc-DEF_1.2~");
        assert_eq!(encode("a/b c?"), "a%2Fb%20c%3F");
        assert_eq!(encode("é"), "%C3%A9");
    }

    #[test]
    fn error_bodies_become_api_errors() {
        let body = serde_json::to_vec(&ApiError {
            code: "rate_limited".into(),
            message: "slow down".into(),
            retry_after_ms: Some(1000),
        })
        .unwrap();
        let err = check(HttpResponse {
            status: 429,
            headers: Vec::new(),
            body,
        })
        .unwrap_err();
        assert_eq!(err.status(), Some(429));
        assert_eq!(err.code(), Some("rate_limited"));
        assert_eq!(err.retry_after_ms(), Some(1000));
        assert!(err.is_retryable());
        let plain = check(HttpResponse {
            status: 404,
            headers: Vec::new(),
            body: b"nope".to_vec(),
        })
        .unwrap_err();
        assert_eq!(plain.status(), Some(404));
        assert!(plain.code().is_none());
        assert!(!plain.is_retryable());
    }

    #[test]
    fn calls_without_a_session_fail_fast() {
        let ps = PlayerServiceClient::new(&Http::new(), "http://127.0.0.1:9/");
        assert_eq!(ps.base_url(), "http://127.0.0.1:9");
        assert!(!ps.is_logged_in());
        assert_eq!(ps.me().block(), Some(Err(OnlineError::NotLoggedIn)));
        assert_eq!(ps.refresh().block(), Some(Err(OnlineError::NotLoggedIn)));
        assert_eq!(ps.logout().block(), Some(Ok(())));
    }

    #[test]
    fn device_credentials_persist_in_kv() {
        let db = space3d_db::Db::open_in_memory();
        let kv = db.kv("space3d.device");
        let first = DeviceCredentials::load_or_create(&kv).block().unwrap().unwrap();
        let again = DeviceCredentials::load_or_create(&kv).block().unwrap().unwrap();
        assert_eq!(first, again);
        kv.set(DeviceCredentials::KEY, &"garbage").block().unwrap().unwrap();
        let fresh = DeviceCredentials::load_or_create(&kv).block().unwrap().unwrap();
        assert!(fresh.is_well_formed());
        assert_ne!(fresh, first);
    }
}
