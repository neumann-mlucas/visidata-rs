//! A key's label binds that key. A saved macro (`m`) and the default
//! `init.lua` write keys with `Display`; `vd.bind` reads them with `FromStr`.

use proptest::prelude::*;

use super::*;

/// What a terminal can send: any char or named key, any of Shift, Ctrl, Alt.
fn event() -> impl Strategy<Value = ct::KeyEvent> {
    let code = prop_oneof![
        4 => any::<char>().prop_map(ct::KeyCode::Char),
        2 => proptest::sample::select(&['<', '>', '-', ' ', 'C', 'S', 'A', 'F', 'f', 'é', 'É'][..])
            .prop_map(ct::KeyCode::Char),
        1 => (0..=24u8).prop_map(ct::KeyCode::F),
        2 => proptest::sample::select(
            &[
                ct::KeyCode::Enter,
                ct::KeyCode::Esc,
                ct::KeyCode::Tab,
                ct::KeyCode::BackTab,
                ct::KeyCode::Backspace,
                ct::KeyCode::Left,
                ct::KeyCode::Right,
                ct::KeyCode::Up,
                ct::KeyCode::Down,
                ct::KeyCode::Home,
                ct::KeyCode::End,
                ct::KeyCode::Insert,
                ct::KeyCode::Delete,
                ct::KeyCode::PageUp,
                ct::KeyCode::PageDown,
            ][..]
        ),
    ];
    let mods = (any::<bool>(), any::<bool>(), any::<bool>()).prop_map(|(s, c, a)| {
        let mut m = ct::KeyModifiers::NONE;
        m.set(ct::KeyModifiers::SHIFT, s);
        m.set(ct::KeyModifiers::CONTROL, c);
        m.set(ct::KeyModifiers::ALT, a);
        m
    });
    (code, mods).prop_map(|(c, m)| ct::KeyEvent::new(c, m))
}

proptest! {
    #[test]
    fn a_pressed_keys_label_parses_back_to_it(e in event()) {
        let key = Key::from_event(e).unwrap();
        let label = key.to_string();
        prop_assert_eq!(label.parse::<Key>(), Ok(key), "label {:?}", label);
    }

    #[test]
    fn any_text_parses_without_panicking(s in "\\PC{0,12}|<[CSA-]{0,6}\\PC{0,4}>?") {
        let _ = s.parse::<Key>();
    }
}

/// A binding written by hand, with the terminal event of the press it names.
fn binding() -> impl Strategy<Value = (String, ct::KeyEvent)> {
    let named = proptest::sample::select(
        &[
            ("CR", ct::KeyCode::Enter),
            ("Esc", ct::KeyCode::Esc),
            ("Tab", ct::KeyCode::Tab),
            ("BS", ct::KeyCode::Backspace),
            ("Left", ct::KeyCode::Left),
            ("Home", ct::KeyCode::Home),
            ("Del", ct::KeyCode::Delete),
            ("PgDn", ct::KeyCode::PageDown),
            ("F5", ct::KeyCode::F(5)),
            ("Space", ct::KeyCode::Char(' ')),
        ][..],
    )
    .prop_map(|(n, c)| (n.to_string(), c));
    let char = proptest::sample::select(&['a', 'z', 'A', 'F', '1', '!', '-', '<', '>', 'é'][..])
        .prop_map(|c| (c.to_string(), ct::KeyCode::Char(c)));
    (prop_oneof![named, char], any::<bool>(), any::<bool>(), any::<bool>()).prop_map(
        |((name, code), c, s, a)| {
            let mods: String = [(c, "C-"), (s, "S-"), (a, "A-")]
                .iter()
                .filter(|(on, _)| *on)
                .map(|(_, m)| *m)
                .collect();
            let text = match (mods.is_empty(), code) {
                (true, ct::KeyCode::Char(ch)) if ch != ' ' => name,
                _ => format!("<{mods}{name}>"),
            };
            let mut m = ct::KeyModifiers::NONE;
            m.set(ct::KeyModifiers::CONTROL, c);
            m.set(ct::KeyModifiers::SHIFT, s);
            m.set(ct::KeyModifiers::ALT, a);
            (text, ct::KeyEvent::new(code, m))
        },
    )
}

proptest! {
    /// `vd.bind("sheet", "<S-a>", …)` fires on Shift+a, as `A` does.
    #[test]
    fn a_binding_matches_the_press_it_names((text, e) in binding()) {
        prop_assert_eq!(text.parse::<Key>(), Ok(Key::from_event(e).unwrap()), "{}", text);
    }
}
