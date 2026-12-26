//! The ex parser on any line a user can type: no panic, and what it reads
//! writes back (`Action::to_ex`) to a line that reads the same. S-57 checks
//! the other way round, from generated actions.

use proptest::prelude::*;

use super::*;

/// Argument pieces that break word splitting, quoting, ranges and numbers.
const HARD: &[&str] = &[
    " ",
    "  ",
    "\t",
    "\"",
    "'",
    "\\",
    "#",
    ",",
    "=",
    "-",
    "--",
    "+",
    "|",
    "/",
    "%",
    "$1",
    "\\1",
    "0",
    "-1",
    "99999999999999999999",
    "1e3",
    "a b",
    "x",
    "名",
    "e\u{301}",
    "👍🏽",
    "\u{a0}",
];

/// `:` maybe, a command name, then pieces.
fn line() -> impl Strategy<Value = String> {
    let names: Vec<String> = command_names();
    let piece = prop_oneof![
        3 => proptest::sample::select(HARD).prop_map(String::from),
        2 => "[a-z_]{1,6}",
        1 => "\\PC{1,4}",
    ];
    (any::<bool>(), proptest::sample::select(names), proptest::collection::vec(piece, 0..6))
        .prop_map(|(colon, name, pieces)| {
            let args = pieces.concat();
            format!("{}{name} {args}", if colon { ":" } else { "" })
        })
}

proptest! {
    #[test]
    fn any_line_parses_without_panicking(s in "\\PC{0,24}") {
        let _ = parse(&s);
    }

    #[test]
    fn a_parsed_action_writes_back_to_a_line_that_reads_the_same(l in line()) {
        let Ok(actions) = parse(&l) else { return Ok(()) };
        for a in actions {
            let Some(back) = a.to_ex() else { continue };
            prop_assert_eq!(parse(&back).ok(), Some(vec![a.clone()]), "{:?} wrote {:?}", l, back);
        }
    }
}

/// A macro or session writes a named action with `to_ex`, mostly its name:
/// a built-in command of that name must not shadow it.
#[test]
fn every_named_action_reads_back_from_its_ex_line() {
    let bad: Vec<String> = Action::NAMED
        .iter()
        .filter(|(_, a)| a.effect() != Effect::Input) // prompt keys, not commands
        .map(|(_, a)| (a, a.to_ex().unwrap()))
        .filter(|(a, l)| parse(l).ok() != Some(vec![(*a).clone()]))
        .map(|(a, l)| format!(":{l} reads as {:?}, not {a:?}", parse(&l)))
        .collect();
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}
