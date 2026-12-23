use serde_json::{Value, json};
use space3d_editor_protocol::{
    Axis, Command, Component, Entity, EntityKind, Event, Inspect, Kind, PROTOCOL, PathStep, Request, Selection, Space,
    State, Tool, ValueOf,
};

fn parse(message: Value) -> Option<Result<Request, String>> {
    Request::parse(&message.to_string())
}

fn command(name: &str) -> Value {
    json!({"type": "studio:command", "command": name})
}

/// A command with its arguments.
fn with(name: &str, arguments: Value) -> Value {
    let mut message = command(name);
    for (key, value) in arguments.as_object().unwrap() {
        message[key] = value.clone();
    }
    message
}

fn read(message: Value) -> Command {
    match parse(message.clone()) {
        Some(Ok(Request::Command(command))) => command,
        other => panic!("{message}: {other:?}"),
    }
}

#[test]
fn hello_look_and_load_are_read() {
    assert_eq!(parse(json!({"type": "studio:hello"})), Some(Ok(Request::Hello)));
    for panels in [true, false] {
        assert_eq!(
            parse(json!({"type": "studio:look", "panels": panels})),
            Some(Ok(Request::Look { panels }))
        );
    }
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
        ("toggle-snap", Command::ToggleSnap),
        ("toggle-grid", Command::ToggleGrid),
        ("focus", Command::Focus),
        ("frame-all", Command::FrameAll),
        ("delete", Command::Delete),
        ("duplicate", Command::Duplicate),
    ];
    for (name, expected) in commands {
        assert_eq!(parse(command(name)), Some(Ok(Request::Command(expected))), "{name}");
    }
}

#[test]
fn commands_are_read_with_their_arguments() {
    let ids = || vec!["a".to_owned(), "b".to_owned()];
    let cases = [
        (
            with("snap-step", json!({"step": 0.25})),
            Command::SnapStep { step: 0.25 },
        ),
        (with("snap-step", json!({"step": 15})), Command::SnapStep { step: 15.0 }),
        (
            with("select", json!({"ids": ["a", "b"]})),
            Command::Select { ids: ids() },
        ),
        (with("select", json!({"ids": []})), Command::Select { ids: vec![] }),
        (
            with("rename", json!({"id": "a", "name": "box"})),
            Command::Rename {
                id: "a".into(),
                name: "box".into(),
            },
        ),
        (
            with("parent", json!({"ids": ["a", "b"], "parent": "c"})),
            Command::Parent {
                ids: ids(),
                parent: Some("c".into()),
            },
        ),
        (
            with("parent", json!({"ids": ["a", "b"], "parent": null})),
            Command::Parent {
                ids: ids(),
                parent: None,
            },
        ),
        (
            with("hide", json!({"ids": ["a", "b"], "hidden": true})),
            Command::Hide {
                ids: ids(),
                hidden: true,
            },
        ),
        (
            with("add-component", json!({"ids": ["a", "b"], "component": "Tags"})),
            Command::AddComponent {
                ids: ids(),
                component: "Tags".into(),
            },
        ),
        (
            with("remove-component", json!({"ids": ["a", "b"], "component": "Tags"})),
            Command::RemoveComponent {
                ids: ids(),
                component: "Tags".into(),
            },
        ),
    ];
    for (message, expected) in cases {
        assert_eq!(read(message.clone()), expected, "{message}");
    }
    let axes = [
        ("front", Axis::Front),
        ("back", Axis::Back),
        ("left", Axis::Left),
        ("right", Axis::Right),
        ("top", Axis::Top),
        ("bottom", Axis::Bottom),
    ];
    for (name, axis) in axes {
        assert_eq!(
            read(with("view", json!({"axis": name}))),
            Command::View { axis },
            "{name}"
        );
    }
}

#[test]
fn set_is_read_with_its_path_and_value() {
    let set = |more: Value| {
        let mut message = with(
            "set",
            json!({"ids": ["a"], "component": "Transform", "path": ["translation", 0], "value": 1.5}),
        );
        for (key, value) in more.as_object().unwrap() {
            message[key] = value.clone();
        }
        read(message)
    };
    let expected = |last: bool| Command::Set {
        ids: vec!["a".into()],
        component: "Transform".into(),
        path: vec![PathStep::Name("translation".into()), PathStep::Place(0)],
        value: json!(1.5),
        last,
    };
    assert_eq!(set(json!({"final": true})), expected(true));
    assert_eq!(set(json!({"final": false})), expected(false));
    assert_eq!(set(json!({})), expected(true), "one that says nothing is the last");
    let whole = set(json!({"path": [], "value": {"Cube": {"size": null}}}));
    assert!(matches!(whole, Command::Set { path, value, .. } if path.is_empty() && value["Cube"]["size"].is_null()));
    assert_eq!(PathStep::Place(7).to_string(), "7");
    assert_eq!(PathStep::Name("a b".into()).to_string(), "a b");
}

