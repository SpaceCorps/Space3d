//! Deleting an account: what is stored about the player ([`space3d_server_erasure`], one transaction), then what runs
//! for them: their access tokens, their place in queues and lobbies, their seats in rooms. For `DELETE /v1/me` and the
//! admin's `DELETE /admin/v1/players/{id}`.
//!
//! The access tokens are refused from before the database is asked ([`Deletions`]): a request let in between the
//! commit and the database's answer would find no account, and say so. A request that a deletion crosses is answered
//! `account deleted` all the same ([`answer_deleted`]). A deletion may fail yet, so what it crosses waits to hear how it
//! ends ([`PlayerService::deletion_over`]) and, when it has failed, is answered as if there had been none.
//!
//! Game servers are told to remove the player and to refuse their join tickets, those made before the deletion too,
//! until the last of them has run out ([`refused`]). One that was not connected then hears of it when it registers again
//! (`FleetDown::Registered`). A seat lasts longer than a ticket: one that a server still reports is taken away whenever
//! that is ([`PlayerService::kicks_for_deleted`]).

use super::PlayerService;
use super::auth::{admit, bearer_claims, not_erased, refusal};
use super::routes::{ApiErr, RequestMeta, api_err, store_err};
use super::store::{Erased, StoreError};
use crate::config::ServerConfig;
use crate::gs::fleet::{FleetDown, FleetUp};
use crate::logging::AUDIT_TARGET;
use crate::security::deleted::DeletedAccount;
use space3d_net::server::axum::extract::{Request, State};
use space3d_net::server::axum::http::StatusCode;
use space3d_net::server::axum::middleware::Next;
use space3d_net::server::axum::response::{IntoResponse, Response};
use space3d_replication::PlayerId;
use std::collections::hash_map::Entry;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::watch;

/// The accounts whose access tokens are refused for a deletion.
pub(super) struct Deletions {
    /// Deleted (mirrors the store).
    done: HashSet<PlayerId>,
    /// The deletions that the database was asked for and has not answered, by account.
    under_way: HashMap<PlayerId, Pending>,
}

/// The deletions of one account that are under way: the player may ask twice, and the operator too.
struct Pending {
    count: u32,
    /// Closed with the last of them, which wakes whoever waits to hear how they end: nothing is sent on it.
    over: watch::Sender<()>,
}

impl Deletions {
    /// With the accounts that the store says are deleted.
    pub(super) fn new(done: HashSet<PlayerId>) -> Self {
        Self {
            done,
            under_way: HashMap::new(),
        }
    }

    /// Whether the account is deleted, or being deleted.
    pub(super) fn refuses(&self, player: PlayerId) -> bool {
        self.done.contains(&player) || self.under_way.contains_key(&player)
    }
}

/// A deleted account as game servers are told of it. It is refused for as long as a join ticket made before the
/// deletion could count: its TTL, the gatekeeper's leeway and some drift of the clocks. (A seat is not bound to that
/// time: [`PlayerService::kicks_for_deleted`].)
pub(super) fn refused(config: &ServerConfig, player: PlayerId, deleted_ms: i64) -> DeletedAccount {
    let tickets = config.player_service.join_ticket_ttl + Duration::from_secs(10);
    let until_ms = deleted_ms.saturating_add(tickets.as_millis() as i64);
    DeletedAccount { player, until_ms }
}

/// What a game server is told of a deleted account: to remove its player, and to refuse them.
fn kick(account: DeletedAccount) -> FleetDown {
    FleetDown::Kick {
        player: account.player,
        reason: "account deleted".into(),
        refuse_until_ms: Some(account.until_ms),
    }
}

/// A deletion that is under way, until this is dropped. One that fails, or finds no account, so leaves the player as
/// before.
struct UnderWay<'a> {
    service: &'a PlayerService,
    player: PlayerId,
}

impl<'a> UnderWay<'a> {
    fn new(service: &'a PlayerService, player: PlayerId) -> Self {
        let mut deletions = service.deletions.lock();
        let pending = deletions.under_way.entry(player).or_insert_with(|| Pending {
            count: 0,
            over: watch::channel(()).0,
        });
        pending.count += 1;
        drop(deletions);
        Self { service, player }
    }
}

impl Drop for UnderWay<'_> {
    fn drop(&mut self) {
        let mut deletions = self.service.deletions.lock();
        if let Entry::Occupied(mut pending) = deletions.under_way.entry(self.player) {
            pending.get_mut().count -= 1;
            if pending.get().count == 0 {
                pending.remove();
            }
        }
    }
}

impl PlayerService {
    /// Whether the account is deleted: not only being deleted, which may fail ([`PlayerService::is_deleted`]).
    pub(super) fn is_erased(&self, player: PlayerId) -> bool {
        self.deletions.lock().done.contains(&player)
    }

    /// Wait until no deletion of `player` is under way: each is done, or has failed and left the account.
    pub(super) async fn deletion_over(&self, player: PlayerId) {
        let over = {
            let deletions = self.deletions.lock();
            deletions.under_way.get(&player).map(|pending| pending.over.subscribe())
        };
        if let Some(mut over) = over {
            // Nothing is sent: this returns when the sender is dropped.
            let _ = over.changed().await;
        }
    }

