//! The prompt editor against a model: a char list and a cursor index. Wide
//! and multi-byte text checks that the byte cursor stays on a char boundary.

use proptest::prelude::*;

use super::*;

/// Chars of 1 to 4 bytes, blanks that `<C-w>` splits on and blanks it doesn't.
const CHARS: &[char] = &['a', 'b', ' ', ' ', '\t', '\u{a0}', 'é', '名', '👍', '\u{301}'];

#[derive(Debug, Clone)]
enum Op {
    Type(char),
    Backspace,
    Edit(Key),
}

fn op() -> impl Strategy<Value = Op> {
    let ctrl = |c| Key { code: KeyCode::Char(c), ctrl: true, shift: false, alt: false };
    let keys = [
        KeyCode::Left.into(),
        KeyCode::Right.into(),
        KeyCode::Home.into(),
        KeyCode::End.into(),
        KeyCode::Delete.into(),
        ctrl('a'),
        ctrl('e'),
        ctrl('u'),
        ctrl('w'),
    ];
    prop_oneof![
        4 => proptest::sample::select(CHARS).prop_map(Op::Type),
        1 => Just(Op::Backspace),
        3 => proptest::sample::select(keys.to_vec()).prop_map(Op::Edit),
    ]
}

/// What each op does to `cs` with the cursor before char `at`.
fn model(cs: &mut Vec<char>, at: &mut usize, op: &Op) {
    match op {
        Op::Type(c) => {
            cs.insert(*at, *c);
            *at += 1;
        }
        Op::Backspace if *at > 0 => {
            *at -= 1;
            cs.remove(*at);
        }
        Op::Backspace => {}
        Op::Edit(k) => match (k.code, k.ctrl) {
            (KeyCode::Left, false) => *at = at.saturating_sub(1),
            (KeyCode::Right, false) => *at = (*at + 1).min(cs.len()),
            (KeyCode::Home, false) | (KeyCode::Char('a'), true) => *at = 0,
            (KeyCode::End, false) | (KeyCode::Char('e'), true) => *at = cs.len(),
            (KeyCode::Delete, false) if *at < cs.len() => {
                cs.remove(*at);
            }
            (KeyCode::Char('u'), true) => {
                cs.drain(..*at);
                *at = 0;
            }
            (KeyCode::Char('w'), true) => {
                // only ' ' splits words, as in readline's unix-word-rubout
                let mut j = *at;
                while j > 0 && cs[j - 1] == ' ' {
                    j -= 1;
                }
                while j > 0 && cs[j - 1] != ' ' {
                    j -= 1;
                }
                cs.drain(j..*at);
                *at = j;
            }
            _ => {}
        },
    }
}

/// Vim normal-mode keys: motions, then the changes `u` undoes.
const NORMAL: &[char] = &['h', 'l', 'w', 'b', 'e', '0', '$', 'x', 'D', 'd', 'w'];

proptest! {
    #[test]
    fn insert_mode_edits_follow_the_model(ops in proptest::collection::vec(op(), 0..40)) {
        let mut ed = LineEdit::default();
        let (mut cs, mut at) = (Vec::new(), 0);
        for op in &ops {
            match op {
                Op::Type(c) => ed.insert(*c),
                Op::Backspace => ed.backspace(),
                Op::Edit(k) => prop_assert!(ed.edit(*k), "{:?} is an editing key", k),
            }
            model(&mut cs, &mut at, op);
            let (before, after) = ed.split();
            prop_assert_eq!(before, cs[..at].iter().collect::<String>(), "after {:?}", op);
            prop_assert_eq!(after, cs[at..].iter().collect::<String>(), "after {:?}", op);
        }
    }

    /// In normal mode the cursor sits on a char (vim never puts it past the
    /// end), and `u` as often as there were changes gives the text back.
    #[test]
    fn normal_mode_keeps_the_cursor_on_a_char_and_undoes_every_change(
        start in proptest::collection::vec(proptest::sample::select(CHARS), 0..12),
        keys in proptest::collection::vec(proptest::sample::select(NORMAL), 0..30),
    ) {
        let start: String = start.into_iter().collect();
        let mut ed = LineEdit::default();
        ed.set(&start);
        ed.enter_normal();
        for k in &keys {
            ed.normal_key(Key::from(KeyCode::Char(*k)));
            prop_assert!(ed.is_normal(), "{} leaves normal mode", k);
            let (before, after) = ed.split();
            prop_assert!(
                after.is_empty() == ed.text().is_empty(),
                "cursor past the end after {}: {:?}|{:?}", k, before, after
            );
        }
        for _ in &keys {
            ed.normal_key(Key::from(KeyCode::Char('u')));
        }
        prop_assert_eq!(ed.text(), start);
    }
}
