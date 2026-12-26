//! Keyboard translation and shared input fixtures.

mod ime;
mod pointer;

use super::*;
use space3d_platform::{LogicalKey, NamedKey, is_writing_system_key};

fn repeats(ev: &[egui::Event], key: egui::Key) -> usize {
    ev.iter()
        .filter(|e| matches!(e, egui::Event::Key { key: k, pressed: true, repeat: true, .. } if *k == key))
        .count()
}

#[test]
fn held_editing_keys_repeat_after_a_delay() {
    let mut t = InputTranslator::default();
    let mut input = Input::default();
    input.inject_key_down(KeyCode::Backspace);
    input.inject_key_down(KeyCode::KeyA);
    let mut ev = Vec::new();
    t.translate(&input, 1.0, 10.0, "", &mut ev);
    assert_eq!(repeats(&ev, egui::Key::Backspace), 0, "first frame: only the press");
    assert!(ev.iter().any(|e| matches!(
        e,
        egui::Event::Key {
            key: egui::Key::Backspace,
            pressed: true,
            repeat: false,
            ..
        }
    )));
    let mut total = 0;
    let mut frame_time = 10.0;
    for _ in 0..60 {
        input.end_frame();
        frame_time += 1.0 / 60.0;
        ev.clear();
        t.translate(&input, 1.0, frame_time, "", &mut ev);
        if frame_time - 10.0 < REPEAT_DELAY - 1e-9 {
            assert_eq!(repeats(&ev, egui::Key::Backspace), 0, "no repeat before the delay");
        }
        total += repeats(&ev, egui::Key::Backspace);
        assert_eq!(repeats(&ev, egui::Key::A), 0, "letters repeat through text events");
    }
    // 1 s held: repeats during the last 0.5 s at 30 Hz.
    assert!((13..=17).contains(&total), "{total} repeats");
    // A long frame does not burst.
    input.end_frame();
    ev.clear();
    t.translate(&input, 1.0, frame_time + 5.0, "", &mut ev);
    assert!(repeats(&ev, egui::Key::Backspace) <= MAX_REPEATS_PER_FRAME as usize);
    // Released: no more repeats; pressed again: delay starts over.
    input.end_frame();
    input.inject_key_up(KeyCode::Backspace);
    ev.clear();
    t.translate(&input, 1.0, frame_time + 6.0, "", &mut ev);
    assert_eq!(repeats(&ev, egui::Key::Backspace), 0);
    input.end_frame();
    input.inject_key_down(KeyCode::Backspace);
    ev.clear();
    t.translate(&input, 1.0, frame_time + 7.0, "", &mut ev);
    input.end_frame();
    ev.clear();
    t.translate(&input, 1.0, frame_time + 7.1, "", &mut ev);
    assert_eq!(repeats(&ev, egui::Key::Backspace), 0);
}

fn ch(s: &str) -> LogicalKey {
    LogicalKey::Character(s.into())
}

/// `(key, physical_key, pressed)` of every `Event::Key` in `ev`.
fn keys(ev: &[egui::Event]) -> Vec<(egui::Key, Option<egui::Key>, bool)> {
    ev.iter()
        .filter_map(|e| match e {
            egui::Event::Key {
                key,
                physical_key,
                pressed,
                ..
            } => Some((*key, *physical_key, *pressed)),
            _ => None,
        })
        .collect()
}

fn translate_frame(t: &mut InputTranslator, input: &mut Input, clipboard: &str) -> Vec<egui::Event> {
    let mut ev = Vec::new();
    t.translate(input, 1.0, 0.0, clipboard, &mut ev);
    input.end_frame();
    ev
}

#[test]
fn logical_key_mapping_matches_egui_winit() {
    use egui::Key as E;
    assert_eq!(egui_logical_key(&ch("z")), Some(E::Z));
    assert_eq!(egui_logical_key(&ch("Z")), Some(E::Z));
    assert_eq!(egui_logical_key(&ch("?")), Some(E::Questionmark));
    assert_eq!(egui_logical_key(&ch(":")), Some(E::Colon));
    assert_eq!(egui_logical_key(&ch("+")), Some(E::Plus));
    assert_eq!(egui_logical_key(&ch("é")), None);
    assert_eq!(egui_logical_key(&ch("я")), None);
    assert_eq!(egui_logical_key(&LogicalKey::Named(NamedKey::Enter)), Some(E::Enter));
    assert_eq!(egui_logical_key(&LogicalKey::Named(NamedKey::F5)), Some(E::F5));
    assert_eq!(egui_logical_key(&LogicalKey::Named(NamedKey::Shift)), None);
    assert_eq!(egui_logical_key(&LogicalKey::Dead(Some('^'))), None);
}

