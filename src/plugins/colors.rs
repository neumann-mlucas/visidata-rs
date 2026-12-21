//! Colorschemes (option `theme`): the built-in ones, and Lua files
//! `colors/<name>.lua` next to `init.lua`. A file returns a table such as
//! `vd.set_theme` takes: `base`, a scheme it patches (default `dark`), and colours.
//! Only the global config folder holds schemes: a project folder runs no
//! code before `:trust`.

use std::path::PathBuf;

use mlua::{Lua, Table as LuaTable};

use super::config::ConfigDirs;
use crate::style::Color;
use crate::theme::Theme;

/// How many scheme files may load inside each other (`base` links, or a
/// file that sets the theme itself); more is taken as a loop.
const MAX_DEPTH: usize = 8;

thread_local! {
    /// Scheme files loading now, on this thread: [`resolve`] runs them
    /// synchronously in the VM, so the count also catches re-entry from Lua.
    static DEPTH: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Scheme `name`: a built-in one, else `colors/<name>.lua`. `name` is
/// checked as option `theme` checks it, so a `base` can't leave `colors/`.
pub(super) fn resolve(lua: &Lua, name: &str) -> Result<Theme, String> {
    crate::options::check("theme", name)?;
    if let Some(t) = crate::theme::builtin(name) {
        return Ok(t);
    }
    if DEPTH.get() == MAX_DEPTH {
        return Err(format!("colorscheme {name}: base goes round in a loop"));
    }
    DEPTH.set(DEPTH.get() + 1);
    let res = load(lua, name);
    DEPTH.set(DEPTH.get() - 1);
    res
}

fn load(lua: &Lua, name: &str) -> Result<Theme, String> {
    let Some(path) = dir(lua).map(|d| d.join(format!("{name}.lua"))).filter(|p| p.is_file()) else {
        return Err(format!("unknown colorscheme {name} ({})", names(lua).join(", ")));
    };
    let shown = path.display().to_string();
    let src = std::fs::read_to_string(&path).map_err(|e| format!("{shown}: {e}"))?;
    let t: LuaTable =
        super::bounded(super::RUN_BUDGET, || lua.load(src).set_name(&shown).eval())
            .map_err(|e| format!("{shown}: {e} (a colorscheme returns a table of colours)"))?;
    let base: Option<String> = t.get("base").map_err(|e| format!("{shown}: base: {e}"))?;
    let mut th = resolve(lua, base.as_deref().unwrap_or("dark"))?;
    for (k, c) in patch(&t).map_err(|e| format!("{shown}: {e}"))? {
        apply(&mut th, &k, c);
    }
    Ok(th)
}

/// The colours of a scheme table, checked; `base` is left out.
pub(super) fn patch(t: &LuaTable) -> Result<Vec<(String, Color)>, String> {
    let mut out = Vec::new();
    for pair in t.pairs::<String, String>() {
        let (k, v) = pair.map_err(|e| e.to_string())?;
        if k == "base" {
            continue;
        }
        if !Theme::COLOR_KEYS.contains(&k.as_str()) {
            return Err(format!("unknown key {k} ({})", Theme::COLOR_KEYS.join(", ")));
        }
        out.push((k.clone(), crate::theme::parse_color(&v).map_err(|e| format!("{k}: {e}"))?));
    }
    Ok(out)
}

/// Colour `key` of `th` = `c`; `key` came through [`patch`].
pub(super) fn apply(th: &mut Theme, key: &str, c: Color) {
    if let Some(slot) = th.color_mut(key) {
        *slot = c;
    }
}

/// Every scheme name: the built-in ones, then the files whose name option
/// `theme` takes, by name.
pub(super) fn names(lua: &Lua) -> Vec<String> {
    let mut files: Vec<String> = dir(lua)
        .and_then(|d| std::fs::read_dir(d).ok())
        .into_iter()
        .flatten()
        .filter_map(|e| e.ok().filter(|e| e.path().is_file()))
        .filter_map(|e| e.file_name().to_str()?.strip_suffix(".lua").map(String::from))
        .filter(|n| crate::options::check("theme", n).is_ok())
        .filter(|n| crate::theme::builtin(n).is_none())
        .collect();
    files.sort();
    crate::theme::builtin_names().map(String::from).chain(files).collect()
}

/// `colors/` next to `init.lua`.
fn dir(lua: &Lua) -> Option<PathBuf> {
    lua.app_data_ref::<ConfigDirs>()?.global.as_ref().map(|g| g.join("colors"))
}
