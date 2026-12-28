//! What a framed editor tells the page around it, and when: only what changed, and what changes all
//! the time no more often than the protocol allows. [`Reports`] remembers what the page was told.
//!
//! The editor offers what there is ([`Reports::state`], [`Reports::entities`], ...) and sends what
//! it gets back. Listing the entities and reading their values takes a while, so it first asks
//! whether that is due ([`Reports::entities_due`], [`Reports::inspect_due`]).
//!
//! Times are in seconds, from any clock that only goes forward.
#![warn(missing_docs)]

use serde_json::Value;
use space3d_editor_protocol::{Entity, Event, Inspect, Selection, State};

/// The least time between two lists of the entities.
pub const ENTITIES_EVERY: f64 = 0.2;
/// The least time between two reports of the values or the position of what is selected.
pub const VALUES_EVERY: f64 = 0.05;
/// How often to look at the values when nothing says that they changed.
const VALUES_IDLE: f64 = 0.25;
/// The longest time between two reports of values, however many there are.
const VALUES_MOST: f64 = 5.0;
/// So many numbers and words take [`VALUES_EVERY`] longer.
const VALUES_WEIGHT: f64 = 2000.0;

/// Frames are not exactly as long as they say.
const NEARLY: f64 = 1e-4;

/// The last report of one kind.
#[derive(Clone, Debug)]
struct Told<T> {
    last: Option<T>,
    /// When it was sent.
    sent: f64,
    /// When the editor last looked whether it still is so, and the mark it had then.
    looked: f64,
    mark: u64,
}

impl<T> Default for Told<T> {
    fn default() -> Self {
        Self {
            last: None,
            sent: f64::NEG_INFINITY,
            looked: f64::NEG_INFINITY,
            mark: 0,
        }
    }
}

impl<T: PartialEq + Clone> Told<T> {
    /// Whether to look again: `every` after the last report when the mark is another one, else
    /// `idle` after the last look.
    fn due(&self, now: f64, mark: u64, every: f64, idle: f64) -> bool {
        let past = |since: f64, wait: f64| now - since >= wait - NEARLY;
        self.last.is_none() || past(self.sent, every) && (mark != self.mark || past(self.looked, idle))
    }

    /// `value` when it is news.
    fn news(&mut self, now: f64, mark: u64, value: T) -> Option<T> {
        self.looked = now;
        self.mark = mark;
        if self.last.as_ref() == Some(&value) {
            return None;
        }
        self.sent = now;
        self.last = Some(value.clone());
        Some(value)
    }
}

/// What the page was told, and when.
#[derive(Clone, Debug, Default)]
pub struct Reports {
    state: Option<State>,
    entities: Told<Vec<Entity>>,
    selection: Told<Selection>,
    inspect: Told<Inspect>,
    /// How long the last [`Inspect`] keeps the next one waiting.
    values_every: f64,
}

impl Reports {
    /// The page knows nothing (any more): tell it everything, without waiting.
    pub fn again(&mut self) {
        *self = Self::default();
    }

    /// The state, when it changed.
    pub fn state(&mut self, state: State) -> Option<Event> {
        if self.state.as_ref() == Some(&state) {
            return None;
        }
        self.state = Some(state.clone());
        Some(Event::State(state))
    }

    /// Whether it is time to list the entities for [`Self::entities`]. `mark` is a number that
    /// changes when they were edited; without one they are looked at every [`ENTITIES_EVERY`].
    pub fn entities_due(&self, now: f64, mark: u64) -> bool {
        self.entities.due(now, mark, ENTITIES_EVERY, ENTITIES_EVERY)
    }

    /// The entities, when anything about them changed.
    pub fn entities(&mut self, now: f64, mark: u64, entities: Vec<Entity>) -> Option<Event> {
        let entities = self.entities.news(now, mark, entities)?;
        Some(Event::Entities { entities })
    }

    /// The selection, at once when it is another one or has another name, and its position at most
    /// every [`VALUES_EVERY`].
    pub fn selection(&mut self, now: f64, selection: Selection) -> Option<Event> {
        let moved_only =
            (self.selection.last.as_ref()).is_some_and(|last| last.ids == selection.ids && last.name == selection.name);
        if moved_only && !self.selection.due(now, 0, VALUES_EVERY, 0.0) {
            return None;
        }
        self.selection.news(now, 0, selection).map(Event::Selection)
    }

    /// Whether it is time to read the values for [`Self::inspect`]: `primary` is the primary
    /// selected entity and `count` how many are selected (another selection does not wait), `mark` a
    /// number that changes when the values may have.
    pub fn inspect_due(&self, now: f64, mark: u64, primary: Option<&str>, count: usize) -> bool {
        let another =
            (self.inspect.last.as_ref()).is_none_or(|last| last.id.as_deref() != primary || last.count != count);
        let every = self.values_every.max(VALUES_EVERY);
        another || self.inspect.due(now, mark, every, every.max(VALUES_IDLE))
    }

    /// The values of what is selected, when any of them changed. The more there are, the longer the
    /// next ones wait.
    pub fn inspect(&mut self, now: f64, mark: u64, inspect: Inspect) -> Option<Event> {
        let each = inspect.values.iter().flat_map(|values| values.values().flatten());
        let all = inspect.components.iter().map(|c| &c.value).chain(each);
        let weight: usize = all.map(weight).sum();
        let slower = 1.0 + weight as f64 / VALUES_WEIGHT + inspect.count as f64 / 50.0;
        self.values_every = (VALUES_EVERY * slower.floor()).min(VALUES_MOST);
        self.inspect.news(now, mark, inspect).map(Event::Inspect)
    }
}

/// How many numbers and words are in a value.
fn weight(value: &Value) -> usize {
    match value {
        Value::Array(items) => 1 + items.iter().map(weight).sum::<usize>(),
        Value::Object(fields) => 1 + fields.values().map(weight).sum::<usize>(),
        _ => 1,
    }
}
