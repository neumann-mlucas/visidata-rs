//! Golden cases: `tests/golden/<case>/` holds input files plus
//!
//! - `script`: one step per line. `> text` types `text` and Enter into the open
//!   prompt, `>> text` types it without Enter; anything else is space-separated
//!   keys. `{dir}` = the case's folder.
//! - `expected.tsv`: the final view, every row.
//! - `expected.screen`: the final screen.
//! - `no-export` (optional): why `:export` can't reproduce this case.
//! - `ordered` (optional): the exports must keep the view's row order too.
//! - `export-py` (optional, `docs-*`): the guide shows the case's `:export`
//!   Python script instead of its screen.
//! - `init.lua` (optional, not `docs-*`): options and bindings for the case, as
//!   `~/.config/vdrs/init.lua`; a session restore runs under it too.
//! - `no-sql` (optional): why the DuckDB script can't run here (an extension
//!   tests mustn't download).
//! - `corpus` (optional, `docs-wf-*`): the case is in the daily-driver corpus
//!   (S-82). Its first line is the workflow ID, `W-NN`. A corpus case has no
//!   `no-export`, and no two cases share an ID ([`corpus_errors`]).
//!
//! Each case is two tests, `case::<name>` and `session::<name>`, listed in
//! [`cases!`]; `golden_guide_screens` renders the guide from the `docs-*` cases.
//!
//! The sheet opens `input.csv`/`input.tsv`/`input.jsonl`/`input.json`/`input.sqlite`/`input.geojson`. `UPDATE_GOLDEN=1` rewrites the
//! expected files; read the diff before committing it.
//!
//! `docs-*` cases open a file from `docs/fixtures` (named in `open`, default
//! `sales.csv`) on a 100x10 screen, as `vdrs <file>` run in that folder;
//! `{fixtures}/` in a script is that folder. Each case renders, as HTML, the
//! block between `<!-- golden:<case> -->` and `<!-- /golden -->` in a
//! guide page (`crate::guide::PAGES`), so the guide shows real screens. The same pass renders
//! the `generated:` tables (`crate::guide`). A script with
//! `# caption` lines is a recording: one frame per caption, showing the screen
//! after that step's lines, with the keys they type. `expected.screen` then
//! holds every frame, split by `--- frame` lines; `tests/pty.rs` types each
//! step into the real binary and waits for its frame, so a step may start at
//! most one background job (sort, freq, join…), as its last key.
//!
//! Each case's exported scripts then run through DuckDB and Polars
//! (`VDRS_PYTHON` = an interpreter with polars) and must print the same table.
//! Missing tools skip that step, unless `VDRS_REQUIRE_TOOLS` is set (`just` sets it).

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;

use super::scenario::{Harness, csv_text, flat_text};
use super::*;
use unicode_width::UnicodeWidthStr;

const ROOT: &str = "tests/golden";

use crate::guide::PAGES;

fn is_docs(dir: &Path) -> bool {
    dir.file_name().unwrap().to_string_lossy().starts_with("docs-")
}

/// Docs screens: what `tests/pty.rs` gives the real binary.
pub const DOCS_SIZE: (u16, u16) = (100, 10);
const FIXTURES: &str = "docs/fixtures";

/// One recorded step: caption, the keys typed (HTML), the screen after.
struct Frame {
    caption: String,
    keys: String,
    screen: String,
    text: String,
}

/// The case's `init.lua`, applied as the app applies the user's.
fn apply_init(dir: &Path, h: &mut Harness) {
    if let Some(p) = case_init(dir) {
        (h.app.keymap, h.app.theme) = keymap_and_theme(Some(&p));
    }
}

fn case_init(dir: &Path) -> Option<crate::plugins::Plugins> {
    let src = std::fs::read_to_string(dir.join("init.lua")).ok()?;
    Some(crate::plugins::Plugins::load_from_source(&src).expect("case init.lua loads"))
}

async fn play(dir: &Path) -> (Harness, Vec<Frame>) {
    let docs = is_docs(dir);
    let input = if docs {
        let name = std::fs::read_to_string(dir.join("open")).unwrap_or("sales.csv".into());
        PathBuf::from(FIXTURES).join(name.trim())
    } else {
        ["input.csv", "input.tsv", "input.jsonl", "input.json", "input.sqlite", "input.geojson"]
            .iter()
            .map(|f| dir.join(f))
            .find(|p| p.exists())
            .expect("case has an input file")
    };
    // the file opens under the case's options, as `main` loads config first
    // (reader options are global: a case without init.lua resets them)
    keymap_and_theme(case_init(dir).as_ref());
    let mut loaded = crate::reader::open(input.as_os_str(), None).unwrap();
    if docs {
        // as if run from docs/fixtures: `vdrs sales.csv`
        loaded.display_name = input.file_name().unwrap().to_string_lossy().into();
    }
    let tmp = tempfile::NamedTempFile::new().unwrap();
    let mut h = Harness::with_source(loaded, tmp).await;
    apply_init(dir, &mut h);
    if docs {
        h.term.backend_mut().resize(DOCS_SIZE.0, DOCS_SIZE.1);
        h.pump().await;
    }
    let mut frames: Vec<Frame> = Vec::new();
    let script = std::fs::read_to_string(dir.join("script")).unwrap_or_default();
    for line in script.lines() {
        if let Some(caption) = line.strip_prefix("# ") {
            if let Some(f) = frames.last_mut() {
                (f.screen, f.text) = (screen_html(&h), h.screen());
            }
            frames.push(Frame {
                caption: caption.to_string(), // authored HTML
                keys: String::new(),
                screen: String::new(),
                text: String::new(),
            });
            continue;
        }
        if let Some(f) = frames.last_mut() {
            let shown = line.replace("{fixtures}/", "");
            f.keys.push_str(&keys_html(&shown));
        }
        let line = line
            .replace("{dir}", &dir.display().to_string())
            .replace("{fixtures}/", &format!("{FIXTURES}/"));
        if let Some(text) = line.strip_prefix(">> ") {
            h.type_no_enter(text).await;
        } else if let Some(text) = line.strip_prefix("> ") {
            h.type_(text).await;
        } else {
            h.keys(&line).await;
        }
    }
    if let Some(f) = frames.last_mut() {
        (f.screen, f.text) = (screen_html(&h), h.screen());
    }
    (h, frames)
}

