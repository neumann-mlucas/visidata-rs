//! mlua plugin system. See `docs/subsystems/lua.md`.
//!
//! Shapes: keymap (`vd.bind`/`vd.unbind`), loader, aggregator, renderer; hot reload.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

use mlua::{Function as LuaFunction, Lua, Table as LuaTable, Value as LuaValue};

use crate::action::Action;
use crate::key::Key;
use crate::keymap::{Chord, Keymap, Layer};
use crate::reader::{LoadedSource, OpenError, SourceKind};
use crate::style::Style;
use crate::widget::Rendered;
use polars::prelude::{AnyValue, Column, DataFrame, DataType, Series};

mod api;
mod bars;
mod colors;
mod config;
mod events;
mod loaders;
#[cfg(test)]
mod tests;

use api::*;
pub use bars::{Bar, BarCtx, Segments, compose};
pub use config::*;
pub use events::*;
pub use loaders::*;

/// A `vd.command`'s description (S-66 §6).
#[derive(Default, Clone)]
struct CommandSpec {
    help: String,
    usage: String,
    /// Per argument; the last repeats.
    args: Vec<CommandArg>,
    /// `complete(word, index)`: candidates for argument `index` (1-based).
    complete: Option<LuaFunction>,
}

#[derive(Clone)]
enum CommandArg {
    Kind(crate::exline::Arg),
    Words(Vec<String>),
}

/// What a `vd.command`'s argument completes from.
pub enum ArgSpec {
    /// A built-in kind.
    Kind(crate::exline::Arg),
    /// Fixed words, kept when they start with the typed word.
    Words(Vec<String>),
    /// What its `complete` function returned: (text, note), as is.
    Given(Vec<(String, String)>),
}

