//! Files on disk: the default `init.lua`, the vim profile, `macros.lua`,
//! `options.lua`, project `.vdrs.lua` and `:trust`.

use super::*;

/// One binding of the vim profile (S-26 D): `on` is space-separated key
/// names, `action` `None` unbinds the key, `note` is guide markup (S-80).
#[derive(Debug)]
pub struct VimKey {
    pub on: &'static str,
    pub action: Option<&'static str>,
    pub note: &'static str,
}

/// The keys where vim and VisiData disagree. The guide's vim table and
/// [`vim_profile`] are generated from it.
#[rustfmt::skip]
pub const VIM_KEYS: &[VimKey] = &[
    VimKey { on: ".", action: Some("repeat_last"), note: "" },
    VimKey { on: "$", action: Some("goto_rightmost"), note: "" },
    VimKey { on: "<C-d>", action: Some("half_page_down"), note: "" },
    VimKey { on: "<C-u>", action: Some("half_page_up"), note: "" },
    VimKey { on: "<C-r>", action: Some("redo"), note: "" },
    VimKey { on: "<C-o>", action: Some("jump_back"), note: "" },
    VimKey { on: "<C-i>", action: Some("jump_forward"), note: "apart from [Tab] where the terminal tells them apart" },
    VimKey { on: "g v", action: Some("reselect"), note: "" },
    VimKey { on: "x", action: Some("cut_cell"), note: "" },
    VimKey { on: "H", action: Some("screen_top"), note: "" },
    VimKey { on: "M", action: Some("screen_middle"), note: "`:melt` melts here" },
    VimKey { on: "L", action: Some("screen_bottom"), note: "" },
    VimKey { on: "z t", action: Some("scroll_top"), note: "" },
    VimKey { on: "z b", action: Some("scroll_bottom"), note: "" },
    VimKey { on: "w", action: Some("next_cell"), note: "" },
    VimKey { on: "b", action: Some("prev_cell"), note: "[Ctrl-g] cycles the sidebar" },
    VimKey { on: "e", action: Some("last_cell"), note: "[i] edits" },
    VimKey { on: "i", action: Some("start_edit_input"), note: "" },
    VimKey { on: "}", action: Some("next_value"), note: "" },
    VimKey { on: "{", action: Some("prev_value"), note: "" },
    VimKey { on: "*", action: Some("search_cell"), note: "" },
    VimKey { on: "#", action: Some("searchr_cell"), note: "[z][#] casts to integer" },
    VimKey { on: "z #", action: Some("type_cast_int"), note: "" },
    VimKey { on: "<C-w> s", action: Some("split"), note: "" },
    VimKey { on: "<C-w> v", action: Some("vsplit"), note: "" },
    VimKey { on: "<C-w> w", action: Some("focus_pane"), note: "" },
    VimKey { on: "<C-w> o", action: Some("close_pane"), note: "" },
    VimKey { on: "<C-w> q", action: Some("close_pane"), note: "" },
    VimKey { on: "Z Z", action: Some("pop_sheet"), note: "" },
    VimKey { on: "d", action: Some("operator_delete"), note: "[d][d] deletes the row; [d] and a motion cut its rows" },
    VimKey { on: "y", action: Some("operator_yank"), note: "[y][y] copies the row" },
    VimKey { on: "c", action: Some("operator_change"), note: "sets the column on the rows it acts on, after a prompt" },
    VimKey { on: "\"", action: Some("register_prefix"), note: "[\"][a][y] copies into register a, [\"][a][p] pastes from it, [\"][+] is the system clipboard; `:dupsel` opens the selected rows as a sheet" },
    VimKey { on: "m", action: Some("set_mark"), note: "[m][a] marks the cell as a; [Q] records macros" },
    VimKey { on: "'", action: Some("go_mark"), note: "['][a] goes to mark a, on its sheet; `:freeze-col` makes a frozen copy" },
    VimKey { on: "q", action: Some("pop_sheet"), note: "back, as the default keys; [Q] records macros" },
    VimKey { on: "Q", action: Some("record_macro"), note: "[Q][a] records into register a, [Q] stops; [Z][Z] or `:q` closes the sheet" },
    VimKey { on: "@", action: Some("play_macro"), note: "[@][a] plays register a, [@][@] the last one; [z][@] casts to date" },
    VimKey { on: "z @", action: Some("type_cast_date"), note: "" },
    VimKey { on: "z s", action: Some("freeze_column"), note: "" },
    VimKey { on: "z c", action: Some("unfreeze_all"), note: "" },
    VimKey { on: "z o", action: Some("clear_sort"), note: "" },
    VimKey { on: "<C-v>", action: Some("visual_block"), note: "" },
];

