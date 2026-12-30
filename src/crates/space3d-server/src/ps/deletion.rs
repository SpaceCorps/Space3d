//! Deleting an account: what is stored about the player ([`space3d_server_erasure`], one transaction), then what runs
//! for them: their access tokens, their place in queues and lobbies, their seats in rooms. For `DELETE /v1/me` and the
//! admin's `DELETE /admin/v1/players/{id}`.
//!
//! The access tokens are refused from before the database is asked ([`Deletions`]): a request let in between the
//! commit and the database's answer would find no account, and say so. A request that a deletion crosses is answered
//! `account deleted` all the same ([`answer_deleted`]).
//!
//! Game servers are told to remove the player and to refuse them for a while ([`refused`]): a join ticket made before
//! the deletion still reads as good. One that was not connected then hears of it when it registers again
//! (`FleetDown::Registered`).

use super::PlayerService;
use super::auth::{admit, bearer_claims, not_deleted, refusal};
use super::routes::{ApiErr, RequestMeta, api_err, store_err};
use super::store::{Erased, StoreError};
use crate::config::ServerConfig;
use crate::gs::fleet::FleetDown;
use crate::logging::AUDIT_TARGET;
use crate::security::deleted::DeletedAccount;
use space3d_net::server::axum::extract::{Request, State};
use space3d_net::server::axum::http::StatusCode;
use space3d_net::server::axum::middleware::Next;
use space3d_net::server::axum::response::{IntoResponse, Response};
use space3d_replication::PlayerId;
use std::collections::hash_map::Entry;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Duration;

/// The accounts whose access tokens are refused for a deletion.
pub(super) struct Deletions {
    /// Deleted (mirrors the store).
    done: HashSet<PlayerId>,
    /// The deletions that the database was asked for and has not answered, counted by account: the player may ask
    /// twice, and the operator too.
    under_way: HashMap<PlayerId, u32>,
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
/// deletion could count (its TTL, the gatekeeper's leeway and some drift of the clocks), and for as long as a session
/// lasts, so that a game server that was cut off from the player service then hears of it when it registers again.
pub(super) fn refused(config: &ServerConfig, player: PlayerId, deleted_ms: i64) -> DeletedAccount {
    let service = &config.player_service;
    let tickets = service.join_ticket_ttl + Duration::from_secs(10);
    let until_ms = deleted_ms.saturating_add(service.session_ttl.max(tickets).as_millis() as i64);
    DeletedAccount { player, until_ms }
}

/// A deletion that is under way, until this is dropped. One that fails, or finds no account, so leaves the player as
/// before.
struct UnderWay<'a> {
    service: &'a PlayerService,
    player: PlayerId,
}

impl<'a> UnderWay<'a> {
    fn new(service: &'a PlayerService, player: PlayerId) -> Self {
        *service.deletions.lock().under_way.entry(player).or_default() += 1;
        Self { service, player }
    }
}

impl Drop for UnderWay<'_> {
    fn drop(&mut self) {
        let mut deletions = self.service.deletions.lock();
        if let Entry::Occupied(mut count) = deletions.under_way.entry(self.player) {
            *count.get_mut() -= 1;
            if *count.get() == 0 {
                count.remove();
            }
        }
    }
}

impl PlayerService {
    /// Whether the account is deleted: not only being deleted, which may fail ([`PlayerService::is_deleted`]).
    pub(super) fn is_erased(&self, player: PlayerId) -> bool {
        self.deletions.lock().done.contains(&player)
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
        let kick = FleetDown::Kick {
            player,
            reason: "account deleted".into(),
            refuse_until_ms: Some(account.until_ms),
        };
        self.send_fleet("*", kick);
        Ok(erased)
    }
}

/// Around every route that takes a player's access token: a request that a deletion crossed is answered `401 account
/// deleted`, whatever its handler found: that it waited through it, that there is no such account (`404`), that the
/// search it asked about was cancelled (`200`). Not around `DELETE /v1/me`, which is the deletion.
pub(super) async fn answer_deleted(
    State(svc): State<Arc<PlayerService>>,
    meta: RequestMeta,
    request: Request,
    next: Next,
) -> Response {
    // Read before the handler runs: the token may run out while it waits.
    let caller = bearer_claims(&svc, meta.authorization.as_deref()).ok();
    let answer = next.run(request).await;
    match caller.map(|claims| not_deleted(&svc, claims.player)) {
        Some(Err(e)) => refusal(e).into_response(),
        _ => answer,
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