#[derive(Default, Clone)]
struct Registry {
    patches: Vec<KeymapPatch>,
    loaders: Vec<LoaderRule>,
    options: Options,
    /// `vd.register_aggregator`: name, function, help.
    aggregators: Vec<(String, LuaFunction, String)>,
    renderers: Vec<RendererRule>,
    /// `vd.bind` / `vd.command` functions, indexed by `Action::Lua`.
    callbacks: Vec<LuaFunction>,
    /// `vd.command` ex commands → callback index.
    commands: Vec<(String, usize)>,
    /// What each `vd.command` takes (S-66 §6), by name.
    command_specs: Vec<(String, CommandSpec)>,
    /// While a callback runs: what `vd.sheet()` returns, and `vd.toast` messages.
    current: Option<LuaTable>,
    toasts: Vec<String>,
    pushed: Vec<(String, DataFrame)>,
    /// `vd.exec` commands, run once the callback returns.
    execs: Vec<String>,
    /// `vd.on` handlers (S-29, S-40 A), in registration order.
    handlers: Vec<Handler>,
    next_handler: i64,
    /// The config file running now (`init.lua`, `.vdrs.lua`, …): where an
    /// option was set, for `O` (S-40 B4).
    loading: String,
    /// `vd.statusline` / `vd.titlebar` (S-40 D), by `Bar`.
    bars: [bars::BarSlot; 2],
    bar_error: Option<String>,
    /// `vd.register_page` sidebar pages (S-40 E), and the last page drawn:
    /// (name + Debug text of its input, lines).
    pages: Vec<(String, LuaFunction)>,
    page_cache: Option<(String, Vec<ratatui::text::Line<'static>>)>,
    /// `vd.fake` calls so far: with `fake_seed` set, call `i` uses seed
    /// (`fake_seed`, `i`), so calls differ and a run repeats.
    fake_calls: u64,
}

/// Settings from `vd.set_theme` and `vd.option`.
#[derive(Clone, Default)]
pub struct Options {
    /// `vd.set_theme { … }`'s colours, patched over the scheme of option `theme`.
    pub theme_patch: Vec<(String, crate::style::Color)>,
    /// `vd.option("clipboard_copy_cmd", …)`.
    pub clipboard_copy_cmd: Option<String>,
    /// `vd.option("clipboard_paste_cmd", …)`.
    pub clipboard_paste_cmd: Option<String>,
    /// `vd.option("duckdb_cmd", …)`.
    pub duckdb_cmd: Option<String>,
    /// `vd.option("session_autosave", "false")` turns saving the session on quit off (S-29 D).
    pub no_autosave: bool,
    /// `vd.option("mouse", "true")`: wheel and clicks move the cursor (S-26 A9).
    pub mouse: bool,
    /// `vd.option("disp_float_fmt", …)`: decimals for float columns (S-32).
    pub float_digits: Option<u8>,
    /// `vd.option("numeric_binning", true)` / `("histogram_bins", N)` (S-35 C1; 0 bins: ⌊√rows⌋).
    pub numeric_binning: bool,
    pub histogram_bins: usize,
    /// `vd.option("regex_maxsplit", N)` (S-101): 0 is no limit.
    pub regex_maxsplit: usize,
    /// `vd.option("incr_base", N)` (S-41 E): where `i` starts; None: 1.
    pub incr_base: Option<u64>,
    /// `vd.option("unfurl_empty", true)` (S-42 C).
    pub unfurl_empty: bool,
    /// `vd.option("csv_skipinitialspace", false)` (S-48): CSV cells keep leading blanks.
    pub csv_keep_space: bool,
    /// `vd.option("regex_skip", …)` (S-69): CSV/TSV lines left out at open.
    pub regex_skip: String,
    /// `vd.option("xlsx_meta_columns", true)` (S-38 D): xlsx colour columns.
    pub xlsx_meta_columns: bool,
    /// `vd.option("dir_depth", N)` (S-67 §4): subdirectory levels a directory sheet lists.
    pub dir_depth: usize,
    /// `vd.option("dir_hidden", true)` (S-67 §4): a directory sheet lists dot files.
    pub dir_hidden: bool,
    /// `vd.option("postgres_schema", s)` (S-72): a bare table's schema; empty: public.
    pub postgres_schema: String,
    /// `vd.option("s3_endpoint", url)` (S-67 §5): MinIO, R2; empty: AWS.
    pub s3_endpoint: String,
    /// `vd.option("s3_anon", true)` (S-67 §5): unsigned S3 requests.
    pub s3_anon: bool,
    /// `vd.option("disp_footer", false)` (S-36 C): no aggregator rows.
    pub no_footer: bool,
    /// `vd.option("disp_header_rule", true)` (S-59): a rule under the header.
    pub disp_header_rule: bool,
    /// `vd.option("disp_graph_grid", true)`: grid lines on plots.
    pub disp_graph_grid: bool,
    /// `vd.option("disp_graph_labels", false)` (S-102): plots without axis labels and legend.
    pub no_graph_labels: bool,
    /// `vd.option("which_key_delay", N)` (S-63): milliseconds before the which-key popup.
    pub which_key_delay: u64,
    /// `vd.option("disp_hints", false)` (S-63): no key hints on the status line.
    pub no_hints: bool,
    /// `vd.option("highlight_search", false)` (S-69): search matches not marked.
    pub no_highlight: bool,
    /// Every value set, as checked (S-37 P0c): what `O` shows.
    pub set: std::collections::BTreeMap<String, String>,
    /// The file (or `:set`) each value in `set` came from (S-40 B4).
    pub from: std::collections::BTreeMap<String, String>,
}

/// Set the reader globals from `init.lua`'s options:
/// `csv_skipinitialspace`, `xlsx_meta_columns`, `dir_depth`, `dir_hidden`,
/// `s3_endpoint`, `s3_anon` and `regex_skip`. Every app start and config
/// reload calls it, and `main` does before it opens the first file.
pub fn set_reader_options(plugins: Option<&Plugins>) {
    let o = plugins.map(|p| p.options());
    crate::reader::set_skipinitialspace(!o.as_ref().is_some_and(|o| o.csv_keep_space));
    crate::reader::set_xlsx_meta(o.as_ref().is_some_and(|o| o.xlsx_meta_columns));
    let (depth, hidden) = o.as_ref().map_or((0, false), |o| (o.dir_depth, o.dir_hidden));
    crate::reader::set_dir_options(depth, hidden);
    let (endpoint, anon) = o.as_ref().map_or(("", false), |o| (o.s3_endpoint.as_str(), o.s3_anon));
    crate::reader::s3::set_s3_options(endpoint, anon);
    crate::reader::set_regex_skip(o.as_ref().map_or("", |o| o.regex_skip.as_str()));
    crate::pg::set_schema(o.as_ref().map_or("", |o| o.postgres_schema.as_str()));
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

    /// Store option `name` = `v`, already checked by [`crate::options::check`].
    pub fn apply(&mut self, name: &str, v: &str) {
        let on = v == "true";
        match name {
            "clipboard_copy_cmd" => self.clipboard_copy_cmd = Some(v.into()),
            "clipboard_paste_cmd" => self.clipboard_paste_cmd = Some(v.into()),
            "duckdb_cmd" => self.duckdb_cmd = Some(v.into()),
            "session_autosave" => self.no_autosave = !on,
            "disp_float_fmt" => self.float_digits = float_fmt_digits(v),
            "numeric_binning" => self.numeric_binning = on,
            "disp_footer" => self.no_footer = !on,
            "disp_header_rule" => self.disp_header_rule = on,
            "disp_graph_grid" => self.disp_graph_grid = on,
            "disp_graph_labels" => self.no_graph_labels = !on,
            "disp_hints" => self.no_hints = !on,
            "highlight_search" => self.no_highlight = !on,
            "which_key_delay" => self.which_key_delay = v.parse().unwrap_or(0),
            "histogram_bins" => self.histogram_bins = v.parse().unwrap_or(0),
            "regex_maxsplit" => self.regex_maxsplit = v.parse().unwrap_or(0),
            "incr_base" => self.incr_base = v.parse().ok(),
            "unfurl_empty" => self.unfurl_empty = on,
            "csv_skipinitialspace" => self.csv_keep_space = !on,
            "regex_skip" => self.regex_skip = v.into(),
            "xlsx_meta_columns" => self.xlsx_meta_columns = on,
            "dir_depth" => self.dir_depth = v.parse().unwrap_or(0),
            "dir_hidden" => self.dir_hidden = on,
            "s3_endpoint" => self.s3_endpoint = v.into(),
            "postgres_schema" => self.postgres_schema = v.into(),
            "s3_anon" => self.s3_anon = on,
            "mouse" => self.mouse = on,
            _ => {} // keymap: applied when set (the vim profile's binds)
        }
        self.set.insert(name.into(), v.into());
    }

    /// Option `name` back to its default (S-65 §4, `d` on `O`): the other
    /// values set apply again over fresh defaults; `vd.set_theme`'s colours stay.
    pub fn unset(&mut self, name: &str) {
        let mut set = std::mem::take(&mut self.set);
        set.remove(name);
        let mut from = std::mem::take(&mut self.from);
        from.remove(name);
        let theme_patch = std::mem::take(&mut self.theme_patch);
        *self = Options { theme_patch, from, ..Options::default() };
        for (n, v) in &set {
            self.apply(n, v);
        }
    }

    /// Option `name`'s value: as set, else its default.
    pub fn value(&self, name: &str) -> String {
        match self.set.get(name) {
            Some(v) => v.clone(),
            None => crate::options::find(name).map_or("", |o| o.default).into(),
        }
    }
}

/// What a `vd.bind` function asked for: status messages and new sheets.
#[derive(Default)]
pub struct LuaOutput {
    pub toasts: Vec<String>,
    pub sheets: Vec<(String, DataFrame)>,
    /// `vd.exec` ex commands (without the `:`), in call order.
    pub execs: Vec<String>,
}

/// What a `vd.bind` function sees through `vd.sheet()`.
#[derive(Debug)]
pub struct SheetCtx<'a> {
    pub name: &'a str,
    /// 1-based row in the view, 1-based column.
    pub row: u64,
    pub col: usize,
    pub column_names: Vec<String>,
    pub value: AnyValue<'a>,
}

