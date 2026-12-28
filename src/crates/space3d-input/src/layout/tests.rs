use super::*;

#[test]
fn writing_keys_and_names_do_not_overlap() {
    let keys: Vec<KeyCode> = writing_system_keys().collect();
    assert_eq!(keys.len(), 50);
    for k in &keys {
        assert!(english_key_name(*k).is_none(), "{k:?} has a name");
        assert!(us_qwerty_label(*k).is_some());
        assert_eq!(w3c_code(*k), Some(format!("{k:?}").as_str()), "W3C code of {k:?}");
    }
    assert!(!is_writing_system_key(KeyCode::Space));
    assert_eq!(english_key_name(KeyCode::Space), Some("Space"));
    assert_eq!(english_key_name(KeyCode::F1), Some("F1"));
    assert_eq!(english_key_name(KeyCode::ShiftRight), Some("Shift"));
    assert_eq!(english_key_name(KeyCode::Numpad7), Some("Numpad 7"));
    assert_eq!(us_qwerty_label(KeyCode::Semicolon), Some(";"));
}

#[test]
fn labels_are_normalized() {
    assert_eq!(normalize_label("q").as_deref(), Some("q"));
    assert_eq!(normalize_label("\u{302}").as_deref(), Some("^"), "dead circumflex");
    assert_eq!(normalize_label("\u{308}").as_deref(), Some("¨"));
    assert_eq!(normalize_label(""), None);
    assert_eq!(normalize_label("\r"), None);
    assert_eq!(normalize_label("\u{f704}"), None, "macOS F1 glyph");
    assert_eq!(logical_key_label(&LogicalKey::Dead(Some('´'))).as_deref(), Some("´"));
    assert_eq!(logical_key_label(&LogicalKey::Dead(None)), None);
    assert_eq!(logical_key_label(&LogicalKey::Named(NamedKey::Enter)), None);
}

#[test]
fn learned_labels_win_and_layout_changes_forget_them() {
    let mut l = KeyboardLayout::default();
    assert!(l.set_os_layout(
        Some("us".into()),
        [
            (KeyCode::KeyA, "a".into(), Some("A".into())),
            (KeyCode::Digit2, "2".into(), Some("@".into())),
            (KeyCode::F1, "x".into(), None), // not a writing-system key: ignored
        ],
    ));
    assert!(!l.set_os_layout(
        Some("us".into()),
        [
            (KeyCode::KeyA, "a".into(), Some("A".into())),
            (KeyCode::Digit2, "2".into(), Some("@".into())),
        ],
    ));
    let g = l.generation();
    assert_eq!(l.label(KeyCode::KeyA).unwrap().source, KeyLabelSource::Os);
    assert!(l.learn(KeyCode::KeyA, Some("q"), None));
    assert!(!l.learn(KeyCode::KeyA, Some("q"), None), "unchanged");
    assert!(!l.learn(KeyCode::Enter, Some("\r"), None));
    assert!(l.generation() > g);
    let a = l.label(KeyCode::KeyA).unwrap();
    assert_eq!((a.text.as_str(), a.source), ("q", KeyLabelSource::Learned));
    assert_eq!(a.shifted, None, "OS shifted value belongs to another character");
    assert_eq!(l.label(KeyCode::F1), None);
    // Another layout: learned labels are dropped.
    assert!(l.set_os_layout(Some("fr".into()), [(KeyCode::KeyA, "q".into(), Some("Q".into()))]));
    let a = l.label(KeyCode::KeyA).unwrap();
    assert_eq!((a.text.as_str(), a.source), ("q", KeyLabelSource::Os));
    assert_eq!(l.label(KeyCode::Digit2), None);
    l.clear_os_layout();
    assert!(!l.has_os_layout() && l.os_layout_id().is_none());
}

