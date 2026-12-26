//! The player's saved data and name, with a room or without one: one load, save or new name after another, each
//! signing in first when need be. A call that fails is answered with why; nothing is tried again.

use crate::requests::MOST_WHY;
use crate::signer::Signer;
use crate::way::Build;
use crate::{Account, Address, Trouble};
use space3d_dotnet_wire as wire;
use space3d_tasks::{Task, TaskState, spawn};
use std::collections::VecDeque;

/// The most bytes of a value: what a client saves, and what a room does.
pub(crate) const MOST_VALUE: usize = 16 * 1024;
/// The most calls that wait their turn.
const MOST_WAITING: usize = 64;

/// Who a call is for: the account that a sign-in with these takes.
pub(crate) struct Who {
    pub url: String,
    pub name: String,
    pub profile: String,
    pub folder: String,
}

/// Which account a session is of.
#[derive(Clone, PartialEq, Eq)]
pub(crate) struct Key {
    origin: String,
    profile: String,
    folder: String,
}

impl Key {
    pub fn new(server: &Address, profile: &str, folder: &str) -> Self {
        Self {
            origin: server.origin().to_owned(),
            profile: profile.to_owned(),
            folder: folder.to_owned(),
        }
    }
}

pub(crate) enum What {
    Load(String),
    Save(String, String),
    /// The name of the account becomes that of [`Who`].
    Rename,
}

/// What C# is told of a load or a save.
pub(crate) struct Answer {
    pub id: u32,
    /// `DATA_FAILED` and the others.
    pub outcome: u32,
    /// The value, or why it did not work.
    pub text: String,
}

impl Answer {
    fn new(id: u32, outcome: Result<Option<String>, String>) -> Self {
        let (outcome, text) = match outcome {
            Ok(Some(value)) => (wire::DATA_VALUE, value),
            Ok(None) => (wire::DATA_DONE, String::new()),
            Err(mut why) => {
                why.truncate(why.floor_char_boundary(MOST_WHY));
                (wire::DATA_FAILED, why)
            }
        };
        Self { id, outcome, text }
    }
}

/// The session to call with.
enum Signed {
    Have(Account),
    SigningIn(Task<Result<Account, Trouble>>),
}

/// What a call gives back: the account to keep, and the answer.
struct Done {
    account: Option<Account>,
    outcome: Result<Option<String>, String>,
}

struct Busy {
    id: u32,
    key: Key,
    rename: bool,
    /// The call signs in first: this device's secret is read, and made when there is none.
    signs_in: bool,
    task: Task<Done>,
}

/// The calls that wait, the one under way and their answers.
#[derive(Default)]
pub(crate) struct Saves {
    waiting: VecDeque<(u32, Who, What)>,
    busy: Option<Busy>,
    answers: VecDeque<Answer>,
    /// The session of the last sign-in, of the way into a room or of a call: the next calls of that account take it.
    account: Option<(Key, Account)>,
}

impl Saves {
    /// Do `what` once its turn comes. A rename takes no answer, and its `id` is 0. Only the last name of an account
    /// counts: it takes the place of the one that still waits, and takes no room from loads and saves.
    pub fn ask(&mut self, id: u32, who: Who, what: What) {
        if matches!(what, What::Rename) {
            let same =
                |other: &Who| (&other.url, &other.profile, &other.folder) == (&who.url, &who.profile, &who.folder);
            let waits = self.waiting.iter().position(|(id, other, _)| *id == 0 && same(other));
            if let Some(at) = waits {
                self.waiting[at].1 = who;
                return;
            }
        } else if self.waiting.iter().filter(|(id, ..)| *id != 0).count() >= MOST_WAITING {
            let why = "too many loads and saves wait their turn";
            self.answers.push_back(Answer::new(id, Err(why.into())));
            return;
        }
        self.waiting.push_back((id, who, what));
    }

    /// Whether a call signs in to the account of `key` just now. The way into a room waits for that: on a new
    /// device, two sign-ins at once would each make a secret, and only one of the two would be kept.
    pub fn signs_in(&self, key: &Key) -> bool {
        self.busy.as_ref().is_some_and(|busy| busy.signs_in && busy.key == *key)
    }

    /// A sign-in of the way into a room.
    pub fn remember(&mut self, key: Key, account: Account) {
        self.account = Some((key, account));
    }

    /// The name of the account that signed in last, "" before the first sign-in.
    pub fn name(&self) -> &str {
        self.account.as_ref().map_or("", |(_, account)| account.name())
    }