/// `vd.option("keymap", "vim")`: [`VIM_KEYS`] as `vd.bind` patches over the
/// defaults, plus normal mode in prompts. Copy it into init.lua to change it.
pub fn vim_profile() -> String {
    let lua_keys = |on: &str| {
        let keys: Vec<String> = on.split(' ').map(lua_str).collect();
        if keys.len() == 1 { keys[0].clone() } else { format!("{{{}}}", keys.join(", ")) }
    };
    let mut out = String::from(
        "-- vdrs vim profile\n\
         local function b(keys, action) vd.bind(\"sheet\", keys, action, \"vim: \" .. action) end\n",
    );
    for k in VIM_KEYS {
        out += &match k.action {
            Some(a) => format!("b({}, \"{a}\")\n", lua_keys(k.on)),
            None => format!("vd.unbind(\"sheet\", {})\n", lua_keys(k.on)),
        };
    }
    out + "vd.bind(\"input\", \"<Esc>\", \"input_normal\", \"vim: normal mode\")  -- Esc again cancels\n"
}

/// First TUI start: write [`default_init_lua`] where `init.lua` goes, unless
/// a file is there. A failed write (read-only home) is not worth a warning.
pub fn ensure_default_config() {
    if let Some(p) = default_config_path() {
        let _ = write_default_config(&p);
    }
}

/// Create `path` holding [`default_init_lua`]; never replaces a file.
pub(super) fn write_default_config(path: &Path) -> std::io::Result<()> {
    use std::io::Write;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let mut f = std::fs::OpenOptions::new().write(true).create_new(true).open(path)?;
    f.write_all(default_init_lua().as_bytes())
}

