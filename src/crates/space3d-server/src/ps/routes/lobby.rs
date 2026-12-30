//! Player lobby actions, membership and ticket renewal.

use super::*;

fn lobby_err(e: String) -> ApiErr {
    let status = if e.contains("not found") || e.contains("not a member") {
        404
    } else {
        409
    };
    api_err(status, "lobby", &e)
}

pub(super) async fn lobby_create(
    State(svc): State<Arc<PlayerService>>,
    meta: RequestMeta,
    body: Bytes,
) -> Res<LobbyState> {
    let who = require(&svc, &meta)?;
    let req: CreateLobbyRequest = parse_json(&body)?;
    if !valid_mode(&req.mode) {
        return Err(api_err(400, "bad_request", "mode: 1-32 of [A-Za-z0-9_.-]"));
    }
    if req.game_id.len() > 64 {
        return Err(api_err(400, "bad_request", "game_id too long"));
    }
    let account = account_of(&svc, who.player()).await?;
    let code = super::super::lobbies::random_code();
    let mut lobbies = svc.lobbies.lock();
    not_deleted(&svc, account.id).map_err(refusal)?;
    // A host has one open lobby: this closes their previous one.
    let state = lobbies.create(
        account.id,
        &account.display_name,
        &req.mode,
        req.max_players,
        code,
        svc.now_ms(),
    );
    lobbies.set_build(&state.lobby_id, Build::new(&req.game_id, req.schema_hash));
    lobbies.set_rating(&state.lobby_id, account.id, account.rating);
    drop(lobbies);
    Ok(Json(state))
}

pub(super) async fn lobby_join(
    State(svc): State<Arc<PlayerService>>,
    meta: RequestMeta,
    body: Bytes,
) -> Res<LobbyState> {
    let who = require(&svc, &meta)?;
    let req: JoinLobbyRequest = parse_json(&body)?;
    let account = account_of(&svc, who.player()).await?;
    // Codes are not to be guessed: a join that fails costs a token of the account and of its address. Both are drawn
    // before the code is looked at, so that guesses sent at once cannot all be looked at, and given back to one that
    // gets in.
    let address = rate_key(meta.ip);
    let too_many = || limited(6_000, "too many joins that failed");
    {
        let (mut limits, now) = (svc.limits.lock(), svc.limiter_now());
        if !limits.join_miss.check(&account.id, now) {
            return Err(too_many());
        }
        if !limits.join_miss_ip.check(&address, now) {
            limits.join_miss.refund(&account.id);
            return Err(too_many());
        }
    }
    let state = {
        let mut lobbies = svc.lobbies.lock();
        not_deleted(&svc, account.id).map_err(refusal)?;
        let state = lobbies
            .join(&req.code, account.id, &account.display_name, svc.now_ms())
            .map_err(lobby_err)?;
        lobbies.set_rating(&state.lobby_id, account.id, account.rating);
        state
    };
    let mut limits = svc.limits.lock();
    limits.join_miss.refund(&account.id);
    limits.join_miss_ip.refund(&address);
    Ok(Json(state))
}