/// `vd.register_renderer { column = "price" | dtype = "f64", render = fn(v) }`.
#[derive(Clone)]
struct RendererRule {
    column: Option<String>,
    dtype: Option<String>,
    render: LuaFunction,
}

/// Lua aggregator result, ready to become a Polars value.
#[derive(Debug, Clone, PartialEq)]
pub enum AggValue {
    Num(f64),
    Text(String),
    Null,
}

/// A Lua aggregator, callable from any thread.
#[derive(Clone)]
pub struct Aggregator {
    lua: Lua,
    f: LuaFunction,
}

impl Aggregator {
    /// Reduce one group's values (a Lua array; nulls are nil).
    pub fn call(&self, values: &Series) -> mlua::Result<AggValue> {
        let t = self.lua.create_table()?;
        for (i, v) in values.iter().enumerate() {
            t.raw_set(i + 1, to_lua(&self.lua, &v)?)?;
        }
        Ok(match bounded(RUN_BUDGET, || self.f.call::<LuaValue>(t))? {
            LuaValue::Integer(n) => AggValue::Num(n as f64),
            LuaValue::Number(n) => AggValue::Num(n),
            LuaValue::String(s) => AggValue::Text(s.to_str()?.to_string()),
            LuaValue::Nil => AggValue::Null,
            other => AggValue::Text(format!("{other:?}")),
        })
    }
}

#[derive(Clone, Debug)]
/// A `vd.bind` (`chord`) or a `vd.unbind` (`None`: every binding of `on` goes).
struct KeymapPatch {
    layer: Layer,
    on: Vec<Key>,
    chord: Option<Chord>,
}

pub struct Plugins {
    lua: Lua,
    /// `init.lua` this host was loaded from and its mtime then (hot reload).
    config: Option<(PathBuf, Option<std::time::SystemTime>)>,
    /// The project's `.vdrs.lua` (S-40 B), its mtime then, and whether it ran.
    project: Option<(PathBuf, Option<std::time::SystemTime>, bool)>,
    /// Renderer results by (column, dtype, value): renderers run on the UI
    /// thread, so each distinct cell is rendered once, not every frame.
    rendered: RefCell<HashMap<(String, String, String), Option<Rendered>>>,
    /// Where `options.lua` and `macros.lua` load from: next to `init.lua`,
    /// or the config directory when `-c` names another file (S-65).
    sidecars: Option<PathBuf>,
    /// Options from the command line, in order (S-65): set again after a
    /// reload, so they still win over the files.
    cli: Vec<(String, String)>,
}