/// The `init.lua` written on first run: every default, commented out, so a
/// later release's defaults still apply until a line is uncommented.
pub fn default_init_lua() -> String {
    let mut out = String::from(
        "-- vdrs config: loaded at startup, reloaded when saved.\n\
         -- vdrs wrote this file because there was none. Every line below is a\n\
         -- default, commented out: uncomment and edit one to change it. Deleting\n\
         -- the file is safe; the next start writes a fresh one.\n\
         -- Pre-alpha: the Lua API may change in any release until beta.\n\
         -- Guide: https://neumann-mlucas.github.io/visidata-rs/\n\
         \n\
         -- Theme: \"dark\" or \"light\".\n\
         -- vd.set_theme(\"dark\")\n\
         \n\
         -- System clipboard (Y, gY, zY, gzY): a command that reads stdin, or \"osc52\".\n\
         -- Default: osc52 over SSH, else wl-copy / xclip / pbcopy / clip.exe.\n\
         -- vd.option(\"clipboard_copy_cmd\", \"xclip -selection clipboard -filter\")\n\
         -- zP, gzP read it back with a command that prints it. Default: none over SSH\n\
         -- (paste with the terminal), else wl-paste / xclip -o / pbpaste / powershell.\n\
         -- vd.option(\"clipboard_paste_cmd\", \"xclip -selection clipboard -o\")\n\
         \n\
         -- .duckdb files: the DuckDB program vdrs runs. Default: duckdb on PATH.\n\
         -- vd.option(\"duckdb_cmd\", \"/usr/local/bin/duckdb\")\n\
         \n\
         -- .csv files: drop blanks at the start of each cell and name (VisiData's).\n\
         -- vd.option(\"csv_skipinitialspace\", \"true\")\n\
         \n\
         -- .xlsx files: X_fontColor and X_fillColor (AARRGGBB) after each column X.\n\
         -- Default off.\n\
         -- vd.option(\"xlsx_meta_columns\", \"true\")\n\
         \n\
         -- Directories: levels of subdirectories listed (0: none), and dot files.\n\
         -- vd.option(\"dir_depth\", \"0\")\n\
         -- vd.option(\"dir_hidden\", \"false\")\n\
         \n\
         -- S3 (build with --features s3): an S3-compatible service, unsigned requests.\n\
         -- vd.option(\"s3_endpoint\", \"http://localhost:9000\")\n\
         -- vd.option(\"s3_anon\", \"false\")\n\
         \n\
         -- Postgres (build with --features postgres): the schema of postgres://host/db/table.\n\
         -- vd.option(\"postgres_schema\", \"public\")\n\
         \n\
         -- Mark the last search's matches in the cells it searched (VisiData's).\n\
         -- vd.option(\"highlight_search\", \"false\")\n\
         \n\
         -- .csv and .tsv files: leave out lines this regex matches at their start\n\
         -- (case ignored), such as comments. Default: none.\n\
         -- vd.option(\"regex_skip\", \"#\")\n\
         \n\
         -- Saved .json and .jsonl: characters past ASCII as \\u escapes (VisiData's).\n\
         -- vd.option(\"json_ensure_ascii\", \"false\")\n\
         \n\
         -- setcol-fake, :fake-mask and vd.fake (build with --features fake): the\n\
         -- seed (empty: a new one each time; :fake-mask needs one) and the locale.\n\
         -- vd.option(\"fake_seed\", \"my salt\")\n\
         -- vd.option(\"fake_locale\", \"en\")\n\
         \n\
         -- Keys: \"visidata\" (default) or \"vim\": rebinds the keys where vim and VisiData\n\
         -- disagree (d/y/c operators, Q macros, m/' marks, w/b/e cell motions); q back,\n\
         -- u unselect, U undo and R redo as in the default keys.\n\
         -- vd.option(\"keymap\", \"vim\")\n\
         \n\
         -- Decimals of every float column (\"%.Nf\" or \"{:.Nf}\"). Default: shortest\n\
         -- exact text, up to 15 significant digits. Alt++ / Alt+- / :precision per column.\n\
         -- vd.option(\"disp_float_fmt\", \"%.2f\")\n\
         \n\
         -- F on a number column: ranges instead of values. Default off. histogram_bins:\n\
         -- how many (0: the square root of the row count).\n\
         -- vd.option(\"numeric_binning\", \"true\")\n\
         -- vd.option(\"histogram_bins\", \"0\")\n\
         \n\
         -- Aggregator columns of the describe sheet (I). Default mean stdev, as VisiData.\n\
         -- vd.option(\"describe_aggrs\", \"mean stdev skew kurtosis outliers\")\n\
         \n\
         -- First number of i, gi and :addcol-incr-key. Default 1.\n\
         -- vd.option(\"incr_base\", \"1\")\n\
         \n\
         -- Rows read as column names (csv, tsv, xlsx, fixed width, usv); 0 names\n\
         -- them column_1, column_2, … Default 1.\n\
         -- vd.option(\"header\", \"1\")\n\
         \n\
         -- More load options for later opens, as VisiData's: field separator and\n\
         -- quote of .csv, separator of .tsv (one ASCII character), lines left out\n\
         -- before the header (.csv, .tsv), rows read at most, the format when none\n\
         -- is named (as -f; empty: from the extension), names as a_b identifiers.\n\
         -- vd.option(\"csv_delimiter\", \",\")\n\
         -- vd.option(\"csv_quotechar\", \"\\\"\")\n\
         -- vd.option(\"delimiter\", \"\\t\")\n\
         -- vd.option(\"skip\", \"0\")\n\
         -- vd.option(\"max_rows\", \"1000000000\")\n\
         -- vd.option(\"filetype\", \"\")\n\
         -- vd.option(\"clean_names\", \"false\")\n\
         \n\
         -- zM on an empty list keeps the row, key and value empty. Default off.\n\
         -- vd.option(\"unfurl_empty\", \"true\")\n\
         \n\
         -- :join-cols puts name_joiner between the column names and value_joiner\n\
         -- between the values. Defaults \"_\" and one space.\n\
         -- vd.option(\"name_joiner\", \"_\")\n\
         -- vd.option(\"value_joiner\", \" \")\n\
         \n\
         -- A Lua loader's poll sheet keeps this many rows, the newest. 0: all.\n\
         -- vd.option(\"source_max_rows\", \"1000000\")\n\
         \n\
         -- A row per + aggregator under the table, as VisiData. Default on; :footer\n\
         -- turns it off or on.\n\
         -- vd.option(\"disp_footer\", \"false\")\n\
         \n\
         -- A ─ rule under the header row. Default off.\n\
         -- vd.option(\"disp_header_rule\", \"true\")\n\
         \n\
         -- Display, as VisiData's: date columns without a format of their own\n\
         -- (strftime; default 2024-01-31), the widest a column sizes itself to\n\
         -- (default 40, VisiData 20), the mark of a cut cell, the second pane's\n\
         -- percent after Z (0: half; zZ), rows per wheel step (sign ignored).\n\
         -- vd.option(\"disp_date_fmt\", \"%b %d, %Y\")\n\
         -- vd.option(\"default_width\", \"20\")\n\
         -- vd.option(\"disp_truncator\", \"…\")\n\
         -- vd.option(\"disp_splitwin_pct\", \"30\")\n\
         -- vd.option(\"scroll_incr\", \"-3\")\n\
         \n\
         -- Dotted grid lines on plots, at the axis ticks. Default off; v on a plot\n\
         -- turns them on or off.\n\
         -- vd.option(\"disp_graph_grid\", \"true\")\n\
         \n\
         -- Key hints on the status line: a command's g and z forms, the sheet's main\n\
         -- keys. Default on.\n\
         -- vd.option(\"disp_hints\", \"false\")\n\
         \n\
         -- Milliseconds after a prefix key (g, z) before the popup of what can follow\n\
         -- shows. Default 0.\n\
         -- vd.option(\"which_key_delay\", \"300\")\n\
         \n\
         -- An edit that fails a :validate rule: \"refuse\" (default) or \"warn\" (it\n\
         -- lands, with a toast; failing cells show red either way).\n\
         -- vd.option(\"validation\", \"warn\")\n\
         \n\
         -- Mouse: wheel moves the cursor, a click picks a cell. Default off, so the\n\
         -- terminal's own text selection keeps working.\n\
         -- vd.option(\"mouse\", \"true\")\n\
         \n\
         -- Save the open sheets on quit, for vdrs -S. Default: true.\n\
         -- vd.option(\"session_autosave\", \"false\")\n\
         \n\
         -- Keys: vd.bind(layer, keys, action, description?)\n\
         --   keys: \"x\", or {\"g\", \"g\"} for a sequence; <C-d>, <CR>, <Esc>, <Tab>, …\n\
         --   action: a name below, \":ex command\", or a Lua function.\n\
         -- vd.unbind(layer, keys) removes a binding.\n",
    );
    let keymap = crate::keymap::Keymap::defaults();
    for (layer, title) in [(Layer::Sheet, "sheet"), (Layer::Input, "input")] {
        out += &format!("\n-- {title} layer\n");
        for chord in keymap.chords(layer) {
            let keys: Vec<String> = chord.on.iter().map(|k| lua_str(&k.to_string())).collect();
            let keys = match keys.as_slice() {
                [one] => one.clone(),
                many => format!("{{{}}}", many.join(", ")),
            };
            let name = match chord.run.as_slice() {
                [a] => Action::NAMED.iter().find(|(_, n)| n == a).map(|(n, _)| *n),
                _ => None,
            };
            out += &match name {
                Some(n) => format!("-- vd.bind(\"{title}\", {keys}, \"{n}\")  -- {}\n", chord.desc),
                None => format!("-- {keys}: {} (built in)\n", chord.desc),
            };
        }
    }
    let unbound: Vec<&str> = Action::NAMED
        .iter()
        .filter(|(_, a)| {
            !keymap
                .chords(Layer::Sheet)
                .iter()
                .chain(keymap.chords(Layer::Input))
                .any(|c| c.run == [a.clone()])
        })
        .map(|(n, _)| *n)
        .collect();
    let wrap = |text: String| -> String {
        let (mut lines, mut line) = (Vec::new(), String::from("--"));
        for word in text.split(' ') {
            if line.len() + word.len() > 77 {
                lines.push(std::mem::replace(&mut line, String::from("--")));
            }
            line.push(' ');
            line.push_str(word);
        }
        lines.push(line);
        lines.join("\n") + "\n"
    };
    out += "\n";
    out += &wrap(format!("Actions without a default key: {}.", unbound.join(", ")));
    out += "\n";
    out += &wrap(format!(
        "Ex commands (`:`, Tab completes): {}, and every action name above with - for _ (:select-all). Add your own:",
        crate::exline::commands().collect::<Vec<_>>().join(" ")
    ));
    out += "-- vd.command(\"hello\", function(args) vd.toast(\"hello \" .. args) end)\n\n";
    out += &wrap(
        "More (see the guide): vd.register_loader { name, extensions, open }, vd.register_aggregator(name, fn), vd.register_renderer { column, render }, vd.sheet(), vd.toast(msg), vd.push_sheet { name, columns, rows }, vd.on(event, [opts,] fn), vd.off(id), vd.augroup(name), vd.exec(\":ex command\")."
            .into(),
    );
    out
}

