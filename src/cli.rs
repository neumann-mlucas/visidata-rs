//! The command line in order (S-65 §2.3): options, cursor positions and files
//! as vdrs reads them, left to right. clap parses only the flags, because it
//! can't keep options in their place among the paths.

use std::ffi::OsString;

/// One argument in its place.
#[derive(Debug, Clone, PartialEq)]
pub enum Step {
    /// `--name value`: the value is checked as `:set` checks it.
    Set { name: String, value: String },
    /// `+row` or `+col:row`: the cursor in the file named just before.
    Pos(String),
    /// A path, or `-` for stdin.
    Open(OsString),
}

/// `argv` split in two: the steps in order, and the flags for clap (the
/// program name first).
#[derive(Debug, Default, PartialEq)]
pub struct Walk {
    pub steps: Vec<Step>,
    /// `name=value` after `-p FILE`: what replaces `{name}` in the log.
    pub values: Vec<(String, String)>,
    pub flags: Vec<OsString>,
}

/// clap's flags, and whether each takes the next argument.
const FLAGS: &[(&str, bool)] = &[
    ("-f", true),
    ("--format", true),
    ("-S", true),
    ("--session", true),
    ("-p", true),
    ("--play", true),
    ("--headless", false),
    ("--head", true),
    ("-N", false),
    ("--nothing", false),
    ("-b", false),
    ("--batch", false),
    ("-o", true),
    ("--output", true),
    ("-c", true),
    ("--config", true),
    ("--listen", false),
    ("--allow-exec", false),
    ("--server", true),
    ("-h", false),
    ("--help", false),
    ("-V", false),
    ("--version", false),
];

/// Split `args` (the program name first). An unknown `--name` is an error
/// that names the closest option: vdrs has no plugin that defines an option
/// later, so it is a typo.
pub fn walk(args: impl IntoIterator<Item = OsString>) -> Result<Walk, String> {
    let mut args = args.into_iter();
    let mut w = Walk { flags: args.next().into_iter().collect(), ..Walk::default() };
    let mut only_paths = false;
    let mut play = false;
    while let Some(arg) = args.next() {
        let text = arg.to_string_lossy().into_owned();
        if only_paths {
            w.steps.push(Step::Open(arg));
            continue;
        }
        let flag = text.split_once('=').map_or(text.as_str(), |(f, _)| f);
        match text.as_str() {
            "--" => only_paths = true,
            // vd's global and sheet-only switches: reading in order gives -g's result
            "-g" | "-n" => {}
            // the client's own arguments: a method and its parameters
            "--remote" => {
                w.flags.push(arg);
                w.flags.extend(args.by_ref());
            }
            "-d" => {
                let value = args.next().ok_or("-d needs a value")?;
                w.steps.push(set("delimiter", &value.to_string_lossy())?);
            }
            "-w" => {
                let value = args.next().ok_or("-w needs a value")?;
                w.steps.push(set("replay_wait", &value.to_string_lossy())?);
            }
            _ if let Some(&(_, takes)) = FLAGS.iter().find(|(f, _)| *f == flag) => {
                play |= matches!(flag, "-p" | "--play");
                w.flags.push(arg);
                if takes && flag == text {
                    w.flags.extend(args.next());
                }
            }
            t if t.starts_with("--") => {
                let (name, value) = match t[2..].split_once('=') {
                    Some((n, v)) => (n.replace('-', "_"), Some(v.to_string())),
                    None => (t[2..].replace('-', "_"), None),
                };
                let Some(o) = crate::options::find(&name) else {
                    let hint = closest(&name).map_or(String::new(), |c| {
                        format!("; did you mean --{}?", c.replace('_', "-"))
                    });
                    return Err(format!("unknown option --{}{hint}", &t[2..]));
                };
                let value = match (value, o.kind) {
                    (Some(v), _) => v,
                    (None, crate::options::Kind::Bool) => "true".into(),
                    (None, _) => args
                        .next()
                        .ok_or_else(|| format!("--{} needs a value", &t[2..]))?
                        .to_string_lossy()
                        .into_owned(),
                };
                w.steps.push(set(&name, &value)?);
            }
            t if t.starts_with('+') && t.len() > 1 => w.steps.push(Step::Pos(t[1..].into())),
            // `-x`: clap names it in its error
            t if t.starts_with('-') && t != "-" => w.flags.push(arg),
            t => match t.split_once('=') {
                Some((name, value)) if play => w.values.push((name.into(), value.into())),
                _ => w.steps.push(Step::Open(arg)),
            },
        }
    }
    Ok(w)
}

fn set(name: &str, value: &str) -> Result<Step, String> {
    let value = crate::options::check(name, value).map_err(|e| format!("--{name}: {e}"))?;
    Ok(Step::Set { name: name.into(), value })
}

