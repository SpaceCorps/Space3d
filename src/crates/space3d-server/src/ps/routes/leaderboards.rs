//! Leaderboard queries for the top players and the signed-in player.

use super::*;

#[derive(serde::Deserialize)]
pub(super) struct TopQuery {
    #[serde(default)]
    top: Option<u32>,
}

fn valid_board(b: &str) -> bool {
    valid_key(b)
}

pub(super) async fn lb_top(
    State(svc): State<Arc<PlayerService>>,
    Path(board): Path<String>,
    Query(q): Query<TopQuery>,
) -> Res<Vec<LeaderboardRow>> {
    if !valid_board(&board) {
        return Err(api_err(400, "invalid_board", "bad board name"));
    }
    let n = q.top.unwrap_or(50).clamp(1, 100);
    Ok(Json(wait(svc.store.leaderboard_top(board, n)).await?))
}

pub(super) async fn lb_me(
    State(svc): State<Arc<PlayerService>>,
    meta: RequestMeta,
    Path(board): Path<String>,
) -> Res<Option<LeaderboardRow>> {
    let who = require(&svc, &meta).await?;
    if !valid_board(&board) {
        return Err(api_err(400, "invalid_board", "bad board name"));
    }
    Ok(Json(wait(svc.store.leaderboard_rank(board, who.player())).await?))
}
