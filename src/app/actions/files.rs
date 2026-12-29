//! Opening, saving and exporting: files, tails, joins, SQL, `:source`.

use super::*;
use crate::sheet::{Format, NOT_OPEN, PlanStep, SaveFormat, Saved};
use std::path::{Path, PathBuf};

/// The file of the sheet `name` in the folder that `:save-all` fills;
/// `filetype` is option `save_filetype`.
fn dir_file(dir: &Path, name: &str, filetype: &str) -> PathBuf {
    dir.join(format!("{name}.{filetype}"))
}

/// An ex script's steps, and the missing files whose blocks were skipped.
fn source_steps(text: &str, exists: impl Fn(&str) -> bool) -> (Vec<Action>, Vec<String>) {
    let (mut steps, mut missing, mut skipping) = (Vec::new(), Vec::new(), false);
    for line in text.lines() {
        let line = line.trim();
        let cmd = line.strip_prefix(':').unwrap_or(line).trim();
        if cmd.is_empty() || cmd.starts_with('#') {
            continue;
        }
        if let Ok([Action::Open { path, .. } | Action::Tail { path, .. }]) =
            crate::exline::parse(cmd).as_deref()
        {
            skipping = !exists(path);
            if skipping {
                missing.push(path.clone());
            }
        }
        if !skipping {
            steps.push(Action::ExCommand(cmd.to_string()));
        }
    }
    (steps, missing)
}

impl App {
    /// Open the cell's URL with `$BROWSER`.
    pub(super) fn open_url(&mut self) {
        let s = self.sheets.active();
        let column = self.current_column_name();
        let value = column.and_then(|c| s.cursor_value(&c)).filter(|v| !v.is_null());
        match (value, self.browser.clone()) {
            (None, _) => self.fail("open-url: no value in this cell".into()),
            (Some(v), None) => {
                self.fail(format!("open-url: no $BROWSER for {}", crate::sheet::any_text(&v)))
            }
            // the browser would read a leading `-` as one of its options
            (Some(v), Some(_)) if crate::sheet::any_text(&v).starts_with('-') => {
                self.fail(format!("open-url: not a URL: {}", crate::sheet::any_text(&v)))
            }
            (Some(v), Some(b)) => {
                let url = crate::sheet::any_text(&v);
                self.toast = Some(format!("opening {url}"));
                let request = TerminalRequest::Launch { program: b, arg: url };
                self.terminal_requests.push_back(request);
            }
        }
    }

    pub(super) fn mksession(&mut self, path: Option<String>) {
        let path = path.map_or_else(crate::session::default_path, Into::into);
        let r = crate::session::save(self.sheets.iter(), &path)
            .map(|()| format!("session saved to {}", path.display()))
            .map_err(|e| format!("mksession {}: {e}", path.display()));
        self.report(r);
    }

    /// Persist the active sheet to disk. Writer picked by extension; applies
    /// the sheet's `view_plan` (type-casts + filter + sort + visible projection,
    /// all rows — not just the materialized window) so the saved file matches
    /// what the user sees, not raw source data. Without `force`, a file that
    /// exists is replaced only after a y/N question, as VisiData.
    pub(in crate::app) fn save_active(&mut self, path: &str, force: bool) {
        if !force && std::path::Path::new(path).exists() {
            self.ask_overwrite(path, SaveWhat::Sheet);
            return;
        }
        let s = self.sheets.active();
        let sheet = s.save_parts(s.table_name(), std::path::Path::new(path));
        let edits = s.edits();
        // A sheet that reads its file lazily (Parquet, a big CSV) would read
        // the saved view back as its rows and run its edits on them again:
        // it keeps the old rows in memory, as VisiData always does.
        let same =
            |a: &std::path::Path| std::fs::canonicalize(a).ok() == std::fs::canonicalize(path).ok();
        let lazy = s.state.memory_base.is_none() && s.state.tail.is_none();
        let keep =
            (lazy && s.source.path.as_deref().is_some_and(same)).then(|| s.source.lazy.clone());
        let (path, opts) = (path.to_string(), self.save_opts());
        self.spawn_job("save", move || {
            let base =
                keep.map(|b| b.collect().map_err(|e| format!("collect: {e}"))).transpose()?;
            let saved = crate::sheet::save(&[sheet], std::path::Path::new(&path), &opts)?;
            let rows = saved.rows;
            let note = format!("saved {rows} rows → {path}{}", saved.note());
            Ok(JobDone::Saved { note, edits, path, rows, base })
        });
    }

    pub(in crate::app) fn ask_overwrite(&mut self, path: &str, what: SaveWhat) {
        let q = format!("{path} exists; overwrite?");
        self.ask(Confirm::Overwrite { path: path.into(), what }, q);
    }

    /// `:save-col` / `:save-col-keys` (S-101): the cursor column of the view,
    /// after the key columns with `keys`. The sheet's edits stay unsaved.
    pub(in crate::app) fn save_cols(
        &mut self,
        path: &str,
        keys: bool,
        force: bool,
    ) -> ControlFlow<()> {
        let Some(column) = self.current_column_name() else {
            return Break(());
        };
        let s = self.sheets.active();
        let file = Path::new(path);
        let same = |a: &Path| std::fs::canonicalize(a).ok() == std::fs::canonicalize(file).ok();
        // the sheet still reads its rows from this file
        if file.exists() && s.source.path.as_deref().is_some_and(same) {
            self.fail(format!("save-col: {path} is this sheet's own file"));
            return Break(());
        }
        if !force && file.exists() {
            self.ask_overwrite(path, SaveWhat::Cols { keys });
            return Continue(());
        }
        let mut cols = if keys { s.view.keys.clone() } else { vec![] };
        if !cols.contains(&column) {
            cols.push(column);
        }
        let mut sheet = s.save_parts(s.table_name(), file);
        sheet.plan =
            sheet.plan.select([by_name(cols.iter().map(String::as_str), true, false).as_expr()]);
        let (path, opts) = (path.to_string(), self.save_opts());
        self.spawn_job("save", move || {
            let saved = crate::sheet::save(&[sheet], Path::new(&path), &opts)?;
            let rows = saved.rows;
            let note = format!("saved {rows} rows of {} → {path}{}", cols.join(", "), saved.note());
            Ok(JobDone::SavedAll { note, edits: vec![], path, rows })
        });
        Continue(())
    }