impl Plugins {
    /// Build a plugin host from `$XDG_CONFIG_HOME/vdrs/init.lua`. Never fails:
    /// a broken `init.lua` keeps everything registered before the error and the
    /// error comes back as a warning. Missing init.lua is the common case.
    pub fn load() -> (Self, Option<String>) {
        // tests never pick up a `.vdrs.lua` from where they run
        let project = match cfg!(test) {
            true => None,
            false => std::env::current_dir()
                .ok()
                .and_then(|cwd| find_project(&cwd, std::env::var_os("HOME").map(PathBuf::from))),
        };
        Self::load_with(default_config_path(), project)
    }

    /// The command line's choice (S-65): `-N` loads no file at all, `-c FILE`
    /// runs `FILE` in place of `init.lua`; `options.lua`, `macros.lua` and
    /// `.vdrs.lua` still load.
    pub fn load_for_cli(nothing: bool, config: Option<PathBuf>) -> (Self, Option<String>) {
        match (nothing, config) {
            (true, _) => Self::load_with(None, None),
            (false, None) => Self::load(),
            (false, Some(file)) => {
                let sidecars =
                    default_config_path().and_then(|p| p.parent().map(Path::to_path_buf));
                let project = match cfg!(test) {
                    true => None,
                    false => std::env::current_dir().ok().and_then(|cwd| {
                        find_project(&cwd, std::env::var_os("HOME").map(PathBuf::from))
                    }),
                };
                Self::load_full(Some(file), sidecars, project)
            }
        }
    }

    /// [`Self::load`] with `init.lua` at `path` and the project file `project`.
    pub fn load_with(path: Option<PathBuf>, project: Option<PathBuf>) -> (Self, Option<String>) {
        let sidecars = path.as_deref().and_then(Path::parent).map(Path::to_path_buf);
        Self::load_full(path, sidecars, project)
    }

    /// [`Self::load_with`], with `options.lua` and `macros.lua` from `sidecars`.
    fn load_full(
        path: Option<PathBuf>,
        sidecars: Option<PathBuf>,
        project: Option<PathBuf>,
    ) -> (Self, Option<String>) {
        let trusted = project.as_deref().is_some_and(is_trusted);
        let (mut host, mut warn) = Self::load_from(path, sidecars, project.as_deref(), trusted);
        let Some(p) = project else {
            return (host, warn);
        };
        let mtime = std::fs::metadata(&p).and_then(|m| m.modified()).ok();
        if trusted {
            match std::fs::read_to_string(&p)
                .map_err(|e| e.to_string())
                .and_then(|src| host.exec(&src, ".vdrs.lua").map_err(|e| e.to_string()))
            {
                Ok(()) => {}
                Err(e) => {
                    warn =
                        Some(warn.map_or(String::new(), |w| w + "; ") + &format!(".vdrs.lua: {e}"))
                }
            }
        } else {
            let msg =
                format!("{} not trusted: :trust to run it, :trust view to read it", p.display());
            warn = Some(warn.map_or(String::new(), |w| w + "; ") + &msg);
        }
        host.project = Some((p, mtime, trusted));
        (host, warn)
    }

    /// The project `.vdrs.lua` found at start, and whether it ran.
    pub fn project_file(&self) -> Option<(&Path, bool)> {
        self.project.as_ref().map(|(p, _, t)| (p.as_path(), *t))
    }

    fn load_from(
        path: Option<PathBuf>,
        sidecars: Option<PathBuf>,
        project: Option<&Path>,
        trusted: bool,
    ) -> (Self, Option<String>) {
        let mtime = |p: &Path| std::fs::metadata(p).and_then(|m| m.modified()).ok();
        let config = path.map(|p| {
            let m = mtime(&p);
            (p, m)
        });
        let src = match &config {
            Some((p, Some(_))) => match std::fs::read_to_string(p) {
                Ok(s) => Some(s),
                Err(e) => return (Self::empty(config), Some(format!("init.lua: {e}"))),
            },
            _ => None,
        };
        let mut host = Self::empty(config);
        host.sidecars = sidecars;
        let global = host.config.as_ref().and_then(|(p, _)| p.parent().map(Path::to_path_buf));
        let project = project.and_then(Path::parent).map(Path::to_path_buf);
        if let Err(e) = host.set_dirs(global, project, trusted) {
            return (host, Some(format!("package.path: {e}")));
        }
        let err = src.and_then(|s| host.exec(&s, "init.lua").err());
        let mut warn = err.map(|e| format!("init.lua: {e}"));
        // options.lua (`O`, S-37 P0c) then macros.lua (S-19) sit next to
        // init.lua and run after it.
        for name in ["options.lua", "macros.lua"] {
            let file = host.sidecars.as_ref().map(|d| d.join(name));
            if let Some(Ok(src)) = file.map(std::fs::read_to_string)
                && let Err(e) = host.exec(&src, name)
            {
                warn = Some(warn.map_or(String::new(), |w| w + "; ") + &format!("{name}: {e}"));
            }
        }
        (host, warn)
    }

