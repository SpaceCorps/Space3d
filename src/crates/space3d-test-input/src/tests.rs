use super::*;

#[test]
fn builder_orders_events_and_duration() {
    let s = InputScript::new()
        .key_up(5, KeyCode::KeyA)
        .key_down(0, KeyCode::KeyA)
        .at(5, InputEvent::Text("x".into()));
    assert_eq!(s.duration(), 6);
    assert_eq!(s.events()[0].tick, 0);
    let at5: Vec<_> = s.events_at(5).cloned().collect();
    assert_eq!(
        at5,
        vec![InputEvent::KeyUp(KeyCode::KeyA), InputEvent::Text("x".into())]
    );
    assert_eq!(s.events_at(3).count(), 0);
    let later = s.then(&InputScript::new().tap_key(0, KeyCode::Space));
    assert_eq!(later.duration(), 8);
    assert_eq!(InputScript::new().duration(), 0);
}

#[test]
fn gestures_shape() {
    let s = InputScript::new().swipe(2, 7, Vec2::ZERO, Vec2::new(100.0, 0.0), 4);
    assert_eq!(s.len(), 6);
    assert_eq!(s.duration(), 2 + 4 + 2);
    assert_eq!(
        s.events()[4].event,
        InputEvent::Touch {
            id: 7,
            phase: TouchPhase::Moved,
            position: Vec2::new(100.0, 0.0)
        }
    );
    let p = InputScript::new().pinch(0, 1, Vec2::new(50.0, 50.0), 10.0, 30.0, 2);
    assert_eq!(p.len(), 2 + 4 + 2);
    let d = InputScript::new().drag(0, MouseButton::Left, Vec2::ZERO, Vec2::ONE, 3);
    assert_eq!(d.duration(), 5);
    assert_eq!(d.events().last().unwrap().event, InputEvent::MouseUp(MouseButton::Left));
}

#[test]
fn ron_roundtrip_all_variants() {
    let s = InputScript::new()
        .key_down(0, KeyCode::ArrowLeft)
        .key_tap_same_frame(1, KeyCode::Enter)
        .type_text(1, "hi")
        .click(2, MouseButton::Other(9), Vec2::new(1.5, 2.5))
        .at(3, InputEvent::MouseMotion(Vec2::X))
        .at(3, InputEvent::MouseLeft)
        .wheel(4, Vec2::new(0.0, -1.0))
        .touch_tap(5, 3, Vec2::splat(4.0))
        .at(6, InputEvent::GamepadConnected(2))
        .gamepad_press(6, 2, GamepadButton::DPadUp, 2)
        .gamepad_axis(7, 2, GamepadAxis::RightTrigger, 0.5)
        .at(9, InputEvent::GamepadDisconnected(2))
        .at(9, InputEvent::WindowSize(Vec2::new(640.0, 480.0)))
        .at(10, InputEvent::ReleaseAll);
    let text = s.to_ron().unwrap();
    assert!(text.contains("ArrowLeft"), "{text}");
    assert_eq!(InputScript::from_ron(&text).unwrap(), s);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("nested/script.ron");
    s.save(&path).unwrap();
    assert_eq!(InputScript::load(&path).unwrap(), s);
    assert!(matches!(InputScript::from_ron("nope"), Err(ScriptError::Ron(_))));
}

