//! What each built-in ex command takes (S-66 §3): its names, usage, text
//! and argument kinds. `parse` takes its usage texts from here
//! ([`usage_of`]), completion reads the argument kinds, and the guide's ex
//! table is generated from it (S-80).

/// What one argument of a command is, for completion.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Arg {
    Column,
    /// Column names joined by commas.
    Columns,
    Path,
    /// A sheet on the stack or a file.
    Source,
    /// A sheet on the stack.
    Sheet,
    OptionName,
    /// A value for the option named by the argument before.
    OptionValue,
    Aggregator,
    /// An `:addcol-aggregate` aggregator (S-94): a built-in group one, or a
    /// running, change or rank one.
    ColumnAggregator,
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
    /// What it does, in the guide's markup (S-80): the ex table shows it,
    /// and [`Signature::help`] its first clause.
    pub text: &'static str,
    pub args: &'static [Arg],
    /// Optional parameters given by name only (`by=store,model`), S-85.
    /// Empty for a command that does not take named arguments.
    pub named: &'static [(&'static str, Arg)],
}

impl Signature {
    /// The short help: [`keymap::label`](crate::keymap::label) of `text`.
    pub fn help(&self) -> String {
        crate::keymap::label(&crate::keymap::plain(self.text)).to_string()
    }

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

    /// The kind of the named parameter `name`.
    pub fn named_kind(&self, name: &str) -> Option<Arg> {
        self.named.iter().find(|(n, _)| *n == name).map(|(_, k)| *k)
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
    "any",
    "customdate",
];

/// The formats `:open` takes: those of `--format`, and `duckdb`, which
/// `--format` hides.
pub(super) const FORMATS: &[&str] = &[
    "csv", "tsv", "psv", "parquet", "arrow", "jsonl", "json", "xlsx", "sqlite", "duckdb", "fixed",
    "usv", "lsv", "jsonla", "yaml", "toml", "html", "zip", "xml", "msgpack", "geojson", "txt",
];

const JOIN_MODES: &[&str] =
    &["inner", "left", "full", "merge", "extend", "append", "concat", "diff"];

const fn sig(
    names: &'static [&'static str],
    usage: &'static str,
    text: &'static str,
    args: &'static [Arg],
) -> Signature {
    Signature { names, usage, text, args, named: &[] }
}

/// A signature with named parameters (S-85): every `args` entry is required.
const fn sig_named(
    names: &'static [&'static str],
    usage: &'static str,
    text: &'static str,
    args: &'static [Arg],
    named: &'static [(&'static str, Arg)],
) -> Signature {
    Signature { names, usage, text, args, named }
}

use Arg::*;