    /// How many requests wait to hear how a deletion of `player` ends.
    #[cfg(feature = "testing")]
    pub fn waiting_for_deletion(&self, player: PlayerId) -> usize {
        let deletions = self.deletions.lock();
        let pending = deletions.under_way.get(&player);
        pending.map_or(0, |pending| pending.over.receiver_count())
    }

    /// What a game server is told when it reports its rooms: to remove each seated player whose account is deleted. It
    /// was not connected when that happened or the message was lost, or it has not got to it yet.
    pub(super) fn kicks_for_deleted(&self, report: &FleetUp) -> Vec<FleetDown> {
        let FleetUp::Heartbeat(heartbeat) = report else {
            return Vec::new();
        };
        let seated = heartbeat.rooms.iter().flat_map(|room| &room.player_ids).copied();
        let gone: BTreeSet<PlayerId> = {
            let deletions = self.deletions.lock();
            seated.filter(|player| deletions.done.contains(player)).collect()
        };
        let now = self.now_ms();
        gone.into_iter()
            .map(|player| kick(refused(&self.config, player, now)))
            .collect()
    }

    /// Delete the account of `player` and what is stored about them, and remove them from the rooms. `actor` (who
    /// asked) goes to the audit log. Deleting it again answers [`Erased::Before`].
    ///
    /// Once asked, it runs to its end in a task of its own. A caller that stops waiting (the server drops the request
    /// of a connection that closes) cannot leave the account deleted and its player still in queues and rooms.
    pub async fn delete_account(self: &Arc<Self>, player: PlayerId, actor: &str) -> Result<Erased, StoreError> {
        let (svc, actor) = (self.clone(), actor.to_owned());
        space3d_tasks::spawn(async move { svc.erase_and_put_out(player, actor).await })
            .wait()
            .await
            .unwrap_or_else(|| Err(StoreError::Db("the deletion stopped".into())))
    }

    async fn erase_and_put_out(&self, player: PlayerId, actor: String) -> Result<Erased, StoreError> {
        // Until the account is marked as deleted below, or left as it was.
        let _under_way = UnderWay::new(self, player);
        let erased = self
            .store
            .delete_account(player, actor.clone(), self.now_ms())
            .wait()
            .await
            .unwrap_or_else(|| Err(StoreError::Db("worker gone".into())))?;
        if erased == Erased::NoAccount {
            return Ok(erased);
        }
        if erased == Erased::Now {
            tracing::info!(target: AUDIT_TARGET, event = "account_deleted", %player, %actor, "account deleted");
        }
        self.deletions.lock().done.insert(player);
        self.matchmaker.lock().forget(player);
        self.lobbies.lock().forget(player, self.now_ms());
        // (Deleted before, it is refused anew: an account that is gone loses nothing by that.)
        let now = self.now_ms();
        let account = refused(&self.config, player, now);
        self.deleted.add([account], now);
        self.send_fleet("*", kick(account));
        Ok(erased)
    }
}

/// Around every route that takes a player's access token: a request that a deletion crossed is answered `401 account
/// deleted`, whatever its handler found: that it waited through it, that there is no such account (`404`), that the
/// search it asked about was cancelled (`200`). A deletion that is still under way when the handler is done is waited
/// for, and one that fails leaves the handler's answer: a write that was made is not to be asked for again. Not around
/// `DELETE /v1/me`, which is the deletion.
pub(super) async fn answer_deleted(
    State(svc): State<Arc<PlayerService>>,
    meta: RequestMeta,
    request: Request,
    next: Next,
) -> Response {
    // Read before the handler runs: the token may run out while it waits. A request that comes while the account is
    // being deleted, or after, is refused by its handler: no deletion crossed it.
    let caller = bearer_claims(&svc, meta.authorization.as_deref()).ok();
    let player = caller
        .map(|claims| claims.player)
        .filter(|&player| !svc.is_deleted(player));
    let answer = next.run(request).await;
    let Some(player) = player else {
        return answer;
    };
    match not_erased(&svc, player).await {
        Ok(()) => answer,
        Err(e) => e.into_response(),
    }
}

/// `DELETE /v1/me`: delete the caller's account. Only the bearer token counts (there are no cookies), so no page of
/// another site can make the request. Asked again with the same token, it is answered as the first time.
pub(super) async fn me_delete(State(svc): State<Arc<PlayerService>>, meta: RequestMeta) -> Response {
    match delete_own(&svc, &meta).await {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(e) => e.into_response(),
    }
}

async fn delete_own(svc: &Arc<PlayerService>, meta: &RequestMeta) -> Result<(), ApiErr> {
    let claims = bearer_claims(svc, meta.authorization.as_deref()).map_err(refusal)?;
    // The answer of the first time may have been lost on the way; everywhere else the token is refused by now.
    if svc.deletions.lock().done.contains(&claims.player) {
        return Ok(());
    }
    // A banned player is refused as everywhere: the operator deletes the account on request. One whose deletion is
    // under way is not refused here: this request waits for the database behind that one, and is answered by what it
    // finds there.
    let who = admit(svc, claims).map_err(refusal)?;
    match svc.delete_account(who.player(), "player").await.map_err(store_err)? {
        Erased::Now | Erased::Before => Ok(()),
        Erased::NoAccount => Err(api_err(401, "unauthorized", "account gone")),
    }
}
