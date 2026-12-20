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

/// How many `base` links a scheme may follow; more is taken as a loop.
const MAX_BASES: usize = 8;

/// Scheme `name`: a built-in one, else `colors/<name>.lua`.
pub(super) fn resolve(lua: &Lua, name: &str) -> Result<Theme, String> {
    resolve_at(lua, name, 0)
}

fn resolve_at(lua: &Lua, name: &str, bases: usize) -> Result<Theme, String> {
    if let Some(t) = crate::theme::builtin(name) {
        return Ok(t);
    }
    if bases == MAX_BASES {
        return Err(format!("colorscheme {name}: base goes round in a loop"));
    }
    let Some(path) = dir(lua).map(|d| d.join(format!("{name}.lua"))).filter(|p| p.is_file()) else {
        return Err(format!("unknown colorscheme {name} ({})", names(lua).join(", ")));
    };
    let shown = path.display().to_string();
    let src = std::fs::read_to_string(&path).map_err(|e| format!("{shown}: {e}"))?;
    let t: LuaTable = (lua.load(src).set_name(&shown).eval())
        .map_err(|e| format!("{shown}: {e} (a colorscheme returns a table of colours)"))?;
    let base: Option<String> = t.get("base").map_err(|e| format!("{shown}: base: {e}"))?;
    let mut th = resolve_at(lua, base.as_deref().unwrap_or("dark"), bases + 1)?;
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

/// Every scheme name: the built-in ones, then the files, by name.
pub(super) fn names(lua: &Lua) -> Vec<String> {
    let mut files: Vec<String> = dir(lua)
        .and_then(|d| std::fs::read_dir(d).ok())
        .into_iter()
        .flatten()
        .filter_map(|e| e.ok()?.file_name().to_str()?.strip_suffix(".lua").map(String::from))
        .filter(|n| crate::theme::builtin(n).is_none())
        .collect();
    files.sort();
    crate::theme::builtin_names().map(String::from).chain(files).collect()
}

/// `colors/` next to `init.lua`.
fn dir(lua: &Lua) -> Option<PathBuf> {
    lua.app_data_ref::<ConfigDirs>()?.global.as_ref().map(|g| g.join("colors"))
}
