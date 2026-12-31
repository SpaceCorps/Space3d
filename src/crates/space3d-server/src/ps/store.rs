//! Player storage behind a trait (SQLite via `space3d-db` today; Postgres later for a
//! multi-instance player service). Internal to the server builder: shape may evolve.
//!
//! Every call returns a pollable [`Task`]; SQLite work runs on the `space3d-db` worker thread.
//! Writes from game servers are idempotent: each op runs in **one transaction** that checks
//! `applied_ops(op_id)`, applies, and records the op id. Any error rolls the transaction back.

use crate::gs::fleet::DataWrite;
use crate::gs::room::MatchResult;
use crate::security::bans::Ban;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use space3d_db::rusqlite::{self, Connection};
use space3d_db::{Db, DbError};
use space3d_replication::api::{AccountKind, LeaderboardRow, PlayerDataEntry};
use space3d_replication::{PlayerId, RoomId};
pub use space3d_server_erasure::Erased;
use space3d_tasks::Task;
use std::sync::Arc;

/// Storage failure.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum StoreError {
    /// Unique constraint (username taken, ...).
    #[error("conflict: {0}")]
    Conflict(String),
    /// Optimistic version mismatch.
    #[error("version mismatch")]
    VersionMismatch,
    /// Not found, or of a deleted account.
    #[error("not found")]
    NotFound,
    /// A ban stands in the way; its reason.
    #[error("banned: {0}")]
    Banned(String),
    /// The account of this device was deleted a short while ago.
    #[error("account deleted")]
    AccountDeleted,
    /// Database failure.
    #[error("db: {0}")]
    Db(String),
}

impl From<rusqlite::Error> for StoreError {
    fn from(e: rusqlite::Error) -> Self {
        let db: DbError = e.into();
        db.into()
    }
}

impl From<DbError> for StoreError {
    fn from(e: DbError) -> Self {
        if e.is_constraint_violation() {
            StoreError::Conflict(e.to_string())
        } else {
            StoreError::Db(e.to_string())
        }
    }
}

impl From<serde_json::Error> for StoreError {
    fn from(e: serde_json::Error) -> Self {
        StoreError::Db(e.to_string())
    }
}

/// An account row.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Account {
    /// Id.
    pub id: PlayerId,
    /// Kind.
    pub kind: AccountKind,
    /// Display name.
    pub display_name: String,
    /// Username (password accounts).
    pub username: Option<String>,
    /// Elo rating.
    pub rating: f64,
    /// Created (unix ms).
    pub created_ms: i64,
    /// Banned until (unix ms).
    pub banned_until_ms: Option<i64>,
    /// The last sign-in with a secret or a password (unix ms); refreshes do not count.
    pub last_login_ms: Option<i64>,
}

/// A stored checkpoint: `(saved unix ms, bytes)`.
pub type StoredCheckpoint = (i64, Vec<u8>);

/// Result of a refresh-token rotation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Rotation {
    /// Rotated; the new token hash was stored in the same family.
    Rotated {
        /// Account.
        player: PlayerId,
        /// Family / session id.
        family: [u8; 16],
    },
    /// The presented token was already rotated: the whole family is revoked (theft signal).
    ReuseDetected {
        /// The revoked family.
        family: [u8; 16],
    },
    /// Unknown / expired / revoked.
    Invalid,
}

