//! What this device keeps: the secret of each player's account, one per game, server and profile, and which profile
//! each running copy of a game holds.

use crate::{Address, Trouble, clean_name};
use space3d_db::{Db, KvStore};
use space3d_replication::services::DeviceCredentials;
use space3d_tasks::{Task, spawn};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

/// The most copies of a game that get accounts of their own.
const MOST_COPIES: u32 = 64;

/// This device's storage, and the profiles that this program holds until it ends.
pub struct Device {
    folder: Option<PathBuf>,
    db: Db,
    /// The secrets of a browser that keeps nothing, for this run.
    run: Arc<Mutex<HashMap<String, DeviceCredentials>>>,
    held: Vec<Held>,
}

/// A profile that this program took. Another copy of the program takes the next one.
struct Held {
    game: String,
    server: String,
    profile: String,
    /// Locked while this lives. `None` where there is no file to lock.
    _lock: Option<std::fs::File>,
}

impl Device {
    /// `folder` is where a desktop keeps the data, made when need be. It is empty on the web, where the page's
    /// storage keeps it. A desktop without a folder keeps nothing past the run.
    pub fn open(folder: &str) -> Self {
        let folder = (!folder.is_empty()).then(|| PathBuf::from(folder));
        let db = if cfg!(target_arch = "wasm32") {
            Db::open("online.db")
        } else if let Some(folder) = &folder {
            Db::open(folder.join("online.db"))
        } else {
            tracing::warn!("there is no folder to keep the account in: it lasts this run");
            Db::open_in_memory()
        };
        Self {
            folder,
            db,
            run: Arc::default(),
            held: Vec::new(),
        }
    }

    /// Whether this is the device opened with `folder`.
    pub fn is_in(&self, folder: &str) -> bool {
        self.folder.as_deref() == (!folder.is_empty()).then(|| std::path::Path::new(folder))
    }

    /// The profile to use for `game` at `server`: that of the name `given`, or else the first of `#1`, `#2`, ... that
    /// no running copy of the program holds. The web takes `#1`: its copies cannot tell each other apart. A given
    /// name's profile is never one of those, so no name, `#1` neither, takes over another's account.
    pub fn profile(&mut self, game: &str, server: &Address, given: &str) -> Result<String, Trouble> {
        let given = clean_name(given);
        if !given.is_empty() {
            return Ok(format!("name:{given}"));
        }
        if cfg!(target_arch = "wasm32") {
            return Ok("#1".into());
        }
        let server = server.origin();
        if let Some(held) = self.held.iter().find(|held| held.game == game && held.server == server) {
            return Ok(held.profile.clone());
        }
        for number in 1..=MOST_COPIES {
            let profile = format!("#{number}");
            let lock = match self.lock(game, server, &profile) {
                Lock::Taken(lock) => lock,
                Lock::Busy => continue,
            };
            self.held.push(Held {
                game: game.to_owned(),
                server: server.to_owned(),
                profile: profile.clone(),
                _lock: lock,
            });
            return Ok(profile);
        }
        Err(Trouble::Final(format!("{MOST_COPIES} copies of the game run already")))
    }

    fn lock(&self, game: &str, server: &str, profile: &str) -> Lock {
        let Some(folder) = &self.folder else {
            return Lock::Taken(None);
        };
        // Never the raw text in a file name.
        let name = format!("profile-{:016x}.lock", fnv(&[game, server, profile]));
        let file = std::fs::create_dir_all(folder).and_then(|()| {
            std::fs::OpenOptions::new()
                .create(true)
                .truncate(false)
                .write(true)
                .open(folder.join(name))
        });
        match file {
            Ok(file) => match file.try_lock() {
                Ok(()) => Lock::Taken(Some(file)),
                Err(std::fs::TryLockError::WouldBlock) => Lock::Busy,
                Err(std::fs::TryLockError::Error(err)) => {
                    tracing::warn!(%err, "a profile cannot be locked: copies of the game may share an account");
                    Lock::Taken(None)
                }
            },
            // The database is in the same folder, and says what is wrong with it.
            Err(err) => {
                tracing::warn!(%err, "a profile cannot be locked: copies of the game may share an account");
                Lock::Taken(None)
            }
        }
    }

    /// Where the secret of a profile's account is, to remove it once the account is deleted.
    pub(crate) fn kept(&self, game: &str, server: &Address, profile: &str) -> Kept {
        let namespace = namespace(game, server, profile);
        Kept {
            store: self.db.kv(namespace.clone()),
            run: self.run.clone(),
            namespace,
        }
    }

    /// The secret of a profile's account: the kept one, or a new one that is kept from now on. A secret that cannot
    /// be read is never replaced: it would lose the account.
    pub fn secret(&self, game: &str, server: &Address, profile: &str) -> Task<Result<DeviceCredentials, Trouble>> {
        let namespace = namespace(game, server, profile);
        let store = self.db.kv(namespace.clone());
        let run = self.run.clone();
        spawn(async move {
            if let Some(secret) = run.lock().expect("no thread panicked").get(&namespace) {
                return Ok(secret.clone());
            }
            let failed = |why: &str| Trouble::Final(format!("cannot keep an account on this device: {why}"));
            match DeviceCredentials::load_or_create(&store).wait().await {
                Some(Ok(secret)) => Ok(secret),
                // A browser that keeps nothing (a private window, a frame without storage).
                Some(Err(err)) if cfg!(target_arch = "wasm32") => {
                    tracing::warn!(%err, "the browser keeps nothing: the account lasts this run");
                    let mut run = run.lock().expect("no thread panicked");
                    Ok(run.entry(namespace).or_insert_with(DeviceCredentials::generate).clone())
                }
                Some(Err(err)) => Err(failed(&err.to_string())),
                None => Err(failed("the storage stopped")),
            }
        })
    }
}

/// The name of the storage of one profile's account.
fn namespace(game: &str, server: &Address, profile: &str) -> String {
    format!("space3d.online/{game}/{}/{profile}", server.origin())
}

/// Where a device keeps the secret of one profile's account.
pub(crate) struct Kept {
    /// Where it stays, between runs.
    pub store: KvStore,
    run: Arc<Mutex<HashMap<String, DeviceCredentials>>>,
    namespace: String,
}

impl Kept {
    /// Forget the secret of this run (a browser that keeps nothing).
    pub fn forget_run(&self) {
        self.run.lock().expect("no thread panicked").remove(&self.namespace);
    }
}

enum Lock {
    /// Ours, with the file that holds it where there is one.
    Taken(Option<std::fs::File>),
    /// Another running copy has it.
    Busy,
}

/// FNV-1a 64 of the parts, the same in every build.
fn fnv(parts: &[&str]) -> u64 {
    parts
        .iter()
        .flat_map(|part| part.bytes().chain([0]))
        .fold(0xcbf2_9ce4_8422_2325, |hash, byte| {
            (hash ^ u64::from(byte)).wrapping_mul(0x0000_0100_0000_01b3)
        })
}