#[test]
fn any_deserializer_sorts_events() {
    let text = r#"(events: [
            (tick: 5, event: KeyUp(KeyA)),
            (tick: 0, event: KeyDown(KeyA)),
            (tick: 5, event: Text("x")),
            (tick: 2, event: Wheel((0.0, 1.0))),
        ])"#;
    // Plain `ron::from_str` (not just `from_ron`) and JSON, also nested in another struct.
    let s: InputScript = ron::from_str(text).unwrap();
    let ticks: Vec<u64> = s.events().iter().map(|e| e.tick).collect();
    assert_eq!(ticks, [0, 2, 5, 5]);
    assert_eq!(s.duration(), 6);
    assert_eq!(
        s.events_at(5).cloned().collect::<Vec<_>>(),
        [InputEvent::KeyUp(KeyCode::KeyA), InputEvent::Text("x".into())],
        "same-tick order is kept"
    );
    #[derive(Deserialize)]
    struct Level {
        intro: InputScript,
    }
    let json = format!(
        r#"{{"intro": {}}}"#,
        serde_json::to_string(&s.clone().reversed_for_test()).unwrap()
    );
    let level: Level = serde_json::from_str(&json).unwrap();
    assert_eq!(level.intro.events().first().unwrap().tick, 0);
    assert_eq!(level.intro.duration(), 6);
    let mut pushed = level.intro;
    pushed.push(3, InputEvent::ReleaseAll);
    assert_eq!(pushed.events()[2].tick, 3);
}

impl InputScript {
    /// Events in reverse order (bypasses the sorted invariant to build unsorted input).
    fn reversed_for_test(mut self) -> Self {
        self.events.reverse();
        self
    }
}

#[test]
fn recorder_diffs_input_state() {
    let mut input = Input::default();
    let mut rec = InputRecorder::default();
    rec.start(10);
    input.inject_key_down(KeyCode::KeyW);
    input.inject_key_tap(KeyCode::Space);
    input.inject_mouse_move(Vec2::new(5.0, 5.0));
    input.inject_touch(1, TouchPhase::Started, Vec2::ONE);
    input.inject_gamepad_axis(0, GamepadAxis::LeftStickX, 0.25);
    rec.observe(10, &input);
    input.end_frame();
    input.inject_key_up(KeyCode::KeyW);
    input.inject_mouse_move(Vec2::new(7.0, 5.0));
    input.inject_mouse_motion(Vec2::new(1.0, 0.0));
    input.inject_touch(1, TouchPhase::Moved, Vec2::new(3.0, 1.0));
    rec.observe(11, &input);
    input.end_frame();
    input.inject_touch(1, TouchPhase::Ended, Vec2::new(3.0, 1.0));
    input.inject_gamepad_disconnected(0);
    rec.observe(12, &input);
    let s = rec.stop();
    assert!(!rec.is_recording());
    let at = |t| s.events_at(t).cloned().collect::<Vec<_>>();
    assert_eq!(
        at(0),
        vec![
            InputEvent::KeyDown(KeyCode::KeyW),
            InputEvent::KeyTap(KeyCode::Space),
            InputEvent::MouseMove(Vec2::new(5.0, 5.0)),
            InputEvent::Touch {
                id: 1,
                phase: TouchPhase::Started,
                position: Vec2::ONE
            },
            InputEvent::GamepadConnected(0),
            InputEvent::GamepadAxis {
                pad: 0,
                axis: GamepadAxis::LeftStickX,
                value: 0.25
            },
        ]
    );
    assert_eq!(
        at(1),
        vec![
            InputEvent::KeyUp(KeyCode::KeyW),
            InputEvent::MouseMove(Vec2::new(7.0, 5.0)),
            InputEvent::MouseMotion(Vec2::new(1.0, 0.0)),
            InputEvent::Touch {
                id: 1,
                phase: TouchPhase::Moved,
                position: Vec2::new(3.0, 1.0)
            },
        ]
    );
    assert_eq!(
        at(2),
        vec![
            InputEvent::Touch {
                id: 1,
                phase: TouchPhase::Ended,
                position: Vec2::new(3.0, 1.0)
            },
            InputEvent::GamepadDisconnected(0),
        ]
    );
}