    /// `g Ctrl+S` / `:save-all` (VisiData save-all, S-46 B7): every sheet on
    /// the stack. `path/` (or a directory): one `<table_name>.tsv` each
    /// (option `save_filetype`), and `.zip` the same files. Other formats hold
    /// several sheets or refuse them (`Format::holds_many`).
    // ponytail: a derived sheet's `table_name` is its parent's, so a name met
    // again gets `_2`, `_3`, …; VisiData's would be `<sheet>_<col>_freq` etc.
    ///
    /// `what`: `All`, or `Selected` for the sheets selected on the sheets
    /// list (VisiData save-selected, S-101).
    pub(in crate::app) fn save_all(&mut self, path: &str, what: SaveWhat, force: bool) {
        let cmd = if what == SaveWhat::Selected { "save-selected" } else { "save-all" };
        let picked: Vec<Sheet> = match what {
            SaveWhat::Selected => match self.listed_sheets(cmd) {
                Some(s) => s,
                None => return,
            },
            _ => self.sheets.iter().cloned().collect(),
        };
        let p = std::path::Path::new(path);
        let opts = self.save_opts();
        let dir = path.ends_with('/') || p.is_dir();
        let format = SaveFormat::of(p).map(|f| f.format);
        // each sheet is a file of its own: its name can't have a `/`
        let files = dir || format == Ok(Format::Zip);
        let one = PathBuf::from(format!("x.{}", opts.filetype));
        let mut used = std::collections::HashSet::new();
        let sheets: Vec<_> = (picked.iter())
            .map(|s| {
                let name = s.table_name();
                let name = if files { name.replace('/', "_") } else { name };
                let name = crate::sheet::unused_name(&name, None, &mut used);
                (s.id, s.save_parts(name, if files { &one } else { p }), s.edits())
            })
            .collect();
        let holds_many = format.is_ok_and(|f| f.holds_many());
        if !dir && !holds_many && sheets.len() > 1 {
            self.fail(format!(
                "{cmd}: {} sheets can't go in one file; use a folder/, .zip or .xlsx",
                sheets.len()
            ));
            return;
        }
        let existing = match dir {
            true => (sheets.iter())
                .filter(|(_, s, _)| dir_file(p, &s.name, &opts.filetype).exists())
                .count(),
            false => usize::from(p.exists()),
        };
        if !force && existing > 0 {
            let q = match dir {
                true => format!("{existing} files exist in {path}; overwrite?"),
                false => format!("{path} exists; overwrite?"),
            };
            self.ask(Confirm::Overwrite { path: path.into(), what }, q);
            return;
        }
        let path = path.to_string();
        self.spawn_job("save", move || {
            let base = std::path::Path::new(&path);
            if dir {
                std::fs::create_dir_all(base).map_err(|e| format!("{path}: {e}"))?;
            }
            let (sheets, edits): (Vec<_>, Vec<_>) =
                sheets.into_iter().map(|(id, sheet, e)| (sheet, (id, e))).unzip();
            let saved = if dir {
                let mut all = Saved::default();
                for sheet in &sheets {
                    let file = dir_file(base, &sheet.name, &opts.filetype);
                    let one = crate::sheet::save(std::slice::from_ref(sheet), &file, &opts)
                        .map_err(|e| format!("{}: {e}", sheet.name))?;
                    all.add(one);
                }
                all
            } else {
                crate::sheet::save(&sheets, base, &opts)?
            };
            let rows = saved.rows;
            let note = format!("saved {} sheets → {path}{}", edits.len(), saved.note());
            Ok(JobDone::SavedAll { note, edits, path, rows })
        });
    }

    /// `z Ctrl+S` on a DuckDB or SQLite table (VisiData commit-sheet, S-46
    /// B8): asks first, as VisiData; the commit can't be undone.
    pub(super) fn ask_commit_sheet(&mut self) {
        match self.sheets.active().commit_plan() {
            Ok(p) => {
                let q = format!("really commit the changes to {}? (not undoable)", p.table.part);
                self.ask(Confirm::Commit, q);
            }
            Err(e) => self.fail(format!("commit-sheet: {e}")),
        }
    }

    /// The commit [`Self::ask_commit_sheet`] asked for, in a job; then the
    /// table is read again in place of the sheet's source.
    pub(in crate::app) fn commit_sheet(&mut self) {
        let plan = match self.sheets.active().commit_plan() {
            Ok(p) => p,
            Err(e) => return self.fail(format!("commit-sheet: {e}")),
        };
        let read = self.read_opts();
        let stamp = self.sheets.active().scan_stamp();
        self.spawn_job("commit", move || {
            let note = crate::commit::commit(&plan)?;
            let t = &plan.table;
            let loaded = crate::reader::open_part_with(&t.db, t.kind, &t.part, &read)
                .map_err(|e| e.to_string())?;
            Ok(JobDone::Committed { note, loaded: Box::new(loaded), stamp })
        });
    }

    /// `:open`: like the command line, a multi-part file opens on its list.
    pub(super) fn open_file(&mut self, path: &str, format: Option<&str>) {
        if let Some(open) = self.opener(path, format) {
            self.spawn_job("open", move || Ok(JobDone::PushSheet(Box::new(open()?))));
        }
    }

    /// What reads `path` as a new sheet in a job; `None` when a Lua loader
    /// already failed (the toast says why).
    pub(super) fn opener(
        &mut self,
        path: &str,
        format: Option<&str>,
    ) -> Option<impl FnOnce() -> Result<Sheet, String> + Send + use<>> {
        let opened = self.open_with_format("open", path, format).ok()?;
        let id = self.sheets.alloc_id();
        let path = path.to_string();
        let filetype = self.plugins.as_ref().and_then(|p| p.options().filetype().map(String::from));
        let kind = format.or(filetype.as_deref()).and_then(crate::plugins::builtin_format);
        let read = self.read_opts();
        let batch = self.replay.batch;
        Some(move || {
            let loaded = match opened {
                Some(l) => l,
                None => match crate::reader::open_with(path.as_ref(), kind, &read) {
                    // `vdrs -b`: a missing file is an error, as on its command line
                    l if batch => l,
                    l => crate::reader::LoadedSource::or_new_file(l, path.as_ref()),
                }
                .map_err(|e| match e.to_string() {
                    // most open errors name the file already
                    e if e.contains(path.as_str()) => e,
                    e => format!("{path}: {e}"),
                })?,
            };
            Ok(Sheet::opened(id, loaded))
        })
    }

    /// `gP` (S-46 B6): the clipboard's text, read by the paste command in the
    /// background, or the last terminal paste (SSH), as sheet `syspaste`.
    pub(super) fn open_syspaste(&mut self, format: &str) {
        let Some(kind) = crate::plugins::builtin_format(format) else {
            self.fail(format!("open-syspaste: unknown filetype {format}"));
            return;
        };
        let (argv, pasted) = (self.paste_cmd.clone(), self.pasted.clone());
        if argv.is_none() && pasted.is_none() {
            self.fail("nothing pasted: paste with the terminal first".into());
            return;
        }
        let id = self.sheets.alloc_id();
        let read = self.read_opts().for_made_data();
        self.spawn_job("open", move || {
            let text = match (argv, pasted) {
                (Some(argv), _) => crate::clipboard::read(&argv)?,
                (None, text) => text.unwrap_or_default(),
            };
            // VisiData strips the text first
            let text = text.trim();
            if text.is_empty() {
                return Err("nothing to open".into());
            }
            let loaded =
                crate::reader::open_bytes(text.as_bytes().to_vec(), "syspaste", Some(kind), &read)
                    .map_err(|e| e.to_string())?;
            Ok(JobDone::PushSheet(Box::new(Sheet::opened(id, loaded))))
        });
    }

