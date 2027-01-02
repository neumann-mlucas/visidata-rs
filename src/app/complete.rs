//! Tab completion in prompts (S-63 §5): what the word under the cursor can
//! become, by prompt and argument, and the menu that cycles through it.

use super::input::subsequence;
use crate::exline::Arg;
use crate::plugins::ArgSpec;

/// One completion: the text that replaces the word, and a dim note.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Candidate {
    pub text: String,
    pub note: String,
}

/// A command `:` takes: its menu line, and all that is known of it.
#[derive(Debug, Clone)]
pub(super) struct Command {
    pub item: Candidate,
    /// The whole description, for a search by meaning.
    pub about: String,
}

/// What a value list was taken from: the sheet, its state and the column.
pub(super) type ValuesKey = (crate::sheet::SheetId, crate::sheet::ScanStamp, String);

/// The values of a column for completion (S-66 §4).
pub(super) struct ColumnValues {
    pub key: ValuesKey,
    /// Most frequent first, at most [`VALUES_MAX`].
    pub items: Vec<String>,
    /// From the view's first `VALUES_ROWS` rows; `false`: from the loaded
    /// window, until the job lands.
    pub full: bool,
}

/// Values a completion lists, at most.
pub(super) const VALUES_MAX: u32 = 200;

/// Rows of the view the values job counts. A column of 10M distinct values
/// took 2 GB and seconds to count whole; the most frequent values show in a
/// sample, and the menu lists only `VALUES_MAX` of them.
pub(super) const VALUES_ROWS: u32 = 100_000;

/// An open completion menu over the prompt text.
#[derive(Debug, Clone)]
pub(super) struct Menu {
    /// Byte offset in the prompt text where the completed word starts.
    pub start: usize,
    pub items: Vec<Candidate>,
    /// A dim line above the items, e.g. `(first 1024 rows)`.
    pub title: Option<String>,
    /// The item written into the line; `None` before the first `<Tab>` cycles.
    pub at: Option<usize>,
    /// It opened as a command name was typed, not on `<Tab>` (S-114).
    pub auto: bool,
}

impl Menu {
    /// Writes the next item into `line`, or with `back` the one before.
    pub fn step(&mut self, line: &mut crate::lineedit::LineEdit, back: bool) {
        let n = self.items.len();
        let at = match (self.at, back) {
            (None, false) => 0,
            (None, true) => n - 1,
            (Some(i), false) => (i + 1) % n,
            (Some(i), true) => (i + n - 1) % n,
        };
        self.at = Some(at);
        let text = format!("{}{}", &line.text()[..self.start], self.items[at].text);
        line.set(&text);
    }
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
    /// A file path (`D`).
    Path,
    /// A value of the column (`e`, `ge`, `/`, `|`): the whole text is the
    /// word. `regex`: each value is escaped.
    Values { regex: bool },
    /// A new name for the current column (`^`): the current one.
    CurrentName,
}

/// A Lua command's argument: (command, word, index) → its source.
type LuaArgFn<'a> = dyn Fn(&str, &str, usize) -> Option<ArgSpec> + 'a;

/// What completions draw from.
pub(super) struct Sources<'a> {
    pub commands: Vec<Command>,
    /// The active sheet's columns with their type names.
    pub columns: &'a [(String, String)],
    /// The sheets on the stack, by name.
    pub sheets: Vec<String>,
    /// The column's values, most frequent first.
    pub values: Vec<String>,
    /// The current column's name.
    pub current: Option<String>,
    /// Aggregators a Lua config registered, with their help.
    pub lua_aggregators: Vec<Candidate>,
    /// An option's current value.
    pub option_value: Box<dyn Fn(&str) -> String + 'a>,
    /// The names option `theme` takes; read only when a `theme` value completes.
    pub colorschemes: Box<dyn Fn() -> Vec<String> + 'a>,
    /// A Lua command's argument `index` (1-based) with `word` typed: `None`
    /// when the command describes no arguments.
    pub lua_arg: Box<LuaArgFn<'a>>,
}

