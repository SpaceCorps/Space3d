use serde_json::{Value, json};
use space3d_editor_protocol::{Command, Event, Kind, PROTOCOL, Request, Selection, Space, State, Tool};

fn parse(message: Value) -> Option<Result<Request, String>> {
    Request::parse(&message.to_string())
}

fn command(name: &str) -> Value {
    json!({"type": "studio:command", "command": name})
}

#[test]
fn hello_and_load_are_read() {
    assert_eq!(parse(json!({"type": "studio:hello"})), Some(Ok(Request::Hello)));
    assert_eq!(
        parse(json!({"type": "studio:load", "path": "assets/scene.ron", "text": "(entities: [])"})),
        Some(Ok(Request::Load {
            path: "assets/scene.ron".into(),
            text: "(entities: [])".into()
        }))
    );
}

#[test]
fn every_command_is_read() {
    let commands = [
        ("save", Command::Save),
        ("undo", Command::Undo),
        ("redo", Command::Redo),
        ("play", Command::Play),
        ("pause", Command::Pause),
        ("stop", Command::Stop),
        ("step", Command::Step),
        ("translate", Command::Translate),
        ("rotate", Command::Rotate),
        ("scale", Command::Scale),
        ("toggle-space", Command::ToggleSpace),
        ("focus", Command::Focus),
        ("delete", Command::Delete),
        ("duplicate", Command::Duplicate),
    ];
    for (name, expected) in commands {
        assert_eq!(parse(command(name)), Some(Ok(Request::Command(expected))), "{name}");
    }
    assert_eq!(
        parse(json!({"type": "studio:command", "command": "select", "id": "abc"})),
        Some(Ok(Request::Command(Command::Select { id: "abc".into() })))
    );
}

#[test]
fn add_takes_every_kind() {
    let kinds = [
        ("empty", Kind::Empty),
        ("cube", Kind::Cube),
        ("sphere", Kind::Sphere),
        ("plane", Kind::Plane),
        ("directional-light", Kind::DirectionalLight),
        ("point-light", Kind::PointLight),
        ("camera", Kind::Camera),
    ];
    for (name, kind) in kinds {
        assert_eq!(
            parse(json!({"type": "studio:command", "command": "add", "kind": name})),
            Some(Ok(Request::Command(Command::Add { kind }))),
            "{name}"
        );
    }
}

#[test]
fn what_is_not_for_the_editor_is_ignored() {
    for message in [
        "not json",
        "[1, 2]",
        r#"{"type": "webpackHotUpdate"}"#,
        r#"{"type": "studio:console", "text": "x"}"#,
        r#"{"command": "save"}"#,
    ] {
        assert_eq!(Request::parse(message), None, "{message}");
    }
}

#[test]
fn a_command_it_does_not_know_is_an_error() {
    for message in [
        command("explode"),
        json!({"type": "studio:command"}),
        json!({"type": "studio:command", "command": "add", "kind": "dragon"}),
        json!({"type": "studio:command", "command": "select"}),
        json!({"type": "studio:load", "path": "a"}),
    ] {
        let parsed = parse(message.clone());
        assert!(matches!(parsed, Some(Err(_))), "{message}: {parsed:?}");
    }
}

fn wire(event: Event) -> Value {
    serde_json::from_str(&event.to_json()).unwrap()
}

#[test]
fn events_are_written_as_the_contract_says() {
    assert_eq!(PROTOCOL, 1);
    assert_eq!(
        wire(Event::Ready { protocol: PROTOCOL }),
        json!({"type": "space3d:ready", "protocol": 1})
    );
    assert_eq!(
        wire(Event::Loaded {
            path: "assets/scene.ron".into(),
            entities: 3
        }),
        json!({"type": "space3d:loaded", "path": "assets/scene.ron", "entities": 3})
    );
    assert_eq!(
        wire(Event::Saved {
            path: "assets/scene.ron".into(),
            text: "(entities: [])\n".into()
        }),
        json!({"type": "space3d:saved", "path": "assets/scene.ron", "text": "(entities: [])\n"})
    );
    assert_eq!(
        wire(Event::State(State {
            playing: false,
            paused: false,
            dirty: true,
            can_undo: true,
            can_redo: false,
            tool: Tool::Rotate,
            space: Space::Local,
        })),
        json!({"type": "space3d:state", "playing": false, "paused": false, "dirty": true,
               "canUndo": true, "canRedo": false, "tool": "rotate", "space": "local"})
    );
    assert_eq!(
        wire(Event::Selection(Selection {
            ids: vec!["a".into()],
            name: "player".into(),
            position: vec![1.0, 0.5, -2.25],
        })),
        json!({"type": "space3d:selection", "ids": ["a"], "name": "player", "position": [1.0, 0.5, -2.25]})
    );
    assert_eq!(
        wire(Event::Selection(Selection::default())),
        json!({"type": "space3d:selection", "ids": [], "name": "", "position": []})
    );
    assert_eq!(
        wire(Event::Error { message: "no".into() }),
        json!({"type": "space3d:error", "message": "no"})
    );
}