#[rustfmt::skip]
pub const SIGNATURES: &[Signature] = &[
    // sheets and quitting
    sig(&["q", "quit"], ":q", "close the current sheet (quit on the last)", &[]),
    sig(&["q!"], ":q!", "close the current sheet without asking about unsaved edits", &[]),
    sig(&["qa"], ":qa", "quit", &[]),
    sig(&["qa!", "quit!"], ":qa!", "quit without asking about unsaved edits", &[]),
    sig(&["ls", "sheets"], ":ls", "list the open sheets", &[]),
    sig(&["jump-sheet"], ":jump-sheet <name>", "go to the open sheet of this name; of two, the one nearest the top", &[Sheet]),
    sig(&["rename-sheet"], ":rename-sheet <name>", "rename this sheet (`:rename` is the column)", &[Text]),
    sig(&["dup"], ":dup", "a frozen copy of this sheet", &[]),
    sig(&["dupsel"], ":dupsel", "the selected rows as a new sheet ([\"])", &[]),
    sig(&["describe"], ":describe", "column statistics", &[]),
    sig(&["corr"], ":corr", "correlation matrix of the visible number columns; each cell is the Pearson correlation of the pair over the rows in view (a pair skips rows with a null in either). `:scale` on its columns colors it as a heatmap. [Ctrl-r] refreshes it; `:export` writes it", &[]),
    sig(&["macros"], ":macros", "the macros sheet ([g][m])", &[]),
    sig(&["memo-cell"], ":memo-cell <name>", "store the current cell's value under a name ([Alt-m]). An SQL expression reads it by that name, if no column has it; the expression keeps the value when you change the memo later. Memos last until you quit; [:open-memos] lists them", &[Text]),
    sig(&["options"], ":options", "the options sheet ([O])", &[]),
    sig(&["help"], ":help", "a sheet of the key bindings ([z][Ctrl-h]), with where VisiData's menu has each command", &[]),
    sig(&["handlers"], ":handlers", "a sheet of the Lua `vd.on` handlers", &[]),
    sig(&["validations"], ":validations", "list the `:validate` rules", &[]),
    sig(&["plan"], ":plan", "the query plan in the sidebar, then the optimized plan, then closed", &[]),
    sig(&["sidebar"], ":sidebar [column|cell|help|plan|plan-opt|<lua page>]", "toggle the sidebar, or open it on a page; `column`, `cell`, `help`, `plan`, `plan-opt` or a `vd.register_page` page",
        &[OneOf(&["column", "cell", "help", "plan", "plan-opt"])]),
    sig(&["split"], ":split", "two panes, top and bottom ([Z])", &[]),
    sig(&["vsplit"], ":vsplit", "two panes, side by side", &[]),
    sig(&["refresh"], ":refresh", "rebuild a derived sheet from its parent as it is now ([Ctrl-r])", &[]),
    sig(&["link"], ":link", "refresh this derived sheet by itself when you come back to it and its parent changed", &[]),
    sig(&["unlink"], ":unlink", "stop refreshing this derived sheet by itself", &[]),
    // files
    sig(&["open", "o"], ":open <path> [format]", "open a file as a new sheet, as on the command line; `format` as `--format` (a built-in format or a Lua loader's name)", &[Path, OneOf(FORMATS)]),
    sig(&["save", "w", "write"], ":save <path.{csv|tsv|md|parquet|jsonl|…}>", "save the view; the extension picks the format (the list is in Saving & export). In text formats, list and struct cells are written as JSON text (`[\"x\", \"y\"]`, `{\"p\": 1}`), as VisiData. `.geojson`: a feature per row, from the geometry of a GeoJSON sheet or else from `lon` and `lat`. An edited `lon` or `lat` moves its point; geometry text that isn't GeoJSON fails the save", &[Path]),
    sig(&["save-col"], ":save-col <path>", "save the current column alone, in any format `:save` writes", &[Path]),
    sig(&["save-col-keys"], ":save-col-keys <path>", "save the key columns and the current column", &[Path]),
    sig(&["save-all"], ":save-all <dir/|file>", "save every sheet on the stack (VisiData's `save-all`). A path that ends in `/`, or a directory, gets one `name.tsv` per sheet (made if missing; option `save_filetype` names another format); a `.zip` gets the same files. A `.xlsx`, `.sqlite` or `.duckdb` file gets one worksheet or table per sheet; `.md`, `.html` and `.fixed` get one table after another, each under its name; `.json` gets an object from each name to its rows. A sheet is named as `:save` names its table; a name met again, in any case, gets `_2`, `_3`, …. Any other file takes one sheet only. Files that exist are replaced only after a y/N question", &[Path]),
    sig(&["save-selected"], ":save-selected <dir/|file>", "on the sheets list ([S]): save the sheets selected with [s], as `:save-all` saves every sheet", &[Path]),
    sig(&["sysedit-selected"], ":sysedit-selected <tsv|csv|psv|json|jsonl>", "edit the selected rows' visible columns in `$VISUAL` or `$EDITOR`, as a file of that format ([g][Ctrl-o]). Cells you change there are set in the sheet, as one undo step. Rows go by position and columns by name: a column you remove stays as it is, and a file with another number of rows changes nothing. On a directory sheet, without a format: open the selected files", &[OneOf(crate::sheet::EDIT_FORMATS)]),
    sig(&["copy-row"], ":copy-row <dir>", "on a directory sheet: copy the file in the cursor row, or a directory with everything in it, into a directory. A file already there is never overwritten: it is skipped and named. Without a directory: the row into the register, as [y] on other sheets", &[Path]),
    sig(&["copy-selected"], ":copy-selected <dir>", "[:copy-row] for the selected rows' files", &[Path]),
    sig(&["tail"], ":tail <path> [--follow]", "open the last rows of a file or Parquet directory; `--follow` keeps reading as it grows", &[Path, OneOf(&["--follow"])]),
    sig(&["diff"], ":diff <path> [key1,key2,...]", "compare with a file by key columns", &[Path, Columns]),
    sig(&["source", "so"], ":source <path>", "run an ex script; one command per line (the `:` optional), each after the previous one's background work, blank lines and `#` comments skipped. From an `:open` of a missing file to the next `:open`, lines are skipped", &[Path]),
    sig(&["export"], ":export <path.py|path.sql>", "write a Polars (`.py`) or DuckDB (`.sql`) script that rebuilds the view", &[Path]),
    sig(&["save-cmdlog"], ":save-cmdlog <path>", "save the command log of every sheet as an ex script ([Ctrl-d]): `:source` or `vdrs -S` runs it. It has one command per line, with a `:cursor` line before a command that reads the cursor and a `:jump-sheet` line where the sheet changes. A command without an ex form is a `#` comment. Paths stay as you typed them", &[Path]),
    sig(&["mksession"], ":mksession [path]", "save the sheets as a session", &[Path]),
    sig(&["open-dir-parent"], ":open-dir-parent", "on a directory sheet, the parent directory; on another sheet its source: the sheet it came from, or the directory of its file ([`])", &[]),
    sig(&["open-syspaste"], ":open-syspaste [filetype]", "the clipboard's text as a new sheet `syspaste` of that built-in format (default `tsv`), as [g][P]. The text comes from `clipboard_paste_cmd` (or the platform's paste command), else the last paste into the terminal (over SSH). Blank lines and blanks at its start and end are dropped first", &[Text]),
    sig(&["open-url"], ":open-url", "run `$BROWSER` on the current cell's text; vdrs hands the terminal over until it exits. A text that starts with `-` is refused: the browser would read it as an option", &[]),
    sig(&["patch"], ":patch cells <column> <file> | :patch rows <file>", "restore pasted cells or added rows from a Parquet file; sessions use it", &[OneOf(&["cells", "rows"]), Column, Path]),
    sig(&["trust"], ":trust [view|off]", "run the project's `.vdrs.lua`, show it, or stop trusting it", &[OneOf(&["view", "off"])]),
    // rows
    sig(&["filter"], ":filter <col> <regex>", "keep the rows where the column matches a regex, ignoring case as `|`", &[Column, Text]),
    sig(&["unfilter", "clear-filter"], ":unfilter", "remove the filter", &[]),
    sig(&["filter-expr"], ":filter-expr [sql predicate]", "keep the rows where a SQL condition holds; no argument removes the filter", &[Rest(&Expr)]),
    sig(&["select", "unselect"], ":select <sql predicate> / :unselect <sql predicate>", "select or unselect the rows where a SQL condition holds", &[Rest(&Expr)]),
    sig(&["select-ids"], ":select-ids <id,id,...>", "select rows by id; sessions use it", &[Text]),
    sig(&["select-first"], ":select-first", "on a frequency sheet: select the source sheet's first row of each bin", &[]),
    sig(&["select-equal-selected"], ":select-equal-selected", "select the rows whose current column holds a value of a selected row", &[]),
    sig(&["select-random"], ":select-random <n>", "select `n` random rows; rows already selected stay selected", &[Number]),
    sig(&["select-around-n"], ":select-around-n <n>", "select the `n` rows before and after each selected row", &[Number]),
    sig(&["random-rows"], ":random-rows <n>", "a sheet `<name>_sample` of `n` random rows, in the order of this sheet", &[Number]),
    sig(&["hits"], ":hits <regex> (every column)", "a sheet of the search hits: every cell of the view that matches (as [g][/]); columns `row`, `column`, `value` and the key columns, at most 100,000. [Enter] on a hit goes to that cell; the hit sheet stays open ([S] to come back)", &[Text]),
    sig(&["highlight-clear"], ":highlight-clear", "stop marking the last search's matches; [n] still searches", &[]),
    sig(&["sort"], ":sort [+|-]<col>", "sort by a column; `+` (the default) ascending, `-` descending", &[Column]),
    sig(&["unsort", "clear-sort"], ":unsort", "clear the sort (vim profile [z][o])", &[]),
    sig(&["cursor"], ":cursor <row> [column]", "move to a row (from 1) and the named column", &[Number, Column]),
    sig(&["go-row-number"], ":go-row-number <n>", "move to row `n`, from 0; a negative `n` counts from the end, as `:go-row-number -1` ([z][r])", &[Number]),
    sig(&["jumps"], ":jumps", "the jumplist: where the cursor was before each big jump ([g][g], [G], `:cursor`, [n]/[N], [Enter], [F], [S], [Ctrl-^]); `:jump-back` and `:jump-forward` walk it", &[]),
    sig(&["jump-back"], ":jump-back", "go back along the jumplist; bind it with `vd.bind`", &[]),
    sig(&["jump-forward"], ":jump-forward", "go forward along the jumplist; bind it with `vd.bind`", &[]),
    sig(&["reselect"], ":reselect", "open the last visual range again; `:'<,'>` names its rows in a range", &[]),
    sig(&["delete", "d"], ":delete", "delete the cursor row; with a range, its rows", &[]),
    sig(&["yank", "y"], ":yank", "copy the cursor row; with a range, its rows", &[]),
    sig(&["registers"], ":registers", "the registers sheet; `\"\"` is what [p] pastes, `\"0` the last copy, `\"1`–`\"9` the last cuts, `\"a`–`\"z` named ones (vim profile [\"])", &[]),
    sig(&["stats"], ":stats", "copy the selection's status-line stats to the clipboard, as TSV", &[]),
    // cells
    sig(&["edit"], ":edit <value>", "set the cursor cell; no value sets null", &[Values]),
    sig(&["setcol"], ":setcol <value> (current column, selected rows)", "set the current column of the selected rows to a value", &[Values]),
    sig(&["setcol-fake"], ":setcol-fake <kind> (current column, selected rows)", "set the current column of the selected rows to fake values; kinds `name`, `first_name`, `last_name`, `email`, `phone`, `address`, `city`, `country`, `company`, `job`, `word`, `sentence`, `uuid`, `ipv4`, `date`, `int` and `float`. Equal values get equal fakes; an empty cell stays empty. One undo step. Needs a build with `--features fake`", &[OneOf(crate::fake::KINDS)]),
    sig(&["fake-mask"], ":fake-mask <kind> (current column, every row; needs fake_seed)", "mask the current column with repeatable fakes; every row's value becomes a fake that only the value, the column name and option `fake_seed` decide. So the mask repeats, and a join on two masked columns of the same name still matches. It keeps how often each value occurs, so it doesn't hide data from a reader who knows those counts. Needs a build with `--features fake`", &[OneOf(crate::fake::KINDS)]),
    sig(&["setexpr"], ":setexpr <sql expression> (current column, selected rows)", "set the current column of the selected rows to a SQL expression. A result the column's type can't hold without loss (a float into an int column, a datetime into a date) is refused: CAST it", &[Rest(&Expr)]),
    sig(&["setcell-expr"], ":setcell-expr <sql expression> (current cell)", "set the current cell to a SQL expression over its row ([z][=])", &[Rest(&Expr)]),
    sig(&["setcol-fill"], ":setcol-fill", "fill down ([f])", &[]),
    sig(&["note"], ":note [text]", "note on the cursor cell; no text deletes it", &[Text]),
    sig(&["notes"], ":notes", "a sheet of this file's notes; [Enter] jumps to the cell", &[]),
    // columns
    sig(&["rename"], ":rename <new-name> (operates on current column)", "rename the current column; a visible column of that name refuses, a hidden one moves aside to `name_1`", &[Text]),
    sig(&["clean-names"], ":clean-names", "make every visible column name an identifier; a run of other characters becomes one `_`, none at either end (`First Name` → `First_Name`). One undo step", &[]),
    sig(&["type"], ":type int|float|string|date|datetime|date-only|currency|decimal|json|len|floatsi|any|customdate <format>", "convert the current column. `decimal` is exact: it keeps digits, `.`, `+` and `-`, reads `(12.34)` as −12.34, and keeps as many digits after the point as the column's longest (at most 18). `floatsi` reads SI suffixes: `1.2k` is 1200, `5u` is 0.000005. `any` drops the type you gave: the column shows as it was read ([z][~]). `customdate` reads text as dates in a strptime format, as `:type customdate %d/%m/%Y`, and shows them in it; a time in the format (`%H:%M`) makes a datetime, and text that doesn't match is null", &[OneOf(TYPES)]),
    sig(&["type-customdate-selected"], ":type-customdate-selected <format>", "on the columns sheet: read the selected columns as dates in a strptime format, as [z@] does for one", &[Text]),
    sig(&["hide"], ":hide [column]", "hide the current or the named column", &[Column]),
    sig(&["unhide", "unhide-cols"], ":unhide", "show all hidden columns", &[]),
    sig(&["uniform", "hide-uniform"], ":uniform", "hide the columns with one distinct value", &[]),
    sig(&["key"], ":key", "toggle the current column as a key", &[]),
    sig(&["unkey"], ":unkey", "clear the key columns", &[]),
    sig(&["order"], ":order [column…]", "these columns first, in this order ([H] [L] slide one); no columns: back to the file's order", &[Rest(&Column)]),
    sig(&["freeze"], ":freeze", "freeze the columns up to the cursor at the left edge (vim profile [z][s])", &[]),
    sig(&["freeze-col"], ":freeze-col", "a frozen copy of the current column, as [']", &[]),
    sig(&["unfreeze"], ":unfreeze", "unfreeze the columns (vim profile [z][c])", &[]),
    sig(&["width"], ":width N (1 or more)", "the current column's width ([z][_])", &[Number]),
    sig(&["widths"], ":widths N (1 or more)", "every visible column's width ([g][z][_])", &[Number]),
    sig(&["height"], ":height N (1 or more)", "the cursor row's height in lines ([z][v]); [v] toggles it", &[Number]),
    sig(&["precision"], ":precision [0-15]", "decimals in this float column ([Alt-+] / [Alt--]); none: the default", &[Number]),
    sig(&["fmtstr"], ":fmtstr [fmt]", "this column's format; `%.Nf` or `{:,.2f}` for a number, strftime for a date ([F] counts by it), none: the default", &[Text]),
    sig(&["setcol-format-enum"], ":setcol-format-enum [value=text …]", "show each of these values as its text, in this column; a value not listed shows as it is, and a text can't hold a space. Display only: the values stay. None: the default", &[Text]),
    sig(&["addcol"], ":addcol <name>", "an empty text column ([z][a])", &[Text]),
    sig(&["derive"], ":derive <name> = <sql expression>", "add a column computed from a SQL expression", &[Rest(&Expr)]),
    sig(&["capture"], ":capture <regex with groups>", "a column of the regex's groups in the current column ([;])", &[Text]),
    sig(&["addcol-split"], ":addcol-split <regex>", "a list column of the current column's text split at the regex; [(] expands it (option `regex_maxsplit`: the most splits)", &[Text]),
    sig(&["expand"], ":expand [depth] (0 = all the way)", "expand the struct or list column `depth` levels ([z][(])", &[Number]),
    sig(&["contract"], ":contract [depth] (0 = all the way)", "fold expanded columns back into their struct, `depth` levels ([z][)])", &[Number]),
    sig(&["join-cols"], ":join-cols", "on the columns sheet: a column joining the selected columns' values; `value_joiner` goes between them (an empty cell joins as empty text). It is named after them, joined with `name_joiner` (`region_rep`), and goes before the cursor row's column. A `:derive` step, so [U], `:export` and sessions follow it", &[]),
    sig(&["color"], ":color <column|*> <sql predicate> <style> (red, bg=yellow,bold …)", "paint the cells where a SQL condition holds; `*` paints the rows. A style `@<column>` takes each row's style from that column's cell", &[Column, Rest(&Expr)]),
    sig(&["color-cell-from-col"], ":color-cell-from-col <column>", "paint each cell of the current column with the style its row holds in another column (`red`, `bg=yellow,bold`); a cell with no style there stays as it was (VisiData's `color-cell-from-col`)", &[Column]),
    sig(&["color-row-from-col"], ":color-row-from-col <column>", "paint each row with the style it holds in a column (VisiData's `color-row-from-col`)", &[Column]),
    sig(&["nocolor"], ":nocolor [col|*]", "clear color rules; a column's, the row rules (`*`), or with no argument all", &[Column]),
    sig(&["scale"], ":scale <column> [low-color high-color]", "color a number column's cells from low to high by value", &[Column, Text, Text]),
    sig(&["databar"], ":databar <column>", "a bar behind each cell of a number column, by value. With values on both sides of 0, bars grow from 0: negative ones left, in red, positive ones right. All at or below 0: red bars from the right edge. Run again on the same column, it takes the column's range again and replaces the earlier bars (`:scale` the same)", &[Column]),
    sig(&["validate"], ":validate <column> [sql predicate]", "edits of the column must keep a SQL condition; no condition clears it", &[Column, Rest(&Expr)]),
    sig(&["addcol-shell"], ":addcol-shell [delay=<seconds>] <command>", "a column of a shell command's output, one run per row ([z][;]). `$name` or `${two words}` is the row's cell in that column; in single quotes it stays as it is. A command that fails gives an empty cell. Commands run ten at a time, and `delay=` spaces their starts. Asks first above 100 rows, and always when a script or a macro runs it", &[Rest(&Text)]),
    sig(&["addcol-histogram"], ":addcol-histogram", "add a column of `■` bars for the current column; none at its smallest value, 20 at its largest, none for NaN and infinities. It is named `col_histogram`, a derived column, so it saves and exports. `:databar` draws a bar inside the cell instead", &[]),
    sig(&["addcol-sparkline"], ":addcol-sparkline", "add a `sparkline` column; a `▁`…`▇` for each visible number column that isn't a key, scaled between the row's smallest and largest value. A derived column", &[]),
    // aggregation and reshaping
    sig(&["aggregate"], ":aggregate <names> (current column)", "add aggregators to the current column ([+])", &[Rest(&Aggregator)]),
    sig_named(&["addcol-aggregate"], ":addcol-aggregate <agg> … [col=<col>] [by=<col,…>] [order=<col,-col,…>] [name=<name>] [cast=<col:type,…>]", "a column per aggregator of the current column, named `col_agg` and placed after it, as `:addcol-aggregate sum rank`. A group aggregator (the ones [+] takes) gives each row its group's value. A running one (`cumsum`, `cummin`, `cummax`, `cummean`) gives the value over the group's rows up to the row; a rolling one (`sum`, `mean`, `min`, `max` or `stdev` with `:<n>`, as `stdev:20`, named `col_stdev20`) over the row and the `n - 1` rows above it, nulls skipped, fewer at the start. `delta` is the change from the row above, `pct` the ratio change (`value / previous - 1`), null on a group's first row and after a null or a 0. `rank` numbers the rows 1, 2, … by `order=` (none: by the column, descending when the sheet sorts it so), ties sharing a number; it needs a key column unless `by=` or `col=` is given. `window:<before>:<after>` lists the values around each row, named `col_window2_0` for `window:2:0`. A row with a null value gets null from all but the group aggregators. The groups are the key columns' values (none: the whole sheet), and the rows go in the sheet's sort order. `by=` gives the groups, `order=` the row order (`-col` descending, `+col` ascending, as for `:sort`), `name=` the name of a single new column, and `cast=col:int|float|str` a type to read a column as, groups included (`string` too, as for `:type`). With `col=`, the command reads nothing from the sheet: `:addcol-aggregate pct col=close by=ticker order=date`. Sessions and `:export` write that form. A window counts rows, not time. Like `:aggregate`, it reads every row of the sheet, filtered out or not: to count only some rows, copy them first with [\"]", &[Rest(&ColumnAggregator)], &[("col", Column), ("by", Columns), ("order", Columns), ("name", Text), ("cast", Columns)]),
    sig(&["addcol-aggr"], ":addcol-aggr <agg> [column]", "on a pivot sheet: a column that aggregates the source of the current column, or of `column`, over each row's group, whatever the pivoted value. It goes after the current column and is named `col_agg`, as `qty_mean`. Several aggregators go in quotes: `:addcol-aggr \"sum mean\"`. A pivot with an edited key column refuses it", &[Aggregator, Column]),
    sig(&["addcol-rank-sheet"], ":addcol-rank-sheet", "a column `sheet_sheetrank` after the current one: each row's rank by its key values, ties sharing a number. Sorted key columns count first, in their sort direction, then the other keys ascending; a null ranks lowest (VisiData's `addcol-rank-sheet`)", &[]),
    sig(&["addcol-source"], ":addcol-source", "the current column, made with `=`, added to the sheet this one was made from (a frequency table's source, a copy's original), as its last column; that sheet's `U` takes it back (VisiData's `addcol-source`)", &[]),
    sig(&["addcol-incr"], ":addcol-incr", "number the rows ([i])", &[]),
    sig(&["addcol-incr-key"], ":addcol-incr-key", "number the rows, restarting at each new key", &[]),
    sig(&["setcol-incr"], ":setcol-incr", "number the selected rows ([g][i])", &[]),
    sig_named(&["pivot"], ":pivot <index,…> <on> <values> [agg=<agg>]", "a pivot table: a row per combination of the `index` columns' values, a column per value of `on`, each cell the `agg=` (default `sum`) of `values`", &[Columns, Column, Column], &[("agg", Aggregator)]),
    sig_named(&["melt", "unpivot"], ":melt <on,…> [index=<col,…>]", "turn the `on` columns into rows; the `index=` columns stay as row keys", &[Columns], &[("index", Columns)]),
    sig(&["melt-regex"], ":melt-regex <regex>", "melt the non-key columns whose name matches the regex, keys kept. Its last capture group names the value column and the groups before it become `Variable` columns: `(.*)_(.*)` turns `unit_cost` and `total_cost` into rows `unit` and `total` with a `cost` column. One group: `Variable` and `Value`", &[]),
    sig(&["join"], ":join <file|sheet> <key1,key2,...> [inner|left|full|merge|extend|diff] | :join <file|sheet> [append|concat]", "join with a file or sheet. `left` keeps every row on the left (VisiData's `outer`, a name `:join` takes too); `diff` keeps only the rows with no match on the other side. Key columns of different types match by the text they show, numbers by value", &[Source, Columns, OneOf(JOIN_MODES)]),
    sig(&["join-all"], ":join-all <inner|left|full|merge|extend|append|concat|diff>", "join this sheet with every sheet below it, nearest first, on this sheet's key columns (same names in the others), as `:join-all full`; `append` and `concat` need no keys, and `diff` takes exactly two sheets. On the sheets list ([S]) it joins the sheets selected with [s], the most recently used first. An edit there goes back to the sheet its cell came from, as with `:join`", &[OneOf(JOIN_MODES)]),
    sig(&["join-sheets-cols"], ":join-sheets-cols <inner|left|full|merge|extend|append|concat|diff>", "on the columns sheet: join the sheets of the columns selected with [s], with those columns as the join keys. The first selected column of each sheet pairs with the first of the others, and so on, so each sheet needs the same number of them; names can differ, and the result has the first sheet's names. The sheets keep their own keys. `:join-cols-full` is `:join-sheets-cols full`", &[OneOf(JOIN_MODES)]),
    sig(&["lookup"], ":lookup <sheet|file> <key>[=<theirkey>] [<name>=]<col>[,…]", "add another sheet's columns by key (XLOOKUP)", &[Source, Text, Text]),
    sig(&["sql"], ":sql <SELECT ... FROM self ...>", "a new sheet from a SQL query on `self` and `s<id>`", &[Rest(&Expr)]),
    sig(&["exec-sql"], ":exec-sql <statements> (in a .duckdb file)", "run SQL in this sheet's `.duckdb` file through the `duckdb` program", &[Rest(&Expr)]),
    sig(&["addcol-window"], ":addcol-window <before> <after>", "a column of each row's neighbours in the current column ([w]); `col_window` lists the values from `before` rows above to `after` below, in the sheet's sort order as it is then, and the first and last rows get shorter lists (VisiData's `addcol-window`). `:derive ma = array_mean(col_window)` is a moving average, `array_sum` a moving total; `:addcol-aggregate mean:3` gives a trailing one without the list. `:addcol-aggregate window:2:0 by=g` takes the windows within each group of `g`. Frequency, filters, selects and dives compare a list by its JSON text (`[1, 2.5, null]`), as `:save` writes it. Arithmetic on the list itself (`col_window + 1`) is refused, and so is a type other than `len`", &[Number, Number]),
    sig(&["bin"], ":bin [n | edge edge…] (n 1–1000; edges ascending)", "a column naming each row's range of the current number column; `col_bin` holds text such as `1.00 - 4.00`, a `:derive`. With no argument, the ranges [F] counts with `numeric_binning` (`histogram_bins` of them, default the square root of the row count); with `n`, that many: the same labels, and each value in the same range. Each range includes its lower edge, the last its upper one too. A column of few whole numbers gets its values, as [F]. Given edges in ascending order, as `:bin 0 10 100`, a value outside them gets an empty cell; the labels keep two decimals, or as many as an edge has (`:bin 1 2.125 4`: `1.000 - 2.125`). Group by it with [F], [W] or `by=`; for a histogram in order, [F] on the number column itself", &[Rest(&Number)]),
    sig_named(&["plot"], ":plot <x> <y,…> [by=<col,…>] [top=<n>]", "plot columns against `x` (numbers or dates), a series per combination of the `by=` columns' values; `top=n` (1–50, default 6) gives the `n` most frequent groups a series each, the rest share `other`", &[Column, Columns], &[("by", Columns), ("top", Number)]),
    sig_named(&["line"], ":line <x> <y,…> [by=<col,…>] [top=<n>]", "a line plot of columns against `x` (numbers or dates), a line per combination of the `by=` columns' values; `top=n` as for `:plot`", &[Column, Columns], &[("by", Columns), ("top", Number)]),
    sig_named(&["map"], ":map <lon> <lat> [by=<col,…>]", "points over the world map, a color per combination of the `by=` columns' values", &[Column, Column], &[("by", Columns)]),
    sig_named(&["bar"], ":bar [<x> <y,…> [agg=<agg>] [by=<col,…>] [top=<n>]]", "bars; on a frequency table its counts, with columns a bar per row of `x` (grouped for more than one `y`), with `agg=` a bar per label, with `by=` a bar per label and group (summed unless `agg=` says otherwise); `top=n` as for `:plot`", &[Column, Columns], &[("agg", Aggregator), ("by", Columns), ("top", Number)]),
    sig(&["graph-grid"], ":graph-grid", "on a plot: dotted grid lines at round values of both axes, each labelled, or off again (option `disp_graph_grid`)", &[]),
    sig(&["resize-x-input"], ":resize-x-input <min> <max>", "on a plot: show this x range ([x]); a date axis takes `2024-01-31` or `2024-01-31T10:00`. With no argument, the line opens with the range in view", &[Text, Text]),
    sig(&["resize-y-input"], ":resize-y-input <min> <max>", "on a plot: show this y range ([y]), as `:resize-x-input`", &[Number, Number]),
    sig(&["set-aspect"], ":set-aspect <ratio>", "on a plot: draw one x unit as long as `ratio` y units ([z][_]), through every zoom; `0` turns it off", &[Number]),
    sig(&["draw-refline-x"], ":draw-refline-x <value …>", "on a `:plot` or `:line`: a vertical line at each value ([g][x]), as `:draw-refline-x 100 200`. With no argument, the line opens with the middle of the cursor box", &[Rest(&Text)]),
    sig(&["draw-refline-y"], ":draw-refline-y <value …>", "on a `:plot` or `:line`: a horizontal line at each value ([g][y])", &[Rest(&Number)]),
    sig(&["erase-refline-x"], ":erase-refline-x <value …>", "on a plot: remove the vertical lines at these values ([z][x]); `:erase-reflines-x` ([g][z][x]) removes them all. With no argument, the line opens with the first one", &[Rest(&Text)]),
    sig(&["erase-refline-y"], ":erase-refline-y <value …>", "on a plot: remove the horizontal lines at these values ([z][y]); `:erase-reflines-y` ([g][z][y]) removes them all", &[Rest(&Number)]),
    sig(&["qq"], ":qq", "normal QQ plot of the cursor column; pushes its rows with a finite number (no null, NaN or ±inf) sorted by it, with `normal_quantile` (where the value would sit in a normal distribution) and `normal_fit` (the mean plus the stdev times that quantile), then plots both against `normal_quantile`. Points along the `normal_fit` line: about normal. Points that bend above it on the right: a long right tail. [s] on the plot selects the rows in the box; [q] goes back to the sorted rows", &[]),
    sig(&["footer"], ":footer", "turn the aggregator rows under the table off or on; they are on by default, as in VisiData. As soon as a column has a [+] aggregator, a grey row per aggregator name shows its value under each column that has it, over every row of the filtered view, in the column's number format, with the name on the right (`sum`, `max`). A value wider than its column runs right. The rows follow filters and edits, computed in the background (dim while they catch up). Same as `:set disp_footer false` / `true`", &[]),
    // undo and options
    sig(&["undo"], ":undo", "undo", &[]),
    sig(&["redo"], ":redo", "redo", &[]),
    sig(&["earlier", "later"], ":earlier [n] / :later [n]", "walk undo states back or on in the order they were made, across branches; `n` states, default 1, as vim's `:earlier`. Bind them with `vd.bind`; they have no keys", &[Number]),
    sig(&["undotree", "undo-tree"], ":undotree", "a sheet of the current sheet's states: id, parent, how long ago, the change (indented by depth, so branches show), `*` on the current one. [Enter] goes back to the state under the cursor", &[]),
    sig(&["addcol-bulk"], ":addcol-bulk <n>", "`n` empty columns after the cursor ([g][z][a])", &[Number]),
    sig(&["addcol-incr-step"], ":addcol-incr-step <step>", "a column counting by a step; `incr_base`·step, (`incr_base`+1)·step, … ([z][i]). The step is a whole number, as `:addcol-incr-step 5`", &[Number]),
    sig(&["setcol-incr-step"], ":setcol-incr-step <step>", "count by a step in the selected rows of the current column; `incr_base`·step, (`incr_base`+1)·step, … ([g][z][i])", &[Number]),
    sig(&["set"], ":set <option> [value]", "change an option for this run; any `vd.option` name, no value shows it, `\"\"` is empty text. Sessions write it; `init.lua` isn't touched", &[OptionName, OptionValue]),
];