impl Default for Sources<'_> {
    fn default() -> Self {
        Sources {
            commands: Vec::new(),
            columns: &[],
            sheets: Vec::new(),
            values: Vec::new(),
            current: None,
            lua_aggregators: Vec::new(),
            option_value: Box::new(|_| String::new()),
            colorschemes: Box::new(Vec::new),
            lua_arg: Box::new(|_, _, _| None),
        }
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
            let word = before.rsplit(char::is_whitespace).next().unwrap_or_default();
            let start = before.len() - word.len();
            Some((start, aggregators("", word, &src.lua_aggregators)))
        }
        Context::Path => Some((0, paths(before, false))),
        Context::Values { regex } => Some((0, values(before, &src.values, regex, false))),
        Context::CurrentName => {
            let items = src.current.iter().filter(|c| c.starts_with(before));
            Some((0, items.map(|c| Candidate { text: c.clone(), note: String::new() }).collect()))
        }
        Context::Ex => {
            let (start, index) = arg_start(before);
            let cmd = before.split_whitespace().next().unwrap_or_default();
            let word = &before[start..];
            if index == 0 {
                let named = named_commands(&src.commands, word);
                let found = match named.is_empty() {
                    false => named,
                    true => described_commands(&src.commands, word),
                };
                return Some((start, found));
            }
            // a built-in's argument kinds (S-66 §3); an action takes none; a Lua
            // command's as it describes them, else columns
            let arg = match crate::exline::signature(cmd) {
                Some(s) if !s.named.is_empty() => return named_items(s, before, start, src),
                Some(s) => s.arg(index)?,
                None if crate::action::Action::from_name(cmd).is_some() => return None,
                None => match (src.lua_arg)(cmd, word, index) {
                    None => Arg::Column,
                    Some(ArgSpec::Kind(a)) => a,
                    Some(ArgSpec::Words(ws)) => {
                        let ws = ws.into_iter().filter(|w| w.starts_with(word));
                        let items = ws.map(|text| Candidate { text, note: String::new() });
                        return Some((start, items.collect()));
                    }
                    Some(ArgSpec::Given(items)) => {
                        let items = items.into_iter().map(|(text, note)| Candidate { text, note });
                        return Some((start, items.collect()));
                    }
                },
            };
            if arg == Arg::Expr {
                return Some(expr_word(before, src.columns));
            }
            if arg == Arg::Values {
                // `:edit` and `:setcol` take the rest of the line
                let (_, rest) = before.split_once(char::is_whitespace)?;
                let start = before.len() - rest.len();
                return Some((start, values(rest, &src.values, false, true)));
            }
            let prev = before[..start].split_whitespace().nth(index - 1).unwrap_or_default();
            Some((start, arg_items(arg, word, prev, src)?))
        }
    }
}

/// The candidates of an argument of a command with named parameters (S-85),
/// the word at `start` of `before`: a positional parameter's kind while one is
/// unbound and no named argument came before; after `name=`, that
/// parameter's kind; else the names not given yet, each with `=`.
fn named_items(
    sig: &crate::exline::Signature,
    before: &str,
    start: usize,
    src: &Sources,
) -> Option<(usize, Vec<Candidate>)> {
    let word = &before[start..];
    let given: Vec<&str> = before[..start].split_whitespace().skip(1).collect();
    let names: Vec<&str> = given.iter().filter_map(|t| crate::exline::arg_name(t)).collect();
    if let Some(name) = crate::exline::arg_name(word) {
        let value_at = start + name.len() + 1;
        let kind = sig.named_kind(name)?;
        return Some((value_at, arg_items(kind, &before[value_at..], "", src)?));
    }
    let positional = given.len() - names.len();
    let free = sig.named.iter().filter(|(n, _)| !names.contains(n) && n.starts_with(word));
    let free = free.map(|(n, _)| Candidate { text: format!("{n}="), note: String::new() });
    // a last `Rest` parameter: its kind for every later token, and the names
    if names.is_empty()
        && let Some(Arg::Rest(kind)) = sig.args.last()
        && positional + 1 >= sig.args.len()
    {
        let items = arg_items(**kind, word, "", src).unwrap_or_default();
        return Some((start, items.into_iter().chain(free).collect()));
    }
    if names.is_empty() && positional < sig.args.len() {
        return Some((start, arg_items(sig.args[positional], word, "", src)?));
    }
    Some((start, free.collect()))
}

