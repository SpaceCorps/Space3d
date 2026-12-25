//! The guest account at a server: signing in with the device's secret, the name, and quick play.

use crate::{Address, clean_name};
use space3d_net::{Http, NetError};
use space3d_replication::api::{Assignment, QuickPlayRequest, UpdateProfileRequest};
use space3d_replication::services::{DeviceCredentials, OnlineError, PlayerServiceClient};
use space3d_tasks::{Task, spawn};
use std::time::Duration;

/// A session whose access token ends within this is replaced before a call.
const SOON_MS: i64 = 60_000;
pub(crate) const TOO_MANY: &str = "too many tries, wait a moment";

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

/// The player's account at one server, and the session there. Clones share the session.
#[derive(Clone)]
pub struct Account {
    api: PlayerServiceClient,
    secret: DeviceCredentials,
    /// The server's address, for what is said when it cannot be reached.
    server: String,
    name: String,
}

/// Sign the player in at `server` with the device's `secret` ([`crate::Device::secret`]). A `name` that is not empty
/// becomes the account's. `game` and `schema_hash` say which build plays: quick play finds only rooms of the same.
pub fn sign_in(
    http: &Http,
    server: &Address,
    secret: Task<Result<DeviceCredentials, Trouble>>,
    name: &str,
    game: &str,
    schema_hash: u64,
) -> Task<Result<Account, Trouble>> {
    let api = PlayerServiceClient::new(http, server.origin()).with_build(game, schema_hash);
    let (server, name) = (server.origin().to_owned(), clean_name(name));
    spawn(async move {
        let secret = secret
            .wait()
            .await
            .unwrap_or_else(|| Err(Trouble::Final("the storage stopped".into())))?;
        let mut account = Account {
            api,
            secret,
            server,
            name: String::new(),
        };
        let given = (!name.is_empty()).then_some(name.as_str());
        account.log_in(given).await?;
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

    /// A seat in a room of `mode`, and the ticket for it. Signs in again when the session ends soon or is refused.
    pub fn quick_play(&self, mode: &str) -> Task<Result<Assignment, Trouble>> {
        let (mut account, mode) = (self.clone(), mode.to_owned());
        spawn(async move {
            let request = QuickPlayRequest {
                mode: mode.clone(),
                ..Default::default()
            };
            if !account.signed_in() {
                account.log_in(None).await?;
            }
            let mut answer = answered(account.api.quick_play(&request)).await;
            if answer.as_ref().is_err_and(|err| err.status() == Some(401)) {
                account.log_in(None).await?;
                answer = answered(account.api.quick_play(&request)).await;
            }
            answer.map_err(|err| account.trouble(&err, &mode))
        })
    }

    fn signed_in(&self) -> bool {
        let now = web_time::SystemTime::now()
            .duration_since(web_time::UNIX_EPOCH)
            .map_or(0, |since| since.as_millis() as i64);
        self.api
            .session()
            .is_some_and(|session| session.access_expires_ms.saturating_sub(now) > SOON_MS)
    }

    async fn log_in(&mut self, name: Option<&str>) -> Result<(), Trouble> {
        let tokens = answered(self.api.login_guest(&self.secret, name)).await;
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
                    "unknown_mode" => Trouble::Final(format!("the server has no mode '{mode}'")),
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
                    why.push_str(" (the server must list this page's address in its CORS origins)");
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