    #[expect(clippy::expect_used, reason = "a fresh VM always takes the vd table")]
    fn empty(config: Option<(PathBuf, Option<std::time::SystemTime>)>) -> Self {
        let lua = Lua::new();
        lua.set_app_data(RefCell::new(Registry::default()));
        install_api(&lua).expect("installing the vd table on a fresh VM");
        // B16: Lua past its deadline (`bounded`) stops with an error
        let every = mlua::HookTriggers::new().every_nth_instruction(10_000);
        lua.set_global_hook(every, |_, _| match DEADLINE.get() {
            Some((at, budget)) if std::time::Instant::now() > at => Err(mlua::Error::RuntimeError(
                format!("stopped after {} s: a loop that never ends?", budget.as_secs()),
            )),
            _ => Ok(mlua::VmState::Continue),
        })
        .expect("a fresh VM takes a hook");
        Self {
            lua,
            config,
            project: None,
            rendered: Default::default(),
            sidecars: None,
            cli: Vec::new(),
        }
    }

    /// `vd.config_dirs()`, and `require` from `<global>/lua` and
    /// a `trusted` `<project>/.vdrs/lua` (K4). Never from the current
    /// folder, which Lua's own path ends with: it holds data, not code.
    fn set_dirs(
        &self,
        global: Option<PathBuf>,
        project: Option<PathBuf>,
        trusted: bool,
    ) -> mlua::Result<()> {
        let mut prefix = String::new();
        if let Some(g) = &global {
            prefix += &format!("{}/lua/?.lua;", g.display());
        }
        if let Some(p) = project.as_ref().filter(|_| trusted) {
            prefix += &format!("{}/.vdrs/lua/?.lua;", p.display());
        }
        let package: LuaTable = self.lua.globals().get("package")?;
        let path: String = package.get("path")?;
        let path: Vec<&str> = path.split(';').filter(|p| Path::new(p).is_absolute()).collect();
        package.set("path", prefix + &path.join(";"))?;
        self.lua.set_app_data(ConfigDirs { global, project });
        Ok(())
    }

    fn exec(&self, src: &str, name: &str) -> mlua::Result<()> {
        if let Ok(r) = registry(&self.lua) {
            r.borrow_mut().loading = name.to_string();
        }
        let res = bounded(RUN_BUDGET, || self.lua.load(src).set_name(name).exec());
        if let Ok(r) = registry(&self.lua) {
            r.borrow_mut().loading = ":set".into(); // what sets options from now on
        }
        res
    }

    /// Build with an explicit config string. Used by tests; errors on any Lua error.
    pub fn load_from_source(src: &str) -> mlua::Result<Self> {
        let host = Self::empty(None);
        host.exec(src, "inline")?;
        Ok(host)
    }

    /// `init.lua` changed on disk (created, edited or deleted) since this host
    /// loaded it → a freshly loaded host plus its warning, if any.
    pub fn reload_if_changed(&self) -> Option<(Self, Option<String>)> {
        let mtime = |p: &Path| std::fs::metadata(p).and_then(|m| m.modified()).ok();
        let init = self.config.as_ref().is_some_and(|(p, m)| mtime(p) != *m);
        let project = self.project.as_ref().is_some_and(|(p, m, _)| mtime(p) != *m);
        (init || project).then(|| self.reload())
    }

    /// A fresh host from the same files (`:trust`), the options of the command
    /// line and then of `:set` set again on top.
    pub fn reload(&self) -> (Self, Option<String>) {
        let init = self.config.as_ref().map(|(p, _)| p.clone());
        let project = self.project.as_ref().map(|(p, _, _)| p.clone());
        let (mut host, mut warn) = Self::load_full(init, self.sidecars.clone(), project);
        for (name, value) in &self.cli {
            // a scheme file that fails now: kept, so a later reload tries it again
            if let Err(e) = host.set_cli_option(name, value) {
                warn = Some(warn.map_or(String::new(), |w| w + "; ") + &format!("--{name}: {e}"));
            }
        }
        let now = self.options();
        for (name, value) in &now.set {
            if now.from.get(name).is_some_and(|f| f == ":set")
                && let Err(e) = host.set_option(name, value)
            {
                warn = Some(warn.map_or(String::new(), |w| w + "; ") + &format!(":set: {e}"));
            }
        }
        (host, warn)
    }