/// The candidates of an argument of kind `arg` for `word`; `prev` is the
/// argument before it. `None`: the kind has nothing to offer.
fn arg_items(arg: Arg, word: &str, prev: &str, src: &Sources) -> Option<Vec<Candidate>> {
    let words = |ws: &[&str]| -> Vec<Candidate> {
        ws.iter()
            .filter(|w| w.starts_with(word))
            .map(|w| Candidate { text: w.to_string(), note: String::new() })
            .collect()
    };
    let sheets = |word: &str| -> Vec<Candidate> {
        let names = src.sheets.iter().filter(|n| n.starts_with(word));
        names
            .map(|n| Candidate { text: crate::action::quote_arg(n), note: "sheet".into() })
            .collect()
    };
    Some(match arg {
        Arg::Column => {
            // `:sort -am`: the sign stays
            let n = usize::from(word.starts_with(['+', '-']));
            columns(&word[..n], &word[n..], src.columns)
        }
        Arg::Columns => {
            let (head, tail) = word.rsplit_once(',').map_or(("", word), |(h, t)| (h, t));
            let head = if head.is_empty() { String::new() } else { format!("{head},") };
            columns(&head, tail, src.columns)
        }
        Arg::Path => paths(word, true),
        Arg::Sheet => sheets(word),
        Arg::Source => sheets(word).into_iter().chain(paths(word, true)).collect(),
        Arg::OptionName => crate::options::OPTIONS
            .iter()
            .filter(|o| o.name.starts_with(word))
            .map(|o| Candidate { text: o.name.into(), note: o.help.into() })
            .collect(),
        Arg::OptionValue => {
            let o = crate::options::OPTIONS.iter().find(|o| o.name == prev)?;
            match o.kind {
                crate::options::Kind::Bool => words(&["true", "false"]),
                crate::options::Kind::Choice(cs) => words(cs),
                crate::options::Kind::Theme => {
                    let names = (src.colorschemes)();
                    words(&names.iter().map(String::as_str).collect::<Vec<_>>())
                }
                _ => {
                    let text = crate::action::quote_arg(&(src.option_value)(prev));
                    vec![Candidate { text, note: "now".into() }]
                }
            }
        }
        Arg::Aggregator => aggregators("", word, &src.lua_aggregators),
        Arg::ColumnAggregator => crate::sheet::AddcolAgg::named()
            .map(|a| Candidate { text: a.to_string(), note: a.help().into() })
            .filter(|c| c.text.starts_with(word))
            .collect(),
        Arg::OneOf(ws) => words(ws),
        Arg::Pairs(keys) => match word.split_once('=') {
            Some((k, col)) => columns(&format!("{k}="), col, src.columns),
            None => keys
                .iter()
                .filter(|k| k.starts_with(word))
                .map(|k| Candidate { text: format!("{k}="), note: String::new() })
                .collect(),
        },
        Arg::Expr | Arg::Values | Arg::Number | Arg::Text | Arg::Rest(_) => return None,
    })
}

/// The values that start with `word`; `regex`: escaped, and `word` is
/// escaped text; `quote`: as an ex argument, `word` maybe opening a quote.
fn values(word: &str, all: &[String], regex: bool, quote: bool) -> Vec<Candidate> {
    let bare = match quote {
        true => word.strip_prefix(['"', '\'']).unwrap_or(word),
        false => word,
    };
    let item = |v: &String| {
        let (text, hit) = match (regex, quote) {
            (true, _) => {
                let t = regex::escape(v);
                let hit = t.starts_with(word);
                (t, hit)
            }
            (false, true) => (crate::action::quote_arg(v), v.starts_with(bare)),
            (false, false) => (v.clone(), v.starts_with(word)),
        };
        hit.then_some(Candidate { text, note: String::new() })
    };
    all.iter().filter_map(item).collect()
}