    /// `:source`: a VisiData log, or an ex script. Each line of a script becomes a macro step (blank lines
    /// and `#` comments skipped). A block from `:open`/`:tail` of a missing
    /// file to the next one is skipped whole: its steps were for that file.
    /// `skip_open`: the first `:open` is the sheet already open (`vdrs -S`).
    pub(crate) fn source(&mut self, path: &str, skip_open: bool) {
        let text = match std::fs::read_to_string(path) {
            Ok(t) => t,
            Err(e) => {
                self.fail(format!("source {path}: {e}"));
                return;
            }
        };
        if let Some(format) = crate::vdlog::Format::of(std::path::Path::new(path)) {
            return self.source_visidata(path, &text, format);
        }
        let (mut steps, missing) = source_steps(&text, |p| std::path::Path::new(p).exists());
        if skip_open
            && let Some(i) = steps.iter().position(
                |a| matches!(a, Action::ExCommand(c) if crate::session::root(c).is_some()),
            )
            // `-S` opened the first sheet's file: only an `open` (first_root)
            && matches!(&steps[i], Action::ExCommand(c)
                if crate::session::root(c).is_some_and(|(_, tail)| !tail)
            )
        {
            steps.remove(i);
        }
        if text.starts_with(crate::session::HEADER) {
            self.begin_session_options();
        }
        for a in steps.into_iter().rev() {
            self.macro_queue.push_front(a.into());
        }
        if !missing.is_empty() {
            self.toast = Some(format!("source: skipped (missing): {}", missing.join(", ")));
        }
        self.pump_macro();
    }

    pub(super) fn open_tail(&mut self, path: &str, follow: bool) {
        use std::ffi::OsString;
        // A loader converts once; refreshes would re-scan that stale snapshot.
        if let Some(p) = &self.plugins
            && p.resolve_loader(std::path::Path::new(path)).is_some()
        {
            self.fail(format!("tail: {path} needs a plugin loader; can't follow it"));
            return;
        }
        let id = self.sheets.alloc_id();
        let path = path.to_string();
        let read = self.read_opts();
        self.spawn_job("tail", move || {
            // a directory tails as one Parquet dataset that gains files
            let path = OsString::from(path);
            let dir = std::path::Path::new(&path).is_dir();
            let kind = dir.then_some(crate::reader::SourceKind::Parquet);
            let loaded = crate::reader::open_with(&path, kind, &read).map_err(|e| e.to_string())?;
            let s = Sheet::tail_from(id, loaded, follow).map_err(|e| e.to_string())?;
            Ok(JobDone::PushSheet(Box::new(s)))
        });
    }

    /// Hot reload: `init.lua` edited/created/deleted → fresh VM, keymap, theme.
    pub(in crate::app) fn reload_plugins_if_changed(&mut self) {
        let Some((fresh, warning)) = self.plugins.as_ref().and_then(|p| p.reload_if_changed())
        else {
            return;
        };
        self.install_plugins(fresh, warning.unwrap_or_else(|| "init.lua reloaded".into()));
    }

    /// `:trust [view|off]` (S-40 B2).
    pub(in crate::app) fn trust(&mut self, arg: Option<&str>) {
        let Some((path, trusted)) = self.plugins.as_ref().and_then(|p| p.project_file()) else {
            return self.fail("trust: no .vdrs.lua from here up to $HOME".into());
        };
        let path = path.to_path_buf();
        if arg == Some("view") {
            let text = crate::plugins::trust_bytes(&path)
                .map_or_else(|e| e.to_string(), |b| String::from_utf8_lossy(&b).into_owned());
            let rows: Vec<Vec<String>> = text
                .lines()
                .enumerate()
                .map(|(i, l)| vec![(i + 1).to_string(), l.to_string()])
                .collect();
            let name = path.display().to_string();
            return self.push_new(|_, id| Sheet::listing(id, &name, &["line", "text"], &rows));
        }
        let on = arg != Some("off");
        if let Err(e) = crate::plugins::set_trust(&path, on) {
            return self.fail(format!("trust: {}: {e}", path.display()));
        }
        if on == trusted {
            let state = if on { "trusted" } else { "not trusted" };
            self.toast = Some(format!("{}: {state}", path.display()));
            return; // nothing to run or stop
        }
        let Some((fresh, warning)) = self.plugins.as_ref().map(|p| p.reload()) else {
            return;
        };
        let note = match on {
            true => format!("{} trusted and run", path.display()),
            false => format!("{} no longer trusted", path.display()),
        };
        self.install_plugins(fresh, warning.filter(|_| on).unwrap_or(note));
    }

    /// A freshly loaded Lua host: its keys, theme, options in effect.
    fn install_plugins(&mut self, fresh: crate::plugins::Plugins, toast: String) {
        self.drop_lua_queries();
        self.plugins = Some(fresh);
        (self.keymap, self.theme) = keymap_and_theme(self.plugins.as_ref());
        self.apply_option_effects();
        self.sheets.iter_mut().for_each(Sheet::reset_widths); // renderers may have changed
        // a scheme file that broke since it was set: `dark`, and why
        let theme_err = self.plugins.as_ref().and_then(|p| p.theme().1);
        self.toast = Some(theme_err.map_or(toast.clone(), |e| format!("{toast}; theme: {e}")));
        let paths = self.plugins.as_ref().and_then(|p| p.config_file());
        let paths = paths.map(|p| p.display().to_string());
        self.fire_event("reload", &[("paths", paths.unwrap_or_default())]);
    }

    /// `zCtrl+R`: reopen the active sheet's file in a job, as it was opened:
    /// the same part (`book.xlsx:Sheet2`), format and option `header`.
    /// Without `force`, unsaved edits make it ask first: the reload drops them.
    pub(in crate::app) fn reload_rows(&mut self, force: bool) {
        let s = self.sheets.active();
        let n = s.unsaved_edits();
        if !force && n > 0 {
            let q = format!("reload and discard {}?", super::edits(n));
            return self.ask(Confirm::Reload, q);
        }
        let src = s.source.clone();
        if !s.rereads_file() {
            return self.fail("reload-rows: not a sheet read from a file".into());
        }
        if src.via_loader {
            return self.fail("reload-rows: a Lua loader's sheet; :open the file again".into());
        }
        // the name the user opened: `x.csv.gz`, not its tempfile; `book.xlsx:Sheet2`
        let name = std::ffi::OsString::from(&src.display_name);
        let kind = s.kind;
        self.spawn_job("reload", move || {
            let loaded = crate::reader::open_with(&name, Some(kind), &src.read);
            let loaded = loaded.map_err(|e| e.to_string())?.copied_as(&src);
            Ok(JobDone::ReloadRows(Box::new(loaded)))
        });
    }