    /// `--name value` (S-65): store a checked value; `O` shows it from the
    /// command line, and a reload keeps it. An error names a colorscheme
    /// that doesn't exist.
    pub fn set_cli_option(&mut self, name: &str, v: &str) -> Result<(), String> {
        self.cli.retain(|(n, _)| n != name);
        self.cli.push((name.into(), v.into()));
        self.check_theme(name, v)?;
        if let Some(r) = reg(&self.lua) {
            let mut reg = r.borrow_mut();
            reg.options.apply(name, v);
            reg.options.from.insert(name.into(), "command line".into());
        }
        Ok(())
    }

    /// The aggregator `vd.register_aggregator` defined as `name`. `Send`: pivots
    /// run it on a background job; each call holds the VM lock only for one cell.
    pub fn aggregator(&self, name: &str) -> Option<Aggregator> {
        let reg = reg(&self.lua)?;
        let f = reg.borrow().aggregators.iter().find(|(n, _, _)| n == name)?.1.clone();
        Some(Aggregator { lua: self.lua.clone(), f })
    }

    /// The `vd.register_aggregator` names with their help, for the `+` menu.
    pub fn aggregator_list(&self) -> Vec<(String, String)> {
        let Some(reg) = reg(&self.lua) else { return Vec::new() };
        reg.borrow().aggregators.iter().map(|(n, _, h)| (n.clone(), h.clone())).collect()
    }

    /// A `vd.command`'s help and usage; empty when it gave none.
    pub fn command_help(&self, name: &str) -> Option<(String, String)> {
        let reg = reg(&self.lua)?;
        let reg = reg.borrow();
        let (_, s) = reg.command_specs.iter().find(|(n, _)| n == name)?;
        Some((s.help.clone(), s.usage.clone()))
    }

    /// What argument `index` (1-based) of the `vd.command` `name` completes
    /// from, with `word` typed. `Ok(None)`: the command describes no
    /// arguments. Its `complete` function wins over `args`; its error is `Err`.
    pub fn command_arg(
        &self,
        name: &str,
        word: &str,
        index: usize,
    ) -> Result<Option<ArgSpec>, String> {
        let Some(reg) = reg(&self.lua) else { return Ok(None) };
        let spec =
            reg.borrow().command_specs.iter().find(|(n, _)| n == name).map(|(_, s)| s.clone());
        drop(reg);
        let Some(spec) = spec else { return Ok(None) };
        if let Some(f) = spec.complete {
            let got: LuaTable = bounded(DRAW_BUDGET, || f.call((word, index))).map_err(|e| {
                // the first line: the rest is a traceback
                format!(":{name} complete: {}", e.to_string().lines().next().unwrap_or_default())
            })?;
            let mut items = Vec::new();
            for v in got.sequence_values::<LuaValue>() {
                items.push(match v.map_err(|e| e.to_string())? {
                    LuaValue::Table(t) => (
                        t.get::<String>(1).map_err(|e| e.to_string())?,
                        t.get::<Option<String>>(2).map_err(|e| e.to_string())?.unwrap_or_default(),
                    ),
                    other => (
                        self.lua
                            .coerce_string(other)
                            .ok()
                            .flatten()
                            .and_then(|s| s.to_str().ok().map(|s| s.to_string()))
                            .unwrap_or_default(),
                        String::new(),
                    ),
                });
            }
            return Ok(Some(ArgSpec::Given(items)));
        }
        let Some(arg) = spec.args.get(index - 1).or(spec.args.last()) else { return Ok(None) };
        Ok(Some(match arg {
            CommandArg::Kind(k) => ArgSpec::Kind(*k),
            CommandArg::Words(ws) => ArgSpec::Words(ws.clone()),
        }))
    }

    pub fn has_renderers(&self) -> bool {
        reg(&self.lua).is_some_and(|r| !r.borrow().renderers.is_empty())
    }

    /// Display text from the first renderer matching the cell's column name or
    /// dtype (`i64`, `f64`, `str`, `date`, … as shown in headers). Lua errors
    /// fall back to the default display.
    /// Renderers are assumed pure: results are memoized per distinct value.
    pub fn render(&self, column: &str, dtype: &DataType, value: &AnyValue) -> Option<Rendered> {
        let dt = crate::widget::dtype_badge(dtype);
        // `Debug`, not `Display`: Display rounds floats, merging distinct cells.
        let key = (column.to_string(), dt.clone(), format!("{value:?}"));
        if let Some(hit) = self.rendered.borrow().get(&key) {
            return hit.clone();
        }
        let out = self.render_uncached(column, &dt, value);
        let mut memo = self.rendered.borrow_mut();
        if memo.len() >= 100_000 {
            memo.clear(); // ponytail: crude bound, LRU if anyone scrolls that far
        }
        memo.insert(key, out.clone());
        out
    }

