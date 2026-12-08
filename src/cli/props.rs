//! `walk` on any command line: it never panics, and a command line written
//! from steps reads back as those steps, in order (S-65 §2.3).

use proptest::prelude::*;

use super::*;
use crate::options::{Kind, OPTIONS};

/// Text options: any value, even one that starts with `-` or `+`.
fn text_options() -> Vec<&'static str> {
    OPTIONS.iter().filter(|o| matches!(o.kind, Kind::Text)).map(|o| o.name).collect()
}

/// A step and the arguments that write it. A `--name value` comes in all
/// three spellings: `--a-b v`, `--a_b=v`, and a bare `--flag` for `true`.
fn step() -> impl Strategy<Value = (Step, Vec<String>)> {
    let text = (prop::sample::select(text_options()), any::<String>(), any::<bool>()).prop_map(
        |(name, value, eq)| {
            let flag = format!("--{}", name.replace('_', "-"));
            let args = match eq {
                true => vec![format!("--{name}={value}")],
                false => vec![flag, value.clone()],
            };
            (Step::Set { name: name.into(), value }, args)
        },
    );
    let count = (0usize..1000).prop_map(|n| {
        let step = Step::Set { name: "header".into(), value: n.to_string() };
        (step, vec!["--header".into(), n.to_string()])
    });
    let flag =
        Just((Step::Set { name: "mouse".into(), value: "true".into() }, vec!["--mouse".into()]));
    let pos =
        "[a-z0-9]{0,4}:?[0-9]{1,3}".prop_map(|p| (Step::Pos(p.clone()), vec![format!("+{p}")]));
    // a path: anything that doesn't start like an option or a position
    let open = any::<String>()
        .prop_filter("not an option", |p| !p.starts_with('-') && !p.starts_with('+') || p == "+")
        .prop_map(|p| (Step::Open(p.clone().into()), vec![p]));
    prop_oneof![text, count, flag, pos, open, Just((Step::Open("-".into()), vec!["-".into()]))]
}

fn walk_strings(args: &[String]) -> Result<Walk, String> {
    walk(std::iter::once("vdrs".to_string()).chain(args.iter().cloned()).map(OsString::from))
}

proptest! {
    #[test]
    fn any_command_line_reads_without_panicking(args in prop::collection::vec(any::<String>(), 0..8)) {
        let _ = walk_strings(&args);
    }

    #[test]
    fn written_steps_read_back_in_order(steps in prop::collection::vec(step(), 0..8)) {
        let args: Vec<String> = steps.iter().flat_map(|(_, a)| a.clone()).collect();
        let want: Vec<Step> = steps.into_iter().map(|(s, _)| s).collect();
        let got = walk_strings(&args).map_err(|e| TestCaseError::fail(format!("{e}: {args:?}")))?;
        prop_assert_eq!(got.steps, want, "{:?}", args);
        prop_assert_eq!(got.flags, ["vdrs"]);
    }

    #[test]
    fn after_a_double_dash_every_argument_is_a_file(args in prop::collection::vec(any::<String>(), 0..8)) {
        let line: Vec<String> = std::iter::once("--".to_string()).chain(args.iter().cloned()).collect();
        let got = walk_strings(&line).unwrap();
        let want: Vec<Step> = args.into_iter().map(|a| Step::Open(a.into())).collect();
        prop_assert_eq!(got.steps, want);
    }
}
