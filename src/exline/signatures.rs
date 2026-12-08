//! What each built-in ex command takes (S-66 §3): its names, usage, help
//! line and argument kinds. `parse` takes its usage texts from here
//! ([`usage_of`]), and completion reads the argument kinds.

/// What one argument of a command is, for completion.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Arg {
    Column,
    /// Column names joined by commas.
    Columns,
    Path,
    /// A sheet on the stack or a file.
    Source,
    OptionName,
    /// A value for the option named by the argument before.
    OptionValue,
    Aggregator,
    /// SQL: the identifier before the cursor is a column.
    Expr,
    /// A value of the current column.
    Values,
    Number,
    /// Free text: nothing to complete.
    Text,
    OneOf(&'static [&'static str]),
    /// `key=<column>`: one of the keys, then a column after the `=`.
    Pairs(&'static [&'static str]),
    /// The kind repeats for this and every later argument.
    Rest(&'static Arg),
}

/// One built-in ex command.
#[derive(Debug)]
pub struct Signature {
    /// The name first, then its aliases.
    pub names: &'static [&'static str],
    pub usage: &'static str,
    pub help: &'static str,
    pub args: &'static [Arg],
}

impl Signature {
    /// The kind of argument `index` (1: the first after the name).
    pub fn arg(&self, index: usize) -> Option<Arg> {
        for (i, a) in self.args.iter().enumerate() {
            match a {
                Arg::Rest(k) => return Some(**k),
                a if i + 1 == index => return Some(*a),
                _ => {}
            }
        }
        None
    }
}

/// The `:type` names.
pub const TYPES: &[&str] = &[
    "int",
    "float",
    "string",
    "date",
    "datetime",
    "date-only",
    "currency",
    "decimal",
    "json",
    "len",
    "floatsi",
    "customdate",
];

/// The formats `:open` takes, as their file extensions (`reader::detect`).
const FORMATS: &[&str] = &[
    "csv", "tsv", "parquet", "arrow", "jsonl", "json", "xlsx", "sqlite", "duckdb", "fixed", "usv",
    "lsv", "jsonla", "yaml", "toml", "html", "zip", "xml", "msgpack",
];

const JOIN_MODES: &[&str] = &["inner", "left", "full", "merge", "extend", "append", "concat"];

const fn sig(
    names: &'static [&'static str],
    usage: &'static str,
    help: &'static str,
    args: &'static [Arg],
) -> Signature {
    Signature { names, usage, help, args }
}

use Arg::*;

