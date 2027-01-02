//! The option registry (S-37 P0c): every `vd.option` with its type, default
//! and help. `vd.option`, `:set` and the `O` sheet check values through it.

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Kind {
    Bool,
    /// 0 or more.
    Count,
    /// Any whole number, negative too.
    Int,
    Choice(&'static [&'static str]),
    /// A command line, not empty.
    Command,
    /// `%.Nf` / `{:.Nf}`, N up to 15.
    FloatFmt,
    /// Any text, kept as typed: blanks count (`value_joiner` is a space).
    Text,
    /// A regular expression (Rust syntax), or empty.
    Regex,
    /// One ASCII character; `\t` (or a tab) is a tab, stored as `\t`.
    Byte,
    /// As `Byte`, or empty: none.
    ByteOrNone,
    /// Seconds, 0 or more, with decimals.
    Seconds,
    /// A text encoding (`reader::encoding_named`).
    Encoding,
    /// 0 or more, or empty: none.
    CountOrNone,
    /// An extension that `:save` writes (`sheet::Format`).
    SaveType,
    /// What stands in for a tab or a line break in a saved cell
    /// (`sheet::safe_text`); a control character is stored as `\xNN`.
    SafeText,
    /// A colorscheme name: letters, digits, `-` and `_`. Whether the scheme
    /// exists is checked where the config folders are known
    /// (`Plugins::colorscheme`).
    Theme,
    /// Colors separated by commas or spaces (`theme::parse_colors`), or empty.
    Colors,
}

/// Who takes a new value of an option (S-106). The option store
/// ([`Options`]) owns the value.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Apply {
    /// The next open ([`Options::read_opts`], `filetype`), S-65 §3.1.
    /// On the command line each applies to the files after it.
    Open,
    /// The parsed copy that drawing reads: `Theme::set_display`.
    Theme,
    /// As `Theme`, and column widths are measured again.
    Cells,
    /// `App::option_effect`: something outside the store follows it.
    Effect,
    /// Nobody: the code that needs the value reads it from the store.
    OnUse,
    /// The next start.
    Start,
}

#[derive(Debug)]
pub struct Opt {
    pub name: &'static str,
    pub kind: Kind,
    /// As `O` shows it; `""`: none (detected, or every digit).
    pub default: &'static str,
    pub apply: Apply,
    pub help: &'static str,
}

use Apply::*;

