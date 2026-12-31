//! SQLite row mapping and transactional implementation of the player store.

use super::{Account, Erased, PlayerStore, Rotation, SqliteStore, StoreError, StoredCheckpoint};
use crate::gs::fleet::DataWrite;
use crate::gs::room::MatchResult;
use crate::security::bans::{Ban, BanTarget};
use crate::security::netaddr::Cidr;
use space3d_db::rusqlite::{self, Connection, OptionalExtension, params};
use space3d_replication::api::{AccountKind, LeaderboardRow, PlayerDataEntry};
use space3d_replication::{PlayerId, RoomId};
use space3d_server_erasure::{banned_device, deleted_device, is_erased, note_named, release_device};
use space3d_tasks::Task;
use std::collections::HashSet;

const ACCOUNT_COLS: &str = "id, kind, display_name, username, rating, created_ms, banned_until_ms, last_login_ms";

fn account_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<Account> {
    let kind: String = r.get(1)?;
    Ok(Account {
        id: PlayerId(r.get::<_, i64>(0)? as u64),
        kind: if kind == "password" {
            AccountKind::Password
        } else {
            AccountKind::Guest
        },
        display_name: r.get(2)?,
        username: r.get(3)?,
        rating: r.get(4)?,
        created_ms: r.get(5)?,
        banned_until_ms: r.get(6)?,
        last_login_ms: r.get(7)?,
    })
}

fn load_account(c: &Connection, id: PlayerId) -> Result<Option<Account>, StoreError> {
    Ok(
        c.prepare_cached(&format!("SELECT {ACCOUNT_COLS} FROM accounts WHERE id = ?1"))?
            .query_row([id.0 as i64], account_row)
            .optional()?,
    )
}

fn new_player_id(c: &Connection) -> Result<PlayerId, StoreError> {
    loop {
        let id = u64::from_le_bytes(crate::security::random_bytes::<8>()) & (u64::MAX >> 1);
        if id == 0 {
            continue;
        }
        let taken: Option<i64> = c
            .prepare_cached("SELECT id FROM accounts WHERE id = ?1")?
            .query_row([id as i64], |r| r.get(0))
            .optional()?;
        if taken.is_none() && !is_erased(c, PlayerId(id))? {
            return Ok(PlayerId(id));
        }
    }
}

fn op_applied(c: &Connection, op_id: &str) -> Result<bool, StoreError> {
    Ok(c.prepare_cached("SELECT 1 FROM applied_ops WHERE op_id = ?1")?
        .query_row([op_id], |_| Ok(()))
        .optional()?
        .is_some())
}

fn mark_applied(c: &Connection, op_id: &str, now_ms: i64) -> Result<(), StoreError> {
    c.prepare_cached("INSERT INTO applied_ops(op_id, applied_ms) VALUES (?1, ?2)")?
        .execute(params![op_id, now_ms])?;
    Ok(())
}

fn read_data(c: &Connection, player: PlayerId, keys: &[String]) -> Result<Vec<PlayerDataEntry>, StoreError> {
    let mut out = Vec::with_capacity(keys.len());
    let mut stmt = c.prepare_cached("SELECT value, version FROM player_data WHERE account_id = ?1 AND key = ?2")?;
    for key in keys {
        let row: Option<(String, i64)> = stmt
            .query_row(params![player.0 as i64, key], |r| Ok((r.get(0)?, r.get(1)?)))
            .optional()?;
        if let Some((value, version)) = row {
            out.push(PlayerDataEntry {
                key: key.clone(),
                value: serde_json::from_str(&value)?,
                version,
            });
        }
    }
    Ok(out)
}

/// Keep the best (highest) score — same table and semantics as `space3d_db::Leaderboard`.
fn lb_submit(c: &Connection, board: &str, player: PlayerId, score: i64, now_ms: i64) -> Result<(), StoreError> {
    let key = player.to_string();
    let previous: Option<i64> = c
        .prepare_cached("SELECT score FROM space3d_leaderboard WHERE board = ?1 AND player = ?2")?
        .query_row(params![board, key], |r| r.get(0))
        .optional()?;
    if previous.is_none_or(|p| score > p) {
        c.prepare_cached(
            "INSERT INTO space3d_leaderboard (board, player, score, achieved_at, seq)
             VALUES (?1, ?2, ?3, ?4, (SELECT COALESCE(MAX(seq), 0) + 1 FROM space3d_leaderboard))
             ON CONFLICT (board, player) DO UPDATE SET
                score = excluded.score, achieved_at = excluded.achieved_at, seq = excluded.seq",
        )?
        .execute(params![board, key, score, now_ms])?;
    }
    Ok(())
}

