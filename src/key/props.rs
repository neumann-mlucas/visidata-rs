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