/// By name.
#[rustfmt::skip]
pub const OPTIONS: &[Opt] = &[
    opt("clean_names", Kind::Bool, "false", Open, "later opens change column names to a_b identifiers, as VisiData's clean_names"),
    opt("clipboard_copy_cmd", Kind::Command, "", Effect, "program that copies to the system clipboard; default: detected, else OSC 52"),
    opt("clipboard_paste_cmd", Kind::Command, "", Effect, "program that prints the system clipboard; default: detected"),
    opt("command_menu", Kind::Bool, "true", Theme, "the : prompt lists the commands that match while you type a name; false: only after Tab"),
    opt("csv_delimiter", Kind::Byte, ",", Open, "field separator of later .csv opens; one ASCII character"),
    opt("csv_doublequote", Kind::Bool, "true", Open, "a quote written twice in a quoted cell is one quote, in later .csv opens"),
    opt("csv_escapechar", Kind::ByteOrNone, "", Open, "character that makes the next one text in later .csv opens; empty: none"),
    opt("csv_quotechar", Kind::Byte, "\"", Open, "quote character of later .csv opens"),
    opt("csv_quoting", Kind::Choice(&["0", "1", "3"]), "0", Open, "Python's csv quoting for later .csv opens; 3: quotes are text; 0 and 1 read alike"),
    opt("csv_skipinitialspace", Kind::Bool, "true", Open, "later .csv opens drop blanks at the start of each cell and name"),
    opt("default_width", Kind::Count, "40", Cells, "the widest a column autosizes to; VisiData's default is 20"),
    opt("delimiter", Kind::Byte, r"\t", Open, "field separator of later .tsv opens (-d)"),
    opt("describe_aggrs", Kind::Text, "mean stdev", OnUse, "aggregators the describe sheet (I) adds as columns, as VisiData; e.g. mean stdev skew kurtosis outliers"),
    opt("dir_depth", Kind::Count, "0", Open, "levels of subdirectories a directory sheet lists; 0: none"),
    opt("dir_hidden", Kind::Bool, "false", Open, "a directory sheet lists names that start with ."),
    opt("disp_date_fmt", Kind::Text, "", Cells, "strftime format of date columns without a format of their own (%b %d, %Y); empty: 2024-01-31"),
    opt("disp_float_fmt", Kind::FloatFmt, "", Cells, "decimals of float columns (%.2f); default: shortest exact text"),
    opt("disp_footer", Kind::Bool, "true", Theme, "a row per + aggregator under the table, as VisiData; false: none (:footer)"),
    opt("disp_graph_grid", Kind::Bool, "false", Theme, "dotted grid lines at a plot's axis ticks; :graph-grid turns them on or off"),
    opt("disp_graph_labels", Kind::Bool, "true", Theme, "a plot's axis labels and legend; v on a plot turns them on or off"),
    opt("disp_header_rule", Kind::Bool, "false", Theme, "a ─ rule under the header row"),
    opt("disp_hints", Kind::Bool, "true", Theme, "key hints on the status line: a command's g and z forms, the sheet's main keys"),
    opt("disp_multiline_focus", Kind::Bool, "true", Theme, "with v, only the cursor row is tall, as VisiData; false: every row takes the row height"),
    opt("disp_scroll_context", Kind::Count, "0", Theme, "rows kept on screen above and below the cursor, as vim's scrolloff; a big number keeps the cursor in the middle"),
    opt("disp_splitwin_pct", Kind::Count, "0", Theme, "the second pane's share of the screen in percent (Z, zZ); 0: half"),
    opt("disp_truncator", Kind::Text, "…", Cells, "mark at the end of a cell cut to its column's width"),
    opt("duckdb_cmd", Kind::Command, "duckdb", Effect, "the duckdb program, for .duckdb files and :exec-sql"),
    opt("encoding", Kind::Encoding, "utf-8", Open, "text encoding of later opens: latin-1, cp1252, shift_jis, utf-16, …; a UTF-16 byte order mark needs no option"),
    opt("encoding_errors", Kind::Choice(&["replace", "strict"]), "replace", Open, "a byte that is not in the encoding: shown as �, or the open fails"),
    opt("fake_locale", Kind::Choice(crate::fake::LOCALES), "en", OnUse, "locale of setcol-fake, :fake-mask and vd.fake text (feature fake)"),
    opt("fake_seed", Kind::Text, "", OnUse, "seed of setcol-fake, :fake-mask and vd.fake; empty: a new one each time"),
    opt("filetype", Kind::Text, "", Open, "format of later opens without -f or a format, as -f; empty: from the extension"),
    opt("header", Kind::Count, "1", Open, "rows read as column names by later opens (csv, tsv, xlsx, fixed, usv); 0: column_1, column_2, …"),
    opt("highlight_search", Kind::Bool, "true", Theme, "the last /, g/ or r search's matches marked in the cells it searches"),
    opt("histogram_bins", Kind::Count, "0", OnUse, "ranges F counts with numeric_binning; 0: the square root of the rows"),
    opt("incr_base", Kind::Count, "1", OnUse, "first number of i, gi and :addcol-incr-key"),
    opt("json_ensure_ascii", Kind::Bool, "true", OnUse, "saved .json, .jsonl and .jsonla write characters past ASCII as \\u escapes"),
    opt("json_indent", Kind::CountOrNone, "", OnUse, "spaces per level in saved .json; empty: one line"),
    opt("json_sort_keys", Kind::Bool, "false", OnUse, "saved .json has the keys of each object in order of name"),
    opt("keymap", Kind::Choice(&["visidata", "vim"]), "visidata", Start, "vim rebinds the keys where vim and VisiData disagree"),
    opt("leader", Kind::Bool, "false", Start, "<Space> opens a menu of plain letters: group, then command; applies when init.lua loads"),
    opt("max_rows", Kind::Count, "1000000000", Open, "rows later opens read at most"),
    opt("mouse", Kind::Bool, "false", Start, "wheel and clicks move the cursor"),
    opt("name_joiner", Kind::Text, "_", OnUse, "text between column names that :join-cols joins"),
    opt("null_value", Kind::Text, "", Open, "text that later opens read as null, such as NA; empty: none"),
    opt("numeric_binning", Kind::Bool, "false", OnUse, "F on a number column counts ranges, not values"),
    opt("plot_colors", Kind::Colors, "", Theme, "colors of a chart's series, in order: red,#ff8800,cyan; empty: the theme's six"),
    opt("postgres_schema", Kind::Text, "public", Open, "schema of a Postgres table named without one: postgres://host/db/table"),
    opt("regex_maxsplit", Kind::Count, "0", OnUse, "splits :addcol-split makes at most in a cell; 0: no limit"),
    opt("regex_skip", Kind::Regex, "", Open, "later .csv and .tsv opens leave out lines this matches at their start (case ignored)"),
    opt("replay_ignore_errors", Kind::Bool, "false", OnUse, "a replay of a VisiData log skips a step that fails and goes on"),
    opt("replay_wait", Kind::Seconds, "0", OnUse, "seconds between the steps of a replayed VisiData log; batch mode ignores it"),
    opt("s3_anon", Kind::Bool, "false", Effect, "S3 requests go unsigned: public buckets, no credentials"),
    opt("s3_endpoint", Kind::Text, "", Effect, "an S3-compatible service (MinIO, R2): http(s)://host:port; empty: AWS"),
    opt("save_encoding", Kind::Encoding, "utf-8", OnUse, "text encoding of later saves: latin-1, cp1252, utf-16, …; utf-8-sig for Excel; .html and .geojson keep their own"),
    opt("save_filetype", Kind::SaveType, "tsv", OnUse, "format of -o - and of the files :save-all writes into a folder or a .zip"),
    opt("scroll_incr", Kind::Int, "-3", Theme, "rows per mouse wheel step, rows or columns per z arrow; VisiData's sign is ignored"),
    opt("session_autosave", Kind::Bool, "true", OnUse, "save the session on quit"),
    opt("skip", Kind::Count, "0", Open, "lines later .csv and .tsv opens leave out before the header"),
    opt("source_max_rows", Kind::Count, "1000000", OnUse, "a Lua source with poll keeps its newest rows up to this; 0: all"),
    opt("theme", Kind::Theme, "dark", Effect, "colorscheme: dark, light, a built-in one (gruvbox-dark, nord, …) or colors/<name>.lua next to init.lua"),
    opt("tsv_safe_newline", Kind::SafeText, r"\x1e", OnUse, "what a line break in a cell becomes in saved .tsv, .psv, .usv, .txt, .lsv and .fixed"),
    opt("tsv_safe_tab", Kind::SafeText, r"\x1f", OnUse, "what a field separator in a cell becomes in saved .tsv, .psv, .usv and .txt"),
    opt("unfurl_empty", Kind::Bool, "false", OnUse, "zM keeps a row, key and value empty, for an empty list"),
    opt("validation", Kind::Choice(&["refuse", "warn"]), "refuse", Effect, "an edit failing :validate: refused, or kept with a warning"),
    opt("value_joiner", Kind::Text, " ", OnUse, "text between the values that :join-cols joins"),
    opt("which_key_delay", Kind::Count, "0", Theme, "milliseconds after a prefix key before the which-key popup shows"),
    opt("xlsx_meta_columns", Kind::Bool, "false", Open, "later xlsx opens add X_fontColor and X_fillColor (ARGB) after each column X"),
];

