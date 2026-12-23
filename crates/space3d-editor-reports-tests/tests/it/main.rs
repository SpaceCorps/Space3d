use serde_json::json;
use space3d_editor_protocol::{Component, Entity, EntityKind, Event, Inspect, Selection, Space, State, Tool};
use space3d_editor_reports::{ENTITIES_EVERY, Reports, VALUES_EVERY};

const FRAME: f64 = 1.0 / 60.0;

fn state(undo: &str) -> State {
    State {
        playing: false,
        paused: false,
        dirty: false,
        can_undo: !undo.is_empty(),
        can_redo: false,
        undo: undo.into(),
        redo: String::new(),
        tool: Tool::Translate,
        space: Space::World,
        snap: false,
        snap_step: 0.5,
        grid: true,
    }
}

fn entities(name: &str) -> Vec<Entity> {
    vec![Entity {
        id: "a".into(),
        name: name.into(),
        parent: None,
        kind: EntityKind::Mesh,
        hidden: false,
    }]
}

fn selection(id: &str, x: f32) -> Selection {
    Selection {
        ids: vec![id.into()],
        name: id.to_uppercase(),
        position: vec![x, 0.0, 0.0],
    }
}

fn inspect(id: &str, count: usize, numbers: usize, x: f64) -> Inspect {
    let mut value = vec![json!(0.0); numbers];
    value.push(json!(x));
    Inspect {
        id: Some(id.into()),
        count,
        components: vec![Component {
            name: "Transform".into(),
            value: json!(value),
            fixed: true,
        }],
        ..Default::default()
    }
}

/// How often something that is another one in every frame is sent within ten seconds.
fn sent_in_ten_seconds(mut offer: impl FnMut(f64, u64) -> Option<Event>) -> usize {
    (0..600).filter(|&i| offer(i as f64 * FRAME, i).is_some()).count()
}

#[test]
fn the_state_is_told_when_it_changed() {
    let mut reports = Reports::default();
    assert_eq!(reports.state(state("")), Some(Event::State(state(""))));
    assert_eq!(reports.state(state("")), None);
    assert!(reports.state(state("Move crate 3")).is_some(), "at once");
    assert!(reports.state(state("Move crate 4")).is_some());
    reports.again();
    assert!(reports.state(state("Move crate 4")).is_some(), "the page asked again");
}

#[test]
fn entities_are_told_at_most_five_times_a_second() {
    let mut reports = Reports::default();
    let sent = sent_in_ten_seconds(|now, i| {
        let due = reports.entities_due(now, i);
        due.then(|| reports.entities(now, i, entities(&i.to_string())))
            .flatten()
    });
    assert_eq!(sent, 50);
}

#[test]
fn a_change_after_a_while_is_told_at_once_and_none_is_lost() {
    let mut reports = Reports::default();
    assert!(reports.entities_due(0.0, 1));
    assert!(reports.entities(0.0, 1, entities("a")).is_some());
    // Edited right away: it waits for its turn.
    assert!(!reports.entities_due(FRAME, 2));
    assert!(reports.entities_due(ENTITIES_EVERY, 2));
    assert!(reports.entities(ENTITIES_EVERY, 2, entities("b")).is_some());
    // Nothing new: nothing is said, and it is looked at now and then only.
    let later = 1.0;
    assert!(reports.entities_due(later, 2));
    assert_eq!(reports.entities(later, 2, entities("b")), None);
    assert!(!reports.entities_due(later + FRAME, 2));
    // An edit then does not wait.
    assert!(reports.entities_due(later + FRAME, 3));
    assert!(reports.entities(later + FRAME, 3, entities("c")).is_some());
}

#[test]
fn another_selection_is_told_at_once_and_what_moves_twenty_times_a_second() {
    let mut reports = Reports::default();
    assert!(reports.selection(0.0, selection("a", 0.0)).is_some());
    assert!(reports.selection(0.0, selection("b", 0.0)).is_some());
    assert_eq!(reports.selection(0.0, selection("b", 1.0)), None, "it only moved");
    let told = reports.selection(VALUES_EVERY, selection("b", 1.0));
    assert_eq!(told, Some(Event::Selection(selection("b", 1.0))));
    assert_eq!(reports.selection(1.0, selection("b", 1.0)), None);
    let mut renamed = selection("b", 1.0);
    renamed.name = "ball".into();
    assert!(reports.selection(1.0, renamed).is_some());
    let mut moving = Reports::default();
    let sent = sent_in_ten_seconds(|now, i| moving.selection(now, selection("a", i as f32)));
    assert_eq!(sent, 200);
}

#[test]
fn values_are_told_twenty_times_a_second_and_large_ones_less_often() {
    let sent = |count: usize, numbers: usize| {
        let mut reports = Reports::default();
        sent_in_ten_seconds(|now, i| {
            let due = reports.inspect_due(now, i, Some("a"), count);
            let values = || inspect("a", count, numbers, i as f64);
            due.then(|| reports.inspect(now, i, values())).flatten()
        })
    };
    assert_eq!(sent(1, 12), 200);
    assert!((60..=70).contains(&sent(100, 12)), "{}", sent(100, 12));
    assert!((30..=34).contains(&sent(1, 10_000)), "{}", sent(1, 10_000));
    assert_eq!(sent(1, 1_000_000), 2, "a whole mesh");
}

#[test]
fn another_selection_does_not_wait_for_its_values() {
    let mut reports = Reports::default();
    assert!(reports.inspect_due(0.0, 0, None, 0));
    assert!(
        reports.inspect(0.0, 0, Inspect::default()).is_some(),
        "nothing is selected"
    );
    assert!(!reports.inspect_due(0.0, 1, None, 0));
    assert!(reports.inspect_due(0.0, 0, Some("a"), 1));
    assert!(reports.inspect(0.0, 0, inspect("a", 1, 1_000_000, 0.0)).is_some());
    assert!(reports.inspect_due(0.0, 0, Some("a"), 2), "one more");
    assert!(reports.inspect_due(0.0, 0, Some("b"), 1));
    assert!(!reports.inspect_due(1.0, 7, Some("a"), 1));
}

#[test]
fn values_that_nobody_said_changed_are_looked_at_now_and_then() {
    let mut reports = Reports::default();
    assert!(reports.inspect(0.0, 5, inspect("a", 1, 3, 0.0)).is_some());
    assert!(!reports.inspect_due(0.1, 5, Some("a"), 1));
    assert!(reports.inspect_due(0.1, 6, Some("a"), 1));
    assert!(reports.inspect_due(0.3, 5, Some("a"), 1));
    assert_eq!(reports.inspect(0.3, 5, inspect("a", 1, 3, 0.0)), None);
    assert!(!reports.inspect_due(0.4, 5, Some("a"), 1));
}