/// Storage operations used by the player service. What comes for a deleted account (data, scores, match results,
/// sessions) is refused or left out.
pub trait PlayerStore: Send + Sync + 'static {
    /// Find the guest bound to `device_hash` (SHA-256 of `device_id:device_secret`) or create it. None is created for
    /// a device whose account was deleted less than `hold_ms` ago ([`StoreError::AccountDeleted`]), or while banned, as
    /// long as the ban lasts ([`StoreError::Banned`]).
    fn guest(
        &self,
        device_hash: [u8; 32],
        display_name: Option<String>,
        now_ms: i64,
        hold_ms: i64,
    ) -> Task<Result<Account, StoreError>>;
    /// Create a password account (or upgrade the `upgrade` guest).
    fn create_password(
        &self,
        username: String,
        phc: String,
        display_name: String,
        upgrade: Option<PlayerId>,
        now_ms: i64,
    ) -> Task<Result<Account, StoreError>>;
    /// Account + PHC hash by username.
    fn by_username(&self, username: String) -> Task<Result<Option<(Account, String)>, StoreError>>;
    /// Account by id.
    fn account(&self, id: PlayerId) -> Task<Result<Option<Account>, StoreError>>;
    /// Rename.
    fn set_display_name(&self, id: PlayerId, name: String) -> Task<Result<Account, StoreError>>;
    /// Accounts whose display name or username starts with `prefix`, ignoring the case of ASCII letters (admin search).
    fn search_accounts(&self, prefix: String, limit: u32) -> Task<Result<Vec<Account>, StoreError>>;
    /// Store a new refresh token hash in `family`.
    fn insert_refresh(
        &self,
        player: PlayerId,
        family: [u8; 16],
        token_hash: [u8; 32],
        expires_ms: i64,
    ) -> Task<Result<(), StoreError>>;
    /// Rotate `old_hash` → `new_hash`.
    fn rotate_refresh(
        &self,
        old_hash: [u8; 32],
        new_hash: [u8; 32],
        expires_ms: i64,
        now_ms: i64,
    ) -> Task<Result<Rotation, StoreError>>;
    /// Whose refresh token this is while it can be rotated (not used, revoked or expired). Changes nothing.
    fn refresh_owner(&self, token_hash: [u8; 32], now_ms: i64) -> Task<Result<Option<PlayerId>, StoreError>>;
    /// Delete `player`'s account and what is stored about them in one transaction ([`space3d_server_erasure`]).
    /// `actor` (who asked) goes to the audit log.
    fn delete_account(&self, player: PlayerId, actor: String, now_ms: i64) -> Task<Result<Erased, StoreError>>;
    /// The deleted accounts, and when each was deleted (unix ms): their access tokens are refused.
    fn deleted_accounts(&self) -> Task<Result<Vec<(PlayerId, i64)>, StoreError>>;
    /// Revoke a family (logout / theft).
    fn revoke_family(&self, family: [u8; 16]) -> Task<Result<(), StoreError>>;
    /// Revoke the family of a refresh token (logout); returns the family if the token existed.
    fn revoke_token(&self, token_hash: [u8; 32]) -> Task<Result<Option<[u8; 16]>, StoreError>>;
    /// Revoked families with unexpired tokens (warms the access-token revocation cache).
    fn revoked_families(&self, now_ms: i64) -> Task<Result<Vec<[u8; 16]>, StoreError>>;
    /// Active sessions: refresh families with an unexpired, unrotated, unrevoked token
    /// (`space3d_sessions_active`).
    fn active_sessions(&self, now_ms: i64) -> Task<Result<u64, StoreError>> {
        let _ = now_ms;
        space3d_tasks::spawn(async { Ok(0) })
    }
    /// Player data by keys (missing keys are absent).
    fn get_data(&self, player: PlayerId, keys: Vec<String>) -> Task<Result<Vec<PlayerDataEntry>, StoreError>>;
    /// Idempotent data writes (op id). `expected_version`: `None` = last writer wins,
    /// `Some(0)` = must not exist, `Some(v)` = must be at version `v`.
    fn apply_writes(
        &self,
        op_id: String,
        player: PlayerId,
        writes: Vec<DataWrite>,
        now_ms: i64,
    ) -> Task<Result<Vec<PlayerDataEntry>, StoreError>>;
    /// Idempotent match result: history, ratings (Elo), leaderboard scores.
    fn apply_match(&self, op_id: String, result: MatchResult, now_ms: i64) -> Task<Result<(), StoreError>>;
    /// Idempotent leaderboard submission (keeps the best score).
    fn submit_score(
        &self,
        op_id: String,
        board: String,
        player: PlayerId,
        score: i64,
        now_ms: i64,
    ) -> Task<Result<(), StoreError>>;
    /// Top `n` of a board, with display names.
    fn leaderboard_top(&self, board: String, n: u32) -> Task<Result<Vec<LeaderboardRow>, StoreError>>;
    /// A player's row on a board.
    fn leaderboard_rank(&self, board: String, player: PlayerId) -> Task<Result<Option<LeaderboardRow>, StoreError>>;
    /// Save a room checkpoint (split mode) unless the stored one has a greater `key` (newer
    /// room epoch, or same epoch and later capture). `Ok(false)` = refused as stale.
    fn put_checkpoint(
        &self,
        room: RoomId,
        bytes: Vec<u8>,
        key: crate::gs::checkpoint::CheckpointKey,
    ) -> Task<Result<bool, StoreError>>;
    /// Load a room checkpoint.
    fn get_checkpoint(&self, room: RoomId) -> Task<Result<Option<StoredCheckpoint>, StoreError>>;
    /// Delete a room checkpoint of epoch `through_epoch` or older (room closed normally, or
    /// voided with `u32::MAX`); a newer one belongs to a copy restored elsewhere and stays.
    fn delete_checkpoint(&self, room: RoomId, through_epoch: u32) -> Task<Result<(), StoreError>>;
    /// Rooms with checkpoints saved at or after `min_saved_ms`.
    fn recent_checkpoints(&self, min_saved_ms: i64) -> Task<Result<Vec<RoomId>, StoreError>>;
    /// Delete every checkpoint saved before `before_ms` (garbage collection of checkpoints too
    /// old to restore); returns how many.
    fn prune_checkpoints(&self, before_ms: i64) -> Task<Result<u64, StoreError>>;
    /// All bans.
    fn bans(&self) -> Task<Result<Vec<Ban>, StoreError>>;
    /// Add a ban (`id == 0` assigns one; returns it with its id).
    fn add_ban(&self, ban: Ban, now_ms: i64) -> Task<Result<Ban, StoreError>>;
    /// Remove a ban.
    fn remove_ban(&self, id: u64) -> Task<Result<bool, StoreError>>;
    /// Forget the devices of accounts that were deleted more than `hold_ms` ago and that no ban holds.
    fn forget_devices(&self, hold_ms: i64, now_ms: i64) -> Task<Result<(), StoreError>>;
    /// Append to the audit log.
    fn audit(
        &self,
        actor: String,
        action: String,
        detail: serde_json::Value,
        now_ms: i64,
    ) -> Task<Result<(), StoreError>>;
    /// `VACUUM INTO path` (online backup).
    fn backup(&self, path: String) -> Task<Result<(), StoreError>>;
}

/// SQLite implementation.
#[derive(Clone)]
pub struct SqliteStore {
    /// Database (worker thread).
    pub db: Db,
}

impl SqliteStore {
    /// Store over `db` (migrations must have been applied: [`super::schema::migrations`]).
    pub fn new(db: Db) -> Self {
        Self { db }
    }

    /// Run `f` in one immediate transaction; any `Err` rolls back and is returned typed.
    fn tx<U: Send + 'static>(
        &self,
        f: impl FnOnce(&Connection) -> Result<U, StoreError> + Send + 'static,
    ) -> Task<Result<U, StoreError>> {
        let slot: Arc<Mutex<Option<StoreError>>> = Arc::default();
        let inner = slot.clone();
        let task = self.db.transaction(move |tx| {
            f(tx.connection()).map_err(|e| {
                *inner.lock() = Some(e);
                DbError::other("rolled back")
            })
        });
        space3d_tasks::spawn(async move {
            match task.wait().await {
                Some(Ok(v)) => Ok(v),
                Some(Err(e)) => Err(slot.lock().take().unwrap_or_else(|| e.into())),
                None => Err(StoreError::Db("database worker gone".into())),
            }
        })
    }
}

mod sqlite;

#[cfg(test)]
mod tests;