/// Where `m` saves macros: `macros.lua` next to `init.lua` (a temp dir under
/// `cfg!(test)`, so tests never touch the user's config).
pub fn macros_path() -> Option<PathBuf> {
    if cfg!(test) {
        return Some(crate::state_path("macros.lua"));
    }
    Some(default_config_path()?.with_file_name("macros.lua"))
}

/// Where `O`'s `z<C-s>` saves options: `options.lua` next to `init.lua`
/// (a temp dir under `cfg!(test)`).
pub fn options_path() -> Option<PathBuf> {
    if cfg!(test) {
        return Some(crate::state_path("options.lua"));
    }
    Some(default_config_path()?.with_file_name("options.lua"))
}

/// Save options to `path`: a `vd.option` line each, replacing one for the
/// same option; `None` removes that line. Other lines (hand edits) stay.
pub fn save_options(path: &Path, opts: &[(String, Option<String>)]) -> std::io::Result<()> {
    let old = std::fs::read_to_string(path).unwrap_or_default();
    let prefix = |n: &str| format!("vd.option({}, ", lua_str(n));
    let mut out: Vec<String> = old
        .lines()
        .filter(|l| !opts.iter().any(|(n, _)| l.starts_with(&prefix(n))))
        .map(String::from)
        .collect();
    // `None` (S-65 §4, `d`): the option's line goes, nothing replaces it
    out.extend(
        opts.iter().filter_map(|(n, v)| Some(format!("{}{})", prefix(n), lua_str(v.as_ref()?)))),
    );
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(path, out.join("\n") + "\n")
}