/// A release the device did not report (focus loss, OS state) is recorded as a cancel with
/// its cause, replays as one (RON included), and device releases stay plain `MouseUp`s.
#[test]
fn recorder_keeps_the_cause_of_a_cancelled_release() {
    let (l, r, m) = (MouseButton::Left, MouseButton::Right, MouseButton::Middle);
    let mut input = Input::default();
    let mut rec = InputRecorder::default();
    rec.start(0);
    input.inject_mouse_move(Vec2::new(5.0, 6.0));
    input.inject_mouse_button_down(l);
    input.inject_mouse_button_down(r);
    input.inject_mouse_button_down(m);
    rec.observe(0, &input);
    input.end_frame();
    input.inject_mouse_button_up(l);
    input.release_mouse_button(r, MouseButtonCause::OsReconciled);
    input.release_mouse_button(m, MouseButtonCause::FocusLost);
    rec.observe(1, &input);
    input.end_frame();
    // A press and its cancel within one frame, and a cancel followed by a device press.
    input.inject_mouse_button_down(l);
    input.release_mouse_button(l, MouseButtonCause::FocusLost);
    input.inject_mouse_button_down(r);
    rec.observe(2, &input);
    input.end_frame();
    input.release_all();
    rec.observe(3, &input);
    let script = rec.stop();
    let at = |t| script.events_at(t).cloned().collect::<Vec<_>>();
    // Released buttons come sorted by name (Left, Middle, Right); a press comes before a tap.
    assert_eq!(
        at(1),
        [
            InputEvent::MouseUp(l),
            InputEvent::MouseCancel {
                button: m,
                cause: MouseButtonCause::FocusLost
            },
            InputEvent::MouseCancel {
                button: r,
                cause: MouseButtonCause::OsReconciled
            },
        ]
    );
    assert_eq!(
        at(2),
        [
            InputEvent::MouseDown(r),
            InputEvent::MouseDown(l),
            InputEvent::MouseCancel {
                button: l,
                cause: MouseButtonCause::FocusLost
            },
        ]
    );
    assert_eq!(
        at(3),
        [InputEvent::MouseCancel {
            button: r,
            cause: MouseButtonCause::FocusLost
        }]
    );

    // Through RON, into a fresh `Input`: the same releases with the same causes.
    let script = InputScript::from_ron(&script.to_ron().unwrap()).unwrap();
    let mut replay = Input::default();
    for tick in 0..=3 {
        replay.end_frame();
        for e in script.events_at(tick) {
            e.apply(&mut replay);
        }
        let events: Vec<(MouseButton, bool, MouseButtonCause)> = replay
            .mouse_button_events()
            .iter()
            .map(|e| (e.button, e.pressed, e.cause))
            .collect();
        match tick {
            1 => assert_eq!(
                events,
                [
                    (l, false, MouseButtonCause::Device),
                    (m, false, MouseButtonCause::FocusLost),
                    (r, false, MouseButtonCause::OsReconciled),
                ]
            ),
            3 => assert_eq!(events, [(r, false, MouseButtonCause::FocusLost)]),
            _ => {}
        }
    }
    assert!(!replay.mouse_pressed(r) && !replay.mouse_pressed(l));
}

/// The old wire format (plain `MouseUp`) still loads, and a recorded cancel round-trips
/// through RON and JSON.
#[test]
fn mouse_cancel_serializes_and_old_scripts_load() {
    let old = r#"(events: [(tick: 0, event: MouseDown(Left)), (tick: 1, event: MouseUp(Left))])"#;
    let s = InputScript::from_ron(old).unwrap();
    assert_eq!(s.events()[1].event, InputEvent::MouseUp(MouseButton::Left));
    let s = InputScript::new()
        .mouse_down(0, MouseButton::Left)
        .mouse_cancel(1, MouseButton::Left, MouseButtonCause::FocusLost)
        .mouse_cancel(2, MouseButton::Other(7), MouseButtonCause::OsReconciled);
    let ron = s.to_ron().unwrap();
    assert!(ron.contains("MouseCancel") && ron.contains("FocusLost"), "{ron}");
    assert_eq!(InputScript::from_ron(&ron).unwrap(), s);
    let json = serde_json::to_string(&s).unwrap();
    assert_eq!(serde_json::from_str::<InputScript>(&json).unwrap(), s);
    // A device cause is a plain release.
    let mut input = Input::default();
    input.inject_mouse_button_down(MouseButton::Left);
    InputEvent::MouseCancel {
        button: MouseButton::Left,
        cause: MouseButtonCause::Device,
    }
    .apply(&mut input);
    assert!(!input.mouse_pressed(MouseButton::Left));
    assert!(!input.mouse_button_events().last().unwrap().cancelled());
}