    /// `gCtrl+R` on the sheets list (VisiData reload-selected, S-101): read
    /// the files of the selected sheets again, or of all if none is selected,
    /// then rebuild the derived ones. Other sheets (a loader's, a list) stay.
    /// Without `force`, unsaved edits make it ask once.
    pub(in crate::app) fn reload_selected(&mut self, force: bool) {
        if !matches!(self.sheets.active().origin, Origin::SheetSwitcher { .. }) {
            return self.fail("reload-selected: only on the sheets list (S)".into());
        }
        let picked: Vec<Sheet> = match self.sheets.active().view.selected.is_empty() {
            true => self.sheets.iter().cloned().collect(),
            false => match self.picked_sheets("reload-selected") {
                Some(s) => s,
                None => return,
            },
        };
        let files: Vec<&Sheet> =
            picked.iter().filter(|s| s.rereads_file() && !s.source.via_loader).collect();
        let derived: Vec<SheetId> =
            picked.iter().filter(|s| s.state.lineage.is_some()).map(|s| s.id).collect();
        if files.is_empty() && derived.is_empty() {
            return self.fail("reload-selected: no sheet read from a file".into());
        }
        let n = files.iter().map(|s| s.unsaved_edits()).sum::<usize>();
        if !force && n > 0 {
            let q = format!("reload and discard {}?", super::edits(n));
            return self.ask(Confirm::ReloadSelected, q);
        }
        let files: Vec<_> = files
            .iter()
            .map(|s| {
                let name = std::ffi::OsString::from(&s.source.display_name);
                (s.id, name, s.kind, s.source.clone())
            })
            .collect();
        self.spawn_job("reload", move || {
            let (mut loaded, mut errors) = (Vec::new(), Vec::new());
            for (id, name, kind, src) in files {
                match crate::reader::open_with(&name, Some(kind), &src.read) {
                    Ok(l) => loaded.push((id, l.copied_as(&src))),
                    Err(e) => errors.push(format!("{}: {e}", name.to_string_lossy())),
                }
            }
            Ok(JobDone::ReloadSelected { loaded, derived, errors })
        });
    }

    /// The files [`Self::reload_selected`] read: each on its sheet, then a job
    /// for the derived sheets, which read the new rows.
    pub(in crate::app) fn reloaded_selected(
        &mut self,
        loaded: Vec<(SheetId, crate::reader::LoadedSource)>,
        derived: Vec<SheetId>,
        mut errors: Vec<String>,
    ) {
        let active = self.sheets.active().id;
        let mut n = 0;
        for (id, l) in loaded {
            let Some(s) = self.sheets.find_by_id_mut(id) else { continue };
            match s.reloaded(l) {
                Ok(fresh) => {
                    *s = fresh;
                    s.state.stale = id != active;
                    n += 1;
                }
                Err(e) => errors.push(format!("{}: {e}", s.name)),
            }
        }
        let note = format!(
            "reloaded {}",
            match n + derived.len() {
                1 => "1 sheet".into(),
                n => format!("{n} sheets"),
            }
        );
        match errors.is_empty() {
            true => self.toast = Some(note),
            false => self.fail(format!("reload-selected: {}", errors.join("; "))),
        }
        if !derived.is_empty() {
            let stack: Vec<Sheet> = self.sheets.iter().cloned().collect();
            self.spawn_job("refresh", move || {
                Ok(JobDone::Refreshed(crate::sheet::refresh_all(&derived, stack)?))
            });
        }
    }

    pub(in crate::app) fn on_tail_tick(&mut self) {
        // Only refresh the active sheet's tail if any. Dormant tail sheets are reactivated
        // via sheet-switcher; refreshing all of them per tick would be wasteful.
        let active = self.sheets.active_mut();
        if !matches!(active.origin, Origin::Tail { .. }) && active.state.tail.is_none() {
            return;
        }
        // One reopen at a time: a change meanwhile is seen on a later tick.
        let reopening = self.busy.iter().any(|j| j.label == "tail reopen");
        let active = self.sheets.active_mut();
        if !reopening && let Some(path) = active.tail_needs_reopen() {
            let (kind, read) = (active.kind, active.source.read.clone());
            self.spawn_job("tail reopen", move || {
                let loaded = crate::reader::open_with(path.as_os_str(), Some(kind), &read);
                let loaded = loaded.map_err(|e| e.to_string())?;
                Ok(JobDone::TailSource(Box::new(loaded)))
            });
            return;
        }
        // A file reads only appended bytes, so the UI thread can afford it;
        // rotation rereads the whole file. A Lua source runs on the VM's thread.
        // ponytail: move to a job if a rotated giant log ever stalls a tick.
        self.after_tail_change(Sheet::poll_live);
        if let Some(note) = self.sheets.active().live_note() {
            self.toast = Some(note);
        }
    }

    /// Run `change` on the active tail; keep following the bottom if the cursor was there.
    pub(super) fn after_tail_change(
        &mut self,
        change: impl FnOnce(&mut Sheet) -> Result<bool, String>,
    ) {
        let active = self.sheets.active_mut();
        // a Lua source follows, as `:tail -f` does
        let follow = match active.origin {
            Origin::Tail { follow, .. } => follow,
            _ => true,
        };
        let v = &active.view;
        let abs = v.window_offset + v.row_cursor as u64;
        let was_at_bottom = match (active.row_count(), active.window()) {
            (Some(total), _) => abs + 1 >= total,
            (None, Some(df)) => v.row_cursor + 1 >= df.height(),
            (None, None) => true,
        };
        match change(active) {
            Ok(true) => {}
            Ok(false) => return, // nothing new
            Err(e) => {
                self.fail(format!("tail refresh: {e}"));
                return;
            }
        }
        // Settles across the window + count results the refresh triggers.
        active.view.jump_bottom |= follow && was_at_bottom;
        self.spawn_materialize();
    }

    pub(in crate::app) fn apply_tail_source(
        &mut self,
        sheet_id: SheetId,
        loaded: crate::reader::LoadedSource,
    ) {
        if self.sheets.active().id == sheet_id {
            self.after_tail_change(|s| {
                s.set_tail_source(loaded).map_err(|e| e.to_string())?;
                Ok(true)
            });
        } else if let Some(s) = self.sheets.find_by_id_mut(sheet_id) {
            // Shown next time it's raised and something re-materializes.
            let _ = s.set_tail_source(loaded);
        }
    }