#[test]
fn a_new_character_drops_the_other_half_learned_on_the_old_layout() {
    let mut l = KeyboardLayout::default();
    // QWERTY: "a" / "A".
    assert!(l.learn(KeyCode::KeyA, Some("a"), Some("A")));
    // Undetected switch to AZERTY (Linux, Firefox, mobile), unshifted press only.
    assert!(l.learn(KeyCode::KeyA, Some("q"), None));
    let a = l.label(KeyCode::KeyA).unwrap();
    assert_eq!(
        (a.text.as_str(), a.shifted.as_deref()),
        ("q", None),
        "stale \"A\" dropped"
    );
    assert_eq!(a.cap(), "Q");
    assert!(l.learn(KeyCode::KeyA, None, Some("Q")));
    assert_eq!(l.label(KeyCode::KeyA).unwrap().shifted.as_deref(), Some("Q"));
    // The same character again keeps the other half.
    assert!(!l.learn(KeyCode::KeyA, Some("q"), None));
    assert_eq!(l.label(KeyCode::KeyA).unwrap().shifted.as_deref(), Some("Q"));
    // Web/mobile back on QWERTY, shifted press first: the old unshifted "q" is dropped.
    assert!(l.learn(KeyCode::KeyA, None, Some("A")));
    assert_eq!(l.label(KeyCode::KeyA), None, "unshifted unknown again");
    assert!(l.learn(KeyCode::KeyA, Some("a"), None));
    let a = l.label(KeyCode::KeyA).unwrap();
    assert_eq!(
        (a.text.as_str(), a.shifted.as_deref()),
        ("a", Some("A")),
        "first unshifted keeps shifted"
    );
}

#[test]
fn ambiguous_keys_keep_their_os_label() {
    let mut l = KeyboardLayout::default();
    // macOS ISO French: Backquote is both the key left of 1 ("@") and right of Shift ("<").
    assert!(l.set_os_table(
        Some("fr".into()),
        [
            (KeyCode::Backquote, "@".into(), Some("#".into())),
            (KeyCode::KeyA, "q".into(), Some("Q".into())),
        ],
        [KeyCode::Backquote],
    ));
    let g = l.generation();
    assert!(!l.learn(KeyCode::Backquote, Some("<"), Some(">")));
    assert_eq!(l.generation(), g);
    let b = l.label(KeyCode::Backquote).unwrap();
    assert_eq!((b.text.as_str(), b.source), ("@", KeyLabelSource::Os));
    assert!(l.learn(KeyCode::KeyA, Some("a"), None), "other keys still learn");
    // Same table, other keyboard type (ANSI): no longer ambiguous, labels change.
    assert!(l.set_os_table(
        Some("fr".into()),
        [
            (KeyCode::Backquote, "<".into(), Some(">".into())),
            (KeyCode::KeyA, "q".into(), Some("Q".into())),
        ],
        [],
    ));
    assert!(l.learn(KeyCode::Backquote, Some("x"), None));
    // A table set through the public API (custom platforms) has no ambiguous keys.
    l.set_os_layout(Some("fr".into()), [(KeyCode::Backquote, "@".into(), None)]);
    assert!(l.learn(KeyCode::Backquote, Some("<"), None));
    // Clearing the table forgets the ambiguity with it.
    l.set_os_table(
        Some("fr".into()),
        [(KeyCode::Backquote, "@".into(), None)],
        [KeyCode::Backquote],
    );
    l.clear_os_layout();
    assert!(l.learn(KeyCode::Backquote, Some("<"), None), "no OS table: learned");
}

#[test]
fn pinned_labels_ignore_the_os_until_unpinned() {
    let mut l = KeyboardLayout::default();
    assert!(!l.is_pinned());
    l.set_os_layout(Some("fake".into()), [(KeyCode::KeyA, "q".into(), Some("Q".into()))]);
    l.set_pinned(true);
    assert!(l.is_pinned());
    let g = l.generation();
    assert!(!l.refresh_from_os(), "pinned: the OS table is not read");
    let mut watch = LayoutWatch::default();
    let now = web_time::Instant::now();
    watch.poll(now, true, &mut l);
    assert_eq!(l.os_layout_id(), Some("fake"));
    assert_eq!(l.generation(), g);
    // Explicit calls still apply.
    assert!(l.learn(KeyCode::KeyZ, Some("w"), None));
    assert!(l.set_os_layout(Some("fake2".into()), [(KeyCode::KeyA, "a".into(), None)]));
    assert!(l.is_pinned(), "set_os_layout keeps the pin");
    // Unpinned: the first poll checks the OS at once, however recent the last check.
    l.set_pinned(false);
    watch.poll(now, false, &mut l);
    #[cfg(any(target_os = "macos", target_os = "windows"))]
    assert_eq!(watch.last_check, Some(now), "forced check");
    assert!(!watch.was_pinned);
}

