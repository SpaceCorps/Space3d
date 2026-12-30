//! Deleting a player's account from the player service's database, for good.
//!
//! [`erase`] runs in the caller's transaction, so an account is deleted whole or not at all. What goes: the account
//! (name, username, password hash, the hash of the device's secret, rating), its refresh tokens, saved data,
//! leaderboard rows, match rows, its entries in match results, and the ids by which repeats of its own writes are told
//! apart. What stays: bans and the audit log (moderation records, which name the random id alone), other players'
//! rows, and a record that the id is deleted ([`MIGRATION`], [`is_erased`]): what arrives later for it (a room's save,
//! a score, a match result, a sign-in under way) is refused, so nothing comes back.
//!
//! The record also keeps the hash of the device's secret for as long as the access tokens of the account would count
//! ([`deleted_device`]): the same device makes no new account in that time, so that another running copy of the game,
//! signing in while the deletion is under way, cannot make one with a secret that no device keeps afterwards. A banned
//! account keeps it as long as the ban lasts ([`banned_device`]). Then the hash goes too ([`forget_devices`]).
//!
//! So that what goes does not stay readable in the database file, the connection writes zeros over what is deleted
//! ([`overwrite_deleted`]), and the deletion is folded into the file from the log beside it ([`fold_into_file`]).
//!
//! Every table is read by an index, so a deletion costs what the account has stored, not what the service has: the
//! results that name a player are found by the names noted with each one ([`note_named`]).
//!
//! The tables are the player service's (`space3d-server`). A new table with a player's data belongs in [`erase`] too:
//! `space3d-server-erasure-tests` fails until it is there.

#![cfg(not(target_arch = "wasm32"))]
#![warn(missing_docs)]

use serde_json::Value;
use space3d_db::Migration;
use space3d_db::rusqlite::types::Type;
use space3d_db::rusqlite::{self, Connection, OptionalExtension, params};
use space3d_replication_protocol::PlayerId;
use std::time::Duration;

/// The table of deleted accounts, and what [`erase`] needs to find a player's rows: a migration of the player service,
/// whose versions are 100 to 199.
pub const MIGRATION: Migration = Migration::new(103, "deleted_accounts", SCHEMA);

const SCHEMA: &str = "
CREATE TABLE deleted_accounts(id INTEGER PRIMARY KEY, deleted_ms INTEGER NOT NULL, device_hash BLOB);
CREATE INDEX deleted_accounts_device ON deleted_accounts(device_hash) WHERE device_hash IS NOT NULL;

-- The players that each stored match result names, in `players` or `scores`; also of the results stored before.
CREATE TABLE match_names(player TEXT NOT NULL, match_id INTEGER NOT NULL, PRIMARY KEY(player, match_id)) WITHOUT ROWID;
-- A result that is damaged (no JSON, or an entry of another kind) names no one and is left as it is: the server does
-- not stop for it. The rows go in in the order of the key, several times faster than as they come.
INSERT OR IGNORE INTO match_names
    SELECT json_extract(CASE named.type WHEN 'object' THEN named.value END, '$.player'), matches.id
    FROM matches, json_each(CASE WHEN json_valid(matches.result) THEN matches.result ELSE '{}' END, '$.players') named
    ORDER BY 1, 2;
INSERT OR IGNORE INTO match_names
    SELECT json_extract(CASE scored.type WHEN 'array' THEN scored.value END, '$[1]'), matches.id
    FROM matches, json_each(CASE WHEN json_valid(matches.result) THEN matches.result ELSE '{}' END, '$.scores') scored
    ORDER BY 1, 2;

CREATE INDEX IF NOT EXISTS space3d_leaderboard_by_player ON space3d_leaderboard(player);
CREATE INDEX refresh_tokens_account ON refresh_tokens(account_id);
";

/// Have `c` write zeros over what it deletes or replaces, from now on: SQLite leaves it in the free space of its pages
/// otherwise, where anyone with the file can read it. Call it once for the player service's connection.
pub fn overwrite_deleted(c: &Connection) -> rusqlite::Result<()> {
    c.pragma_update(None, "secure_delete", "ON")
}