/// The commands whose names start with `word`.
fn named_commands(all: &[Command], word: &str) -> Vec<Candidate> {
    all.iter().filter(|c| c.item.text.starts_with(word)).map(|c| c.item.clone()).collect()
}

/// Letters a word needs before descriptions are searched: two fit too many.
const MEANING_MIN: usize = 3;

/// Words people type for what the descriptions call something else.
const SYNONYMS: &[(&str, &str)] = &[
    ("average", "aggregat"),
    ("calculate", "derive"),
    ("chart", "bar"),
    ("chart", "plot"),
    ("compute", "derive"),
    ("convert", "type"),
    ("count", "freq"),
    ("exit", "quit"),
    ("export", "save"),
    ("find", "search"),
    ("formula", "derive"),
    ("graph", "plot"),
    ("group", "freq"),
    ("load", "open"),
    ("mean", "aggregat"),
    ("merge", "join"),
    ("remove", "delete"),
    ("replace", "subst"),
    ("reverse", "sort-desc"),
    ("sample", "random"),
    ("statistics", "describe"),
    ("summary", "describe"),
    ("swap", "transpose"),
    ("unique", "dedupe"),
    ("unique", "distinct"),
];

/// The commands that `word` describes and whose names don't start with it
/// (S-114): a word of the name, of the menu note, then of the whole text
/// starts with it. If there is none, the names with its letters in order.
fn described_commands(all: &[Command], word: &str) -> Vec<Candidate> {
    // `named_commands` has those: it takes the case as it is typed
    let rest = || all.iter().filter(|c| !c.item.text.starts_with(word));
    let word = word.to_lowercase();
    let starts = |text: &str, word: &str| {
        let text = text.to_lowercase();
        text.match_indices(word).any(|(i, _)| !text[..i].ends_with(|c: char| c.is_alphanumeric()))
    };
    let mut found: Vec<(usize, &Command)> = Vec::new();
    if word.chars().count() >= MEANING_MIN {
        let same = SYNONYMS.iter().filter(|(w, _)| w.starts_with(&word)).map(|(_, s)| *s);
        let words: Vec<&str> = std::iter::once(word.as_str()).chain(same).collect();
        found = rest()
            .filter_map(|c| {
                let in_any = |text: &str| words.iter().any(|w| starts(text, w));
                let place = [&c.item.text, &c.item.note, &c.about];
                place.iter().position(|t| in_any(t)).map(|rank| (rank, c))
            })
            .collect();
        found.sort_by_key(|(rank, _)| *rank); // stable: by name within a rank
    }
    if found.is_empty() {
        found = rest().filter(|c| subsequence(&word, &c.item.text)).map(|c| (0, c)).collect();
    }
    found.into_iter().map(|(_, c)| c.item.clone()).collect()
}

/// What the `:` line lists while a name is typed (S-114): the names that
/// start with `word`, then the commands it describes.
pub(super) fn command_menu(all: &[Command], word: &str) -> Vec<Candidate> {
    let mut items = named_commands(all, word);
    if items.is_empty() || word.chars().count() >= MEANING_MIN {
        items.extend(described_commands(all, word));
    }
    items
}

/// Columns whose names start with `word` (any case), quoted as ex arguments,
/// each written after `head`.
fn columns(head: &str, word: &str, all: &[(String, String)]) -> Vec<Candidate> {
    let bare = word.strip_prefix(['"', '\'']).unwrap_or(word).to_lowercase();
    all.iter()
        .filter(|(n, _)| n.to_lowercase().starts_with(&bare))
        .map(|(n, t)| Candidate {
            text: format!("{head}{}", crate::action::quote_arg(n)),
            note: t.clone(),
        })
        .collect()
}

/// The aggregators that start with `word`, each written after `head`: the
/// built-in ones, then `lua` (a config's, with their help).
fn aggregators(head: &str, word: &str, lua: &[Candidate]) -> Vec<Candidate> {
    let builtin = crate::sheet::Agg::NAMED
        .iter()
        .map(|a| Candidate { text: a.to_string(), note: a.help().into() });
    builtin
        .chain(lua.iter().cloned())
        .filter(|c| c.text.starts_with(word))
        .map(|c| Candidate { text: format!("{head}{}", c.text), ..c })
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
            let text = if plain { n.clone() } else { crate::duckdb::ident(n) };
            Candidate { text, note: t.clone() }
        })
        .collect();
    (start, items)
}