#[test]
fn macos_virtual_keys_map_to_their_w3c_positions() {
    use KeyCode as K;
    // ISO: 0x0A left of 1, 0x32 right of left Shift. ANSI/JIS: 0x32 left of 1.
    assert_eq!(macos_key_of_virtual_key(0x0A, true), Some(K::Backquote));
    assert_eq!(macos_key_of_virtual_key(0x32, true), Some(K::IntlBackslash));
    assert_eq!(macos_key_of_virtual_key(0x0A, false), Some(K::IntlBackslash));
    assert_eq!(macos_key_of_virtual_key(0x32, false), Some(K::Backquote));
    assert_eq!(macos_key_of_virtual_key(0x5E, true), Some(K::IntlRo), "JIS Ro");
    assert_eq!(macos_key_of_virtual_key(0x5E, false), Some(K::IntlRo));
    assert_eq!(macos_key_of_virtual_key(0x00, true), None, "winit's KeyA: unchanged");
    assert_eq!(
        macos_key_of_virtual_key(0x5D, false),
        None,
        "winit's IntlYen: unchanged"
    );
    for iso in [true, false] {
        for (vk, ..) in MACOS_KEYS {
            let key = macos_key_of_virtual_key(vk, iso).unwrap();
            assert!(is_writing_system_key(key));
            assert_eq!(macos_virtual_key_of_key(key, iso), Some(vk), "{key:?} (ISO: {iso})");
        }
    }
    assert_eq!(macos_virtual_key_of_key(K::KeyA, true), None);
    // Off macOS (and for other keys) the runner keeps winit's key.
    #[cfg(not(target_os = "macos"))]
    {
        use winit::keyboard::NativeKeyCode;
        let ro = PhysicalKey::Unidentified(NativeKeyCode::MacOS(0x5E));
        assert_eq!(physical_key(ro), ro);
    }
    assert_eq!(physical_key(PhysicalKey::Code(K::KeyA)), PhysicalKey::Code(K::KeyA));
}

#[test]
fn a_release_finds_the_iso_key_its_press_named() {
    use KeyCode as K;
    let held = |keys: &'static [KeyCode]| move |k: KeyCode| keys.contains(&k);
    // Pressed as IntlBackslash (virtual key known), released as Backquote (unknown).
    assert_eq!(
        macos_released_key(K::Backquote, held(&[K::IntlBackslash])),
        K::IntlBackslash
    );
    assert_eq!(
        macos_released_key(K::IntlBackslash, held(&[K::Backquote])),
        K::Backquote
    );
    assert_eq!(
        macos_released_key(K::Backquote, held(&[K::Backquote, K::IntlBackslash])),
        K::Backquote
    );
    assert_eq!(macos_released_key(K::Backquote, held(&[])), K::Backquote);
    assert_eq!(macos_released_key(K::KeyA, held(&[K::KeyB])), K::KeyA);
}