#[test]
fn egui_gets_the_logical_key_and_the_physical_key() {
    use egui::Key as E;
    let mut t = InputTranslator::default();
    let mut input = Input::default();
    // (physical key, modifier-free key, logical key if different, egui key, egui physical key)
    type Case = (KeyCode, LogicalKey, Option<LogicalKey>, E, Option<E>);
    let cases: [Case; 11] = [
        // AZERTY: QWERTY's W position is labelled Z.
        (KeyCode::KeyW, ch("z"), None, E::Z, Some(E::W)),
        // QWERTZ: QWERTY's Y position is labelled Z.
        (KeyCode::KeyY, ch("z"), None, E::Z, Some(E::Y)),
        // Dvorak: QWERTY's period position types "v".
        (KeyCode::Period, ch("v"), None, E::V, Some(E::Period)),
        // JIS: QWERTY's quote position types ":".
        (KeyCode::Quote, ch(":"), None, E::Colon, Some(E::Quote)),
        // AZERTY digit row types "&": egui has no such key, the physical key is used.
        (KeyCode::Digit1, ch("&"), None, E::Num1, Some(E::Num1)),
        // Cyrillic: non-Latin letters fall back to the physical key (Ctrl+Z still works).
        (KeyCode::KeyZ, ch("я"), None, E::Z, Some(E::Z)),
        // US Shift+/: the shifted logical key, like egui-winit.
        (KeyCode::Slash, ch("/"), Some(ch("?")), E::Questionmark, Some(E::Slash)),
        // macOS AZERTY Option+(labelled W): logical "Ω", the modifier-free key names W.
        (KeyCode::KeyZ, ch("w"), Some(ch("Ω")), E::W, Some(E::Z)),
        // A key egui has no physical key for, whose character it knows (JIS ろ).
        (KeyCode::IntlRo, ch("\\"), None, E::Backslash, None),
        // The ISO key right of left Shift: "`" on US/British Macs, "<" (no egui key: the
        // physical key, like egui-winit) on French/German keyboards.
        (
            KeyCode::IntlBackslash,
            ch("`"),
            None,
            E::Backtick,
            Some(E::IntlBackslash),
        ),
        (
            KeyCode::IntlBackslash,
            ch("<"),
            None,
            E::IntlBackslash,
            Some(E::IntlBackslash),
        ),
    ];
    for (code, key, logical, want, want_physical) in cases {
        let mut press = space3d_platform::KeyEvent::press(code, key.clone());
        if let Some(l) = logical {
            press = press.with_logical_key(l);
        }
        input.inject_key_event(press);
        input.inject_key_up_logical(code, key);
        let ev = translate_frame(&mut t, &mut input, "");
        assert_eq!(
            keys(&ev),
            vec![(want, want_physical, true), (want, want_physical, false)],
            "{code:?}"
        );
    }
    // Legacy injection (no logical key): physical for both.
    input.inject_key_tap(KeyCode::KeyW);
    let ev = translate_frame(&mut t, &mut input, "");
    assert_eq!(keys(&ev), vec![(E::W, Some(E::W), true), (E::W, Some(E::W), false)]);
}

#[test]
fn release_matches_its_press() {
    let mut t = InputTranslator::default();
    let mut input = Input::default();
    // US: Shift, then "/" pressed as "?"; Shift released before the key.
    input.inject_key_down(KeyCode::ShiftLeft);
    input.inject_key_event(space3d_platform::KeyEvent::press(KeyCode::Slash, ch("/")).with_logical_key(ch("?")));
    let ev = translate_frame(&mut t, &mut input, "");
    assert_eq!(
        keys(&ev),
        vec![
            (egui::Key::Questionmark, Some(egui::Key::Slash), true),
            (egui::Key::ShiftLeft, Some(egui::Key::ShiftLeft), true)
        ]
    );
    input.inject_key_up(KeyCode::ShiftLeft);
    translate_frame(&mut t, &mut input, "");
    input.inject_key_up_logical(KeyCode::Slash, ch("/"));
    let ev = translate_frame(&mut t, &mut input, "");
    assert_eq!(
        keys(&ev),
        vec![(egui::Key::Questionmark, Some(egui::Key::Slash), false)],
        "egui sees the key it saw pressed go up"
    );
}

