//! Tab completion in prompts (S-63 §5): what the word under the cursor can
//! become, by prompt and argument, and the menu that cycles through it.

use super::input::subsequence;

/// One completion: the text that replaces the word, and a dim note.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Candidate {
    pub text: String,
    pub note: String,
}

/// An open completion menu over the prompt text.
#[derive(Debug, Clone)]
pub(super) struct Menu {
    /// Byte offset in the prompt text where the completed word starts.
    pub start: usize,
    pub items: Vec<Candidate>,
    /// The item written into the line; `None` before the first `<Tab>` cycles.
    pub at: Option<usize>,
}

/// What the prompt's text holds, for the word under the cursor.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum Context {
    /// The `:` line: a command, then its arguments.
    Ex,
    /// A SQL expression: the word is the identifier before the cursor.
    Expr,
    /// A column name regex (`c`).
    ColumnRegex,
    /// Aggregator names split by blanks (`+`).
    Aggregators,
}

/// What completions draw from.
pub(super) struct Sources<'a> {
    /// Command names with their notes (keys).
    pub commands: Vec<Candidate>,
    /// The active sheet's columns with their type names.
    pub columns: &'a [(String, String)],
}

/// What argument kind each command takes (S-63 §5); `Column` otherwise.
#[derive(Debug, PartialEq)]
enum Kind {
    Command,
    Option,
    Path,
    Aggregator,
    Column,
    Expr,
}

fn arg_kind(cmd: &str, index: usize) -> Kind {
    match (cmd, index) {
        (_, 0) => Kind::Command,
        ("set", 1) => Kind::Option,
        (
            "open" | "save" | "w" | "write" | "tail" | "diff" | "source" | "export" | "save-all"
            | "mksession",
            1,
        ) => Kind::Path,
        ("aggregate", _) => Kind::Aggregator,
        ("derive" | "filter-expr" | "setexpr" | "sql", _) => Kind::Expr,
        _ => Kind::Column,
    }
}

/// The word before the cursor and its candidates, for `before` (the prompt
/// text up to the cursor). `None`: nothing to complete here.
pub(super) fn candidates(
    ctx: Context,
    before: &str,
    src: &Sources,
) -> Option<(usize, Vec<Candidate>)> {
    match ctx {
        Context::Expr => Some(expr_word(before, src.columns)),
        Context::ColumnRegex => {
            let items = src
                .columns
                .iter()
                .filter(|(n, _)| n.to_lowercase().starts_with(&before.to_lowercase()))
                .map(|(n, t)| Candidate { text: regex::escape(n), note: t.clone() })
                .collect();
            Some((0, items))
        }
        Context::Aggregators => {
            let start = before.rfind(char::is_whitespace).map_or(0, |i| i + 1);
            Some((start, aggregators("", &before[start..])))
        }
        Context::Ex => {
            let (start, index) = arg_start(before);
            let cmd = before.split_whitespace().next().unwrap_or_default();
            let word = &before[start..];
            let items = match arg_kind(cmd, index) {
                Kind::Command => {
                    let prefixed: Vec<Candidate> =
                        src.commands.iter().filter(|c| c.text.starts_with(word)).cloned().collect();
                    match prefixed.is_empty() {
                        false => prefixed,
                        true => src
                            .commands
                            .iter()
                            .filter(|c| subsequence(word, &c.text))
                            .cloned()
                            .collect(),
                    }
                }
                Kind::Option => crate::options::OPTIONS
                    .iter()
                    .filter(|o| o.name.starts_with(word))
                    .map(|o| Candidate { text: o.name.into(), note: o.help.into() })
                    .collect(),
                Kind::Aggregator => {
                    // `:aggregate sum,mean`: complete the name after the last comma
                    let (head, tail) = word.rsplit_once(',').map_or(("", word), |(h, t)| (h, t));
                    let head = if head.is_empty() { String::new() } else { format!("{head},") };
                    aggregators(&head, tail)
                }
                Kind::Path => paths(word),
                Kind::Expr => {
                    let (s, items) = expr_word(before, src.columns);
                    return Some((s, items));
                }
                Kind::Column => {
                    let bare = word.strip_prefix(['"', '\'']).unwrap_or(word).to_lowercase();
                    src.columns
                        .iter()
                        .filter(|(n, _)| n.to_lowercase().starts_with(&bare))
                        .map(|(n, t)| Candidate {
                            text: crate::action::quote_arg(n),
                            note: t.clone(),
                        })
                        .collect()
                }
            };
            Some((start, items))
        }
    }
}