/// The option nearest `name`: one that starts with it, else the fewest edits
/// (at most a third of the name, and 2 at least).
fn closest(name: &str) -> Option<&'static str> {
    let names = crate::options::OPTIONS.iter().map(|o| o.name);
    if let Some(n) = names.clone().find(|n| n.starts_with(name) && !name.is_empty()) {
        return Some(n);
    }
    let most = (name.chars().count() / 3).max(2);
    names.map(|n| (edits(name, n), n)).filter(|(d, _)| *d <= most).min().map(|(_, n)| n)
}

/// Levenshtein distance in characters.
fn edits(a: &str, b: &str) -> usize {
    let b: Vec<char> = b.chars().collect();
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.chars().enumerate() {
        let mut prev = row[0];
        row[0] = i + 1;
        for (j, cb) in b.iter().enumerate() {
            let cur = row[j + 1];
            row[j + 1] = (prev + usize::from(ca != *cb)).min(row[j] + 1).min(cur + 1);
            prev = cur;
        }
    }
    row[b.len()]
}

#[cfg(test)]
mod props;

#[cfg(test)]
mod tests {
    use super::*;

    fn w(args: &[&str]) -> Result<Walk, String> {
        walk(std::iter::once("vdrs").chain(args.iter().copied()).map(OsString::from))
    }

    fn s(name: &str, value: &str) -> Step {
        Step::Set { name: name.into(), value: value.into() }
    }

    fn open(p: &str) -> Step {
        Step::Open(p.into())
    }

    /// `--remote` takes the rest of the line; `--listen` takes no word.
    #[test]
    fn the_agent_socket_flags() {
        let walk = w(&["--listen", "a.csv", "--listen=/tmp/s", "--allow-exec"]).unwrap();
        assert_eq!(walk.steps, [open("a.csv")]);
        assert_eq!(walk.flags[1..], ["--listen", "--listen=/tmp/s", "--allow-exec"]);
        let walk = w(&["--server", "s", "--remote", "rows", "{\"limit\": 1}"]).unwrap();
        assert_eq!(walk.steps, []);
        assert_eq!(walk.flags[1..], ["--server", "s", "--remote", "rows", "{\"limit\": 1}"]);
    }

    #[test]
    fn options_keep_their_place_among_files() {
        let got = w(&["--header", "0", "a.csv", "--header=2", "b.csv", "+3", "--mouse"]).unwrap();
        let want = [s("header", "0"), open("a.csv"), s("header", "2"), open("b.csv")];
        assert_eq!(got.steps[..4], want);
        assert_eq!(got.steps[4..], [Step::Pos("3".into()), s("mouse", "true")]);
        assert_eq!(got.flags, ["vdrs"]);
    }

    #[test]
    fn dashes_bools_flags_and_the_end_of_options() {
        let got = w(&["--disp-hints=false", "-g", "-f", "csv", "--head", "3", "-", "--", "--x"]);
        let got = got.unwrap();
        assert_eq!(got.steps, [s("disp_hints", "false"), open("-"), open("--x")]);
        assert_eq!(got.flags, ["vdrs", "-f", "csv", "--head", "3"]);
        // a non-bool option takes the next argument, even one with a dash
        assert_eq!(w(&["--name-joiner", "-"]).unwrap().steps, [s("name_joiner", "-")]);
        assert_eq!(w(&["--format=tsv", "-x"]).unwrap().flags, ["vdrs", "--format=tsv", "-x"]);
    }

    #[test]
    fn values_come_after_play() {
        let got = w(&["a=1.csv", "-w", "0.5", "-p", "x.vdj", "n=a=b", "b.csv", "--", "c=2.csv"]);
        let got = got.unwrap();
        let steps = [open("a=1.csv"), s("replay_wait", "0.5"), open("b.csv"), open("c=2.csv")];
        assert_eq!(got.steps, steps);
        assert_eq!(got.values, [("n".to_string(), "a=b".to_string())]);
        assert_eq!(got.flags, ["vdrs", "-p", "x.vdj"]);
        let e = w(&["-w", "-1"]).unwrap_err();
        assert_eq!(e, "--replay_wait: replay_wait is seconds, 0 or more (got \"-1\")");
    }

    #[test]
    fn unknown_and_bad_options_say_why() {
        assert_eq!(
            w(&["--hedder", "0"]).unwrap_err(),
            "unknown option --hedder; did you mean --header?"
        );
        assert_eq!(w(&["--mous"]).unwrap_err(), "unknown option --mous; did you mean --mouse?");
        assert_eq!(w(&["--zzzzzz"]).unwrap_err(), "unknown option --zzzzzz");
        assert_eq!(
            w(&["--header", "x"]).unwrap_err(),
            "--header: header is a count, 0 or more (got \"x\")"
        );
        assert_eq!(w(&["--header"]).unwrap_err(), "--header needs a value");
        assert_eq!(w(&["-d"]).unwrap_err(), "-d needs a value");
    }
}