#[test]
fn clipboard_shortcuts_follow_the_layout() {
    let cmd = if cfg!(any(target_os = "macos", target_os = "ios")) {
        KeyCode::SuperLeft
    } else {
        KeyCode::ControlLeft
    };
    let mut t = InputTranslator::default();
    let mut input = Input::default();
    input.inject_key_down(cmd);
    // Dvorak: "v" is on QWERTY's period position; QWERTY's V position types "k".
    input.inject_key_tap_logical(KeyCode::Period, ch("v"));
    let ev = translate_frame(&mut t, &mut input, "clip");
    assert!(ev.contains(&egui::Event::Paste("clip".into())), "{ev:?}");
    assert!(
        !ev.iter().any(|e| matches!(e, egui::Event::Text(_))),
        "no text under Cmd"
    );
    input.inject_key_tap_logical(KeyCode::KeyV, ch("k"));
    let ev = translate_frame(&mut t, &mut input, "clip");
    assert!(!ev.iter().any(|e| matches!(e, egui::Event::Paste(_))));
    assert_eq!(keys(&ev)[0].0, egui::Key::K);
    // AZERTY: "c" and "x" keep their QWERTY positions.
    input.inject_key_tap_logical(KeyCode::KeyC, ch("c"));
    input.inject_key_tap_logical(KeyCode::KeyX, ch("x"));
    let ev = translate_frame(&mut t, &mut input, "");
    assert!(ev.contains(&egui::Event::Copy) && ev.contains(&egui::Event::Cut));
}

/// The text egui is given in one frame with `held` down and `text` typed (the platform's text of a press).
fn typed_under(held: &[KeyCode], text: &str) -> Vec<String> {
    let mut t = InputTranslator::default();
    let mut input = Input::default();
    for key in held {
        input.inject_key_down(*key);
    }
    input.inject_text(text);
    translate_frame(&mut t, &mut input, "")
        .into_iter()
        .filter_map(|e| match e {
            egui::Event::Text(s) => Some(s),
            _ => None,
        })
        .collect()
}

/// AltGr is typed text. A Windows browser reports it as Ctrl+Alt (the fake Ctrl and the right Alt), and Windows maps Ctrl+Alt of either Alt to the
/// AltGr layer, so `$` on an Estonian keyboard (Ctrl+Alt+4) and `@ { } [ ] \ ~ €` reach a text field; a Ctrl chord, a Cmd chord and the Windows
/// key with it still type nothing.
#[test]
fn altgr_characters_are_typed() {
    use KeyCode as K;
    let dollar = |held: &[K]| typed_under(held, "$");
    // the AltGr key: the browser's Ctrl and the right Alt; the owner's literal Ctrl+Alt (the left one)
    assert_eq!(dollar(&[K::ControlLeft, K::AltRight]), vec!["$"]);
    assert_eq!(dollar(&[K::ControlLeft, K::AltLeft]), vec!["$"]);
    assert_eq!(dollar(&[K::ControlRight, K::AltLeft]), vec!["$"]);
    // with Shift too (a layer's shifted character)
    assert_eq!(
        typed_under(&[K::ControlLeft, K::AltRight, K::ShiftLeft], "€"),
        vec!["€"]
    );
    // Alt alone and nothing at all type, as they did
    assert_eq!(dollar(&[K::AltLeft]), vec!["$"]);
    assert_eq!(dollar(&[]), vec!["$"]);
    // Ctrl alone is a shortcut: its letter is no text
    assert!(dollar(&[K::ControlLeft]).is_empty());
    assert!(typed_under(&[K::ControlRight], "v").is_empty());
    // a Super key (Cmd in a browser on a Mac, the Windows key) keeps the chord a chord
    assert!(dollar(&[K::SuperLeft, K::ControlLeft, K::AltLeft]).is_empty());
    assert!(dollar(&[K::SuperRight, K::ControlLeft, K::AltRight]).is_empty());
    if cfg!(any(target_os = "macos", target_os = "ios")) {
        // (Cmd is the command key there)
        assert!(dollar(&[K::SuperLeft]).is_empty());
        assert!(dollar(&[K::SuperLeft, K::AltLeft]).is_empty());
    }
    // what is no printable text stays out, under AltGr too
    assert!(typed_under(&[K::ControlLeft, K::AltRight], "\u{3}").is_empty());
}