/// The `vd.bind` line `m` writes for a macro on `keys`.
pub fn macro_line(keys: &[Key], steps: &[String]) -> String {
    let list = |v: Vec<String>| v.iter().map(|s| lua_str(s)).collect::<Vec<_>>().join(", ");
    let keys = list(keys.iter().map(Key::to_string).collect());
    format!("vd.bind(\"sheet\", {{{keys}}}, {{{}}}, \"macro\")", list(steps.to_vec()))
}

/// Save a macro to `path`, replacing an earlier one on the same keys; other
/// lines (hand edits) stay.
pub fn save_macro(path: &Path, keys: &[Key], steps: &[String]) -> std::io::Result<()> {
    let line = macro_line(keys, steps);
    let prefix = macro_prefix(keys);
    let old = std::fs::read_to_string(path).unwrap_or_default();
    let mut out: Vec<&str> = old.lines().filter(|l| !l.starts_with(&prefix)).collect();
    out.push(&line);
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(path, out.join("\n") + "\n")
}

/// The start of the line `m` writes for a macro on `keys`, up to its steps.
pub fn macro_prefix(keys: &[Key]) -> String {
    let line = macro_line(keys, &[]);
    line[..line.find("}, {").map_or(line.len(), |i| i + 3)].to_string()
}