fn display_name(c: &Connection, player: &str) -> Result<String, StoreError> {
    let Ok(id) = player.parse::<PlayerId>() else {
        return Ok(player.to_owned());
    };
    Ok(load_account(c, id)?.map_or_else(|| player.to_owned(), |a| a.display_name))
}

/// `bans` row: `(id, account, cidr, until_ms, reason)`.
type BanRow = (i64, Option<i64>, Option<String>, Option<i64>, String);

fn ban_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<BanRow> {
    Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
}

fn to_ban((id, account, cidr, until_ms, reason): BanRow) -> Option<Ban> {
    let target = match (account, cidr) {
        (Some(a), _) => BanTarget::Player(PlayerId(a as u64)),
        (None, Some(c)) => BanTarget::Ip(Cidr::parse(&c).ok()?),
        _ => return None,
    };
    Some(Ban {
        id: id as u64,
        target,
        until_ms,
        reason,
    })
}

fn family_of(bytes: Vec<u8>) -> [u8; 16] {
    let mut f = [0u8; 16];
    let n = bytes.len().min(16);
    f[..n].copy_from_slice(&bytes[..n]);
    f
}

impl PlayerStore for SqliteStore {
    fn guest(
        &self,
        device_hash: [u8; 32],
        display_name: Option<String>,
        now_ms: i64,
        hold_ms: i64,
    ) -> Task<Result<Account, StoreError>> {
        self.tx(move |c| {
            let existing: Option<i64> = c
                .prepare_cached("SELECT id FROM accounts WHERE device_hash = ?1")?
                .query_row([&device_hash[..]], |r| r.get(0))
                .optional()?;
            let id = match existing {
                Some(id) => {
                    c.prepare_cached("UPDATE accounts SET last_login_ms = ?2 WHERE id = ?1")?
                        .execute(params![id, now_ms])?;
                    PlayerId(id as u64)
                }
                None => {
                    if let Some(reason) = banned_device(c, &device_hash, now_ms)? {
                        return Err(StoreError::Banned(reason));
                    }
                    if deleted_device(c, &device_hash, now_ms.saturating_sub(hold_ms))? {
                        return Err(StoreError::AccountDeleted);
                    }
                    release_device(c, &device_hash)?;
                    let id = new_player_id(c)?;
                    let name = display_name.unwrap_or_else(|| format!("Guest-{}", &id.to_string()[..6]));
                    c.prepare_cached(
                        "INSERT INTO accounts(id, kind, display_name, device_hash, created_ms, last_login_ms)
                         VALUES (?1, 'guest', ?2, ?3, ?4, ?4)",
                    )?
                    .execute(params![id.0 as i64, name, &device_hash[..], now_ms])?;
                    id
                }
            };
            load_account(c, id)?.ok_or(StoreError::NotFound)
        })
    }

    fn create_password(
        &self,
        username: String,
        phc: String,
        display_name: String,
        upgrade: Option<PlayerId>,
        now_ms: i64,
    ) -> Task<Result<Account, StoreError>> {
        self.tx(move |c| {
            let taken: Option<i64> = c
                .prepare_cached("SELECT id FROM accounts WHERE username = ?1")?
                .query_row([&username], |r| r.get(0))
                .optional()?;
            if taken.is_some() {
                return Err(StoreError::Conflict("username taken".into()));
            }
            let id = match upgrade {
                Some(id) => {
                    let n = c
                        .prepare_cached(
                            "UPDATE accounts SET kind = 'password', username = ?2, password_phc = ?3,
                             display_name = ?4, last_login_ms = ?5 WHERE id = ?1 AND kind = 'guest'",
                        )?
                        .execute(params![id.0 as i64, username, phc, display_name, now_ms])?;
                    if n == 0 {
                        return Err(StoreError::Conflict("account is not an upgradable guest".into()));
                    }
                    id
                }
                None => {
                    let id = new_player_id(c)?;
                    c.prepare_cached(
                        "INSERT INTO accounts(id, kind, display_name, username, password_phc, created_ms, last_login_ms)
                         VALUES (?1, 'password', ?2, ?3, ?4, ?5, ?5)",
                    )?
                    .execute(params![id.0 as i64, display_name, username, phc, now_ms])?;
                    id
                }
            };
            load_account(c, id)?.ok_or(StoreError::NotFound)
        })
    }