    fn render_uncached(&self, column: &str, dt: &str, value: &AnyValue) -> Option<Rendered> {
        let reg = reg(&self.lua)?;
        let f = {
            let reg = reg.borrow();
            let rule = reg
                .renderers
                .iter()
                .find(|r| r.column.as_deref() == Some(column) || r.dtype.as_deref() == Some(dt))?;
            rule.render.clone()
        };
        let v = to_lua(&self.lua, value).ok()?;
        match bounded(DRAW_BUDGET, || f.call::<LuaValue>(v)).ok()? {
            LuaValue::Table(t) => Some(styled(&t)),
            other => Some(Rendered {
                text: Some(self.lua.coerce_string(other).ok()??.to_str().ok()?.to_string()),
                style: Style::default(),
            }),
        }
    }

    #[cfg(test)]
    fn render_text(&self, column: &str, dtype: &DataType, value: &AnyValue) -> Option<String> {
        self.render(column, dtype, value)?.text
    }

    /// Callback index of the `vd.command` named `name`.
    pub fn command(&self, name: &str) -> Option<usize> {
        let reg = reg(&self.lua)?;
        reg.borrow().commands.iter().find(|(n, _)| n == name).map(|(_, id)| *id)
    }

    /// Names of the `vd.command` ex commands.
    pub fn command_names(&self) -> Vec<String> {
        reg(&self.lua)
            .map(|r| r.borrow().commands.iter().map(|(n, _)| n.clone()).collect())
            .unwrap_or_default()
    }

    /// Run callback `id` with `vd.sheet()` = `ctx`; a `vd.command` function gets
    /// the text after its name (`args`), a `vd.bind` one nil. Returns its toasts
    /// and pushed sheets; a Lua error comes back as Err and discards both.
    pub fn call(&self, id: usize, ctx: &SheetCtx, args: Option<&str>) -> mlua::Result<LuaOutput> {
        let lua = &self.lua;
        let t = self.ctx_table(ctx)?;
        let f = {
            let r = registry(lua)?;
            let mut reg = r.borrow_mut();
            reg.current = Some(t);
            reg.callbacks.get(id).cloned()
        };
        let result = match f {
            Some(f) => bounded(RUN_BUDGET, || f.call::<()>(args)),
            None => Err(mlua::Error::RuntimeError(format!("no lua binding #{id}"))),
        };
        let out = self.take_output()?;
        result?;
        Ok(out)
    }

    /// The `init.lua` this VM loaded, if any.
    pub fn config_file(&self) -> Option<&Path> {
        self.config.as_ref().map(|(p, _)| p.as_path())
    }

    /// End of a callback: what it asked for, and `vd.sheet()` unset.
    fn take_output(&self) -> mlua::Result<LuaOutput> {
        let r = registry(&self.lua)?;
        let mut reg = r.borrow_mut();
        reg.current = None;
        Ok(LuaOutput {
            toasts: std::mem::take(&mut reg.toasts),
            sheets: std::mem::take(&mut reg.pushed),
            execs: std::mem::take(&mut reg.execs),
        })
    }

    /// What `vd.sheet()` returns for `ctx`.
    fn ctx_table(&self, ctx: &SheetCtx) -> mlua::Result<LuaTable> {
        let lua = &self.lua;
        let t = lua.create_table()?;
        t.set("name", ctx.name)?;
        let cursor = lua.create_table()?;
        cursor.set("row", ctx.row)?;
        cursor.set("col", ctx.col)?;
        t.set("cursor", cursor)?;
        t.set("column", ctx.column_names.get(ctx.col.wrapping_sub(1)).cloned())?;
        t.set("column_names", ctx.column_names.clone())?;
        t.set("value", to_lua(lua, &ctx.value)?)?;
        Ok(t)
    }

    /// `:set` / `O` (S-37 P0c): store a checked option value. An error
    /// names a colorscheme that doesn't exist.
    pub fn set_option(&self, name: &str, v: &str) -> Result<(), String> {
        self.check_theme(name, v)?;
        if let Some(r) = reg(&self.lua) {
            let mut reg = r.borrow_mut();
            reg.options.apply(name, v);
            reg.options.from.insert(name.into(), ":set".into());
        }
        Ok(())
    }

    /// The options as a session's `set` lines expect them: the load options it
    /// writes at their defaults, then `set`. Gives the options before, for
    /// [`Self::restore_options`].
    pub fn session_options(&self, set: &[(String, String)]) -> Options {
        let before = self.options();
        for (name, _) in crate::reader::ReadOpts::default().all() {
            self.unset_option(name);
        }
        self.unset_option("xlsx_meta_columns");
        for (name, v) in set {
            let _ = self.set_option(name, v); // the replay says why a bad line fails
        }
        before
    }