/// Ctrl+Alt is not a clipboard shortcut: AltGr+C, +X and +V are "&", "#" and "@" on a Hungarian keyboard and must not copy, cut or paste.
/// Ctrl+C, +X and +V (and Cmd's) still do.
#[test]
fn altgr_letters_are_not_clipboard_shortcuts() {
    use KeyCode as K;
    let events = |held: &[K], tap: K, letter: &str| {
        let mut t = InputTranslator::default();
        let mut input = Input::default();
        for key in held {
            input.inject_key_down(*key);
        }
        input.inject_key_tap_logical(tap, ch(letter));
        translate_frame(&mut t, &mut input, "clip")
    };
    let clipboard = |ev: &[egui::Event]| {
        ev.iter()
            .any(|e| matches!(e, egui::Event::Copy | egui::Event::Cut | egui::Event::Paste(_)))
    };
    for (letter, name) in [(K::KeyC, "c"), (K::KeyX, "x"), (K::KeyV, "v")] {
        let ev = events(&[K::ControlLeft, K::AltRight], letter, name);
        assert!(!clipboard(&ev), "Ctrl+Alt+{name}: {ev:?}");
        // the key itself still goes to egui, as Alt: no Ctrl and no Command (egui's fields run chords on those: `altgr_letters_run_no_shortcut_of_a_text_field`)
        assert!(
            ev.iter().any(|e| matches!(e, egui::Event::Key { modifiers, pressed: true, .. } if modifiers.alt && !modifiers.ctrl && !modifiers.command)),
            "Ctrl+Alt+{name}: {ev:?}"
        );
    }
    let cmd = if cfg!(any(target_os = "macos", target_os = "ios")) {
        K::SuperLeft
    } else {
        K::ControlLeft
    };
    assert!(clipboard(&events(&[cmd], K::KeyV, "v")), "Ctrl/Cmd+V is still a paste");
    assert!(clipboard(&events(&[cmd], K::KeyC, "c")), "Ctrl/Cmd+C is still a copy");
    assert!(clipboard(&events(&[cmd], K::KeyX, "x")), "Ctrl/Cmd+X is still a cut");
}

/// The Key events of an AltGr keystroke as egui sees them: Alt and Shift stay, Ctrl and Command are gone; a Ctrl chord (and a Cmd chord) is as it was. Held keys repeat the same way.
#[test]
fn altgr_key_events_carry_no_ctrl_and_no_command() {
    use KeyCode as K;
    let key_mods = |held: &[K], tap: K, letter: &str| -> Vec<egui::Modifiers> {
        let mut t = InputTranslator::default();
        let mut input = Input::default();
        for key in held {
            input.inject_key_down(*key);
        }
        input.inject_key_tap_logical(tap, ch(letter));
        translate_frame(&mut t, &mut input, "")
            .into_iter()
            .filter_map(|e| match e {
                egui::Event::Key { modifiers, .. } => Some(modifiers),
                _ => None,
            })
            .collect()
    };
    for alt in [K::AltRight, K::AltLeft] {
        let m = key_mods(&[K::ControlLeft, alt], K::KeyA, "a");
        assert!(!m.is_empty());
        for m in m {
            assert!(m.alt && !m.ctrl && !m.command && !m.shift, "AltGr: {m:?}");
        }
    }
    let m = key_mods(&[K::ControlLeft, K::AltRight, K::ShiftLeft], K::KeyA, "A");
    assert!(
        m.iter().all(|m| m.alt && m.shift && !m.ctrl && !m.command),
        "AltGr+Shift: {m:?}"
    );
    // a Ctrl chord keeps its Ctrl (and Command: Ctrl is the command key off a Mac)
    let m = key_mods(&[K::ControlLeft], K::KeyA, "a");
    assert!(!m.is_empty() && m.iter().all(|m| m.ctrl && !m.alt), "Ctrl+A: {m:?}");
    if !cfg!(any(target_os = "macos", target_os = "ios")) {
        assert!(m.iter().all(|m| m.command), "Ctrl+A is the command chord: {m:?}");
    }
    // a plain key is a plain key
    let m = key_mods(&[], K::KeyA, "a");
    assert!(!m.is_empty() && m.iter().all(|m| m.is_none()), "A: {m:?}");

    // a held key repeats without the Ctrl too
    let mut t = InputTranslator::default();
    let mut input = Input::default();
    input.inject_key_down(K::ControlLeft);
    input.inject_key_down(K::AltRight);
    input.inject_key_down(K::Backspace);
    let mut ev = Vec::new();
    t.translate(&input, 1.0, 10.0, "", &mut ev);
    let mut seen = 0;
    let mut frame_time = 10.0;
    for _ in 0..60 {
        input.end_frame();
        frame_time += 1.0 / 60.0;
        ev.clear();
        t.translate(&input, 1.0, frame_time, "", &mut ev);
        for e in &ev {
            if let egui::Event::Key {
                repeat: true,
                modifiers,
                ..
            } = e
            {
                seen += 1;
                assert!(
                    modifiers.alt && !modifiers.ctrl && !modifiers.command,
                    "repeat: {modifiers:?}"
                );
            }
        }
    }
    assert!(seen > 0, "the key repeated");
}