pub(super) async fn lobby_get(
    State(svc): State<Arc<PlayerService>>,
    meta: RequestMeta,
    Path(id): Path<String>,
    Query(q): Query<WaitQuery>,
) -> Res<LobbyState> {
    let who = require(&svc, &meta)?;
    let deadline = std::time::Instant::now() + Duration::from_secs(q.wait.unwrap_or(0).min(20));
    let start_version = {
        let mut lobbies = svc.lobbies.lock();
        // Asking says that the member's program is still there: a lobby drops a member whom it does not hear.
        lobbies.heard(&id, who.player(), svc.now_ms());
        lobbies.view(&id, who.player()).map(|(version, _)| version)
    };
    let start_version = start_version.ok_or_else(|| api_err(404, "not_found", "no such lobby"))?;
    loop {
        let (version, state) = svc
            .lobbies
            .lock()
            .view(&id, who.player())
            .ok_or_else(|| api_err(404, "not_found", "no such lobby"))?;
        if version != start_version || std::time::Instant::now() >= deadline {
            return Ok(Json(with_live_ticket(&svc, who.player(), state)));
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// A member whose program was away when the lobby started (a hidden browser tab asks nothing) gets a new ticket for the
/// same room while that room is there: the one made at the start is good for a short time only. One with half of its
/// time or less to go is made anew. One who has been in the room gets no new one: somebody who was kicked out of it
/// stays out.
fn with_live_ticket(svc: &PlayerService, player: PlayerId, mut state: LobbyState) -> LobbyState {
    let now = svc.now_ms();
    let half = svc.config.player_service.join_ticket_ttl.as_millis() as i64 / 2;
    let Some(old) = state.assignment.as_ref().filter(|old| old.expires_ms - now <= half) else {
        return state;
    };
    let room = old.room_id;
    let hosted = {
        let fleet = svc.fleet.lock();
        let here = fleet.room(room).filter(|entry| {
            !entry.orphaned
                && fleet.moving(room, now) == super::super::fleet::Moving::No
                && !fleet.has_been_in_lobby_room(room, player)
        });
        here.and_then(|entry| Some((fleet.server(&entry.server)?.clone(), entry.spec.clone()?)))
    };
    let member = state.members.iter().find(|member| member.player_id == player);
    if let (Some((server, spec)), Some(member)) = (hosted, member) {
        state.assignment = Some(svc.lobby_ticket(&state.lobby_id, member, &server, &spec));
    }
    state
}

#[derive(serde::Deserialize, Default)]
struct ReadyBody {
    #[serde(default = "yes")]
    ready: bool,
}

fn yes() -> bool {
    true
}

pub(super) async fn lobby_action(
    State(svc): State<Arc<PlayerService>>,
    meta: RequestMeta,
    Path((id, action)): Path<(String, String)>,
    body: Bytes,
) -> Res<LobbyState> {
    let who = require(&svc, &meta)?;
    let now = svc.now_ms();
    let player = who.player();
    // A start makes a room: it is of the account's budget of new rooms, which quick play draws on too, and of the
    // address's, since accounts cost nothing to make. One that is refused costs nothing.
    let start = action == "start";
    let address = rate_key(meta.ip);
    let refund = || {
        let mut limits = svc.limits.lock();
        limits.room_create.refund(&player);
        limits.lobby_rooms_ip.refund(&address);
    };
    if start {
        let (mut limits, at) = (svc.limits.lock(), svc.limiter_now());
        if !limits.room_create.check(&player, at) {
            return Err(limited(10_000, "too many new rooms"));
        }
        if !limits.lobby_rooms_ip.check(&address, at) {
            limits.room_create.refund(&player);
            return Err(limited(10_000, "too many new rooms from this address"));
        }
    }
    let mut lobbies = svc.lobbies.lock();
    // Asked while the lobbies are locked, as a join is: a deletion marks the account, then takes its player out under
    // this lock. A start that comes after the mark makes no room.
    if let Err(e) = not_deleted(&svc, player) {
        drop(lobbies);
        if start {
            refund();
        }
        return Err(refusal(e));
    }
    let result = match action.as_str() {
        "ready" => {
            let ready = if body.is_empty() {
                true
            } else {
                parse_json::<ReadyBody>(&body)?.ready
            };
            lobbies.ready(&id, player, ready, now)
        }
        "start" => lobbies
            .start(&id, player, now)
            .inspect(|_| lobbies.set_started_from(&id, address)),
        "leave" => lobbies.leave(&id, player, now).and_then(|()| {
            lobbies
                .view(&id, player)
                .map(|(_, s)| s)
                // Left: the caller is no longer a member (answered as 404 below).
                .ok_or_else(|| "left".to_owned())
        }),
        _ => return Err(api_err(404, "not_found", "unknown lobby action")),
    };
    // The answer is how the member sees the lobby now: one that has started says which room is theirs.
    let result = result.map(|state| lobbies.view(&id, player).map_or(state, |(_, seen)| seen));
    drop(lobbies);
    match result {
        Ok(state) => Ok(Json(with_live_ticket(&svc, player, state))),
        Err(e) if e == "left" => Err(api_err(404, "not_found", "left the lobby")),
        Err(e) => {
            if start {
                refund();
            }
            Err(lobby_err(e))
        }
    }
}