    fn by_username(&self, username: String) -> Task<Result<Option<(Account, String)>, StoreError>> {
        self.tx(move |c| {
            let row: Option<(i64, Option<String>)> = c
                .prepare_cached("SELECT id, password_phc FROM accounts WHERE username = ?1")?
                .query_row([&username], |r| Ok((r.get(0)?, r.get(1)?)))
                .optional()?;
            match row {
                Some((id, Some(phc))) => Ok(load_account(c, PlayerId(id as u64))?.map(|a| (a, phc))),
                _ => Ok(None),
            }
        })
    }

    fn account(&self, id: PlayerId) -> Task<Result<Option<Account>, StoreError>> {
        self.tx(move |c| load_account(c, id))
    }

    fn set_display_name(&self, id: PlayerId, name: String) -> Task<Result<Account, StoreError>> {
        self.tx(move |c| {
            c.prepare_cached("UPDATE accounts SET display_name = ?2 WHERE id = ?1")?
                .execute(params![id.0 as i64, name])?;
            load_account(c, id)?.ok_or(StoreError::NotFound)
        })
    }

    fn search_accounts(&self, prefix: String, limit: u32) -> Task<Result<Vec<Account>, StoreError>> {
        self.tx(move |c| {
            // `%` and `_` of a name stand for themselves: a username may have `_` in it.
            let literal = prefix.replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_");
            let pattern = format!("{literal}%");
            let mut stmt = c.prepare_cached(&format!(
                "SELECT {ACCOUNT_COLS} FROM accounts
                 WHERE display_name LIKE ?1 ESCAPE '\\' OR username LIKE ?1 ESCAPE '\\'
                 ORDER BY created_ms LIMIT ?2"
            ))?;
            let rows = stmt
                .query_map(params![pattern, limit], account_row)?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            Ok(rows)
        })
    }

    fn insert_refresh(
        &self,
        player: PlayerId,
        family: [u8; 16],
        token_hash: [u8; 32],
        expires_ms: i64,
    ) -> Task<Result<(), StoreError>> {
        self.tx(move |c| {
            // A sign-in that was under way while the account was deleted.
            if is_erased(c, player)? {
                return Err(StoreError::NotFound);
            }
            c.prepare_cached(
                "INSERT INTO refresh_tokens(token_hash, account_id, family, expires_ms) VALUES (?1, ?2, ?3, ?4)",
            )?
            .execute(params![&token_hash[..], player.0 as i64, &family[..], expires_ms])?;
            Ok(())
        })
    }

    fn refresh_owner(&self, token_hash: [u8; 32], now_ms: i64) -> Task<Result<Option<PlayerId>, StoreError>> {
        self.tx(move |c| {
            Ok(c.prepare_cached(
                "SELECT account_id FROM refresh_tokens
                 WHERE token_hash = ?1 AND rotated = 0 AND revoked = 0 AND expires_ms > ?2",
            )?
            .query_row(params![&token_hash[..], now_ms], |r| {
                Ok(PlayerId(r.get::<_, i64>(0)? as u64))
            })
            .optional()?)
        })
    }

    fn delete_account(&self, player: PlayerId, actor: String, now_ms: i64) -> Task<Result<Erased, StoreError>> {
        let erasing = self.tx(move |c| Ok(space3d_server_erasure::erase(c, player, &actor, now_ms)?));
        let db = self.db.clone();
        space3d_tasks::spawn(async move {
            let erased = erasing
                .wait()
                .await
                .unwrap_or_else(|| Err(StoreError::Db("database worker gone".into())))?;
            if erased == Erased::Now {
                // Committed by now: what was deleted is in the log beside the file until it is folded in.
                let folding = db.with_connection(|c| Ok(space3d_server_erasure::fold_into_file(c)?));
                match folding.wait().await {
                    Some(Ok(true)) => {}
                    other => tracing::warn!(?other, "what was deleted stays in the database's log for now"),
                }
            }
            Ok(erased)
        })
    }