/// A real egui text field holding `start`, after one keystroke: the keys in `held` are down, `tap` goes down and up and the layout types `letter` with it (the key event and the text
/// of one keystroke come in one frame, as a platform delivers them). Returns the field's text.
fn field_after(start: &str, held: &[KeyCode], tap: KeyCode, letter: &str) -> String {
    field_after_as(start, held, tap, letter, false)
}

/// [`field_after`], and with `before_the_fix` the Key events get their Ctrl and Command back, as the translator sent them before `key_modifiers` took them off an AltGr keystroke.
fn field_after_as(start: &str, held: &[KeyCode], tap: KeyCode, letter: &str, before_the_fix: bool) -> String {
    let ctx = egui::Context::default();
    let id = egui::Id::unique("altgr-field");
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(400.0, 100.0));
    let mut text = start.to_owned();
    let mut frame = |events: Vec<egui::Event>, focus: bool| {
        let raw = egui::RawInput {
            screen_rect: Some(screen),
            events,
            ..Default::default()
        };
        ctx.run_ui(raw, |ui| {
            let response = ui.add(egui::TextEdit::singleline(&mut text).id(id));
            if focus {
                response.request_focus();
            }
        })
        .drop_without_applying_deltas();
    };
    // the field takes the keyboard (and shows itself once more, as egui needs a frame to hold the focus)
    frame(Vec::new(), true);
    frame(Vec::new(), false);
    frame(Vec::new(), false);
    let mut t = InputTranslator::default();
    let mut input = Input::default();
    for key in held {
        input.inject_key_down(*key);
    }
    // (the tap carries the text of the key: `KeyEvent::press`)
    input.inject_key_tap_logical(tap, ch(letter));
    let mut events = translate_frame(&mut t, &mut input, "");
    if before_the_fix {
        for e in &mut events {
            if let egui::Event::Key { modifiers, .. } = e {
                modifiers.ctrl = true;
                modifiers.command = true;
            }
        }
    }
    frame(events, false);
    frame(Vec::new(), false);
    text
}

/// AltGr's letters (the Polish ą and ż, the Maltese ħ, the Nordic å) reach a real egui text field as their character and run none of its Ctrl chords. egui's `TextEdit` acts on a
/// key event with Ctrl or Command whatever Alt says (Ctrl+A selects all, Ctrl+Z undoes, Ctrl+H, +K, +U and +W delete), and the text of the keystroke comes after the key event in the
/// same pass: before the key events of AltGr lost their Ctrl, "ą" replaced the whole field.
#[test]
fn altgr_letters_run_no_shortcut_of_a_text_field() {
    use KeyCode as K;
    for alt in [K::AltRight, K::AltLeft] {
        let altgr = [K::ControlLeft, alt];
        for (tap, letter) in [
            (K::KeyA, "ą"),
            (K::KeyW, "å"),
            (K::KeyH, "ħ"),
            (K::KeyK, "ĸ"),
            (K::KeyU, "ŭ"),
            (K::KeyZ, "ż"),
            (K::KeyY, "ÿ"),
        ] {
            assert_eq!(
                field_after("abc", &altgr, tap, letter),
                format!("abc{letter}"),
                "AltGr+{tap:?} typing {letter:?} into \"abc\" ({alt:?})"
            );
        }
        // a word before the cursor stays where it is
        assert_eq!(
            field_after("one two", &altgr, K::KeyW, "å"),
            "one twoå",
            "AltGr+W ({alt:?})"
        );
    }
    // negative control: the same keystroke with the Ctrl and the Command back on its Key events (what the translator sent before the fix) makes egui's field run Ctrl+A, and the
    // character replaces the whole text: the harness sees the defect. If egui ever stops doing that, this fails: `key_modifiers` is then no longer needed.
    assert_eq!(
        field_after_as("abc", &[K::ControlLeft, K::AltRight], K::KeyA, "ą", true),
        "ą",
        "egui's field acts on Ctrl+A whatever Alt says"
    );
    // control: with no AltGr a plain letter types as before (the harness types at all)
    assert_eq!(field_after("abc", &[], K::KeyA, "a"), "abca");
    // and Ctrl alone is still a chord: Ctrl+A types no "a" (its text is withheld)
    assert_eq!(field_after("abc", &[K::ControlLeft], K::KeyA, "a"), "abc");
}