/// A system-cancelled touch is recorded as cancelled, so a replay is no tap either.
#[test]
fn recorder_keeps_a_cancelled_touch_cancelled() {
    let mut input = Input::default();
    let mut rec = InputRecorder::default();
    rec.start(0);
    input.inject_touch(1, TouchPhase::Started, Vec2::new(4.0, 4.0));
    input.inject_touch(2, TouchPhase::Started, Vec2::new(9.0, 9.0));
    rec.observe(0, &input);
    input.end_frame();
    input.inject_touch(1, TouchPhase::Cancelled, Vec2::new(4.0, 4.0));
    input.inject_touch(2, TouchPhase::Ended, Vec2::new(9.0, 9.0));
    rec.observe(1, &input);
    let script = rec.stop();
    let phases: Vec<TouchPhase> = script
        .events_at(1)
        .filter_map(|e| match e {
            InputEvent::Touch { phase, .. } => Some(*phase),
            _ => None,
        })
        .collect();
    assert_eq!(phases, [TouchPhase::Cancelled, TouchPhase::Ended]);
    let mut replay = Input::default();
    for tick in 0..=1 {
        replay.end_frame();
        script.events_at(tick).for_each(|e| e.apply(&mut replay));
    }
    assert_eq!(replay.just_ended_touches().len(), 2);
    assert_eq!(replay.just_cancelled_touches().len(), 1);
}

/// End to end, with nothing but what the crate always had: a session with a cancelled
/// release is recorded, saved, loaded and replayed, and the replayed release is still a
/// cancel (not a plain device release, which the UI would count as a click).
#[test]
fn a_recorded_cancel_replays_as_a_cancel() {
    let mut input = Input::default();
    let mut rec = InputRecorder::default();
    rec.start(0);
    input.inject_mouse_move(Vec2::new(8.0, 8.0));
    input.inject_mouse_button_down(MouseButton::Left);
    rec.observe(0, &input);
    input.end_frame();
    input.release_mouse_button(MouseButton::Left, MouseButtonCause::OsReconciled);
    rec.observe(1, &input);
    let script = InputScript::from_ron(&rec.stop().to_ron().unwrap()).unwrap();

    let mut replay = Input::default();
    for tick in 0..=1 {
        replay.end_frame();
        script.events_at(tick).for_each(|e| e.apply(&mut replay));
    }
    let release = replay
        .mouse_button_events()
        .last()
        .copied()
        .expect("the release replayed");
    assert!(!release.pressed && release.button == MouseButton::Left);
    assert!(release.cancelled(), "replayed as {:?}", release.cause);
}

#[test]
fn the_recorder_plugin_preserves_key_edges_across_idle_ticks() {
    let mut app = App::new();
    app.add_plugin(space3d_input::InputPlugin);
    app.add_plugin(InputRecorderPlugin {
        start_immediately: true,
    });
    app.resources.expect_mut::<Input>().inject_key_down(KeyCode::Space);
    app.step_ticks(3);
    app.resources.expect_mut::<Input>().inject_key_up(KeyCode::Space);
    app.step_ticks(1);

    let recorded = app.resources.expect_mut::<InputRecorder>().stop();
    assert_eq!(recorded, InputScript::new().hold_key(0, KeyCode::Space, 3));
    let mut replay = Input::default();
    for tick in 0..recorded.duration() {
        for event in recorded.events_at(tick) {
            event.apply(&mut replay);
        }
        assert_eq!(replay.pressed(KeyCode::Space), tick < 3);
        assert_eq!(replay.just_pressed(KeyCode::Space), tick == 0);
        assert_eq!(replay.just_released(KeyCode::Space), tick == 3);
        replay.end_frame();
    }
}