/// Drop the macro on `keys` from `path` (`gm`, S-36 E); other lines stay.
pub fn remove_macro(path: &Path, keys: &[Key]) -> std::io::Result<()> {
    let prefix = macro_prefix(keys);
    let old = std::fs::read_to_string(path).unwrap_or_default();
    let out: Vec<&str> = old.lines().filter(|l| !l.starts_with(&prefix)).collect();
    std::fs::write(path, out.iter().map(|l| format!("{l}\n")).collect::<String>())
}

/// A Lua string literal.
pub(super) fn lua_str(s: &str) -> String {
    let mut out = String::from('"');
    for c in s.chars() {
        match c {
            '"' | '\\' => {
                out.push('\\');
                out.push(c);
            }
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            c if c.is_ascii_control() => out.push_str(&format!("\\{:03}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// `vd.config_dirs()`: the folders of `init.lua` and of the project file.
pub(super) struct ConfigDirs {
    pub(super) global: Option<PathBuf>,
    pub(super) project: Option<PathBuf>,
}

/// The first `.vdrs.lua` from `cwd` up (S-40 B1, K1). The walk stops at
/// `home`, which is searched only when it is `cwd`.
pub fn find_project(cwd: &Path, home: Option<PathBuf>) -> Option<PathBuf> {
    for dir in cwd.ancestors() {
        if home.as_deref() == Some(dir) && dir != cwd {
            return None;
        }
        let f = dir.join(".vdrs.lua");
        if f.is_file() {
            return Some(f);
        }
        if home.as_deref() == Some(dir) {
            return None;
        }
    }
    None
}

/// Where `:trust` keeps the bytes it trusted for `project`.
pub(super) fn trust_copy(project: &Path) -> PathBuf {
    let abs = std::fs::canonicalize(project).unwrap_or_else(|_| project.to_path_buf());
    let name: String = abs
        .display()
        .to_string()
        .chars()
        .map(|c| if c == '/' || c == '\\' { '%' } else { c })
        .collect();
    crate::state_path(&format!("trust/{name}"))
}

/// `project` runs: its bytes are the ones `:trust` saw (K2: any edit needs a
/// new `:trust`).
pub fn is_trusted(project: &Path) -> bool {
    match (std::fs::read(project), std::fs::read(trust_copy(project))) {
        (Ok(now), Ok(seen)) => now == seen,
        _ => false,
    }
}

/// `:trust` (`on`) / `:trust off` for `project`.
pub fn set_trust(project: &Path, on: bool) -> std::io::Result<()> {
    let copy = trust_copy(project);
    if !on {
        return match std::fs::remove_file(&copy) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            r => r,
        };
    }
    if let Some(d) = copy.parent() {
        std::fs::create_dir_all(d)?;
    }
    std::fs::write(copy, std::fs::read(project)?)
}

pub fn default_config_path() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))?;
    Some(base.join("vdrs").join("init.lua"))
}