#[test]
fn reverse_lookup_finds_the_first_key_and_follows_changes() {
    let mut l = KeyboardLayout::default();
    assert_eq!(l.key_for_label("a"), None);
    l.set_os_layout(
        Some("fr".into()),
        [
            (KeyCode::KeyA, "q".into(), Some("Q".into())),
            (KeyCode::KeyQ, "a".into(), Some("A".into())),
            (KeyCode::Semicolon, "m".into(), Some("M".into())),
            (KeyCode::Backquote, "<".into(), None),
            (KeyCode::IntlBackslash, "<".into(), None),
        ],
    );
    assert_eq!(l.key_for_label("m"), Some(KeyCode::Semicolon));
    assert_eq!(l.key_for_label("a"), Some(KeyCode::KeyQ));
    assert_eq!(
        l.key_for_label("<"),
        Some(KeyCode::Backquote),
        "first in keyboard order"
    );
    assert_eq!(l.key_for_label("M"), None, "unshifted labels only");
    assert!(l.by_label.get().is_some(), "cached");
    let upper = |t: &str| t.chars().all(char::is_alphabetic) && t != "q";
    assert_eq!(
        l.key_for_label_matching(upper),
        Some(KeyCode::KeyQ),
        "keyboard order: Q row first"
    );
    let mut seen = Vec::new();
    assert_eq!(
        l.key_for_label_matching(|t| {
            seen.push(t.to_owned());
            false
        }),
        None
    );
    assert_eq!(
        seen,
        ["<", "a", "q", "m"],
        "each distinct label once, in keyboard order"
    );
    // Learned labels win, and every change rebuilds the map.
    assert!(l.learn(KeyCode::Semicolon, Some("ñ"), None));
    assert!(l.by_label.get().is_none(), "dropped by the change");
    assert_eq!(l.key_for_label("m"), None);
    assert_eq!(l.key_for_label("ñ"), Some(KeyCode::Semicolon));
    for key in writing_system_keys() {
        assert_eq!(l.label_text(key), l.label(key).map(|x| x.text).as_deref(), "{key:?}");
    }
    assert_eq!(l.label_text(KeyCode::F1), None);
    l.clear_learned();
    assert_eq!(l.key_for_label("m"), Some(KeyCode::Semicolon));
    l.clear_os_layout();
    assert_eq!(l.key_for_label("m"), None);
    // A clone carries its own map.
    l.learn(KeyCode::KeyA, Some("x"), None);
    let copy = l.clone();
    l.learn(KeyCode::KeyA, Some("y"), None);
    assert_eq!(copy.key_for_label("x"), Some(KeyCode::KeyA));
    assert_eq!(l.key_for_label("x"), None);
}

#[test]
fn reverse_lookup_is_shared_across_threads() {
    fn send_sync<T: Send + Sync>() {}
    send_sync::<KeyboardLayout>();
    let mut l = KeyboardLayout::default();
    for (key, us) in WRITING_KEYS.iter().map(|w| (w.0, w.2)) {
        l.learn(key, Some(us), None);
    }
    let l = &l;
    std::thread::scope(|s| {
        let threads: Vec<_> = (0..8)
            .map(|_| s.spawn(move || (l.key_for_label("m"), l.key_for_label("\\"))))
            .collect();
        for t in threads {
            // US labels: `\` is printed by Backslash, IntlBackslash and IntlRo; Backslash first.
            assert_eq!(t.join().unwrap(), (Some(KeyCode::KeyM), Some(KeyCode::Backslash)));
        }
    });
}

#[test]
fn caps_lock_case_is_undone_for_letters_only() {
    assert_eq!(unshifted_case("A"), "a");
    assert_eq!(unshifted_case("É"), "é");
    assert_eq!(unshifted_case("Я"), "я");
    assert_eq!(unshifted_case("a"), "a");
    assert_eq!(unshifted_case("2"), "2");
    assert_eq!(unshifted_case("AB"), "AB", "not one letter");
    assert_eq!(shifted_case("a"), "A");
    assert_eq!(shifted_case("ö"), "Ö");
    assert_eq!(
        shifted_case("µ"),
        "µ",
        "micro sign (AZERTY Shift+*) has no own upper case"
    );
    assert_eq!(shifted_case("ß"), "ß", "upper case is two letters");
    assert_eq!(shifted_case("ı"), "ı", "dotless i does not round-trip");
    assert_eq!(shifted_case("?"), "?");
}

#[test]
fn key_caps() {
    let label = |key, text: &str, shifted: Option<&str>| {
        KeyLabel::new(key, text, shifted.map(Into::into), KeyLabelSource::Learned)
    };
    assert_eq!(label(KeyCode::KeyA, "q", None).cap(), "Q");
    assert_eq!(label(KeyCode::KeyA, "q", Some("Q")).cap(), "Q");
    assert_eq!(label(KeyCode::Digit2, "é", Some("2")).cap(), "é", "AZERTY digit row");
    assert_eq!(label(KeyCode::Digit2, "é", None).cap(), "é", "not a letter row");
    assert_eq!(label(KeyCode::Semicolon, "ö", Some("Ö")).cap(), "Ö", "German ö");
    assert_eq!(label(KeyCode::Minus, "ß", Some("?")).cap(), "ß");
    assert_eq!(label(KeyCode::KeyZ, "я", None).cap(), "Я", "Cyrillic");
    assert_eq!(label(KeyCode::Comma, ",", None).cap(), ",");
    assert_eq!(
        KeyLabel::new(KeyCode::Space, "Space", None, KeyLabelSource::Named).cap(),
        "Space"
    );
}
