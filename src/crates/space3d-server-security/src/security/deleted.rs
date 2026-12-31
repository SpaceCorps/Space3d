//! Accounts deleted a short while ago, refused until no join ticket made before the deletion counts any more: the
//! player service tells the game servers, and their gatekeeper and rooms ask.

use parking_lot::RwLock;
use serde::{Deserialize, Serialize};
use space3d_replication_protocol::PlayerId;
use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

/// A deleted account, and until when it is refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeletedAccount {
    /// The account.
    pub player: PlayerId,
    /// Refused until then (unix ms).
    pub until_ms: i64,
}

/// The deleted accounts that are still refused (clone = shared).
#[derive(Clone, Debug, Default)]
pub struct DeletedList {
    refused_until: Arc<RwLock<HashMap<PlayerId, i64>>>,
    generation: Arc<AtomicU64>,
}

impl DeletedList {
    /// Refuse each of `accounts` until its time, or longer if it already was. Those whose time is past at `now_ms` are
    /// left out, and the ones held whose time is past are forgotten.
    pub fn add(&self, accounts: impl IntoIterator<Item = DeletedAccount>, now_ms: i64) {
        let mut refused = self.refused_until.write();
        refused.retain(|_, until| *until > now_ms);
        let mut added = false;
        for account in accounts.into_iter().filter(|a| a.until_ms > now_ms) {
            let until = refused.entry(account.player).or_insert(account.until_ms);
            *until = account.until_ms.max(*until);
            added = true;
        }
        if added {
            self.generation.fetch_add(1, Ordering::AcqRel);
        }
    }

    /// Whether `player` is refused at `now_ms`.
    pub fn refuses(&self, player: PlayerId, now_ms: i64) -> bool {
        self.refused_until
            .read()
            .get(&player)
            .is_some_and(|until| *until > now_ms)
    }

    /// Changes whenever accounts are added.
    pub fn generation(&self) -> u64 {
        self.generation.load(Ordering::Acquire)
    }

    /// The accounts that are refused at `now_ms`.
    pub fn snapshot(&self, now_ms: i64) -> Vec<DeletedAccount> {
        self.refused_until
            .read()
            .iter()
            .filter(|(_, until)| **until > now_ms)
            .map(|(&player, &until_ms)| DeletedAccount { player, until_ms })
            .collect()
    }
}
