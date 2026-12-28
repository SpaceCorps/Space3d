//! Deleting an account: what is stored about the player ([`space3d_server_erasure`], one transaction), then what runs
//! for them: their access tokens, their place in queues and lobbies, their seats in rooms. For `DELETE /v1/me` and the
//! admin's `DELETE /admin/v1/players/{id}`.

use super::PlayerService;
use super::auth::{bearer_claims, require};
use super::routes::{ApiErr, RequestMeta, api_err, store_err};
use super::store::{Erased, StoreError};
use crate::gs::fleet::FleetDown;
use crate::logging::AUDIT_TARGET;
use space3d_net::server::axum::extract::State;
use space3d_net::server::axum::http::StatusCode;
use space3d_net::server::axum::response::{IntoResponse, Response};
use space3d_replication::PlayerId;
use std::sync::Arc;

impl PlayerService {
    /// Delete the account of `player` and what is stored about them, and remove them from the rooms. `actor` (who
    /// asked) goes to the audit log. Deleting it again answers [`Erased::Before`].
    pub async fn delete_account(&self, player: PlayerId, actor: &str) -> Result<Erased, StoreError> {
        let erased = self
            .store
            .delete_account(player, actor.to_owned(), self.now_ms())
            .wait()
            .await
            .unwrap_or_else(|| Err(StoreError::Db("worker gone".into())))?;
        if erased == Erased::NoAccount {
            return Ok(erased);
        }
        if erased == Erased::Now {
            tracing::info!(target: AUDIT_TARGET, event = "account_deleted", %player, %actor, "account deleted");
        }
        self.deleted.lock().insert(player);
        self.matchmaker.lock().forget(player);
        self.lobbies.lock().forget(player, self.now_ms());
        let reason = "account deleted".into();
        self.send_fleet("*", FleetDown::Kick { player, reason });
        Ok(erased)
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

async fn delete_own(svc: &PlayerService, meta: &RequestMeta) -> Result<(), ApiErr> {
    // The answer of the first time may have been lost on the way; everywhere else the token is refused by now.
    if bearer_claims(svc, meta.authorization.as_deref()).is_ok_and(|claims| svc.is_deleted(claims.player)) {
        return Ok(());
    }
    // A banned player is refused as everywhere: the operator deletes the account on request.
    let who = require(svc, meta)?;
    match svc.delete_account(who.player(), "player").await.map_err(store_err)? {
        Erased::Now | Erased::Before => Ok(()),
        Erased::NoAccount => Err(api_err(401, "unauthorized", "account gone")),
    }
}