    pub fn answer(&mut self) -> Option<Answer> {
        self.answers.pop_front()
    }

    /// Whether anything waits for a step.
    pub fn is_busy(&self) -> bool {
        self.busy.is_some() || !self.waiting.is_empty()
    }

    /// One step: the answer of the call under way, and the start of the next. `signing_in` is the account that the
    /// way into a room signs in just now: its calls wait for that session. Gives the account that got a new name.
    pub fn advance(
        &mut self,
        signer: &mut Signer,
        build: Option<&Build>,
        signing_in: Option<&Key>,
    ) -> Option<(Key, Account)> {
        let renamed = self.finish();
        while self.busy.is_none() && self.start(signer, build, signing_in) {}
        renamed
    }

    fn finish(&mut self) -> Option<(Key, Account)> {
        let busy = self.busy.as_mut()?;
        let done = if busy.task.state() == TaskState::Cancelled {
            Done {
                account: None,
                outcome: Err("the call stopped".into()),
            }
        } else {
            busy.task.poll()?
        };
        let Busy { id, key, rename, .. } = self.busy.take()?;
        let account = done.account.map(|account| (key, account));
        if let Some(account) = &account {
            self.account = Some(account.clone());
        }
        match done.outcome {
            Err(why) if rename => tracing::warn!(%why, "the new name was not kept"),
            Ok(_) if rename => return account,
            outcome => self.answers.push_back(Answer::new(id, outcome)),
        }
        None
    }

    /// Take the next call. Gives false when there is none to take now.
    fn start(&mut self, signer: &mut Signer, build: Option<&Build>, signing_in: Option<&Key>) -> bool {
        let Some((_, who, what)) = self.waiting.front() else {
            return false;
        };
        let server = match server(who, what) {
            Ok(server) => server,
            Err(why) => return self.refuse(why),
        };
        let key = Key::new(&server, &who.profile, &who.folder);
        if signing_in == Some(&key) {
            return false;
        }
        let account = self.account.as_ref().filter(|(of, _)| *of == key);
        let signed = match account {
            Some((_, account)) => Signed::Have(account.clone()),
            // The next sign-in takes the name by itself.
            None if matches!(what, What::Rename) => {
                self.waiting.pop_front();
                return true;
            }
            None => {
                let Some(build) = build else {
                    return false;
                };
                match signer.sign_in(build, &server, &who.folder, &who.profile, &who.name) {
                    Ok(task) => Signed::SigningIn(task),
                    Err(trouble) => return self.refuse(trouble.why().into()),
                }
            }
        };
        let Some((id, who, what)) = self.waiting.pop_front() else {
            return false;
        };
        self.busy = Some(Busy {
            id,
            key,
            rename: matches!(what, What::Rename),
            signs_in: matches!(signed, Signed::SigningIn(_)),
            task: spawn(run(signed, who.name, what)),
        });
        true
    }

    /// The next call cannot be made. Gives true: the one after it can be taken.
    fn refuse(&mut self, why: String) -> bool {
        match self.waiting.pop_front() {
            Some((0, ..)) | None => {}
            Some((id, ..)) => self.answers.push_back(Answer::new(id, Err(why))),
        }
        true
    }
}

/// The server of a call, or why it cannot be made.
fn server(who: &Who, what: &What) -> Result<Address, String> {
    if let What::Save(_, value) = what
        && value.len() > MOST_VALUE
    {
        return Err("a value is at most 16 KiB of text".into());
    }
    if who.url.starts_with("ws://") || who.url.starts_with("wss://") {
        return Err("saved data needs a server with accounts: connect with https://host".into());
    }
    Address::parse(&who.url)
}

async fn run(signed: Signed, name: String, what: What) -> Done {
    let account = match signed {
        Signed::Have(account) => Ok(account),
        Signed::SigningIn(task) => match task.wait().await {
            Some(signed) => signed.map_err(|trouble| trouble.why().to_owned()),
            None => Err("the sign-in stopped".into()),
        },
    };
    let mut account = match account {
        Ok(account) => account,
        Err(why) => {
            return Done {
                account: None,
                outcome: Err(why),
            };
        }
    };
    let outcome = match what {
        What::Load(key) => account.load(&key).await,
        What::Save(key, value) => account.save(&key, value).await.map(|()| None),
        What::Rename => account.rename(&name).await.map(|()| None),
    };
    Done {
        account: Some(account),
        outcome,
    }
}