#[test]
fn physical_key_for_egui_key_inverts_the_translation() {
    use egui::Key as E;
    type Layout = &'static [(KeyCode, &'static str)];
    type Expected = &'static [(E, Option<KeyCode>)];
    // (layout, keys taught, egui key → expected physical key)
    let cases: [(&str, Layout, Expected); 8] = [
        (
            "unknown (US assumed)",
            &[],
            &[(E::M, Some(KeyCode::KeyM)), (E::G, Some(KeyCode::KeyG))],
        ),
        (
            "AZERTY",
            &[(KeyCode::Semicolon, "m"), (KeyCode::KeyM, ","), (KeyCode::KeyW, "z")],
            &[
                (E::M, Some(KeyCode::Semicolon)),
                (E::Comma, Some(KeyCode::KeyM)),
                (E::Z, Some(KeyCode::KeyW)),
                (E::L, Some(KeyCode::KeyL)),
            ],
        ),
        (
            "AZERTY, M's position not seen yet",
            &[(KeyCode::KeyM, ",")],
            &[(E::M, None)],
        ),
        (
            "Dvorak",
            &[
                (KeyCode::KeyU, "g"),
                (KeyCode::KeyP, "l"),
                (KeyCode::KeyG, "i"),
                (KeyCode::KeyL, "n"),
            ],
            &[(E::G, Some(KeyCode::KeyU)), (E::L, Some(KeyCode::KeyP))],
        ),
        (
            "Cyrillic",
            &[(KeyCode::KeyM, "ь"), (KeyCode::KeyZ, "я")],
            &[(E::M, Some(KeyCode::KeyM)), (E::Z, Some(KeyCode::KeyZ))],
        ),
        (
            "US on an ISO Mac: ` right of left Shift",
            &[(KeyCode::Backquote, "§"), (KeyCode::IntlBackslash, "`")],
            &[(E::Backtick, Some(KeyCode::IntlBackslash))],
        ),
        (
            "German on an ISO Mac",
            &[(KeyCode::Backquote, "^"), (KeyCode::IntlBackslash, "<")],
            &[
                (E::IntlBackslash, Some(KeyCode::IntlBackslash)),
                (E::Backtick, Some(KeyCode::Backquote)),
            ],
        ),
        (
            "named keys",
            &[],
            &[
                (E::Enter, Some(KeyCode::Enter)),
                (E::Escape, Some(KeyCode::Escape)),
                (E::F1, Some(KeyCode::F1)),
            ],
        ),
    ];
    for (name, taught, expected) in cases {
        let mut input = Input::default();
        for &(code, c) in taught {
            input.inject_key_tap_logical(code, ch(c));
        }
        input.end_frame();
        for &(key, want) in expected {
            assert_eq!(physical_key_for_egui_key(&input, key), want, "{name}: {key:?}");
            // Pressing that key sends `key` to egui.
            let Some(code) = want else { continue };
            let label = input.key_label(code).filter(|_| is_writing_system_key(code));
            let mut t = InputTranslator::default();
            match label {
                Some(l) => input.inject_key_tap_logical(code, ch(&l)),
                None => input.inject_key_tap(code),
            }
            let ev = translate_frame(&mut t, &mut input, "");
            assert_eq!(keys(&ev)[0].0, key, "{name}: {code:?} sends {key:?}");
        }
    }
}

#[test]
fn keys_table_is_fully_mapped() {
    for &k in KEYS {
        assert!(egui_key(k).is_some(), "{k:?} unmapped");
    }
    assert_eq!(egui_key(KeyCode::KeyA), Some(egui::Key::A));
    assert_eq!(egui_key(KeyCode::CapsLock), None);
}