    /// Whether a Lua loader claims `path`: those run here, on the VM's thread.
    pub(super) fn lua_loader_for(&self, path: &str) -> bool {
        let p = self.plugins.as_ref();
        p.is_some_and(|p| p.loader_for(path, None).is_some())
    }

    /// Open `path` now through a Lua loader, or return None for a job to read
    /// it. `format`: a loader's name runs it (an unknown one is an error), a
    /// built-in kind is for the job's reader.
    pub(super) fn open_with_format(
        &mut self,
        label: &str,
        path: &str,
        format: Option<&str>,
    ) -> Result<Option<crate::reader::LoadedSource>, ()> {
        let lua = match format {
            Some(f) => crate::plugins::builtin_format(f).is_none(),
            None => self.lua_loader_for(path),
        };
        if !lua {
            return Ok(None);
        }
        crate::plugins::open(self.plugins.as_ref(), path.as_ref(), format)
            .map(Some)
            .map_err(|e| self.fail(format!("{label}: {e}")))
    }

    pub(super) fn open_diff(&mut self, path: &str, keys: &[String]) {
        let Ok(opened) = self.open_with_format("diff", path, None) else {
            return;
        };
        let (path, keys, read) = (path.to_string(), keys.to_vec(), self.read_opts());
        self.spawn_sheet("diff", move |parent, id| {
            let loaded = match opened {
                Some(l) => l,
                None => crate::reader::open_with(path.as_ref(), None, &read)
                    .map_err(|e| e.to_string())?,
            };
            if keys.is_empty() {
                Sheet::schema_diff_from(parent, id, &loaded)
            } else {
                Sheet::row_diff_from(parent, id, &Sheet::from_source(NOT_OPEN, loaded), &keys)?
                    .collected()
            }
        });
    }
}

/// Another sheet a command reads: open already, or a file to read in its job.
pub(in crate::app) enum Other {
    Open(Box<Sheet>),
    File(String, crate::reader::ReadOpts),
    Loaded(Box<crate::reader::LoadedSource>),
}

impl Other {
    /// The sheet; a file is read now (call it in the job).
    pub(in crate::app) fn sheet(self) -> Result<Sheet, String> {
        Ok(match self {
            Other::Open(s) => *s,
            Other::Loaded(l) => Sheet::from_source(NOT_OPEN, *l),
            Other::File(path, read) => {
                let l = crate::reader::open_with(path.as_ref(), None, &read);
                Sheet::from_source(NOT_OPEN, l.map_err(|e| e.to_string())?)
            }
        })
    }
}

impl App {
    /// `:join` / `:lookup` source: `#<id>` or the exact name of an open
    /// sheet, else a file (through a Lua loader when one claims it). `None`:
    /// the loader failed, with a toast.
    pub(in crate::app) fn other_sheet(&mut self, label: &str, source: &str) -> Option<Other> {
        let active = self.sheets.active().id;
        let open = self.sheets.iter().find(|s| {
            s.id != active
                && (s.name == source || source.strip_prefix('#') == Some(&s.id.to_string()))
        });
        if let Some(s) = open {
            return Some(Other::Open(Box::new(s.clone())));
        }
        let opened = self.open_with_format(label, source, None).ok()?;
        Some(match opened {
            Some(l) => Other::Loaded(Box::new(l)),
            None => Other::File(source.to_string(), self.read_opts()),
        })
    }

    pub(super) fn open_join(&mut self, source: &str, keys: &[String], how: JoinHow) {
        let Some(right) = self.other_sheet("join", source) else {
            return;
        };
        let keys = keys.to_vec();
        self.spawn_sheet("join", move |left, id| {
            Sheet::join_from(left, id, &right.sheet()?, &keys, how)?.collected()
        });
    }

    /// `g&` / `:join-all` (VisiData join-sheets-all): the active sheet joined
    /// with each sheet below it, nearest first, on its key columns. On the
    /// sheets list, the selected sheets (join-selected). A sheet with keys of
    /// its own joins on those, in their order.
    pub(super) fn open_join_all(&mut self, how: JoinHow) {
        let Some(mut sheets) = self.picked_sheets("join-all") else { return };
        let left = sheets.pop();
        let others: Vec<Sheet> = sheets.into_iter().rev().collect();
        let Some(left) = left.filter(|_| !others.is_empty()) else {
            return self.fail("join-all: no other sheet".into());
        };
        let keys = left.view.keys.clone();
        let others = others.into_iter().map(|s| (s.clone(), s.own_join_keys(&keys))).collect();
        self.join_stack("join-all", left, others, &keys, how);
    }

    /// `left` joined with each of `others` in turn on `keys`, in a job; each
    /// of `others` comes with its names of the keys. `cmd` names the command
    /// in a refusal.
    pub(in crate::app) fn join_stack(
        &mut self,
        cmd: &str,
        left: Sheet,
        others: Vec<(Sheet, Vec<String>)>,
        keys: &[String],
        how: JoinHow,
    ) {
        // "no match on the other side" is only clear with one other side
        if how == JoinHow::Diff && others.len() > 1 {
            return self
                .fail(format!("{cmd}: diff joins two sheets; select two in the sheets list (S)"));
        }
        if keys.is_empty() && !how.stacks() {
            return self.fail(format!("{cmd}: no key columns"));
        }
        let id = self.sheets.alloc_id();
        let keys = keys.to_vec();
        self.spawn_job("join", move || {
            let rights = others.iter().map(|(s, _)| s);
            let names: Vec<&str> =
                std::iter::once(&left).chain(rights).map(|s| s.name.as_str()).collect();
            let name = format!("{} ({how})", names.join("&"));
            let mut acc = (others.iter()).try_fold(left, |acc, (right, own)| {
                Sheet::join_on(&acc, id, right, &keys, own, how)
            })?;
            acc.name = name;
            Ok(JobDone::PushSheet(Box::new(acc.collected()?)))
        });
    }