#[test]
fn set_each_is_read_with_a_value_for_each() {
    let message = |more: Value| {
        let mut message = with(
            "set-each",
            json!({"component": "Material", "path": ["base_color"],
                   "values": [{"id": "a", "value": [1, 0, 0, 1]}, {"id": "b", "value": null}]}),
        );
        for (key, value) in more.as_object().unwrap() {
            message[key] = value.clone();
        }
        message
    };
    let expected = |last: bool| Command::SetEach {
        component: "Material".into(),
        path: vec![PathStep::Name("base_color".into())],
        values: vec![
            ValueOf {
                id: "a".into(),
                value: json!([1, 0, 0, 1]),
            },
            ValueOf {
                id: "b".into(),
                value: json!(null),
            },
        ],
        last,
    };
    assert_eq!(read(message(json!({}))), expected(true));
    assert_eq!(read(message(json!({"final": false}))), expected(false));
    for wrong in [
        json!({"values": [{"id": "a"}]}),
        json!({"values": [{"value": 1}]}),
        json!({"values": {"a": 1}}),
        json!({"path": null}),
    ] {
        let parsed = parse(message(wrong.clone()));
        assert!(matches!(parsed, Some(Err(_))), "{wrong}: {parsed:?}");
    }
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
        ("model", Kind::Model),
    ];
    for (name, kind) in kinds {
        let expected = Command::Add {
            kind,
            path: None,
            parent: None,
            at: None,
        };
        assert_eq!(read(with("add", json!({"kind": name}))), expected, "{name}");
    }
    let model = json!({"kind": "model", "path": "assets/tree.glb", "parent": "a", "at": [0.25, 1]});
    let expected = Command::Add {
        kind: Kind::Model,
        path: Some("assets/tree.glb".into()),
        parent: Some("a".into()),
        at: Some([0.25, 1.0]),
    };
    assert_eq!(read(with("add", model)), expected);
}

#[test]
fn fields_it_does_not_know_are_ignored() {
    assert_eq!(read(with("save", json!({"why": "because"}))), Command::Save);
    let look = json!({"type": "studio:look", "panels": false, "theme": "dark"});
    assert_eq!(parse(look), Some(Ok(Request::Look { panels: false })));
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
        json!({"type": "studio:load", "path": "a"}),
        json!({"type": "studio:load", "path": "a", "text": null}),
        json!({"type": "studio:look"}),
        json!({"type": "studio:look", "panels": "no"}),
        json!({"type": "studio:command", "command": ["save"]}),
        with("add", json!({"kind": "dragon"})),
        with("add", json!({"kind": "cube", "at": [0.5]})),
        with("add", json!({"kind": "cube", "at": [0.5, null]})),
        with("add", json!({"kind": "cube", "at": {"x": 1}})),
        with("add", json!({"kind": "cube", "parent": 7})),
        with("select", json!({})),
        with("select", json!({"ids": "a"})),
        with("select", json!({"ids": [1, 2]})),
        with("select", json!({"ids": null})),
        with("snap-step", json!({"step": "1"})),
        with("snap-step", json!({"step": null})),
        with("view", json!({"axis": "up"})),
        with("rename", json!({"id": "a", "name": 5})),
        with("parent", json!({"ids": ["a"]})),
        with("hide", json!({"ids": ["a"], "hidden": 1})),
        with("set", json!({"ids": ["a"], "component": "Name", "value": "x"})),
        with("set", json!({"ids": ["a"], "component": "Name", "path": []})),
        with(
            "set",
            json!({"ids": ["a"], "component": "Tags", "path": [-1], "value": "x"}),
        ),
        with(
            "set",
            json!({"ids": ["a"], "component": "Tags", "path": [0.5], "value": "x"}),
        ),
        with(
            "set",
            json!({"ids": ["a"], "component": "Tags", "path": [null], "value": "x"}),
        ),
        with(
            "set",
            json!({"ids": ["a"], "component": "Tags", "path": "0", "value": "x"}),
        ),
        with("set", json!({"ids": ["a"], "component": 1, "path": [], "value": "x"})),
        with(
            "set",
            json!({"ids": ["a"], "component": "Tags", "path": [], "value": [], "final": "no"}),
        ),
        with("add-component", json!({"ids": ["a"]})),
    ] {
        let parsed = parse(message.clone());
        assert!(matches!(parsed, Some(Err(_))), "{message}: {parsed:?}");
    }
}

