//! Fleet checkpoint uploads, downloads and retention queries.

use super::*;

pub(super) async fn cp_put(
    State(svc): State<Arc<PlayerService>>,
    meta: RequestMeta,
    Path(id): Path<String>,
    body: space3d_net::server::axum::body::Body,
) -> Result<StatusCode, ApiErr> {
    fleet_auth(&svc, &meta)?;
    let room: RoomId = id.parse().map_err(|_| api_err(400, "bad_request", "room id"))?;
    let limit = crate::gs::checkpoint::MAX_CHECKPOINT_BYTES;
    let body = tokio::time::timeout(
        INTERNAL_BODY_TIMEOUT,
        space3d_net::server::axum::body::to_bytes(body, limit),
    )
    .await
    .map_err(|_| api_err(408, "timeout", "request body too slow"))?
    .map_err(|_| api_err(413, "too_large", "checkpoint too large"))?;
    // Ordered by the blob's own (epoch, capture time), never by arrival: a slow upload of an
    // older capture, or one from a room's previous incarnation, never replaces newer state.
    let (id, key) = crate::gs::checkpoint::Checkpoint::peek(&body)
        .map_err(|e| api_err(400, "bad_checkpoint", &format!("invalid checkpoint: {e}")))?;
    if id != room {
        return Err(api_err(400, "bad_checkpoint", "checkpoint is for another room"));
    }
    if !wait(svc.store.put_checkpoint(room, body.to_vec(), key)).await? {
        tracing::debug!(%room, epoch = key.epoch, saved_ms = key.saved_ms, "stale checkpoint upload ignored");
    }
    Ok(StatusCode::NO_CONTENT)
}

pub(super) async fn cp_get(
    State(svc): State<Arc<PlayerService>>,
    meta: RequestMeta,
    Path(id): Path<String>,
) -> Response {
    if let Err(e) = fleet_auth(&svc, &meta) {
        return e.into_response();
    }
    let Ok(room) = id.parse::<RoomId>() else {
        return api_err(400, "bad_request", "room id").into_response();
    };
    match wait(svc.store.get_checkpoint(room)).await {
        Ok(Some((_, bytes))) => ([(header::CONTENT_TYPE, "application/octet-stream")], bytes).into_response(),
        Ok(None) => api_err(404, "not_found", "no checkpoint").into_response(),
        Err(e) => e.into_response(),
    }
}

#[derive(serde::Deserialize)]
pub(super) struct DeleteQuery {
    /// Delete only a checkpoint of this epoch or older (the deleting copy's); absent = any.
    #[serde(default)]
    through_epoch: Option<u32>,
}

pub(super) async fn cp_delete(
    State(svc): State<Arc<PlayerService>>,
    meta: RequestMeta,
    Path(id): Path<String>,
    Query(q): Query<DeleteQuery>,
) -> Result<StatusCode, ApiErr> {
    fleet_auth(&svc, &meta)?;
    let room: RoomId = id.parse().map_err(|_| api_err(400, "bad_request", "room id"))?;
    let through = q.through_epoch.unwrap_or(u32::MAX);
    wait(svc.store.delete_checkpoint(room, through)).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(serde::Deserialize)]
pub(super) struct SinceQuery {
    #[serde(default)]
    since: i64,
}

pub(super) async fn cp_recent(
    State(svc): State<Arc<PlayerService>>,
    meta: RequestMeta,
    Query(q): Query<SinceQuery>,
) -> Res<Vec<RoomId>> {
    fleet_auth(&svc, &meta)?;
    Ok(Json(wait(svc.store.recent_checkpoints(q.since)).await?))
}