    /// `:lookup` (S-36 A): `cols` (their column, new name) of `source` by
    /// `key` = their `their_key`, after the cursor column. An open sheet stays
    /// linked (A4); a file is a snapshot.
    pub(super) fn lookup(
        &mut self,
        source: &str,
        key: &str,
        their_key: &str,
        cols: &[(String, String)],
    ) {
        let me = self.sheets.active();
        if let Err(e) = me.editable() {
            return self.fail(format!("lookup: {e}"));
        }
        if !me.has_column(key) {
            return self.fail(format!("lookup: no column {key}"));
        }
        let Some(other) = self.other_sheet("lookup", source) else {
            return;
        };
        if let Other::Open(s) = &other
            && self.lookup_reaches(s.id, self.sheets.active().id)
        {
            return self.fail(format!("lookup: {} looks up this sheet", s.name));
        }
        let at = self.current_column_name();
        let (key, their_key, cols) = (key.to_string(), their_key.to_string(), cols.to_vec());
        self.spawn_job("lookup", move || {
            let live = matches!(other, Other::Open(_));
            let their = other.sheet()?;
            let stamp = their.lookup_stamp();
            let mut steps = Vec::new();
            let mut dups = 0;
            for (column, name) in cols {
                let (table, d) =
                    their.lookup_table(&their_key, &column).map_err(|e| format!("lookup: {e}"))?;
                dups = d;
                steps.push(PlanStep::Lookup {
                    name,
                    key: key.clone(),
                    table: Arc::new(table),
                    link: live.then(|| crate::sheet::LookupLink {
                        sheet: their.id,
                        their_key: their_key.clone(),
                        column,
                        stamp: stamp.clone(),
                    }),
                });
            }
            let note = (dups > 0)
                .then(|| format!("lookup: {dups} rows repeat a {their_key}; first match kept"));
            Ok(JobDone::Lookup { steps, at, note })
        });
    }

    /// Some chain of live lookups from sheet `from` reads sheet `to`.
    fn lookup_reaches(&self, from: SheetId, to: SheetId) -> bool {
        let mut todo = vec![from];
        let mut seen = Vec::new();
        while let Some(id) = todo.pop() {
            if id == to {
                return true;
            }
            if seen.contains(&id) {
                continue;
            }
            seen.push(id);
            if let Some(s) = self.sheets.find_by_id(id) {
                todo.extend(s.lookup_sources());
            }
        }
        false
    }

    /// Clones of sheet `id` and the open sheets its live lookups read,
    /// directly or through others, each after the sheets it reads.
    fn lookup_chain(&self, id: SheetId) -> Vec<Sheet> {
        fn visit(app: &App, id: SheetId, seen: &mut Vec<SheetId>, out: &mut Vec<Sheet>) {
            if seen.contains(&id) {
                return;
            }
            seen.push(id);
            let Some(s) = app.sheets.find_by_id(id) else {
                return;
            };
            for src in s.lookup_sources() {
                visit(app, src, seen, out);
            }
            out.push(s.clone());
        }
        let mut out = Vec::new();
        visit(self, id, &mut Vec::new(), &mut out);
        out
    }

    /// The active sheet's live lookups catch up with their sheets (A4): a
    /// changed one is collected again in a job, after the sheets it reads catch
    /// up in turn; a closed one keeps its values.
    pub(in crate::app) fn follow_lookups(&mut self) {
        let s = self.sheets.active();
        let ids: Vec<SheetId> = s.lookup_sources().collect();
        if ids.is_empty() {
            return;
        }
        let gone: Vec<SheetId> =
            ids.iter().copied().filter(|id| self.sheets.find_by_id(*id).is_none()).collect();
        if !gone.is_empty() {
            let names = self.sheets.active_mut().freeze_lookups(&gone);
            self.toast = Some(format!(
                "lookup: source sheet closed; {} keep their values",
                names.join(", ")
            ));
        }
        // A reads B, B reads C: B catches up with C before A reads B
        let chain = self.lookup_chain(self.sheets.active().id);
        let stamps: Vec<(SheetId, String)> =
            chain.iter().map(|s| (s.id, s.lookup_stamp())).collect();
        let stale = chain.iter().flat_map(|s| &s.state.steps).any(|step| {
            matches!(step, PlanStep::Lookup { link: Some(l), .. }
                if stamps.iter().any(|(id, st)| *id == l.sheet && *st != l.stamp))
        });
        if !stale {
            return;
        }
        self.spawn_job("lookup", move || {
            let mut chain = chain;
            let mut out = Vec::new();
            for i in 0..chain.len() {
                let (done, rest) = chain.split_at_mut(i);
                let me = &mut rest[0];
                let mut fresh = Vec::new();
                for step in &me.state.steps {
                    let PlanStep::Lookup { name, key, link: Some(l), .. } = step else {
                        continue;
                    };
                    let Some(src) = done.iter().find(|o| o.id == l.sheet) else {
                        continue;
                    };
                    let stamp = src.lookup_stamp();
                    if stamp == l.stamp {
                        continue;
                    }
                    let (table, _) = src.lookup_table(&l.their_key, &l.column)?;
                    let mut l = l.clone();
                    l.stamp = stamp;
                    fresh.push(PlanStep::Lookup {
                        name: name.clone(),
                        key: key.clone(),
                        table: Arc::new(table),
                        link: Some(l),
                    });
                }
                if !fresh.is_empty() {
                    me.refresh_lookups(fresh.clone()).map_err(|e| e.to_string())?;
                    out.push((me.id, fresh));
                }
            }
            Ok(JobDone::LookupRefresh(out))
        });
    }

    pub(super) fn open_unpivot(&mut self, on: &[String], index: &[String]) {
        // the melt makes these two; Polars holds one column per name
        if let Some(c) = (index.iter()).find(|c| ["Variable", "Value"].contains(&c.as_str())) {
            self.fail(format!("unpivot: key {c} clashes with the melt's own column"));
            return;
        }
        self.push_new(|parent, id| Sheet::unpivot_from(parent, id, on, index));
    }

    /// `gM` / `:melt-regex`; the columns whose name doesn't match are named.
    pub(super) fn open_melt_regex(&mut self, regex: &str) {
        let id = self.sheets.alloc_id();
        let parent = self.sheets.active();
        let keys = parent.view.keys.clone();
        let made = crate::sheet::MeltGroups::of(parent, regex, &keys)
            .and_then(|g| Ok((g.skipped, Sheet::melt_regex_from(parent, id, regex, &keys)?)));
        match made {
            Ok((skipped, child)) => {
                self.push_sheet(child);
                if !skipped.is_empty() {
                    self.toast = Some(format!("no match, left out: {}", skipped.join(", ")));
                }
            }
            Err(e) => self.fail(e),
        }
    }