/// The aggregators that start with `word`, each written after `head`.
fn aggregators(head: &str, word: &str) -> Vec<Candidate> {
    crate::sheet::AGGREGATORS
        .iter()
        .filter(|a| a.starts_with(word))
        .map(|a| Candidate { text: format!("{head}{a}"), note: crate::sheet::agg_help(a).into() })
        .collect()
}

/// Where the last argument of the `:` line starts, and its index (0: the
/// command). A quote opens an argument; blanks inside it don't end it.
fn arg_start(before: &str) -> (usize, usize) {
    let (mut start, mut tokens, mut in_token, mut quote) = (0, 0, false, None);
    for (i, c) in before.char_indices() {
        match quote {
            Some(q) if c == q => quote = None,
            Some(_) => {}
            None if c.is_whitespace() => in_token = false,
            None => {
                if !in_token {
                    (in_token, start, tokens) = (true, i, tokens + 1);
                }
                if matches!(c, '"' | '\'') {
                    quote = Some(c);
                }
            }
        }
    }
    match in_token {
        true => (start, tokens - 1),
        false => (before.len(), tokens),
    }
}

/// The SQL identifier before the cursor (or a `"` name being typed) and the
/// columns it can be; names that aren't plain identifiers get `"…"`.
fn expr_word(before: &str, columns: &[(String, String)]) -> (usize, Vec<Candidate>) {
    let ident = |c: char| c.is_alphanumeric() || c == '_';
    let quoted = before.rfind('"').filter(|q| before[..*q].matches('"').count().is_multiple_of(2));
    let start = match quoted {
        Some(q) => q,
        None => before
            .rfind(|c: char| !ident(c))
            .map_or(0, |i| i + before[i..].chars().next().map_or(1, char::len_utf8)),
    };
    let word = before[start..].trim_start_matches('"').to_lowercase();
    let items = columns
        .iter()
        .filter(|(n, _)| n.to_lowercase().starts_with(&word))
        .map(|(n, t)| {
            // a `"` typed asks for a quoted name
            let plain = quoted.is_none()
                && n.chars().next().is_some_and(|c| c.is_alphabetic() || c == '_')
                && n.chars().all(ident);
            let text = if plain { n.clone() } else { format!("\"{}\"", n.replace('"', "\"\"")) };
            Candidate { text, note: t.clone() }
        })
        .collect();
    (start, items)
}

/// Files and directories whose path starts with `word`; directories end in `/`.
fn paths(word: &str) -> Vec<Candidate> {
    let (dir, name) = match word.rfind('/') {
        Some(i) => (&word[..=i], &word[i + 1..]),
        None => ("", word),
    };
    let Ok(entries) = std::fs::read_dir(if dir.is_empty() { "." } else { dir }) else {
        return Vec::new();
    };
    let mut out: Vec<Candidate> = entries
        .filter_map(Result::ok)
        .filter_map(|e| {
            let n = e.file_name().to_string_lossy().into_owned();
            let shown = n.starts_with(name) && (name.starts_with('.') || !n.starts_with('.'));
            let is_dir = e.file_type().is_ok_and(|t| t.is_dir());
            shown.then(|| {
                let text = format!("{dir}{n}{}", if is_dir { "/" } else { "" });
                Candidate { text: crate::action::quote_arg(&text), note: String::new() }
            })
        })
        .collect();
    out.sort_by(|a, b| a.text.cmp(&b.text));
    out
}