const fn opt(
    name: &'static str,
    kind: Kind,
    default: &'static str,
    apply: Apply,
    help: &'static str,
) -> Opt {
    Opt { name, kind, default, apply, help }
}

pub fn find(name: &str) -> Option<&'static Opt> {
    OPTIONS.iter().find(|o| o.name == name)
}

/// Whether a file reads option `name` when it opens.
pub fn is_load(name: &str) -> bool {
    find(name).is_some_and(|o| o.apply == Open)
}

/// `value` for option `name`, as it's stored (`" 3"` → `"3"`); an error says
/// what it takes.
pub fn check(name: &str, value: &str) -> Result<String, String> {
    let Some(o) = find(name) else {
        let names: Vec<&str> = OPTIONS.iter().map(|o| o.name).collect();
        return Err(format!("unknown option {name} ({})", names.join(", ")));
    };
    let v = value.trim();
    match o.kind {
        Kind::Bool => match v {
            "true" | "false" => Ok(v.into()),
            _ => Err(format!("{name} is \"true\" or \"false\"")),
        },
        Kind::CountOrNone if v.is_empty() => Ok(String::new()),
        Kind::Count | Kind::CountOrNone => v
            .parse::<usize>()
            .map(|n| n.to_string())
            .map_err(|_| format!("{name} is a count, 0 or more (got {value:?})")),
        Kind::Seconds => match v.parse().map(std::time::Duration::try_from_secs_f64) {
            Ok(Ok(_)) => Ok(v.into()),
            _ => Err(format!("{name} is seconds, 0 or more (got {value:?})")),
        },
        Kind::Int => v
            .parse::<i64>()
            .map(|n| n.to_string())
            .map_err(|_| format!("{name} is a whole number (got {value:?})")),
        Kind::Choice(cs) => match cs.contains(&v) {
            true => Ok(v.into()),
            false => {
                let cs: Vec<String> = cs.iter().map(|c| format!("{c:?}")).collect();
                Err(format!("{name} is {}", cs.join(" or ")))
            }
        },
        Kind::Command if v.is_empty() => Err(format!("{name} is empty")),
        Kind::Command => Ok(value.into()),
        Kind::Text => Ok(value.into()),
        Kind::Regex => match regex::Regex::new(value) {
            Ok(_) => Ok(value.into()),
            Err(e) => Err(format!("{name} is a regex: {e}")),
        },
        Kind::ByteOrNone if value.is_empty() => Ok(String::new()),
        Kind::Encoding => match crate::reader::encoding_named(v) {
            Some(_) => Ok(v.into()),
            None => Err(format!(
                "{name} is a text encoding: utf-8, latin-1, cp1252, shift_jis, utf-16, … (got {value:?})"
            )),
        },
        Kind::SaveType => {
            let v = v.trim_start_matches('.').to_ascii_lowercase();
            match crate::sheet::Format::from_ext(&v) {
                Some(f) if f != crate::sheet::Format::Zip => Ok(v),
                _ => Err(format!(
                    "{name} is an extension :save writes: tsv, csv, jsonl, md, … (got {value:?})"
                )),
            }
        }
        Kind::SafeText => {
            let text = crate::sheet::safe_text(value).ok_or_else(|| {
                format!("{name} is text without a tab, line break, |, ␟ or ␞ (got {value:?})")
            })?;
            let shown = |c: char| match c.is_ascii_control() {
                true => format!("\\x{:02x}", c as u32),
                false => c.into(),
            };
            Ok(text.chars().map(shown).collect())
        }
        Kind::Byte | Kind::ByteOrNone => match value {
            "\t" | r"\t" => Ok(r"\t".into()),
            v if v.len() == 1 && v.is_ascii() => Ok(v.into()),
            _ => Err(format!("{name} is one ASCII character, \\t for a tab (got {value:?})")),
        },
        Kind::Theme => match !v.is_empty()
            && v.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
        {
            true => Ok(v.into()),
            false => Err(format!(
                "{name} is a colorscheme name: letters, digits, - and _ (got {value:?})"
            )),
        },
        Kind::Colors => match crate::theme::parse_colors(v) {
            Ok(_) => Ok(v.into()),
            Err(e) => Err(format!("{name}: {e}")),
        },
        Kind::FloatFmt => match crate::numfmt::float_fmt_digits(v) {
            Some(_) => Ok(v.into()),
            None => Err(format!("{name} is \"%.Nf\" or \"{{:.Nf}}\", N up to 15 (got {value:?})")),
        },
    }
}