#[rustfmt::skip]
pub const SIGNATURES: &[Signature] = &[
    // sheets and quitting
    sig(&["q", "quit"], ":q", "close this sheet; quit after the last", &[]),
    sig(&["q!"], ":q!", "close this sheet, discarding its edits", &[]),
    sig(&["qa"], ":qa", "quit every sheet", &[]),
    sig(&["qa!", "quit!"], ":qa!", "quit, discarding edits", &[]),
    sig(&["ls", "sheets"], ":ls", "list open sheets", &[]),
    sig(&["dup"], ":dup", "frozen copy of this sheet", &[]),
    sig(&["dupsel"], ":dupsel", "a new sheet of the selected rows", &[]),
    sig(&["describe"], ":describe", "describe columns", &[]),
    sig(&["macros"], ":macros", "macros sheet", &[]),
    sig(&["options"], ":options", "options sheet", &[]),
    sig(&["help"], ":help", "list the key bindings", &[]),
    sig(&["plan"], ":plan", "the sidebar's plan page, then the optimized plan, then closed", &[]),
    sig(&["sidebar"], ":sidebar [column|cell|help|plan|plan-opt|<lua page>]", "toggle the sidebar, or show a page",
        &[OneOf(&["column", "cell", "help", "plan", "plan-opt"])]),
    // files
    sig(&["open", "o"], ":open <path> [format]", "open a file as a new sheet", &[Path, OneOf(FORMATS)]),
    sig(&["save", "w", "write"], ":save <path.{csv|tsv|parquet|ipc|jsonl}>", "save this sheet; the extension picks the format", &[Path]),
    sig(&["save-all"], ":save-all <dir/|file.duckdb>", "save every sheet", &[Path]),
    sig(&["tail"], ":tail <path> [--follow]", "open a file's last rows; --follow keeps reading", &[Path, OneOf(&["--follow"])]),
    sig(&["diff"], ":diff <path> [key1,key2,...]", "compare with a file by key columns", &[Path, Columns]),
    sig(&["source", "so"], ":source <path>", "run a Lua file", &[Path]),
    sig(&["export"], ":export <path.py|path.sql>", "the view as a Polars or DuckDB script", &[Path]),
    sig(&["mksession"], ":mksession [path]", "save the session", &[Path]),
    sig(&["open-dir-parent"], ":open-dir-parent", "the directory sheet of the parent directory", &[]),
    sig(&["open-syspaste"], ":open-syspaste [filetype]", "the clipboard's text as a new sheet", &[Text]),
    sig(&["patch"], ":patch cells <column> <file> | :patch rows <file>", "apply cells or rows a session saved", &[OneOf(&["cells", "rows"]), Column, Path]),
    sig(&["trust"], ":trust [view|off]", "run this project's .vdrs.lua, show it, or stop", &[OneOf(&["view", "off"])]),
    // rows
    sig(&["filter"], ":filter <col> <regex>", "keep the rows where the column matches", &[Column, Text]),
    sig(&["unfilter", "clear-filter"], ":unfilter", "clear the filter", &[]),
    sig(&["filter-expr"], ":filter-expr [sql predicate]", "keep the rows where the predicate holds; none clears", &[Rest(&Expr)]),
    sig(&["select", "unselect"], ":select <sql predicate> / :unselect <sql predicate>", "select (unselect) rows where the predicate holds", &[Rest(&Expr)]),
    sig(&["select-ids"], ":select-ids <id,id,...>", "select rows by id", &[Text]),
    sig(&["hits"], ":hits <regex> (every column)", "a sheet of the search hits", &[Text]),
    sig(&["sort"], ":sort [+|-]<col>", "sort by a column; - descending", &[Column]),
    sig(&["unsort", "clear-sort"], ":unsort", "clear the sort", &[]),
    sig(&["cursor"], ":cursor <row> [column]", "move to a row (from 1) and a column", &[Number, Column]),
    sig(&["delete", "d"], ":delete", "delete current row", &[]),
    sig(&["yank", "y"], ":yank", "copy current row", &[]),
    sig(&["stats"], ":stats", "copy the selection's stats to the clipboard, as TSV", &[]),
    // cells
    sig(&["edit"], ":edit <value>", "set the cursor cell; empty sets null", &[Values]),
    sig(&["setcol"], ":setcol <value> (current column, selected rows)", "set the current column of the selected rows", &[Values]),
    sig(&["setcol-fake"], ":setcol-fake <kind> (current column, selected rows)", "set the selected rows of the current column to fake values (feature fake)", &[OneOf(crate::fake::KINDS)]),
    sig(&["fake-mask"], ":fake-mask <kind> (current column, every row; needs fake_seed)", "replace every value of the current column with a repeatable fake (feature fake)", &[OneOf(crate::fake::KINDS)]),
    sig(&["setexpr"], ":setexpr <sql expression> (current column, selected rows)", "set the current column of the selected rows to an expression", &[Rest(&Expr)]),
    sig(&["setcell-expr"], ":setcell-expr <sql expression> (current cell)", "set the current cell to an expression over its row", &[Rest(&Expr)]),
    sig(&["note"], ":note [text]", "note on the cursor cell; none deletes it", &[Text]),
    // columns
    sig(&["rename"], ":rename <new-name> (operates on current column)", "rename the current column", &[Text]),
    sig(&["type"], ":type int|float|string|date|datetime|date-only|currency|decimal|json|len|floatsi|customdate <format>", "cast the current column", &[OneOf(TYPES)]),
    sig(&["hide"], ":hide [column]", "hide a column, the current one by default", &[Column]),
    sig(&["unhide", "unhide-cols"], ":unhide", "unhide all columns", &[]),
    sig(&["uniform", "hide-uniform"], ":uniform", "hide columns with one distinct value", &[]),
    sig(&["key"], ":key", "toggle current column as key", &[]),
    sig(&["unkey"], ":unkey", "unset all keys", &[]),
    sig(&["order"], ":order [column…]", "these columns first, in this order", &[Rest(&Column)]),
    sig(&["freeze"], ":freeze", "keep the columns up to the cursor on screen while scrolling", &[]),
    sig(&["freeze-col"], ":freeze-col", "add a frozen copy of the current column", &[]),
    sig(&["unfreeze"], ":unfreeze", "stop keeping columns on screen", &[]),
    sig(&["width"], ":width N (1 or more)", "the current column's width", &[Number]),
    sig(&["widths"], ":widths N (1 or more)", "every visible column's width", &[Number]),
    sig(&["precision"], ":precision [0-15]", "digits after the point; none resets", &[Number]),
    sig(&["fmtstr"], ":fmtstr [fmt]", "the current column's format; none clears", &[Text]),
    sig(&["addcol"], ":addcol <name>", "add an empty column", &[Text]),
    sig(&["derive"], ":derive <name> = <sql expression>", "new column from an SQL expression", &[Rest(&Expr)]),
    sig(&["capture"], ":capture <regex with groups>", "a new column per regex group", &[Text]),
    sig(&["expand"], ":expand [depth] (0 = all the way)", "expand the struct or list column", &[Number]),
    sig(&["join-cols"], ":join-cols", "columns sheet: a column joining the selected columns' values", &[]),
    sig(&["color"], ":color <column|*> <sql predicate> <style> (red, bg=yellow,bold …)", "paint cells where the predicate holds", &[Column, Rest(&Expr)]),
    sig(&["nocolor"], ":nocolor [col|*]", "drop a column's color rules (*: row rules); none: all", &[Column]),
    sig(&["scale"], ":scale <column> [low-color high-color]", "cell background from low (the min) to high (the max)", &[Column, Text, Text]),
    sig(&["databar"], ":databar <column>", "a bar under each cell, by its share of the range", &[Column]),
    sig(&["validate"], ":validate <column> [sql predicate]", "edits of the column must keep the predicate; none clears", &[Column, Rest(&Expr)]),
    // aggregation and reshaping
    sig(&["aggregate"], ":aggregate <names> (current column)", "add aggregators to the current column", &[Rest(&Aggregator)]),
    sig(&["addcol-aggregate"], ":addcol-aggregate <aggregator> …", "a column per aggregator over the key groups", &[Rest(&Aggregator)]),
    sig(&["addcol-agg"], ":addcol-agg <name> <agg> by=<col>|desc=<col> … [over=<col> …] [cast=<col>:<type> …]", "a named aggregate column by groups", &[Text, Aggregator, Rest(&Pairs(&["by", "desc", "over", "cast"]))]),
    sig(&["addcol-rank-sheet"], ":addcol-rank-sheet", "a column: the rank of each row's key values", &[]),
    sig(&["pivot"], ":pivot <index> <on> <values> [agg]", "a pivot table: rows by index, columns by on", &[Column, Column, Column, Aggregator]),
    sig(&["unpivot", "melt"], ":unpivot <on1,on2,...> [-- <index1,index2,...>]", "turn columns into rows", &[Columns, OneOf(&["--"]), Columns]),
    sig(&["join"], ":join <file|sheet> <key1,key2,...> [inner|left|full|merge|extend] | :join <file|sheet> [append|concat]", "join with a file or sheet", &[Source, Columns, OneOf(JOIN_MODES)]),
    sig(&["join-all"], ":join-all <inner|left|full|merge|extend|append|concat>", "join every sheet on the stack", &[OneOf(JOIN_MODES)]),
    sig(&["lookup"], ":lookup <sheet|file> <key>[=<theirkey>] [<name>=]<col>[,…]", "add columns from a sheet or file, matched by key", &[Source, Text, Text]),
    sig(&["sql"], ":sql <SELECT ... FROM self ...>", "a new sheet from an SQL query on this one", &[Rest(&Expr)]),
    sig(&["exec-sql"], ":exec-sql <statements> (in a .duckdb file)", "run statements in this sheet's .duckdb file", &[Rest(&Expr)]),
    sig(&["addcol-window"], ":addcol-window <before> <after>", "a column listing the current column's values from <before> rows above to <after> below", &[Number, Number]),
    sig(&["bin"], ":bin [n | edge edge…] (n 1–1000; edges ascending)", "a column naming each row's range of the current column, as F counts them", &[Rest(&Number)]),
    sig(&["plot"], ":plot <x> <y…> [by=<group>] (x numbers or dates)", "plot y columns against x; by=: a series per group value", &[Column, Rest(&Column)]),
    sig(&["line"], ":line <x> <y…> [by=<group>] (x numbers or dates)", "a line plot of y columns against x; by=: a line per group value", &[Column, Rest(&Column)]),
    sig(&["map"], ":map <lon> <lat> [group]", "points over the world map, a color per group", &[Column, Column, Column]),
    sig(&["bar"], ":bar [<label> <value…> [agg] [by=<group>]]", "bars: a frequency table's counts, a value column per row, or per label with an aggregator; by=: a bar per group value", &[Column, Rest(&Column)]),
    // undo and options
    sig(&["undo"], ":undo", "undo", &[]),
    sig(&["redo"], ":redo", "redo", &[]),
    sig(&["earlier", "later"], ":earlier [n] / :later [n]", "walk n undo states back (on), across branches", &[Number]),
    sig(&["undotree", "undo-tree"], ":undotree", "the undo tree", &[]),
    sig(&["addcol-bulk"], ":addcol-bulk <n>", "n empty columns after the cursor", &[Number]),
    sig(&["addcol-incr-step"], ":addcol-incr-step <step>", "a column of base·step, (base+1)·step, …", &[Number]),
    sig(&["setcol-incr-step"], ":setcol-incr-step <step>", "the selected rows get base·step, (base+1)·step, …", &[Number]),
    sig(&["go-row-number"], ":go-row-number <n>", "cursor to row n, 0-based; negative from the end", &[Number]),
    sig(&["set"], ":set <option> [value]", "show or set an option", &[OptionName, OptionValue]),
];

/// The signature `name` (or an alias) has.
pub fn signature(name: &str) -> Option<&'static Signature> {
    SIGNATURES.iter().find(|s| s.names.contains(&name))
}

/// The usage text of `name`'s signature. A name without one fails the build
/// where `parse` calls this in a `const`.
pub const fn usage_of(name: &str) -> &'static str {
    let mut i = 0;
    while i < SIGNATURES.len() {
        let names = SIGNATURES[i].names;
        let mut j = 0;
        while j < names.len() {
            if eq(names[j].as_bytes(), name.as_bytes()) {
                return SIGNATURES[i].usage;
            }
            j += 1;
        }
        i += 1;
    }
    panic!("an ex command without a signature")
}

const fn eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut i = 0;
    while i < a.len() {
        if a[i] != b[i] {
            return false;
        }
        i += 1;
    }
    true
}