/// Files and directories whose path starts with `word`; directories end in `/`.
/// `quoted`: as an ex argument, quoted when it needs to be.
fn paths(word: &str, quoted: bool) -> Vec<Candidate> {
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
                let text = if quoted { crate::action::quote_arg(&text) } else { text };
                Candidate { text, note: String::new() }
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
mod props;

#[cfg(test)]
mod tests {
    use super::*;

    fn cols() -> Vec<(String, String)> {
        ["amount", "amt", "a b", "Name"].iter().map(|n| (n.to_string(), "str".into())).collect()
    }

    fn command(name: &str, note: &str, about: &str) -> Command {
        let item = Candidate { text: name.into(), note: note.into() };
        Command { item, about: about.into() }
    }

    /// S-114: names come first, then names with the word inside, then notes,
    /// then the rest of the text; letters in order only when nothing else fits.
    #[test]
    fn commands_match_by_meaning() {
        let all = [
            command("addcol-sum", "add a column", "add a column; the mean too"),
            command("describe", "column statistics: mean", ""),
            command("mean-of", "", ""),
            command("set-mean", "", ""),
        ];
        let found = |w: &str| -> Vec<String> {
            command_menu(&all, w).into_iter().map(|c| c.text).collect()
        };
        assert_eq!(found("mean"), ["mean-of", "set-mean", "describe", "addcol-sum"]);
        assert_eq!(found("MEAN"), found("mean"));
        assert_eq!(found("tat"), Vec::<String>::new(), "only from the start of a word");
        assert_eq!(found("acs"), ["addcol-sum"]);
        assert_eq!(found("d"), ["describe"], "one letter searches names only");
    }

    fn texts(c: Option<(usize, Vec<Candidate>)>) -> (usize, Vec<String>) {
        let (s, items) = c.unwrap();
        (s, items.into_iter().map(|c| c.text).collect())
    }

    #[test]
    fn a_wide_blank_before_the_word_does_not_panic() {
        let cols = cols();
        let src = Sources { columns: &cols, ..Default::default() };
        // U+00A0 (2 bytes) and U+3000 (3 bytes) count as blanks
        for blank in ['\u{a0}', '\u{3000}'] {
            let line = format!("sum{blank}m");
            let (start, _) = candidates(Context::Aggregators, &line, &src).unwrap();
            assert_eq!(&line[start..], "m");
            let line = format!("edit{blank}x");
            let (start, _) = candidates(Context::Ex, &line, &src).unwrap();
            assert_eq!(&line[start..], "x");
        }
    }

    #[test]
    fn ex_arguments_complete_by_command() {
        let cols = cols();
        let src = Sources {
            commands: vec![command("sort", "", "")],
            columns: &cols,
            sheets: vec!["orders".into()],
            option_value: Box::new(|_| "40".into()),
            ..Default::default()
        };
        assert_eq!(texts(candidates(Context::Ex, "so", &src)), (0, vec!["sort".into()]));
        assert_eq!(
            texts(candidates(Context::Ex, "sort am", &src)),
            (5, vec!["amount".into(), "amt".into()])
        );
        assert_eq!(texts(candidates(Context::Ex, "sort \"a ", &src)), (5, vec!["\"a b\"".into()]));
        assert!(candidates(Context::Ex, "sort amt ", &src).is_none(), ":sort takes one column");
        assert_eq!(texts(candidates(Context::Ex, "order amt ", &src)).0, 10);
        assert_eq!(texts(candidates(Context::Ex, "sort na", &src)).1, ["Name"]);
        assert_eq!(
            texts(candidates(Context::Ex, "set disp_h", &src)).1,
            ["disp_header_rule", "disp_hints"]
        );
        // `:aggregate` takes names split by blanks, as `+` does
        assert_eq!(
            texts(candidates(Context::Ex, "aggregate sum me", &src)),
            (14, vec!["mean".into(), "median".into()])
        );
        assert_eq!(texts(candidates(Context::Ex, "sort -am", &src)).1, ["-amount", "-amt"]);
        assert_eq!(texts(candidates(Context::Ex, "diff x.csv amt,na", &src)).1, ["amt,Name"]);
        assert_eq!(
            texts(candidates(Context::Ex, "type da", &src)).1,
            ["date", "datetime", "date-only"]
        );
        assert_eq!(texts(candidates(Context::Ex, "select am", &src)).1, ["amount", "amt"]);
        assert!(candidates(Context::Ex, "cursor 1", &src).is_none(), "a row number");
        assert!(
            candidates(Context::Ex, "select-all x", &src).is_none(),
            "an action takes no arguments"
        );
        assert_eq!(
            texts(candidates(Context::Ex, "mycmd am", &src)).1,
            ["amount", "amt"],
            "a Lua command"
        );
        assert_eq!(texts(candidates(Context::Ex, "set keymap vis", &src)).1, ["visidata"]);
        assert_eq!(texts(candidates(Context::Ex, "set disp_hints ", &src)).1, ["true", "false"]);
        assert_eq!(texts(candidates(Context::Ex, "set which_key_delay ", &src)).1, ["40"]);
        assert_eq!(texts(candidates(Context::Ex, "join or", &src)).1, ["orders"]);
        assert_eq!(texts(candidates(Context::Ex, "addcol-aggregate sum b", &src)).1, ["by="]);
        assert_eq!(
            texts(candidates(Context::Ex, "addcol-aggregate cumm", &src)).1,
            ["cummin", "cummax", "cummean"]
        );
        assert_eq!(
            texts(candidates(Context::Ex, "addcol-aggregate sum by=am", &src)).1,
            ["amount", "amt"]
        );
        assert_eq!(
            texts(candidates(Context::Ex, "addcol-aggregate pct by=k o", &src)).1,
            ["order="]
        );
        let vals =
            Sources { values: vec!["a.b".into(), "ab".into(), "x y".into()], ..Default::default() };
        assert_eq!(
            texts(candidates(Context::Values { regex: true }, "a", &vals)).1,
            ["a\\.b", "ab"]
        );
        assert_eq!(texts(candidates(Context::Values { regex: false }, "", &vals)).1.len(), 3);
        assert_eq!(texts(candidates(Context::Ex, "edit x", &vals)), (5, vec!["\"x y\"".into()]));
        assert_eq!(
            texts(candidates(Context::Ex, "derive x = am", &src)),
            (11, vec!["amount".into(), "amt".into()])
        );
    }

    #[test]
    fn aggregator_prompt_completes_the_last_name() {
        let src = Sources {
            lua_aggregators: vec![Candidate { text: "mad".into(), note: "median abs dev".into() }],
            ..Default::default()
        };
        let got = candidates(Context::Aggregators, "sum m", &src).unwrap();
        assert_eq!(got.0, 4);
        let names: Vec<&str> = got.1.iter().map(|c| c.text.as_str()).collect();
        assert_eq!(names, ["mean", "median", "mode", "min", "max", "mad"]);
        assert_eq!(got.1[0].note, "mean of the values");
        assert_eq!(texts(candidates(Context::Aggregators, "", &src)).1.len(), 14);
        let lua = candidates(Context::Aggregators, "ma", &src).unwrap().1;
        assert_eq!(
            lua.last(),
            Some(&Candidate { text: "mad".into(), note: "median abs dev".into() })
        );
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
        let got: Vec<String> =
            paths(&format!("{base}da"), true).into_iter().map(|c| c.text).collect();
        assert_eq!(got, [format!("{base}data.csv"), format!("{base}dates/")]);
        assert!(paths(&base, true).iter().all(|c| !c.text.contains(".hidden")));
    }

    #[test]
    fn common_prefix_of_texts() {
        let c = |t: &str| Candidate { text: t.into(), note: String::new() };
        assert_eq!(common_prefix(&[c("unselect-all"), c("unselect-row")]), "unselect-");
        assert_eq!(common_prefix(&[]), "");
    }
}