/// Copy what the write-ahead log holds into the database file and empty the log, so that the old pages of what was just
/// deleted stay nowhere. Call it after the transaction of [`erase`] is committed, not within one. Another connection
/// that reads just then keeps some of it in the log until the next time; the answer says whether it was all done.
pub fn fold_into_file(c: &Connection) -> rusqlite::Result<bool> {
    // Not waited for: a reader that stays would hold up every call of the service.
    let waited: i64 = c.query_row("PRAGMA busy_timeout", [], |r| r.get(0))?;
    c.busy_timeout(Duration::from_millis(100))?;
    let busy: rusqlite::Result<i64> = c.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |r| r.get(0));
    c.busy_timeout(Duration::from_millis(waited.max(0) as u64))?;
    Ok(busy? == 0)
}

/// What [`erase`] found.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Erased {
    /// The account and what was stored about it are deleted.
    Now,
    /// It was deleted before: there was nothing to do.
    Before,
    /// There is no account of this id.
    NoAccount,
}

/// Delete the account of `player` and what is stored about them. `actor` (who asked) goes to the audit log. Call it in
/// one transaction.
pub fn erase(c: &Connection, player: PlayerId, actor: &str, now_ms: i64) -> rusqlite::Result<Erased> {
    if is_erased(c, player)? {
        return Ok(Erased::Before);
    }
    let id = player.0 as i64;
    let account: Option<Option<Vec<u8>>> = c
        .prepare_cached("SELECT device_hash FROM accounts WHERE id = ?1")?
        .query_row([id], |r| r.get(0))
        .optional()?;
    let Some(device_hash) = account else {
        return Ok(Erased::NoAccount);
    };
    let hex = player.to_string();

    // The match results that name the player: their entry goes, the others' stay.
    let named: Vec<(i64, String)> = c
        .prepare_cached(
            "SELECT matches.id, matches.result FROM match_names JOIN matches ON matches.id = match_names.match_id
             WHERE match_names.player = ?1",
        )?
        .query_map([&hex], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<rusqlite::Result<_>>()?;
    for (match_id, result) in named {
        c.prepare_cached("UPDATE matches SET result = ?2 WHERE id = ?1")?
            .execute(params![match_id, without(&result, &hex)?])?;
    }
    for sql in [
        "DELETE FROM player_data WHERE account_id = ?1",
        "DELETE FROM refresh_tokens WHERE account_id = ?1",
        "DELETE FROM match_players WHERE account_id = ?1",
        "DELETE FROM accounts WHERE id = ?1",
    ] {
        c.prepare_cached(sql)?.execute([id])?;
    }
    for sql in [
        "DELETE FROM match_names WHERE player = ?1",
        "DELETE FROM space3d_leaderboard WHERE player = ?1",
    ] {
        c.prepare_cached(sql)?.execute([&hex])?;
    }
    // `client:{player}:{random}` are the ids of the player's own writes (`PUT /v1/me/data`). `;` follows `:`.
    c.prepare_cached("DELETE FROM applied_ops WHERE op_id >= ?1 AND op_id < ?2")?
        .execute([format!("client:{hex}:"), format!("client:{hex};")])?;

    c.prepare_cached("INSERT INTO deleted_accounts(id, deleted_ms, device_hash) VALUES (?1, ?2, ?3)")?
        .execute(params![id, now_ms, device_hash])?;
    c.prepare_cached("INSERT INTO audit_log(at_ms, actor, action, detail) VALUES (?1, ?2, 'account_delete', ?3)")?
        .execute(params![now_ms, actor, format!("{{\"player\":\"{hex}\"}}")])?;
    Ok(Erased::Now)
}

/// Note that the stored result of match `match_id` names `player`: [`erase`] finds it by this. Call it for every player
/// that a stored result names.
pub fn note_named(c: &Connection, player: PlayerId, match_id: u64) -> rusqlite::Result<()> {
    c.prepare_cached("INSERT OR IGNORE INTO match_names(player, match_id) VALUES (?1, ?2)")?
        .execute(params![player.to_string(), match_id as i64])?;
    Ok(())
}

/// Whether the account `player` was deleted.
pub fn is_erased(c: &Connection, player: PlayerId) -> rusqlite::Result<bool> {
    let found = c
        .prepare_cached("SELECT 1 FROM deleted_accounts WHERE id = ?1")?
        .query_row([player.0 as i64], |_| Ok(()))
        .optional()?;
    Ok(found.is_some())
}

/// The deleted accounts, and when each was deleted (unix ms).
pub fn erased(c: &Connection) -> rusqlite::Result<Vec<(PlayerId, i64)>> {
    c.prepare_cached("SELECT id, deleted_ms FROM deleted_accounts")?
        .query_map([], |r| Ok((PlayerId(r.get::<_, i64>(0)? as u64), r.get(1)?)))?
        .collect()
}

/// The reason of a ban that still holds the device whose secret hashes to `device_hash`: an account of it was deleted
/// while banned. That device makes no new account while the ban lasts.
pub fn banned_device(c: &Connection, device_hash: &[u8], now_ms: i64) -> rusqlite::Result<Option<String>> {
    c.prepare_cached(
        "SELECT bans.reason FROM deleted_accounts JOIN bans ON bans.account_id = deleted_accounts.id
         WHERE deleted_accounts.device_hash = ?1 AND (bans.until_ms IS NULL OR bans.until_ms > ?2)
         ORDER BY bans.id LIMIT 1",
    )?
    .query_row(params![device_hash, now_ms], |r| r.get(0))
    .optional()
}

/// Whether an account of the device whose secret hashes to `device_hash` was deleted at or after `since_ms`: that
/// device makes no new account yet.
pub fn deleted_device(c: &Connection, device_hash: &[u8], since_ms: i64) -> rusqlite::Result<bool> {
    let found = c
        .prepare_cached("SELECT 1 FROM deleted_accounts WHERE device_hash = ?1 AND deleted_ms >= ?2")?
        .query_row(params![device_hash, since_ms], |_| Ok(()))
        .optional()?;
    Ok(found.is_some())
}

/// Forget the hashes of the devices that were deleted before `since_ms` and that no ban holds any more: it ran out, or
/// was lifted. The service calls this now and then; until then [`deleted_device`] and [`banned_device`] already let
/// such a device in.
pub fn forget_devices(c: &Connection, since_ms: i64, now_ms: i64) -> rusqlite::Result<()> {
    c.prepare_cached(
        "UPDATE deleted_accounts SET device_hash = NULL
         WHERE device_hash IS NOT NULL AND deleted_ms < ?1 AND NOT EXISTS (
             SELECT 1 FROM bans WHERE bans.account_id = deleted_accounts.id
             AND (bans.until_ms IS NULL OR bans.until_ms > ?2))",
    )?
    .execute([since_ms, now_ms])?;
    Ok(())
}

/// Forget the hash of a device that has a new account: nothing holds it any more.
pub fn release_device(c: &Connection, device_hash: &[u8]) -> rusqlite::Result<()> {
    c.prepare_cached("UPDATE deleted_accounts SET device_hash = NULL WHERE device_hash = ?1")?
        .execute([device_hash])?;
    Ok(())
}

/// A stored match result without `player` in its `players` and `scores`.
fn without(result: &str, player: &str) -> rusqlite::Result<String> {
    let broken = |e: serde_json::Error| rusqlite::Error::FromSqlConversionFailure(0, Type::Text, Box::new(e));
    let mut result: Value = serde_json::from_str(result).map_err(broken)?;
    if let Some(players) = result.get_mut("players").and_then(Value::as_array_mut) {
        players.retain(|p| p["player"] != player);
    }
    if let Some(scores) = result.get_mut("scores").and_then(Value::as_array_mut) {
        scores.retain(|s| s[1] != player);
    }
    serde_json::to_string(&result).map_err(broken)
}