/// Settings from `vd.set_theme` and `vd.option`: the one place that holds an
/// option's value. [`Apply`] says who follows a change.
#[derive(Clone, Default)]
pub struct Options {
    /// `vd.set_theme { … }`'s colours, patched over the scheme of option `theme`.
    pub theme_patch: Vec<(String, crate::style::Color)>,
    /// Every value set, as checked (S-37 P0c): what `O` shows.
    pub set: std::collections::BTreeMap<String, String>,
    /// The file (or `:set`) each value in `set` came from (S-40 B4).
    pub from: std::collections::BTreeMap<String, String>,
}

impl Options {
    /// The load options later opens read with (S-65 §3.1); defaults where unset.
    pub fn read_opts(&self) -> crate::reader::ReadOpts {
        let d = crate::reader::ReadOpts::default();
        let get = |n: &str| self.set.get(n).map(String::as_str);
        let count = |n: &str, d: usize| get(n).and_then(|v| v.parse().ok()).unwrap_or(d);
        // checked: one ASCII byte, or `\t`
        let byte = |n: &str, d: u8| match get(n) {
            Some(r"\t") => b'\t',
            Some(v) => v.bytes().next().unwrap_or(d),
            None => d,
        };
        crate::reader::ReadOpts {
            header: count("header", d.header),
            skip: count("skip", d.skip),
            max_rows: get("max_rows").and_then(|v| v.parse().ok()).unwrap_or(d.max_rows),
            csv_delimiter: byte("csv_delimiter", d.csv_delimiter),
            delimiter: byte("delimiter", d.delimiter),
            quote: byte("csv_quotechar", d.quote),
            escape: get("csv_escapechar")
                .filter(|v| !v.is_empty())
                .map(|_| byte("csv_escapechar", 0)),
            double_quote: get("csv_doublequote") != Some("false"),
            text_quotes: get("csv_quoting") == Some("3"),
            encoding: get("encoding").and_then(crate::reader::encoding_named).unwrap_or(d.encoding),
            strict: get("encoding_errors") == Some("strict"),
            null_value: get("null_value").unwrap_or_default().into(),
            clean_names: get("clean_names") == Some("true"),
            regex_skip: get("regex_skip").unwrap_or_default().into(),
            skip_initial_space: get("csv_skipinitialspace") != Some("false"),
            xlsx_meta: get("xlsx_meta_columns") == Some("true"),
            dir_depth: count("dir_depth", d.dir_depth),
            dir_hidden: get("dir_hidden") == Some("true"),
            postgres_schema: get("postgres_schema")
                .filter(|v| !v.is_empty())
                .map_or(d.postgres_schema, Into::into),
            infer_all: false,
            as_text: false,
        }
    }