    pub fn restore_options(&self, options: Options) {
        if let Some(r) = reg(&self.lua) {
            r.borrow_mut().options = options;
        }
    }

    /// Option `theme` = `v` only names a scheme that loads.
    fn check_theme(&self, name: &str, v: &str) -> Result<(), String> {
        match name {
            "theme" => colors::resolve(&self.lua, v).map(drop),
            _ => Ok(()),
        }
    }

    /// The colours of option `theme`'s scheme with `vd.set_theme`'s patched
    /// over. A scheme file that no longer loads gives `dark`'s, and the
    /// error says why.
    pub fn theme(&self) -> (crate::theme::Theme, Option<String>) {
        let o = self.options();
        let (mut th, err) = match colors::resolve(&self.lua, &o.value("theme")) {
            Ok(th) => (th, None),
            Err(e) => (crate::theme::Theme::default(), Some(e)),
        };
        for (k, c) in &o.theme_patch {
            colors::apply(&mut th, k, *c);
        }
        (th, err)
    }

    /// Every colorscheme option `theme` takes: built-in, then `colors/*.lua`.
    pub fn colorschemes(&self) -> Vec<String> {
        colors::names(&self.lua)
    }

    /// [`Options::unset`]; `false` when `name` had no value set.
    pub fn unset_option(&self, name: &str) -> bool {
        let Some(r) = reg(&self.lua) else { return false };
        let mut reg = r.borrow_mut();
        let was_set = reg.options.set.contains_key(name);
        reg.options.unset(name);
        was_set
    }

    pub fn options(&self) -> Options {
        reg(&self.lua).map(|r| r.borrow().options.clone()).unwrap_or_default()
    }

    /// Mutate `keymap` by appending the bindings of options `keymap` and
    /// `leader`, then the Lua-registered patches.
    /// Last declaration wins at `Keymap::resolve` time (S-04 rule), so user binds shadow defaults.
    pub fn apply_keymap(&self, keymap: &mut Keymap) {
        let reg = match reg(&self.lua) {
            Some(r) => r.borrow().clone(),
            None => return,
        };
        let profile = |on: bool, src: fn() -> String| match on.then(|| profile_patches(&src())) {
            Some(Some(patches)) => patches,
            _ => Vec::new(),
        };
        let vim = profile(reg.options.value("keymap") == "vim", vim_profile);
        let leader = profile(reg.options.value("leader") == "true", leader_profile);
        for patch in vim.into_iter().chain(leader).chain(reg.patches) {
            match patch.chord {
                Some(chord) => keymap.append(patch.layer, chord),
                None => keymap.remove_all(patch.layer, &patch.on),
            }
        }
    }
}

/// The bindings a profile's Lua lines make, in a VM of their own.
fn profile_patches(src: &str) -> Option<Vec<KeymapPatch>> {
    let host = Plugins::load_from_source(src).ok()?;
    let r = reg(&host.lua)?;
    let patches = std::mem::take(&mut r.borrow_mut().patches);
    Some(patches)
}

/// VisiData's float format, `%.2f` or `{:.2f}` (S-32): its decimals, 0–15.
pub fn float_fmt_digits(fmt: &str) -> Option<u8> {
    let n = fmt
        .strip_prefix("%.")
        .and_then(|r| r.strip_suffix('f'))
        .or_else(|| fmt.strip_prefix("{:.").and_then(|r| r.strip_suffix("f}")))?;
    n.parse().ok().filter(|d| *d <= 15)
}

/// Lua that runs on a key, an event, a load or a group (B16).
pub(crate) const RUN_BUDGET: std::time::Duration = std::time::Duration::from_secs(10);

/// Lua that runs on each draw: a cell renderer, a bar, a completion (B16).
pub(crate) const DRAW_BUDGET: std::time::Duration = std::time::Duration::from_secs(1);

thread_local! {
    /// When Lua on this thread must stop, and the budget it had. The hook
    /// runs on the thread that called into Lua, so jobs don't share it.
    static DEADLINE: std::cell::Cell<Option<(std::time::Instant, std::time::Duration)>> =
        const { std::cell::Cell::new(None) };
}

/// Run `f`, which calls into Lua, with `budget` to finish (B16). Past it the
/// instruction hook raises an error, so a loop that never ends can't hang
/// vdrs: Lua runs on the UI thread, where `Ctrl+C` is a key it never reads.
/// A nested call keeps the outer deadline. One long C call (`string.rep`)
/// can't be stopped.
pub(crate) fn bounded<R>(budget: std::time::Duration, f: impl FnOnce() -> R) -> R {
    let outer = DEADLINE.get();
    if outer.is_none() {
        DEADLINE.set(Some((std::time::Instant::now() + budget, budget)));
    }
    let r = f();
    DEADLINE.set(outer);
    r
}
