//! Saved data that a room asks for and writes. The engine's answer names the keys and not the request, so one load
//! of a player is under way at a time, and the next one goes out when it is answered.

use space3d_replication::PlayerId;
use space3d_server::gs::room::{PlayerDataLoaded, RoomControl};
use std::collections::{BTreeMap, VecDeque};

/// The most bytes of a value.
const MOST_VALUE: usize = 16 * 1024;
/// The most loads of one player that wait; more fail.
const MOST_WAITING: usize = 64;
/// A load that is not answered for this long has failed: a request can be dropped before it leaves the room.
const WAIT_SECONDS: f64 = 15.0;

/// What a load found.
pub(crate) enum Found {
    Value(String),
    Nothing,
    Failed,
}

/// The answer of a load, for the C# room.
pub(crate) struct Answer {
    pub player: u64,
    pub request: u32,
    pub found: Found,
}

struct Load {
    request: u32,
    key: String,
    /// The tick in which it went out.
    sent: Option<u32>,
    /// Its player left: nothing is told, but its answer is still waited for, so that it is not taken for another's.
    gone: bool,
}

/// The loads and saves of one room.
pub(crate) struct Data {
    loads: BTreeMap<u64, VecDeque<Load>>,
    saves: Vec<(u64, String, String)>,
    /// Loads that were too many.
    refused: Vec<Answer>,
    /// Ticks after which a load has failed.
    wait: u32,
}

impl Data {
    pub(crate) fn new(tick_hz: f64) -> Self {
        Self {
            loads: BTreeMap::new(),
            saves: Vec::new(),
            refused: Vec::new(),
            wait: (WAIT_SECONDS * tick_hz).ceil() as u32,
        }
    }

    /// Ask for `key` of `player`, to be answered as `request`. False for what is no player or no key.
    pub(crate) fn load(&mut self, player: u64, key: &[u8], request: u32) -> bool {
        let Some(key) = key_of(key).filter(|_| player != 0) else {
            return false;
        };
        let waiting = self.loads.entry(player).or_default();
        if waiting.len() < MOST_WAITING {
            waiting.push_back(Load {
                request,
                key,
                sent: None,
                gone: false,
            });
        } else {
            tracing::warn!(player, %key, "too many loads of saved data wait");
            let found = Found::Failed;
            self.refused.push(Answer { player, request, found });
        }
        true
    }

    /// Write `value` under `key` of `player`. False for what is no player, no key or no value.
    pub(crate) fn save(&mut self, player: u64, key: &[u8], value: &[u8]) -> bool {
        let (Some(key), Ok(value)) = (key_of(key), std::str::from_utf8(value)) else {
            return false;
        };
        if player == 0 || value.len() > MOST_VALUE {
            return false;
        }
        self.saves.push((player, key, value.to_owned()));
        true
    }

    /// The player left: what was asked for them is not answered. What was saved for them is still written.
    pub(crate) fn forget(&mut self, player: u64) {
        if let Some(waiting) = self.loads.get_mut(&player) {
            waiting.retain(|load| load.sent.is_some());
            waiting.iter_mut().for_each(|load| load.gone = true);
        }
    }

    /// The loads that are answered by what was `loaded`, or have failed by the tick `now`.
    pub(crate) fn answers<'a>(
        &mut self,
        loaded: impl IntoIterator<Item = &'a PlayerDataLoaded>,
        now: u32,
    ) -> Vec<Answer> {
        let mut answers = std::mem::take(&mut self.refused);
        for event in loaded {
            let player = event.player.0;
            let asked = |load: &mut Load| load.sent.is_some() && event.keys == [load.key.as_str()];
            let Some(load) = self.loads.get_mut(&player).and_then(|w| w.pop_front_if(asked)) else {
                continue;
            };
            if !load.gone {
                let found = if event.failed {
                    Found::Failed
                } else {
                    let entry = event.entries.iter().find(|entry| entry.key == load.key);
                    entry.map_or(Found::Nothing, |entry| found(player, &load.key, &entry.value))
                };
                let request = load.request;
                answers.push(Answer { player, request, found });
            }
        }
        let wait = self.wait;
        for (&player, waiting) in &mut self.loads {
            let late = |load: &mut Load| load.sent.is_some_and(|sent| now.wrapping_sub(sent) >= wait);
            if let Some(load) = waiting.pop_front_if(late)
                && !load.gone
            {
                tracing::warn!(player, key = %load.key, "a load of saved data was not answered");
                let (request, found) = (load.request, Found::Failed);
                answers.push(Answer { player, request, found });
            }
        }
        self.loads.retain(|_, waiting| !waiting.is_empty());
        answers
    }

    /// Hand what is to be written, and the next load of each player, to the engine.
    pub(crate) fn send(&mut self, control: &mut RoomControl, now: u32) {
        for (player, key, value) in self.saves.drain(..) {
            control.write_player_data(PlayerId(player), &key, value.into());
        }
        for (&player, waiting) in &mut self.loads {
            if let Some(next) = waiting.front_mut().filter(|load| load.sent.is_none()) {
                control.load_player_data(PlayerId(player), &[&next.key]);
                next.sent = Some(now);
            }
        }
    }
}

/// A key: 1 to 64 of `A-Z a-z 0-9 _ . -`. A leaderboard's name is one too.
pub(crate) fn key_of(key: &[u8]) -> Option<String> {
    // Not "." or "..": a player could never read or write them, as an address does not keep them.
    let good = (1..=64).contains(&key.len())
        && !matches!(key, b"." | b"..")
        && key
            .iter()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'-'));
    good.then(|| String::from_utf8_lossy(key).into_owned())
}

/// A saved value as text: a string as it is, anything else (written by another program) as its JSON.
fn found(player: u64, key: &str, value: &serde_json::Value) -> Found {
    let text = match value {
        serde_json::Value::String(text) => text.clone(),
        other => other.to_string(),
    };
    if text.len() > MOST_VALUE {
        tracing::warn!(player, %key, bytes = text.len(), "a saved value is too long");
        return Found::Failed;
    }
    Found::Value(text)
}