    fn deleted_accounts(&self) -> Task<Result<Vec<(PlayerId, i64)>, StoreError>> {
        self.tx(|c| Ok(space3d_server_erasure::erased(c)?))
    }

    fn rotate_refresh(
        &self,
        old_hash: [u8; 32],
        new_hash: [u8; 32],
        expires_ms: i64,
        now_ms: i64,
    ) -> Task<Result<Rotation, StoreError>> {
        self.tx(move |c| {
            let row: Option<(i64, Vec<u8>, i64, bool, bool)> = c
                .prepare_cached(
                    "SELECT account_id, family, expires_ms, rotated, revoked FROM refresh_tokens WHERE token_hash = ?1",
                )?
                .query_row([&old_hash[..]], |r| {
                    Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
                })
                .optional()?;
            let Some((account, family, expires, rotated, revoked)) = row else {
                return Ok(Rotation::Invalid);
            };
            let family = family_of(family);
            if revoked {
                return Ok(Rotation::Invalid);
            }
            if rotated {
                c.prepare_cached("UPDATE refresh_tokens SET revoked = 1 WHERE family = ?1")?
                    .execute([&family[..]])?;
                return Ok(Rotation::ReuseDetected { family });
            }
            if expires <= now_ms {
                return Ok(Rotation::Invalid);
            }
            c.prepare_cached("UPDATE refresh_tokens SET rotated = 1 WHERE token_hash = ?1")?
                .execute([&old_hash[..]])?;
            c.prepare_cached(
                "INSERT INTO refresh_tokens(token_hash, account_id, family, expires_ms) VALUES (?1, ?2, ?3, ?4)",
            )?
            .execute(params![&new_hash[..], account, &family[..], expires_ms])?;
            Ok(Rotation::Rotated {
                player: PlayerId(account as u64),
                family,
            })
        })
    }

    fn revoke_family(&self, family: [u8; 16]) -> Task<Result<(), StoreError>> {
        self.tx(move |c| {
            c.prepare_cached("UPDATE refresh_tokens SET revoked = 1 WHERE family = ?1")?
                .execute([&family[..]])?;
            Ok(())
        })
    }

    fn revoke_token(&self, token_hash: [u8; 32]) -> Task<Result<Option<[u8; 16]>, StoreError>> {
        self.tx(move |c| {
            let family: Option<Vec<u8>> = c
                .prepare_cached("SELECT family FROM refresh_tokens WHERE token_hash = ?1")?
                .query_row([&token_hash[..]], |r| r.get(0))
                .optional()?;
            let Some(family) = family.map(family_of) else {
                return Ok(None);
            };
            c.prepare_cached("UPDATE refresh_tokens SET revoked = 1 WHERE family = ?1")?
                .execute([&family[..]])?;
            Ok(Some(family))
        })
    }

    fn revoked_families(&self, now_ms: i64) -> Task<Result<Vec<[u8; 16]>, StoreError>> {
        self.tx(move |c| {
            let mut stmt =
                c.prepare_cached("SELECT DISTINCT family FROM refresh_tokens WHERE revoked = 1 AND expires_ms > ?1")?;
            let rows = stmt
                .query_map([now_ms], |r| r.get::<_, Vec<u8>>(0))?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            Ok(rows.into_iter().map(family_of).collect())
        })
    }

    fn active_sessions(&self, now_ms: i64) -> Task<Result<u64, StoreError>> {
        self.tx(move |c| {
            let n: i64 = c
                .prepare_cached(
                    "SELECT COUNT(DISTINCT family) FROM refresh_tokens \
                     WHERE revoked = 0 AND rotated = 0 AND expires_ms > ?1",
                )?
                .query_row([now_ms], |r| r.get(0))?;
            Ok(n.max(0) as u64)
        })
    }

    fn get_data(&self, player: PlayerId, keys: Vec<String>) -> Task<Result<Vec<PlayerDataEntry>, StoreError>> {
        self.tx(move |c| read_data(c, player, &keys))
    }