    /// `:exec-sql`: run statements in the `.duckdb` file or the Postgres
    /// database the active sheet came from (its index or one of its tables),
    /// as VisiData.
    pub(super) fn exec_sql(&mut self, sql: String) {
        use crate::reader::{LoadedSource, SourceKind};
        let s = self.sheets.active();
        let (db, kind) = match (&s.origin, &s.source.path) {
            (Origin::Parts { path, kind: k @ (SourceKind::Duckdb | SourceKind::Postgres) }, _) => {
                (path.clone(), *k)
            }
            (_, Some(p)) if matches!(s.kind, SourceKind::Duckdb | SourceKind::Postgres) => {
                (p.clone(), s.kind)
            }
            _ => {
                self.fail("exec-sql: not a .duckdb or postgres sheet".into());
                return;
            }
        };
        let from = s.source.clone();
        let id = self.sheets.alloc_id();
        self.spawn_job("exec-sql", move || {
            let (rows, index) = match kind {
                SourceKind::Postgres => {
                    let url = db.to_string_lossy();
                    (crate::pg::exec(&url, &sql)?, crate::pg::index(&url)?)
                }
                _ => {
                    // a write to a temporary copy would be lost
                    let rows = match &from.copy_of {
                        None => crate::duckdb::exec(&db, &sql),
                        Some(_) => crate::duckdb::query(&db, &sql).map_err(|e| {
                            let why = from.not_in_place();
                            why.filter(|_| e.contains(crate::duckdb::READ_ONLY)).unwrap_or(e)
                        }),
                    };
                    (rows?, crate::duckdb::index(&db)?)
                }
            };
            if let Some(df) = &rows {
                (df.get_column_names().into_iter())
                    .try_for_each(|n| crate::sheet::check_column_name(n))
                    .map_err(|e| format!("the statement ran, but {e}"))?;
            }
            let rows = rows.map(|df| {
                let src = LoadedSource::from_df(kind, "exec-sql".into(), Some(db.clone()), df)
                    .copied_as(&from);
                Box::new(Sheet::from_source(id, src))
            });
            Ok(JobDone::ExecSql { db, index, rows })
        });
    }

    /// `:sql`: `self` = this view; every open sheet is also `s<id>` (see `S`).
    pub(super) fn open_sql(&mut self, query: &str) {
        let others = self.other_sheets();
        let id = self.sheets.alloc_id();
        match Sheet::sql_from(self.sheets.active(), id, query, others) {
            Ok(s) => self.push_collected("sql", s),
            Err(e) => self.fail(format!("sql: {e}")),
        }
    }

    /// Copies of the open sheets but the active one: the `s<id>` tables of a query.
    pub(in crate::app) fn other_sheets(&mut self) -> Vec<Sheet> {
        let active = self.sheets.active().id;
        let ids: Vec<SheetId> = self.sheets.summaries(false).map(|(id, _, _)| id).collect();
        ids.into_iter()
            .filter(|id| *id != active)
            .filter_map(|id| Some(self.sheets.find_by_id_mut(id)?.clone()))
            .collect()
    }

    /// Push `sheet` [`Sheet::collected`], in the background.
    pub(super) fn push_collected(&mut self, label: &'static str, sheet: Sheet) {
        self.spawn_job(label, move || Ok(JobDone::PushSheet(Box::new(sheet.collected()?))));
    }

    pub(super) fn export(&mut self, path: &str) {
        let p = std::path::Path::new(path);
        let result = crate::export::script_for(self.sheets.active(), p)
            .and_then(|script| std::fs::write(p, script).map_err(|e| format!("export: {e}")));
        self.report(result.map(|()| format!("exported → {path}")));
    }
}

impl App {
    pub(super) fn patch(&mut self, column: Option<String>, path: String) {
        let read =
            polars::prelude::LazyFrame::scan_parquet(path.as_str().into(), Default::default())
                .and_then(|lf| lf.collect());
        let done = read
            .map_err(|e| e.to_string())
            .and_then(|df| self.sheets.active_mut().restore_patch(column.as_deref(), df));
        match done {
            Ok(()) => self.spawn_materialize(),
            Err(e) => self.fail(format!("patch {path}: {e}")),
        }
    }

    pub(super) fn open_cell_file(&mut self) {
        let s = self.sheets.active();
        let path = self
            .current_column_name()
            .and_then(|c| {
                let col = s.window()?.column(&c).ok()?;
                crate::widget::cell_display(&s.view, &self.theme, col, s.view.row_cursor)
            })
            .unwrap_or_default();
        if path.is_empty() {
            self.fail("no path given".into());
        } else if !path.contains("://") && !std::path::Path::new(&path).exists() {
            self.fail(format!("file {path} does not exist"));
        } else {
            self.dispatch(Action::Open { path, format: None });
        }
    }
}

impl App {
    /// The active sheet is a directory sheet (S-67 §4).
    pub(super) fn on_dir_sheet(&self) -> bool {
        matches!(
            self.sheets.active().origin,
            Origin::Parts { kind: crate::reader::SourceKind::Dir, .. }
        )
    }

    /// Directory sheet: the path of the file under the cursor, or of each
    /// selected file in view order.
    fn dir_files(&self, selected: bool) -> Vec<String> {
        let s = self.sheets.active();
        if !selected {
            return s.cursor_entry().into_iter().collect();
        }
        let rows = s.selected_rows(&["directory", "filename", "ext"]);
        rows.map_or(Vec::new(), |df| s.entries(&df))
    }

    /// `<CR>` / `g<CR>` on a directory sheet: open the file (a directory as
    /// its directory sheet, an archive as its members), or each selected one.
    pub(super) fn open_dir_rows(&mut self, selected: bool) {
        let files = self.dir_files(selected);
        if files.is_empty() {
            self.fail(match selected {
                true => "g<CR>: no rows selected".into(),
                false => "<CR>: no file here".into(),
            });
        }
        // one job, so the sheets stack in view order: the last on top
        let list = self.sheets.active().clone();
        let opens: Vec<_> = files.iter().filter_map(|f| self.entry_opener(&list, f)).collect();
        if !opens.is_empty() {
            self.spawn_job("open", move || {
                // each file on its own: one that fails doesn't stop the others
                let (mut sheets, mut errors) = (Vec::new(), Vec::new());
                for o in opens {
                    match o() {
                        Ok(s) => sheets.push(s),
                        Err(e) => errors.push(e),
                    }
                }
                match sheets.is_empty() {
                    true => Err(errors.join("; ")),
                    false => Ok(JobDone::PushSheets(sheets, errors)),
                }
            });
        }
    }

    /// `zEnter` on a directory sheet: `:open` the file with a format to type.
    pub(super) fn open_dir_row_as(&mut self) {
        let Some(f) = self.dir_files(false).pop() else { return };
        self.start_input_with(Prompt::Ex, &format!("open {} ", crate::action::quote_arg(&f)));
    }

    /// `^O` / `g^O` on a directory sheet (VisiData sysopen-row, sysopen-rows):
    /// the run loop opens the files in `$EDITOR`, one after another.
    pub(super) fn sysopen_files(&mut self, selected: bool) {
        let files = self.dir_files(selected);
        if files.is_empty() {
            return self.fail(no_files(selected));
        }
        let requests = files.into_iter().map(|f| TerminalRequest::EditFile(f.into()));
        self.terminal_requests.extend(requests);
    }

    /// `y` / `gy` on a directory sheet: ask for the directory to copy to.
    pub(super) fn start_copy_files(&mut self, selected: bool) {
        if self.dir_files(selected).is_empty() {
            return self.fail(no_files(selected));
        }
        self.start_input_with(Prompt::Ex, if selected { "copy-selected " } else { "copy-row " });
    }