/// The longest prefix every item's text shares.
pub(super) fn common_prefix(items: &[Candidate]) -> &str {
    let Some(first) = items.first() else { return "" };
    let n = items.iter().fold(first.text.len(), |n, c| {
        first.text.bytes().zip(c.text.bytes()).take(n).take_while(|(a, b)| a == b).count()
    });
    // stay on a char boundary
    let n = (0..=n).rev().find(|i| first.text.is_char_boundary(*i)).unwrap_or(0);
    &first.text[..n]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cols() -> Vec<(String, String)> {
        ["amount", "amt", "a b", "Name"].iter().map(|n| (n.to_string(), "str".into())).collect()
    }

    fn texts(c: Option<(usize, Vec<Candidate>)>) -> (usize, Vec<String>) {
        let (s, items) = c.unwrap();
        (s, items.into_iter().map(|c| c.text).collect())
    }

    #[test]
    fn ex_arguments_complete_by_command() {
        let cols = cols();
        let src = Sources {
            commands: vec![Candidate { text: "sort".into(), note: String::new() }],
            columns: &cols,
        };
        assert_eq!(texts(candidates(Context::Ex, "so", &src)), (0, vec!["sort".into()]));
        assert_eq!(
            texts(candidates(Context::Ex, "sort am", &src)),
            (5, vec!["amount".into(), "amt".into()])
        );
        assert_eq!(texts(candidates(Context::Ex, "sort \"a ", &src)), (5, vec!["\"a b\"".into()]));
        assert_eq!(texts(candidates(Context::Ex, "sort amt ", &src)).0, 9);
        assert_eq!(texts(candidates(Context::Ex, "sort na", &src)).1, ["Name"]);
        assert_eq!(
            texts(candidates(Context::Ex, "set disp_h", &src)).1,
            ["disp_header_rule", "disp_hints"]
        );
        assert_eq!(
            texts(candidates(Context::Ex, "aggregate sum,me", &src)).1,
            ["sum,mean", "sum,median"]
        );
        assert_eq!(
            texts(candidates(Context::Ex, "derive x = am", &src)),
            (11, vec!["amount".into(), "amt".into()])
        );
    }

    #[test]
    fn aggregator_prompt_completes_the_last_name() {
        let src = Sources { commands: Vec::new(), columns: &[] };
        let got = candidates(Context::Aggregators, "sum m", &src).unwrap();
        assert_eq!(got.0, 4);
        let names: Vec<&str> = got.1.iter().map(|c| c.text.as_str()).collect();
        assert_eq!(names, ["mean", "median", "mode", "min", "max"]);
        assert_eq!(got.1[0].note, "mean of the values");
        assert_eq!(texts(candidates(Context::Aggregators, "", &src)).1.len(), 10);
    }

    #[test]
    fn expressions_quote_names_that_are_not_identifiers() {
        let cols = cols();
        assert_eq!(
            texts(Some(expr_word("amt * a", &cols))),
            (6, vec!["amount".into(), "amt".into(), "\"a b\"".into()])
        );
        assert_eq!(
            texts(Some(expr_word("\"a", &cols))),
            (0, vec!["\"amount\"".into(), "\"amt\"".into(), "\"a b\"".into()])
        );
        assert_eq!(texts(Some(expr_word("upper(na", &cols))), (6, vec!["Name".into()]));
    }

    #[test]
    fn paths_list_the_typed_directory() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("data.csv"), "").unwrap();
        std::fs::create_dir(dir.path().join("dates")).unwrap();
        std::fs::write(dir.path().join(".hidden"), "").unwrap();
        let base = format!("{}/", dir.path().display());
        let got: Vec<String> = paths(&format!("{base}da")).into_iter().map(|c| c.text).collect();
        assert_eq!(got, [format!("{base}data.csv"), format!("{base}dates/")]);
        assert!(paths(&base).iter().all(|c| !c.text.contains(".hidden")));
    }

    #[test]
    fn common_prefix_of_texts() {
        let c = |t: &str| Candidate { text: t.into(), note: String::new() };
        assert_eq!(common_prefix(&[c("unselect-all"), c("unselect-row")]), "unselect-");
        assert_eq!(common_prefix(&[]), "");
    }
}