    fn apply_writes(
        &self,
        op_id: String,
        player: PlayerId,
        writes: Vec<DataWrite>,
        now_ms: i64,
    ) -> Task<Result<Vec<PlayerDataEntry>, StoreError>> {
        self.tx(move |c| {
            if is_erased(c, player)? {
                return Err(StoreError::NotFound);
            }
            let keys: Vec<String> = writes.iter().map(|w| w.key.clone()).collect();
            if op_applied(c, &op_id)? {
                return read_data(c, player, &keys);
            }
            let mut version_of =
                c.prepare_cached("SELECT version FROM player_data WHERE account_id = ?1 AND key = ?2")?;
            let mut current = Vec::with_capacity(writes.len());
            for w in &writes {
                let v: Option<i64> = version_of
                    .query_row(params![player.0 as i64, w.key], |r| r.get(0))
                    .optional()?;
                if let Some(expected) = w.expected_version
                    && expected != v.unwrap_or(0)
                {
                    return Err(StoreError::VersionMismatch);
                }
                current.push(v.unwrap_or(0));
            }
            drop(version_of);
            let mut upsert = c.prepare_cached(
                "INSERT INTO player_data(account_id, key, value, version, updated_ms) VALUES (?1, ?2, ?3, ?4, ?5)
                 ON CONFLICT(account_id, key) DO UPDATE SET value = excluded.value, version = excluded.version,
                 updated_ms = excluded.updated_ms",
            )?;
            for (w, v) in writes.iter().zip(current) {
                upsert.execute(params![player.0 as i64, w.key, w.value.to_string(), v + 1, now_ms])?;
            }
            drop(upsert);
            mark_applied(c, &op_id, now_ms)?;
            read_data(c, player, &keys)
        })
    }