    /// `:copy-row <dir>` / `:copy-selected <dir>` (S-101): see [`copy_into`].
    pub(super) fn copy_files(&mut self, selected: bool, dir: &str) {
        if !self.on_dir_sheet() {
            return self.fail("copying a file: only on a directory sheet".into());
        }
        let files = self.dir_files(selected);
        if files.is_empty() {
            return self.fail(no_files(selected));
        }
        let dir = PathBuf::from(dir);
        self.spawn_job("copy", move || copy_into(&files, &dir).map(JobDone::Toast));
    }

    /// `` ` ``: on a directory sheet, the parent directory (VisiData
    /// open-dir-parent). Elsewhere the sheet's source (open-source): the sheet
    /// it came from, or the directory of its file.
    pub(super) fn open_dir_parent(&mut self) {
        let s = self.sheets.active();
        let dir_sheet =
            matches!(s.origin, Origin::Parts { kind: crate::reader::SourceKind::Dir, .. });
        if let Some(l) = s.state.lineage.as_ref().filter(|_| !dir_sheet) {
            let parent = l.parent.clone();
            if !self.sheets.switch_to(parent.id) {
                self.sheets.push(parent);
            }
            return self.spawn_materialize();
        }
        let s3 = s
            .source
            .path
            .as_ref()
            .and_then(|p| p.to_str())
            .filter(|p| crate::reader::s3::is_url(p));
        if let Some(url) = s3 {
            match crate::reader::s3::parent(url) {
                Some(up) => self.open_file(&up, None),
                None => self.fail("open-dir-parent: at the bucket".into()),
            }
            return;
        }
        let here = match &s.origin {
            Origin::Parts { path, kind: crate::reader::SourceKind::Dir } => Some(path.clone()),
            _ => s.source.path.clone(),
        };
        let Some(here) = here.and_then(|p| std::path::absolute(p).ok()) else {
            self.fail("open-dir-parent: this sheet has no file".into());
            return;
        };
        match here.parent() {
            Some(up) => self.open_file(&up.display().to_string(), None),
            None => self.fail("open-dir-parent: at the root".into()),
        }
    }

    /// A directory sheet, or the list of a file's tables, sheets or members.
    pub(super) fn on_file_list(&self) -> bool {
        let s = self.sheets.active();
        matches!(s.origin, Origin::Parts { .. }) && s.source.parts.is_empty()
    }

    /// `<C-r>` on such a list: read it again, a directory with the current
    /// `dir_depth` and `dir_hidden`, a file with the options it was opened with.
    pub(super) fn relist(&mut self) {
        let s = self.sheets.active();
        let Origin::Parts { path, kind } = &s.origin else { return };
        let (path, kind, src) = (path.clone(), *kind, s.source.clone());
        let read = match kind {
            crate::reader::SourceKind::Dir => self.read_opts(),
            _ => src.read.clone(),
        };
        self.spawn_job("relist", move || {
            let loaded = crate::reader::open_with(path.as_os_str(), Some(kind), &read);
            let mut loaded = loaded.map_err(|e| e.to_string())?.copied_as(&src);
            loaded.display_name = src.display_name.clone();
            let list = Sheet::opened(0, loaded);
            if !matches!(list.origin, Origin::Parts { .. }) {
                return Err(format!("{} has one table now: :open it again", path.display()));
            }
            let index = list.plan.collect().map_err(|e| e.to_string())?;
            Ok(JobDone::Relisted { path, source: list.source, index })
        });
    }
}

fn no_files(selected: bool) -> String {
    if selected { "no rows selected".into() } else { "no file here".into() }
}

/// Copy `files`, and directories with everything in them, into the directory
/// `dir`. A name that `dir` already has is skipped. `Err` names what was not
/// copied, and says how many were.
fn copy_into(files: &[String], dir: &Path) -> Result<String, String> {
    if !dir.is_dir() {
        return Err(format!("{} is not a directory", dir.display()));
    }
    let (mut n, mut left) = (0, Vec::new());
    for f in files {
        let from = Path::new(f);
        let to = dir.join(from.file_name().unwrap_or(from.as_os_str()));
        match copy_new(from, &to) {
            Ok(()) => n += 1,
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                left.push(format!("{} exists", to.display()));
            }
            Err(e) => left.push(format!("{f}: {e}")),
        }
    }
    let files = if n == 1 { "1 file".into() } else { format!("{n} files") };
    let note = format!("copied {files} to {}", dir.display());
    match left.is_empty() {
        true => Ok(note),
        false => Err(format!("{note}; not copied: {}", left.join(", "))),
    }
}

/// Copy the file or directory `from` to the new path `to`, permissions
/// included. A link inside a directory is copied as a link.
fn copy_new(from: &Path, to: &Path) -> std::io::Result<()> {
    let invalid = |why: &str| std::io::Error::new(std::io::ErrorKind::InvalidInput, why);
    let meta = std::fs::metadata(from)?;
    if meta.is_dir() {
        let parent = to.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
        if parent.canonicalize()?.starts_with(from.canonicalize()?) {
            return Err(invalid("can't copy a directory into itself"));
        }
        std::fs::create_dir(to)?;
        for entry in std::fs::read_dir(from)? {
            let entry = entry?;
            let to = to.join(entry.file_name());
            #[cfg(unix)]
            if entry.file_type()?.is_symlink() {
                std::os::unix::fs::symlink(std::fs::read_link(entry.path())?, to)?;
                continue;
            }
            copy_new(&entry.path(), &to)?;
        }
        // last: a read-only directory takes no files
        return std::fs::set_permissions(to, meta.permissions());
    }
    // reading a pipe or a device may never end
    if !meta.is_file() {
        return Err(invalid("not a file"));
    }
    let mut source = std::fs::File::open(from)?;
    let mut target = std::fs::File::create_new(to)?;
    let copied = std::io::copy(&mut source, &mut target)
        .and_then(|_| target.set_permissions(meta.permissions()));
    if copied.is_err() {
        // half a file, made here
        let _ = std::fs::remove_file(to);
    }
    copied
}

#[cfg(test)]
mod source_tests {
    use super::*;

    #[test]
    fn missing_file_skips_only_its_block() {
        let text = "# session\n:open a.csv\n:sort -x\n\n:open gone.csv\n:sort -y\nopen_freq_table\n:tail b.csv\n:cursor 2 x\n";
        let (steps, missing) = source_steps(text, |p| p != "gone.csv");
        let cmds: Vec<String> = steps
            .into_iter()
            .map(|a| match a {
                Action::ExCommand(c) => c,
                other => panic!("{other:?}"),
            })
            .collect();
        assert_eq!(cmds, ["open a.csv", "sort -x", "tail b.csv", "cursor 2 x"]);
        assert_eq!(missing, ["gone.csv"]);
    }
}