#[test]
fn an_error_says_what_was_wrong_and_no_more() {
    let why = |message: Value| parse(message).unwrap().unwrap_err();
    assert_eq!(why(command("fly")), "bad studio:command message: unknown variant `fly`");
    let path = json!({"ids": [], "component": "C", "path": [{}], "value": 1});
    let bad_path = "bad studio:command message: a path has names and whole numbers only";
    assert_eq!(why(with("set", path)), bad_path);
}

fn wire(event: Event) -> Value {
    serde_json::from_str(&event.to_json()).unwrap()
}

#[test]
fn events_are_written_as_the_contract_says() {
    assert_eq!(PROTOCOL, 1);
    assert_eq!(
        wire(Event::Ready {
            protocol: PROTOCOL,
            touch: true
        }),
        json!({"type": "space3d:ready", "protocol": 1, "touch": true})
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
            text: "(entities: [])\n".into(),
            asked: true,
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
            undo: "Move crate 3".into(),
            redo: String::new(),
            tool: Tool::Rotate,
            space: Space::Local,
            snap: true,
            snap_step: 0.1,
            grid: false,
        })),
        json!({"type": "space3d:state", "playing": false, "paused": false, "dirty": true,
               "canUndo": true, "canRedo": false, "undo": "Move crate 3", "redo": "", "tool": "rotate",
               "space": "local", "snap": true, "snapStep": 0.1, "grid": false})
    );
    let entity = |id: &str, parent: Option<&str>, kind| Entity {
        id: id.into(),
        name: id.to_uppercase(),
        parent: parent.map(str::to_owned),
        kind,
        hidden: parent.is_some(),
    };
    assert_eq!(
        wire(Event::Entities {
            entities: vec![
                entity("a", None, EntityKind::Empty),
                entity("b", Some("a"), EntityKind::Model)
            ]
        }),
        json!({"type": "space3d:entities", "entities": [
            {"id": "a", "name": "A", "parent": null, "kind": "empty", "hidden": false},
            {"id": "b", "name": "B", "parent": "a", "kind": "model", "hidden": true},
        ]})
    );
    let kinds = [EntityKind::Camera, EntityKind::Light, EntityKind::Mesh];
    assert_eq!(serde_json::to_value(kinds).unwrap(), json!(["camera", "light", "mesh"]));
    assert_eq!(
        wire(Event::Inspect(Inspect {
            id: Some("a".into()),
            count: 2,
            components: vec![Component {
                name: "Name".into(),
                value: json!("sun"),
                fixed: true
            }],
            addable: vec!["Tags".into()],
            mixed: vec!["/Transform/translation/0".into()],
            values: Some([("/Transform/translation/0".into(), vec![json!(1), json!(2.5)])].into()),
        })),
        json!({"type": "space3d:inspect", "id": "a", "count": 2,
               "components": [{"name": "Name", "value": "sun", "fixed": true}],
               "addable": ["Tags"], "mixed": ["/Transform/translation/0"],
               "values": {"/Transform/translation/0": [1, 2.5]}})
    );
    assert_eq!(
        wire(Event::Inspect(Inspect::default())),
        json!({"type": "space3d:inspect", "id": null, "count": 0, "components": [], "addable": [], "mixed": []})
    );
    assert_eq!(
        wire(Event::Shortcut { key: "k".into() }),
        json!({"type": "space3d:shortcut", "key": "k"})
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
        wire(Event::Saved {
            path: "a.ron".into(),
            text: "()".into(),
            asked: false,
        }),
        json!({"type": "space3d:saved", "path": "a.ron", "text": "()", "asked": false})
    );
    let error = |fatal: bool| Event::Error {
        message: "no".into(),
        fatal,
    };
    assert_eq!(wire(error(false)), json!({"type": "space3d:error", "message": "no"}));
    assert_eq!(
        wire(error(true)),
        json!({"type": "space3d:error", "message": "no", "fatal": true})
    );
}

#[test]
fn a_command_is_a_name() {
    for command in ["3", "null", "[]", "{}", "true"] {
        let answer = Request::parse(&format!(r#"{{"type":"studio:command","command":{command}}}"#));
        assert_eq!(
            answer,
            Some(Err("bad studio:command message: command is not a name".into())),
            "{command}"
        );
    }
}