    fn apply_match(&self, op_id: String, result: MatchResult, now_ms: i64) -> Task<Result<(), StoreError>> {
        self.tx(move |c| {
            if op_applied(c, &op_id)? {
                return Ok(());
            }
            // The players who deleted their account meanwhile: nothing of theirs is stored.
            let mut gone = HashSet::new();
            let players = result.players.iter().map(|p| p.player);
            for player in players.chain(result.scores.iter().map(|(_, player, _)| *player)) {
                if is_erased(c, player)? {
                    gone.insert(player);
                }
            }
            let mut stored = result.clone();
            stored.players.retain(|p| !gone.contains(&p.player));
            stored.scores.retain(|(_, player, _)| !gone.contains(player));
            c.prepare_cached(
                "INSERT OR REPLACE INTO matches(id, room_id, mode, started_ms, ended_ms, result)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            )?
            .execute(params![
                result.match_id.0 as i64,
                result.room_id.0 as i64,
                result.mode,
                result.started_ms,
                result.ended_ms,
                serde_json::to_string(&stored)?
            ])?;
            let players = stored.players.iter().map(|p| p.player);
            for player in players.chain(stored.scores.iter().map(|(_, player, _)| *player)) {
                note_named(c, player, result.match_id.0)?;
            }
            // Ratings: team Elo over the players that have accounts (bots/dev players are skipped).
            let mut rated = Vec::new();
            // The winning team, or without one every player of placement 1 who is on no team: a tie for first.
            let mut winners = Vec::from_iter(result.winner_team);
            for (i, p) in result.players.iter().enumerate() {
                if !gone.contains(&p.player) {
                    c.prepare_cached(
                        "INSERT OR REPLACE INTO match_players(match_id, account_id, team, score, placement, stats)
                         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                    )?
                    .execute(params![
                        result.match_id.0 as i64,
                        p.player.0 as i64,
                        p.team,
                        p.score,
                        p.placement,
                        p.stats.to_string()
                    ])?;
                }
                // Free-for-all: every player is their own team; placement 1 wins.
                let team = p.team.unwrap_or(1000 + i as u16);
                if result.winner_team.is_none() && p.team.is_none() && p.placement == Some(1) {
                    winners.push(team);
                }
                if let Some(a) = load_account(c, p.player)? {
                    rated.push((a.id, a.rating, team));
                }
            }
            for (player, rating) in crate::ps::results::elo_update_tied(&rated, &winners, crate::ps::results::ELO_K) {
                c.prepare_cached("UPDATE accounts SET rating = ?2 WHERE id = ?1")?
                    .execute(params![player.0 as i64, rating])?;
            }
            for (board, player, score) in &stored.scores {
                lb_submit(c, board, *player, *score, now_ms)?;
            }
            mark_applied(c, &op_id, now_ms)
        })
    }

    fn submit_score(
        &self,
        op_id: String,
        board: String,
        player: PlayerId,
        score: i64,
        now_ms: i64,
    ) -> Task<Result<(), StoreError>> {
        self.tx(move |c| {
            if is_erased(c, player)? {
                return Err(StoreError::NotFound);
            }
            if op_applied(c, &op_id)? {
                return Ok(());
            }
            lb_submit(c, &board, player, score, now_ms)?;
            mark_applied(c, &op_id, now_ms)
        })
    }

    fn leaderboard_top(&self, board: String, n: u32) -> Task<Result<Vec<LeaderboardRow>, StoreError>> {
        self.tx(move |c| {
            let rows: Vec<(i64, String, i64)> = c
                .prepare_cached(
                    "SELECT RANK() OVER (ORDER BY score DESC), player, score FROM space3d_leaderboard
                     WHERE board = ?1 ORDER BY score DESC, seq ASC LIMIT ?2",
                )?
                .query_map(params![board, n], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
                .collect::<rusqlite::Result<_>>()?;
            rows.into_iter()
                .filter_map(|(rank, player, score)| {
                    let id = player.parse::<PlayerId>().ok()?;
                    Some(display_name(c, &player).map(|name| LeaderboardRow {
                        rank: rank as u64,
                        player_id: id,
                        display_name: name,
                        score,
                    }))
                })
                .collect()
        })
    }

    fn leaderboard_rank(&self, board: String, player: PlayerId) -> Task<Result<Option<LeaderboardRow>, StoreError>> {
        self.tx(move |c| {
            let key = player.to_string();
            let row: Option<(i64, i64)> = c
                .prepare_cached(
                    "SELECT 1 + (SELECT COUNT(*) FROM space3d_leaderboard o WHERE o.board = e.board AND o.score > e.score),
                            score
                     FROM space3d_leaderboard e WHERE board = ?1 AND player = ?2",
                )?
                .query_row(params![board, key], |r| Ok((r.get(0)?, r.get(1)?)))
                .optional()?;
            row.map(|(rank, score)| {
                Ok(LeaderboardRow {
                    rank: rank as u64,
                    player_id: player,
                    display_name: display_name(c, &key)?,
                    score,
                })
            })
            .transpose()
        })
    }

    fn put_checkpoint(
        &self,
        room: RoomId,
        bytes: Vec<u8>,
        key: crate::gs::checkpoint::CheckpointKey,
    ) -> Task<Result<bool, StoreError>> {
        self.tx(move |c| {
            let n = c
                .prepare_cached(
                    "INSERT INTO room_checkpoints(room_id, epoch, saved_ms, data) VALUES (?1, ?2, ?3, ?4)
                     ON CONFLICT(room_id) DO UPDATE SET epoch = excluded.epoch, saved_ms = excluded.saved_ms,
                                                        data = excluded.data
                     WHERE excluded.epoch > room_checkpoints.epoch
                        OR (excluded.epoch = room_checkpoints.epoch AND excluded.saved_ms >= room_checkpoints.saved_ms)",
                )?
                .execute(params![room.0 as i64, i64::from(key.epoch), key.saved_ms, bytes])?;
            Ok(n > 0)
        })
    }

    fn get_checkpoint(&self, room: RoomId) -> Task<Result<Option<StoredCheckpoint>, StoreError>> {
        self.tx(move |c| {
            Ok(
                c.prepare_cached("SELECT saved_ms, data FROM room_checkpoints WHERE room_id = ?1")?
                    .query_row([room.0 as i64], |r| Ok((r.get(0)?, r.get(1)?)))
                    .optional()?,
            )
        })
    }

    fn delete_checkpoint(&self, room: RoomId, through_epoch: u32) -> Task<Result<(), StoreError>> {
        self.tx(move |c| {
            c.prepare_cached("DELETE FROM room_checkpoints WHERE room_id = ?1 AND epoch <= ?2")?
                .execute(params![room.0 as i64, i64::from(through_epoch)])?;
            Ok(())
        })
    }

    fn recent_checkpoints(&self, min_saved_ms: i64) -> Task<Result<Vec<RoomId>, StoreError>> {
        self.tx(move |c| {
            let rows = c
                .prepare_cached("SELECT room_id FROM room_checkpoints WHERE saved_ms >= ?1 ORDER BY room_id")?
                .query_map([min_saved_ms], |r| r.get::<_, i64>(0))?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            Ok(rows.into_iter().map(|r| RoomId(r as u64)).collect())
        })
    }

    fn prune_checkpoints(&self, before_ms: i64) -> Task<Result<u64, StoreError>> {
        self.tx(move |c| {
            let n = c
                .prepare_cached("DELETE FROM room_checkpoints WHERE saved_ms < ?1")?
                .execute([before_ms])?;
            Ok(n as u64)
        })
    }

    fn bans(&self) -> Task<Result<Vec<Ban>, StoreError>> {
        self.tx(|c| {
            let rows = c
                .prepare_cached("SELECT id, account_id, cidr, until_ms, reason FROM bans ORDER BY id")?
                .query_map([], ban_row)?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            Ok(rows.into_iter().filter_map(to_ban).collect())
        })
    }

    fn add_ban(&self, ban: Ban, now_ms: i64) -> Task<Result<Ban, StoreError>> {
        self.tx(move |c| {
            let (account, cidr) = match &ban.target {
                BanTarget::Player(p) => (Some(p.0 as i64), None),
                BanTarget::Ip(cidr) => (None, Some(cidr.to_string())),
            };
            let id = (ban.id != 0).then_some(ban.id as i64);
            c.prepare_cached(
                "INSERT OR REPLACE INTO bans(id, account_id, cidr, until_ms, reason, created_ms)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            )?
            .execute(params![id, account, cidr, ban.until_ms, ban.reason, now_ms])?;
            let id = id.unwrap_or_else(|| c.last_insert_rowid());
            if let BanTarget::Player(p) = &ban.target {
                c.prepare_cached("UPDATE accounts SET banned_until_ms = ?2, ban_reason = ?3 WHERE id = ?1")?
                    .execute(params![p.0 as i64, ban.until_ms.unwrap_or(i64::MAX), ban.reason])?;
            }
            Ok(Ban { id: id as u64, ..ban })
        })
    }

    fn forget_devices(&self, hold_ms: i64, now_ms: i64) -> Task<Result<(), StoreError>> {
        self.tx(move |c| {
            let since = now_ms.saturating_sub(hold_ms);
            Ok(space3d_server_erasure::forget_devices(c, since, now_ms)?)
        })
    }

    fn remove_ban(&self, id: u64) -> Task<Result<bool, StoreError>> {
        self.tx(move |c| {
            let account: Option<Option<i64>> = c
                .prepare_cached("SELECT account_id FROM bans WHERE id = ?1")?
                .query_row([id as i64], |r| r.get(0))
                .optional()?;
            let n = c
                .prepare_cached("DELETE FROM bans WHERE id = ?1")?
                .execute([id as i64])?;
            if let Some(Some(a)) = account {
                c.prepare_cached("UPDATE accounts SET banned_until_ms = NULL, ban_reason = NULL WHERE id = ?1")?
                    .execute([a])?;
            }
            Ok(n > 0)
        })
    }

    fn audit(
        &self,
        actor: String,
        action: String,
        detail: serde_json::Value,
        now_ms: i64,
    ) -> Task<Result<(), StoreError>> {
        self.tx(move |c| {
            c.prepare_cached("INSERT INTO audit_log(at_ms, actor, action, detail) VALUES (?1, ?2, ?3, ?4)")?
                .execute(params![now_ms, actor, action, detail.to_string()])?;
            Ok(())
        })
    }

    fn backup(&self, path: String) -> Task<Result<(), StoreError>> {
        let task = self.db.with_connection(move |c| {
            c.execute("VACUUM INTO ?1", [path])?;
            Ok(())
        });
        space3d_tasks::spawn(async move {
            match task.wait().await {
                Some(r) => r.map_err(StoreError::from),
                None => Err(StoreError::Db("database worker gone".into())),
            }
        })
    }
}