/// The signature `name` (or an alias) has.
pub fn signature(name: &str) -> Option<&'static Signature> {
    SIGNATURES.iter().find(|s| s.names.contains(&name))
}

/// The usage text of `name`'s signature. A name without one fails the build
/// where `parse` calls this in a `const`.
pub const fn usage_of(name: &str) -> &'static str {
    signature_of(name).usage
}

/// `name`'s signature. A name without one fails the build where `parse`
/// calls this in a `const`.
pub(crate) const fn signature_of(name: &str) -> &'static Signature {
    let mut i = 0;
    while i < SIGNATURES.len() {
        let names = SIGNATURES[i].names;
        let mut j = 0;
        while j < names.len() {
            if eq(names[j].as_bytes(), name.as_bytes()) {
                return &SIGNATURES[i];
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

#[cfg(test)]
mod tests {
    use super::*;

    /// A usage with named parameters lists one `<…>` per positional one, then
    /// one `[name=<…>]` per named one, in table order (S-85).
    #[test]
    fn named_usage_matches_the_parameters() {
        for s in SIGNATURES.iter().filter(|s| !s.named.is_empty()) {
            let (mut positional, mut named) = (0, vec![]);
            for (i, _) in s.usage.match_indices('<') {
                let before = &s.usage[..i];
                match before.strip_suffix('=') {
                    Some(b) => named.push(b.rsplit(['[', ' ']).next().unwrap_or("")),
                    None => positional += 1,
                }
            }
            let want: Vec<&str> = s.named.iter().map(|(n, _)| *n).collect();
            assert_eq!((positional, named), (s.args.len(), want), "{}", s.usage);
        }
    }
}