fn esc(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

/// A script line as the reader types it: `<kbd>` keys, `<code>` prompt text.
fn keys_html(line: &str) -> String {
    let enter = "<kbd>Enter</kbd>";
    if let Some(text) = line.strip_prefix(">> ") {
        return format!("<code>{}</code> ", esc(text));
    }
    if let Some(text) = line.strip_prefix("> ") {
        return format!("<code>{}</code> {enter} ", esc(text));
    }
    line.split_whitespace()
        .map(|k| match k {
            "<CR>" => enter.to_string(),
            "<Esc>" => "<kbd>Esc</kbd>".into(),
            k => format!("<kbd>{}</kbd>", esc(k)),
        })
        .map(|k| k + " ")
        .collect()
}

/// A recording: every frame stays in the page (readable without JS); the
/// guide's script turns it into a step player.
fn recording_html(frames: &[Frame]) -> String {
    let mut out = String::from("<figure class=\"rec\">\n<ol>\n");
    for (i, f) in frames.iter().enumerate() {
        out.push_str(&format!(
            "<li><p class=\"cap\"><span class=\"no\">{}</span><span>{}</span><span class=\"keys\">{}</span></p>\n{}</li>\n",
            i + 1,
            f.caption,
            f.keys.trim_end(),
            f.screen
        ));
    }
    out + "</ol>\n</figure>"
}

/// Compare `got` with the file, or rewrite it under `UPDATE_GOLDEN`.
fn check(path: PathBuf, got: &str, fails: &mut Vec<String>) {
    if std::env::var_os("UPDATE_GOLDEN").is_some() {
        std::fs::write(&path, got).unwrap();
        return;
    }
    let want = std::fs::read_to_string(&path).unwrap_or_default();
    if want != got {
        fails.push(format!("{}\n--- want\n{want}\n--- got\n{got}", path.display()));
    }
}

/// The screen as the guide's `<pre class="screen">`: one `.l` span per line,
/// runs of equal style as inline-styled spans.
fn screen_html(h: &Harness) -> String {
    use ratatui::style::{Color, Modifier};
    let hex = |c: Color| match c {
        Color::Rgb(r, g, b) => Some(format!("#{r:02x}{g:02x}{b:02x}")),
        _ => None,
    };
    let buf = h.term.backend().buffer();
    let mut out =
        String::from(r#"<pre class="screen" role="img" aria-label="vdrs terminal screen">"#);
    for y in 0..buf.area.height {
        let mut runs: Vec<(String, String)> = Vec::new();
        let mut x = 0;
        while x < buf.area.width {
            let cell = &buf[(x, y)];
            let mut css = Vec::new();
            if let Some(c) = hex(cell.bg) {
                css.push(format!("background:{c}"));
            }
            if let Some(c) = hex(cell.fg) {
                css.push(format!("color:{c}"));
            }
            if cell.modifier.contains(Modifier::BOLD) {
                css.push("font-weight:700".into());
            }
            let css = css.join(";");
            let sym = cell.symbol();
            let text = esc(sym);
            match runs.last_mut() {
                Some((c, t)) if *c == css => t.push_str(&text),
                _ => runs.push((css, text)),
            }
            x += sym.width().max(1) as u16;
        }
        out.push_str(r#"<span class="l">"#);
        for (css, text) in runs {
            if css.is_empty() {
                out.push_str(&text);
            } else {
                out.push_str(&format!(r#"<span style="{css}">{text}</span>"#));
            }
        }
        out.push_str("</span>");
    }
    out + "</pre>"
}

/// The README screenshot: this case's final screen.
const README_SVG: (&str, &str) = ("docs-pivot-prompt", "docs/screens/pivot-preview.svg");

/// The screen as an SVG: background rects and text runs on a cell grid,
/// colors as in the guide's `.screen`.
fn screen_svg(h: &Harness) -> String {
    use ratatui::style::{Color, Modifier};
    const CW: f32 = 8.4; // textLength pins each run to the grid whatever monospace font renders it
    const LH: u16 = 20;
    const PAD: f32 = 12.0;
    let (bg0, fg0) = ("#1a1b26", "#c0caf5");
    let hex = |c: Color, d: &str| match c {
        Color::Rgb(r, g, b) => format!("#{r:02x}{g:02x}{b:02x}"),
        _ => d.to_string(),
    };
    let buf = h.term.backend().buffer();
    let (w, hgt) = (buf.area.width, buf.area.height);
    let (sw, sh) = (w as f32 * CW + 2.0 * PAD, (hgt * LH) as f32 + 2.0 * PAD);
    let mut rects = String::new();
    let mut texts = String::new();
    for y in 0..hgt {
        // (start col, cols, bg, fg, bold, text)
        let mut runs: Vec<(u16, u16, String, String, bool, String)> = Vec::new();
        let mut x = 0;
        while x < w {
            let cell = &buf[(x, y)];
            let sym = cell.symbol();
            let cols = sym.width().max(1) as u16;
            let key =
                (hex(cell.bg, bg0), hex(cell.fg, fg0), cell.modifier.contains(Modifier::BOLD));
            match runs.last_mut() {
                Some(r) if (&r.2, &r.3, r.4) == (&key.0, &key.1, key.2) => {
                    r.1 += cols;
                    r.5.push_str(&esc(sym));
                }
                _ => runs.push((x, cols, key.0, key.1, key.2, esc(sym))),
            }
            x += cols;
        }
        let ty = PAD + (y * LH) as f32;
        for (x0, cols, bg, fg, bold, text) in runs {
            let tx = PAD + x0 as f32 * CW;
            if bg != bg0 {
                rects.push_str(&format!(
                    r#"<rect x="{tx:.1}" y="{ty:.1}" width="{:.1}" height="{LH}" fill="{bg}"/>"#,
                    cols as f32 * CW
                ));
                rects.push('\n');
            }
            if !text.trim().is_empty() {
                let weight = if bold { r#" font-weight="700""# } else { "" };
                texts.push_str(&format!(
                    r#"<text x="{tx:.1}" y="{:.1}" textLength="{:.1}" fill="{fg}"{weight}>{text}</text>"#,
                    ty + 14.5,
                    cols as f32 * CW
                ));
                texts.push('\n');
            }
        }
    }
    format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="{sw:.0}" height="{sh:.0}" viewBox="0 0 {sw:.0} {sh:.0}" role="img" aria-label="vdrs terminal screen">
<rect width="100%" height="100%" rx="8" fill="{bg0}"/>
{rects}<g font-family="ui-monospace, 'JetBrains Mono', 'SF Mono', Menlo, Consolas, 'DejaVu Sans Mono', monospace" font-size="14" xml:space="preserve">
{texts}</g>
</svg>
"#
    )
}

/// `page` with every `<!-- golden:<case> -->` block re-rendered. Adds the cases
/// it shows to `used`.
fn render_guide(
    page: &str,
    html: &std::collections::BTreeMap<String, String>,
    used: &mut std::collections::BTreeSet<String>,
) -> String {
    let mut out = String::new();
    let mut rest = page;
    while let Some(i) = rest.find("<!-- golden:") {
        let (head, tail) = rest.split_at(i);
        out.push_str(head);
        let end = tail.find(" -->").expect("golden marker closes");
        let case = &tail["<!-- golden:".len()..end];
        let close = tail.find("<!-- /golden -->").expect("golden block closes");
        let screen = html.get(case).unwrap_or_else(|| panic!("guide: no golden case {case}"));
        used.insert(case.to_string());
        out.push_str(&format!("<!-- golden:{case} -->\n{screen}\n"));
        rest = &tail[close..];
    }
    out.push_str(rest);
    out
}

/// CSV → records of unquoted fields (RFC 4180: `""` in quotes is `"`;
/// quoted fields may hold commas and line breaks).
pub(super) fn csv_records(csv: &str) -> Vec<Vec<String>> {
    let (mut rows, mut row, mut field) = (Vec::new(), Vec::new(), String::new());
    let (mut quoted, mut chars) = (false, csv.chars().peekable());
    while let Some(c) = chars.next() {
        match c {
            '"' if quoted && chars.peek() == Some(&'"') => {
                chars.next();
                field.push('"');
            }
            '"' => quoted = !quoted,
            ',' if !quoted => row.push(std::mem::take(&mut field)),
            '\r' if !quoted && chars.peek() == Some(&'\n') => {}
            '\n' if !quoted => {
                row.push(std::mem::take(&mut field));
                rows.push(std::mem::take(&mut row));
            }
            c => field.push(c),
        }
    }
    if !field.is_empty() || !row.is_empty() {
        row.push(field);
        rows.push(row);
    }
    rows
}

/// CSV → rows of normalized cells, header first, sorted unless `ordered`:
/// scripts may order unsorted rows differently and print `3.0` as `3`.
pub(super) fn table(csv: &str, ordered: bool) -> Vec<String> {
    let norm = |c: &str| {
        match c.parse::<f64>() {
            // engines differ in the last float digits (a stdev of equal
            // values: 0 or 1e-15); DuckDB prints -0.0 as 0
            Ok(f) => format!("{:.9e}", if f.abs() < 1e-12 { 0.0 } else { f }),
            Err(_) if c == "NULL" => String::new(), // DuckDB's CSV null
            Err(_) if c.eq_ignore_ascii_case("true") => "true".into(),
            Err(_) if c.eq_ignore_ascii_case("false") => "false".into(),
            // timestamps: DuckDB `2018-07-03 10:05:00`, Polars `…T10:05:00.000000`
            Err(_) if c.len() >= 19 && matches!(c.as_bytes()[10], b'T' | b' ') => {
                let (day, time) = c.split_at(10);
                let time = match time[1..].split_once('.') {
                    Some((hms, frac)) if frac.bytes().all(|b| b == b'0') => hms,
                    _ => &time[1..],
                };
                format!("{day}T{time}")
            }
            Err(_) => c.to_string(),
        }
    };
    // `{:?}` keeps commas, quotes and line breaks in a cell apart from the
    // separator.
    // an empty line is a row: one null cell (a one-column view)
    let mut lines = csv_records(csv)
        .into_iter()
        .map(|r| r.iter().map(|c| format!("{:?}", norm(c))).collect::<Vec<_>>().join(","));
    let header = lines.next().unwrap_or_default();
    let mut rows: Vec<String> = lines.collect();
    if !ordered {
        rows.sort();
    }
    std::iter::once(header).chain(rows).collect()
}

fn run_script(cmd: &mut Command) -> Result<String, String> {
    let out = cmd.output().map_err(|e| format!("spawn: {e}"))?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    } else {
        Err(String::from_utf8_lossy(&out.stderr).into_owned())
    }
}

fn duckdb_csv(sql: &str, dir: &Path) -> Result<String, String> {
    let f = dir.join("export.sql");
    std::fs::write(&f, sql).unwrap();
    // `.mode csv` + read: DuckDB prints each statement's result.
    run_script(Command::new("duckdb").args(["-csv", "-c"]).arg(format!(".read {}", f.display())))
}

fn polars_csv(python: &str, py: &str, dir: &Path) -> Result<String, String> {
    let (body, last) = py.trim_end().rsplit_once('\n').expect("script has lines");
    let v = last
        .strip_prefix("print(")
        .and_then(|l| l.strip_suffix(".collect())"))
        .expect("script ends printing its view");
    let f = dir.join("export.py");
    std::fs::write(&f, format!("{body}\nprint({v}.collect().write_csv(), end=\"\")\n")).unwrap();
    run_script(Command::new(python).arg(&f))
}

fn tool_ok(cmd: &str, arg: &str) -> bool {
    let ok = Command::new(cmd).arg(arg).output().is_ok_and(|o| o.status.success());
    assert!(
        ok || std::env::var_os("VDRS_REQUIRE_TOOLS").is_none(),
        "VDRS_REQUIRE_TOOLS: {cmd} isn't usable"
    );
    ok
}

/// The exported scripts rebuild the final view `want` (CSV). `ordered`: the
/// rows keep their order too; `sql`: run the DuckDB script as well.
pub(super) fn roundtrip(
    h: &Harness,
    label: &str,
    (ordered, sql): (bool, bool),
    want: &str,
    fails: &mut Vec<String>,
) {
    let sheet = h.app.sheets.active();
    let scratch = tempfile::tempdir().unwrap();
    let want = table(want, ordered);
    let mut compare = |lang: &str, got: Result<String, String>| match got {
        Ok(got) if table(&got, ordered) == want => {}
        Ok(got) => fails.push(format!(
            "{label} {lang}\n--- want\n{}\n--- got\n{}",
            want.join("\n"),
            table(&got, ordered).join("\n")
        )),
        Err(e) => fails.push(format!("{label} {lang}: {e}")),
    };
    // Probed once per process, and not at all when the tools are required:
    // nextest runs each case in its own process, and Python takes about
    // 0.35 s to import polars. A missing required tool fails the script run.
    let required = std::env::var_os("VDRS_REQUIRE_TOOLS").is_some();
    static DUCKDB: OnceLock<bool> = OnceLock::new();
    static POLARS: OnceLock<bool> = OnceLock::new();
    if sql && (required || *DUCKDB.get_or_init(|| tool_ok("duckdb", "--version"))) {
        let sql = crate::export::to_sql(sheet);
        compare("sql", sql.and_then(|q| duckdb_csv(&q, scratch.path())));
    }
    let python = std::env::var("VDRS_PYTHON").unwrap_or_else(|_| "python3".into());
    let has_polars = required
        || *POLARS.get_or_init(|| {
            Command::new(&python)
                .args(["-c", "import polars"])
                .output()
                .is_ok_and(|o| o.status.success())
        });
    assert!(
        has_polars || std::env::var_os("VDRS_REQUIRE_TOOLS").is_none(),
        "VDRS_REQUIRE_TOOLS: {python} lacks polars"
    );
    if has_polars {
        let py = crate::export::to_python(sheet);
        compare("py", py.and_then(|p| polars_csv(&python, &p, scratch.path())));
    }
}

/// The final view and screen of case `dir` match its expected files, and
/// its exported scripts rebuild the view.
async fn golden_case(dir: &Path) {
    let (mut h, frames) = play(dir).await;
    let mut fails = Vec::new();
    let tsv = csv_text(h.app.sheets.active(), b'\t');
    check(dir.join("expected.tsv"), &tsv, &mut fails);
    let screens = if frames.is_empty() {
        h.screen()
    } else {
        let texts: Vec<_> = frames.iter().map(|f| f.text.as_str()).collect();
        texts.join("\n--- frame\n")
    };
    check(dir.join("expected.screen"), &(screens + "\n"), &mut fails);
    if !dir.join("no-export").exists() {
        let csv = csv_text(h.app.sheets.active(), b',');
        let flags = (dir.join("ordered").exists(), !dir.join("no-sql").exists());
        roundtrip(&h, &dir.display().to_string(), flags, &csv, &mut fails);
    }
    h.app.quit = true;
    assert!(fails.is_empty(), "{}", fails.join("\n\n"));
}

/// Case `dir`'s final stack saved with `:mksession` and replayed as `vdrs -S`
/// does rebuilds the active sheet (S-29 C), unless the session says what it
/// couldn't save.
async fn session_case(dir: &Path) {
    let (h, _) = play(dir).await;
    match restore(&h, Some(dir)).await {
        Restore::Same => {}
        Restore::Lossy(why) => eprintln!("{}: lossy: {why}", dir.display()),
        Restore::Differs(how) => panic!("{}\n{how}", dir.display()),
    }
}

/// One test per case and kind, so a run shows every failing case and
/// nextest runs them in parallel. `golden_cases_are_listed` keeps the list
/// in step with `tests/golden`.
macro_rules! cases {
    ($($test:ident = $dir:literal,)*) => {
        const CASES: &[&str] = &[$($dir),*];

        mod case {
            $(
                #[tokio::test(flavor = "multi_thread")]
                async fn $test() {
                    super::golden_case(&std::path::Path::new(super::ROOT).join($dir)).await;
                }
            )*
        }

        mod session {
            $(
                #[tokio::test(flavor = "multi_thread")]
                async fn $test() {
                    super::session_case(&std::path::Path::new(super::ROOT).join($dir)).await;
                }
            )*
        }
    };
}

cases! {
    add_row = "add-row",
    addcol_aggregate = "addcol-aggregate",
    addcol_aggregate_cast_by = "addcol-aggregate-cast-by",
    addcol_aggregate_running = "addcol-aggregate-running",
    addcol_aggregate_typed = "addcol-aggregate-typed",
    addcol_rank_sheet = "addcol-rank-sheet",
    addcol_sparkline_histogram = "addcol-sparkline-histogram",
    bin_column = "bin-column",
    capture_groups = "capture-groups",
    columns_sheet = "columns-sheet",
    copy = "copy",
    corr_export = "corr-export",
    csv_blank_lines = "csv-blank-lines",
    csv_keep_space = "csv-keep-space",
    csv_skipinitialspace = "csv-skipinitialspace",
    csv_trailing_blanks = "csv-trailing-blanks",
    date_from_number = "date-from-number",
    date_keeps_time = "date-keeps-time",
    date_time_fmtstr = "date-time-fmtstr",
    date_time_freq = "date-time-freq",
    date_to_float = "date-to-float",
    dedupe_rows = "dedupe-rows",
    delete_aggregate = "delete-aggregate",
    delete_row = "delete-row",
    delete_selected = "delete-selected",
    derive_bool_arithmetic = "derive-bool-arithmetic",
    derive_length = "derive-length",
    derive_overwrite = "derive-overwrite",
    describe = "describe",
    describe_empty = "describe-empty",
    describe_errors = "describe-errors",
    describe_stats_aggrs = "describe-stats-aggrs",
    describe_unhide = "describe-unhide",
    diff_nulls = "diff-nulls",
    docs_derive = "docs-derive",
    docs_describe = "docs-describe",
    docs_export = "docs-export",
    docs_filter = "docs-filter",
    docs_hero = "docs-hero",
    docs_pivot_prompt = "docs-pivot-prompt",
    docs_plan = "docs-plan",
    docs_prompt_help = "docs-prompt-help",
    docs_screen = "docs-screen",
    docs_select = "docs-select",
    docs_split = "docs-split",
    docs_tour = "docs-tour",
    docs_wf_beta = "docs-wf-beta",
    docs_wf_budget = "docs-wf-budget",
    docs_wf_categories = "docs-wf-categories",
    docs_wf_clean = "docs-wf-clean",
    docs_wf_corr = "docs-wf-corr",
    docs_wf_diff = "docs-wf-diff",
    docs_wf_drawdown = "docs-wf-drawdown",
    docs_wf_dupes = "docs-wf-dupes",
    docs_wf_fill = "docs-wf-fill",
    docs_wf_flag = "docs-wf-flag",
    docs_wf_join = "docs-wf-join",
    docs_wf_logs = "docs-wf-logs",
    docs_wf_macro = "docs-wf-macro",
    docs_wf_notes = "docs-wf-notes",
    docs_wf_qq = "docs-wf-qq",
    docs_wf_quiet = "docs-wf-quiet",
    docs_wf_ranges = "docs-wf-ranges",
    docs_wf_report = "docs-wf-report",
    docs_wf_returns = "docs-wf-returns",
    docs_wf_tickets = "docs-wf-tickets",
    docs_wf_trend = "docs-wf-trend",
    docs_wf_undo = "docs-wf-undo",
    docs_wf_var = "docs-wf-var",
    docs_wf_volatility = "docs-wf-volatility",
    docs_wf_yields = "docs-wf-yields",
    edit_after_derive = "edit-after-derive",
    edit_cell = "edit-cell",
    edit_typed = "edit-typed",
    expand_list = "expand-list",
    expand_struct = "expand-struct",
    expr_filter = "expr-filter",
    expr_setexpr = "expr-setexpr",
    fill_down = "fill-down",
    filter_sort_hide_key = "filter-sort-hide-key",
    filter_unicode_class = "filter-unicode-class",
    floats_exact = "floats-exact",
    fmtstr_date = "fmtstr-date",
    fmtstr_number = "fmtstr-number",
    freq = "freq",
    freq_aggregators = "freq-aggregators",
    freq_binned = "freq-binned",
    freq_binned_dive = "freq-binned-dive",
    freq_binned_dive_last = "freq-binned-dive-last",
    freq_binned_dive_null = "freq-binned-dive-null",
    freq_count_column = "freq-count-column",
    freq_dive = "freq-dive",
    freq_dive_datetime = "freq-dive-datetime",
    freq_dive_except = "freq-dive-except",
    freq_dive_except_selected = "freq-dive-except-selected",
    freq_dive_float = "freq-dive-float",
    freq_fmtstr = "freq-fmtstr",
    freq_fmtstr_dive = "freq-fmtstr-dive",
    freq_fmtstr_number = "freq-fmtstr-number",
    freq_hidden = "freq-hidden",
    freq_hidden_dive = "freq-hidden-dive",
    freq_keys_fmtstr = "freq-keys-fmtstr",
    freq_keys_fmtstr_dive = "freq-keys-fmtstr-dive",
    freq_numeric = "freq-numeric",
    freq_stats_aggregators = "freq-stats-aggregators",
    generated_00c62e33 = "generated-00c62e33",
    generated_00e7caa4 = "generated-00e7caa4",
    generated_09c50eb9 = "generated-09c50eb9",
    generated_0e3ab89d = "generated-0e3ab89d",
    generated_204b67ef = "generated-204b67ef",
    generated_2687aff4 = "generated-2687aff4",
    generated_2ad8fcd2 = "generated-2ad8fcd2",
    generated_47fa63ae = "generated-47fa63ae",
    generated_5b1664e0 = "generated-5b1664e0",
    generated_5c4aedaf = "generated-5c4aedaf",
    generated_5f252c97 = "generated-5f252c97",
    generated_6045a397 = "generated-6045a397",
    generated_6bdfc190 = "generated-6bdfc190",
    generated_72b45861 = "generated-72b45861",
    generated_77c2761d = "generated-77c2761d",
    generated_8207c562 = "generated-8207c562",
    generated_8f58cb4b = "generated-8f58cb4b",
    generated_99677f05 = "generated-99677f05",
    generated_9d4a4a4c = "generated-9d4a4a4c",
    generated_ad572777 = "generated-ad572777",
    generated_aea57c81 = "generated-aea57c81",
    generated_bba4e72e = "generated-bba4e72e",
    generated_d73bccf8 = "generated-d73bccf8",
    generated_da423aeb = "generated-da423aeb",
    generated_ed35dbf8 = "generated-ed35dbf8",
    generated_efd0ccfe = "generated-efd0ccfe",
    generated_fd0ab336 = "generated-fd0ab336",
    geojson_collection = "geojson-collection",
    geojson_feature = "geojson-feature",
    geojson_point = "geojson-point",
    hide_all = "hide-all",
    incr_sorted = "incr-sorted",
    join_append = "join-append",
    join_cols = "join-cols",
    join_concat = "join-concat",
    join_diff = "join-diff",
    join_extend = "join-extend",
    join_extend_twice = "join-extend-twice",
    join_full = "join-full",
    join_inner = "join-inner",
    join_left = "join-left",
    join_merge = "join-merge",
    join_merge_types = "join-merge-types",
    json_object = "json-object",
    late_type_change = "late-type-change",
    latin1 = "latin1",
    lookup = "lookup",
    lookup_number_keys = "lookup-number-keys",
    macro_replay = "macro-replay",
    melt_of_melt = "melt-of-melt",
    melt_regex = "melt-regex",
    numeric_headers = "numeric-headers",
    open_new = "open-new",
    paste_cell = "paste-cell",
    paste_rows = "paste-rows",
    pivot_addcol_aggr = "pivot-addcol-aggr",
    pivot_addcol_aggr_no_keys = "pivot-addcol-aggr-no-keys",
    pivot_addcol_aggr_null_key = "pivot-addcol-aggr-null-key",
    pivot_aggregators = "pivot-aggregators",
    pivot_aggregators_cols = "pivot-aggregators-cols",
    pivot_hidden_key = "pivot-hidden-key",
    pivot_index_on_null = "pivot-index-on-null",
    pivot_key_suffix = "pivot-key-suffix",
    pivot_keys = "pivot-keys",
    pivot_negative_zero = "pivot-negative-zero",
    pivot_no_keys = "pivot-no-keys",
    pivot_null_text = "pivot-null-text",
    pivot_sum = "pivot-sum",
    pivot_two_index = "pivot-two-index",
    plain_open = "plain-open",
    plot_reflines_hidden = "plot-reflines-hidden",
    precision = "precision",
    ragged_rows = "ragged-rows",
    refresh_freq = "refresh-freq",
    rename_currency_derive = "rename-currency-derive",
    repeated_headers = "repeated-headers",
    running_window = "running-window",
    select_col_duplicates = "select-col-duplicates",
    select_dup = "select-dup",
    select_setcol = "select-setcol",
    setcol_clipboard = "setcol-clipboard",
    slide_columns = "slide-columns",
    sort_nulls = "sort-nulls",
    sort_ties_added_row = "sort-ties-added-row",
    sql = "sql",
    sql_with = "sql-with",
    sqlite_typed = "sqlite-typed",
    subst_col = "subst-col",
    subst_dollar = "subst-dollar",
    subst_literal_pattern = "subst-literal-pattern",
    subst_new_col = "subst-new-col",
    text_of_floats = "text-of-floats",
    tsv_quotes = "tsv-quotes",
    type_currency_float = "type-currency-float",
    type_customdate = "type-customdate",
    type_decimal = "type-decimal",
    type_decimal_float = "type-decimal-float",
    type_float_text = "type-float-text",
    type_floatsi = "type-floatsi",
    type_int_datetime = "type-int-datetime",
    type_int_text = "type-int-text",
    type_json = "type-json",
    type_len = "type-len",
    type_len_nested = "type-len-nested",
    undo_branch = "undo-branch",
    unfurl_list = "unfurl-list",
    unfurl_struct = "unfurl-struct",
    unpivot = "unpivot",
    unpivot_mixed = "unpivot-mixed",
    us_dates_parsed_by_at = "us-dates-parsed-by-at",
    us_dates_stay_text = "us-dates-stay-text",
    validate = "validate",
    zero_padded_ids = "zero-padded-ids",
}

/// Every folder in `tests/golden` is a case in [`cases!`], and every listed
/// case has a folder.
#[test]
fn golden_cases_are_listed() {
    let mut dirs: Vec<String> = std::fs::read_dir(ROOT)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.is_dir())
        .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
        .collect();
    dirs.sort();
    let missing: Vec<String> = (dirs.iter())
        .filter(|d| !CASES.contains(&d.as_str()))
        .map(|d| format!("    {} = \"{d}\",", d.replace('-', "_")))
        .collect();
    assert!(missing.is_empty(), "add to cases! in src/app/golden.rs:\n{}", missing.join("\n"));
    let gone: Vec<&&str> = CASES.iter().filter(|c| !dirs.iter().any(|d| d == *c)).collect();
    assert!(gone.is_empty(), "cases! lists cases with no folder: {gone:?}");
    assert!(CASES.windows(2).all(|w| w[0] < w[1]), "keep cases! sorted");
}

/// Why the folders under `root` break the corpus rules (S-82), one message
/// per bad folder or shared ID. A folder without a `corpus` file is not in
/// the corpus.
fn corpus_errors(root: &Path) -> Vec<String> {
    let mut dirs: Vec<PathBuf> = std::fs::read_dir(root)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.is_dir())
        .collect();
    dirs.sort();
    let mut errors = Vec::new();
    let mut ids: std::collections::BTreeMap<String, Vec<String>> = Default::default();
    for dir in dirs.iter().filter(|d| d.join("corpus").exists()) {
        let name = dir.file_name().unwrap().to_string_lossy().into_owned();
        if dir.join("no-export").exists() {
            errors.push(format!("{name}: a corpus case must export, but it has `no-export`"));
        }
        if !name.starts_with("docs-wf-") {
            errors.push(format!("{name}: a corpus case is a `docs-wf-*` case"));
        }
        let text = std::fs::read_to_string(dir.join("corpus")).unwrap();
        let id = text.lines().next().unwrap_or("").trim().to_string();
        let digits = id.strip_prefix("W-").unwrap_or("");
        if digits.len() != 2 || !digits.bytes().all(|b| b.is_ascii_digit()) {
            errors.push(format!("{name}: `corpus` must start with a W-NN ID, not {id:?}"));
            continue;
        }
        ids.entry(id).or_default().push(name);
    }
    for (id, names) in ids.iter().filter(|(_, n)| n.len() > 1) {
        errors.push(format!("{id} is the ID of more than one case: {}", names.join(", ")));
    }
    errors
}

#[test]
fn corpus_errors_none_in_golden() {
    let errors = corpus_errors(Path::new(ROOT));
    assert!(errors.is_empty(), "corpus rules (S-82):\n{}", errors.join("\n"));
}

/// A temp root with `(folder, files)`: each file is `(name, text)`.
fn corpus_root(cases: &[(&str, &[(&str, &str)])]) -> tempfile::TempDir {
    let root = tempfile::tempdir().unwrap();
    for (dir, files) in cases {
        let dir = root.path().join(dir);
        std::fs::create_dir(&dir).unwrap();
        for (name, text) in *files {
            std::fs::write(dir.join(name), text).unwrap();
        }
    }
    root
}

#[test]
fn corpus_errors_ignore_a_folder_without_corpus() {
    let root = corpus_root(&[
        ("unpivot", &[("no-export", "why")]),
        ("docs-wf-a", &[("corpus", "W-01\n")]),
    ]);
    assert_eq!(corpus_errors(root.path()), Vec::<String>::new());
}

#[test]
fn corpus_errors_no_export() {
    let root = corpus_root(&[("docs-wf-a", &[("corpus", "W-01"), ("no-export", "why")])]);
    assert_eq!(
        corpus_errors(root.path()),
        ["docs-wf-a: a corpus case must export, but it has `no-export`"]
    );
}

#[test]
fn corpus_errors_bad_or_empty_id() {
    let root =
        corpus_root(&[("docs-wf-a", &[("corpus", "")]), ("docs-wf-b", &[("corpus", "W-1\n")])]);
    assert_eq!(
        corpus_errors(root.path()),
        [
            "docs-wf-a: `corpus` must start with a W-NN ID, not \"\"",
            "docs-wf-b: `corpus` must start with a W-NN ID, not \"W-1\"",
        ]
    );
}

#[test]
fn corpus_errors_not_a_workflow_case() {
    let root = corpus_root(&[("unpivot", &[("corpus", "W-01")])]);
    assert_eq!(corpus_errors(root.path()), ["unpivot: a corpus case is a `docs-wf-*` case"]);
}

#[test]
fn corpus_errors_shared_id() {
    let root = corpus_root(&[
        ("docs-wf-a", &[("corpus", "W-03")]),
        ("docs-wf-b", &[("corpus", "W-03\n")]),
    ]);
    assert_eq!(
        corpus_errors(root.path()),
        ["W-03 is the ID of more than one case: docs-wf-a, docs-wf-b"]
    );
}

/// The guide's screens and the README picture come from the `docs-*` cases.
#[tokio::test(flavor = "multi_thread")]
async fn golden_guide_screens() {
    let mut fails = Vec::new();
    let mut html = std::collections::BTreeMap::new();
    for case in CASES.iter().filter(|c| c.starts_with("docs-")) {
        let dir = Path::new(ROOT).join(case);
        let (mut h, frames) = play(&dir).await;
        let block = if dir.join("export-py").exists() {
            let py = crate::export::to_python(h.app.sheets.active()).unwrap();
            let py = py.replace(&format!("{FIXTURES}/"), ""); // as run in that folder
            format!("<pre><code>{}</code></pre>", esc(py.trim_end()))
        } else if frames.is_empty() {
            screen_html(&h)
        } else {
            recording_html(&frames)
        };
        if *case == README_SVG.0 {
            check(PathBuf::from(README_SVG.1), &screen_svg(&h), &mut fails);
        }
        html.insert(case.to_string(), block);
        h.app.quit = true;
    }
    let mut used = std::collections::BTreeSet::new();
    let pages = PAGES.map(|page| {
        let old = std::fs::read_to_string(page).unwrap();
        let new = crate::guide::render_generated(&render_guide(&old, &html, &mut used));
        (page, old, new)
    });
    let unused: Vec<_> = html.keys().filter(|k| !used.contains(*k)).collect();
    assert!(unused.is_empty(), "the guide shows no screen for {unused:?}");
    for (page, old, new) in pages {
        if std::env::var_os("UPDATE_GOLDEN").is_some() {
            std::fs::write(page, new).unwrap();
        } else if new != old {
            fails.push(format!(
                "{page}: screens or generated tables are stale; rerun with UPDATE_GOLDEN=1"
            ));
        }
    }
    assert!(fails.is_empty(), "{}", fails.join("\n\n"));
}

/// What a `:mksession` save and a replay of it give back.
pub(super) enum Restore {
    /// The same active view, sheet count and current column.
    Same,
    /// The session says what it couldn't save (its `# not saved` lines).
    Lossy(String),
    /// Another view: the session script and both screens.
    Differs(String),
}

/// Save `h`'s sheet stack as a session and replay it as `vdrs -S` does, under
/// the case's `init.lua` when `dir` has one.
pub(super) async fn restore(h: &Harness, dir: Option<&Path>) -> Restore {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("s.vdrs");
    crate::session::save(h.app.sheets.iter(), &path).unwrap();
    let script = std::fs::read_to_string(&path).unwrap();
    if script.contains("# not saved") {
        let why: Vec<&str> = script.lines().filter(|l| l.starts_with("# not saved")).collect();
        return Restore::Lossy(why.join(" | "));
    }
    let root = crate::session::first_root(&script).expect("session opens a file");
    let loaded = crate::reader::open(root.as_ref(), None).unwrap();
    let mut r = Harness::with_source(loaded, tempfile::NamedTempFile::new().unwrap()).await;
    if let Some(dir) = dir {
        apply_init(dir, &mut r);
    }
    r.app.source(&path.display().to_string(), true);
    r.pump().await;
    // A view that doesn't collect is a difference, not a panic.
    let view = |s: &Sheet| {
        let mut df = flat_text(s.view_plan().collect().map_err(|e| e.to_string())?);
        let mut out = Vec::new();
        CsvWriter::new(&mut out)
            .with_separator(b'\t')
            .finish(&mut df)
            .map_err(|e| e.to_string())?;
        Ok::<_, String>(String::from_utf8(out).unwrap())
    };
    let (want, got) = (view(h.app.sheets.active()), view(r.app.sheets.active()));
    let same = want.is_ok()
        && want == got
        && h.app.sheets.active().view.keys == r.app.sheets.active().view.keys
        && h.app.sheets.len() == r.app.sheets.len()
        && h.current_column() == r.current_column();
    if same {
        Restore::Same
    } else {
        let err = |v: &Result<String, String>| {
            v.as_ref().err().map(|e| format!("\n{e}")).unwrap_or_default()
        };
        Restore::Differs(format!(
            "{script}\n--- want{}\n{}\n--- got{}\n{}",
            err(&want),
            h.screen(),
            err(&got),
            r.screen()
        ))
    }
}