    /// The options later saves write with (S-100); defaults where unset.
    pub fn save_opts(&self) -> crate::sheet::SaveOpts {
        let safe = |n: &str| crate::sheet::safe_text(&self.value(n)).unwrap_or_default();
        crate::sheet::SaveOpts {
            filetype: self.value("save_filetype"),
            encoding: crate::reader::TextEncoding::named(&self.value("save_encoding"))
                .unwrap_or_default(),
            json_indent: self.value("json_indent").parse().ok(),
            json_sort_keys: self.value("json_sort_keys") == "true",
            json_ensure_ascii: self.value("json_ensure_ascii") == "true",
            safe_tab: safe("tsv_safe_tab"),
            safe_newline: safe("tsv_safe_newline"),
        }
    }

    /// `filetype` (S-65 §3.1): the format of an open that names none.
    pub fn filetype(&self) -> Option<&str> {
        self.set.get("filetype").map(String::as_str).filter(|f| !f.is_empty())
    }

    /// Store option `name` = `v`, already checked by [`check`].
    pub fn apply(&mut self, name: &str, v: &str) {
        self.set.insert(name.into(), v.into());
    }

    /// Option `name` back to its default (S-65 §4, `d` on `O`).
    pub fn unset(&mut self, name: &str) {
        self.set.remove(name);
        self.from.remove(name);
    }

    /// Option `name` of kind `Bool`.
    pub fn is_on(&self, name: &str) -> bool {
        self.value(name) == "true"
    }

    /// Option `name`'s value: as set, else its default.
    pub fn value(&self, name: &str) -> String {
        match self.set.get(name) {
            Some(v) => v.clone(),
            None => find(name).map_or("", |o| o.default).into(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checks_by_type() {
        assert_eq!(check("histogram_bins", " 7").unwrap(), "7");
        assert!(check("histogram_bins", "-1").is_err());
        assert_eq!(check("scroll_incr", " -3").unwrap(), "-3");
        assert!(check("scroll_incr", "1.5").is_err());
        assert!(check("mouse", "yes").unwrap_err().contains("\"true\" or \"false\""));
        assert!(check("keymap", "emacs").unwrap_err().contains("\"visidata\" or \"vim\""));
        assert!(check("duckdb_cmd", " ").is_err());
        assert_eq!(check("disp_float_fmt", "{:.3f}").unwrap(), "{:.3f}");
        assert!(check("disp_float_fmt", "%d").is_err());
        assert_eq!(check("value_joiner", " ").unwrap(), " ");
        assert_eq!(check("delimiter", "\t").unwrap(), r"\t");
        assert_eq!(check("csv_delimiter", ";").unwrap(), ";");
        assert!(check("csv_delimiter", ";;").is_err());
        assert_eq!(check("json_indent", "").unwrap(), "");
        assert!(check("json_indent", "x").is_err());
        assert_eq!(check("save_filetype", ".MD").unwrap(), "md");
        assert!(check("save_filetype", "foo").is_err());
        assert!(check("save_filetype", "zip").is_err());
        assert_eq!(check("tsv_safe_tab", "\x1f").unwrap(), r"\x1f");
        assert_eq!(check("tsv_safe_tab", r"\x1F ").unwrap(), r"\x1f ");
        for v in ["\t", r"\x0a", "a|b", r"\x7", r"\xzz"] {
            assert!(check("tsv_safe_tab", v).is_err(), "{v}");
        }
        assert!(check("nope", "x").unwrap_err().starts_with("unknown option nope (clean_names,"));
        let mut names: Vec<&str> = OPTIONS.iter().map(|o| o.name).collect();
        names.sort();
        assert!(names.iter().zip(OPTIONS).all(|(n, o)| *n == o.name), "keep OPTIONS by name");
        assert!(OPTIONS.iter().all(|o| o.default.is_empty() || check(o.name, o.default).is_ok()));
    }
}
