//! Completion over any prompt text: no panic, and the word starts on a
//! char boundary at or before the cursor.

use proptest::prelude::*;

use super::{Candidate, Command, Context, Sources, candidates};

/// Blanks of 1 to 3 bytes, quotes and signs: the edges of word splitting.
const HARD: &[&str] = &[" ", "\u{a0}", "\u{3000}", "\t", "\"", "'", ",", "-", "+", "é", "名", "👍🏽"];

/// A command name, then blanks, words and hard characters. No `/` or `~`:
/// path completion reads only the working directory.
fn line() -> impl Strategy<Value = String> {
    let names: Vec<&str> =
        crate::exline::SIGNATURES.iter().flat_map(|s| s.names).copied().collect();
    let piece = prop_oneof![
        proptest::sample::select(HARD).prop_map(String::from),
        "[a-z_]{1,5}",
        "\\PC{1,4}",
    ];
    (proptest::sample::select(names), proptest::collection::vec(piece, 0..6))
        .prop_map(|(name, pieces)| format!("{name}{}", pieces.concat()).replace(['/', '~'], "x"))
}

fn context() -> impl Strategy<Value = Context> {
    prop_oneof![
        Just(Context::Ex),
        Just(Context::Expr),
        Just(Context::ColumnRegex),
        Just(Context::Aggregators),
        Just(Context::Values { regex: false }),
        Just(Context::Values { regex: true }),
        Just(Context::CurrentName),
    ]
}

proptest! {
    #[test]
    fn any_text_completes_from_a_char_boundary(ctx in context(), before in line()) {
        let cols = vec![
            ("amt".to_string(), "int".to_string()),
            ("名前 x".to_string(), "str".to_string()),
        ];
        let src = Sources {
            commands: vec![Command {
                item: Candidate { text: "sort".into(), note: String::new() },
                about: "order the rows".into(),
            }],
            columns: &cols,
            values: vec!["a b".into(), "é".into()],
            current: Some("amt".into()),
            ..Default::default()
        };
        if let Some((start, _)) = candidates(ctx, &before, &src) {
            prop_assert!(start <= before.len(), "{start} past {before:?}");
            prop_assert!(before.is_char_boundary(start), "{start} in {before:?}");
        }
    }
}
