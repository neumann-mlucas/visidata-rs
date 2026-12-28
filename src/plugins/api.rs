//! The `vd` table a Lua VM gets: `vd.bind`, `vd.on`, `vd.push_sheet`, ….

use super::*;
use crate::reader::cells::{self, Cell};

/// The level of the Lua API (S-16): one more in each release that changes the
/// `vd` functions. The agent socket has its own.
const API_LEVEL: u32 = 1;
/// The oldest level whose configs still work: a new function keeps it, a
/// removed or changed one raises it.
const API_COMPATIBLE: u32 = 1;

pub(super) fn install_api(lua: &Lua) -> Result<(), mlua::Error> {
    let vd = lua.create_table()?;
    let bind = lua.create_function(bind_fn)?;
    let unbind = lua.create_function(unbind_fn)?;
    let register_loader = lua.create_function(register_loader_fn)?;
    vd.set("bind", bind)?;
    vd.set("unbind", unbind)?;
    vd.set("command", lua.create_function(command_fn)?)?;
    vd.set("register_loader", register_loader)?;
    vd.set(
        "toast",
        lua.create_function(|lua, msg: String| {
            registry_in(lua, "vd.toast")?.borrow_mut().toasts.push(msg);
            Ok(())
        })?,
    )?;
    vd.set("sheet", lua.create_function(|lua, ()| Ok(registry(lua)?.borrow().current.clone()))?)?;
    vd.set(
        "on",
        lua.create_function(|lua, (event, opts, f): (String, LuaValue, Option<LuaFunction>)| {
            let err = |m: String| mlua::Error::RuntimeError(format!("vd.on: {m}"));
            if !EVENTS.contains(&event.as_str()) {
                return Err(err(format!("unknown event {event} ({})", EVENTS.join(", "))));
            }
            let (opts, f) = match (opts, f) {
                (LuaValue::Function(f), None) => (None, f),
                (LuaValue::Table(t), Some(f)) => (Some(t), f),
                _ => return Err(err("vd.on(event, [opts,] fn)".into())),
            };
            let (mut group, mut pattern, mut once) = (None, Vec::new(), false);
            if let Some(t) = opts {
                check_keys(&t, "vd.on", &["group", "pattern", "once"])?;
                group = t.get::<Option<String>>("group")?;
                once = t.get::<Option<bool>>("once")?.unwrap_or(false);
                pattern = match t.get::<LuaValue>("pattern")? {
                    LuaValue::Nil => Vec::new(),
                    LuaValue::String(s) => vec![s.to_str()?.to_string()],
                    LuaValue::Table(l) => {
                        l.sequence_values::<String>().collect::<mlua::Result<_>>()?
                    }
                    _ => return Err(err("pattern is a glob or a list of globs".into())),
                };
            }
            if !pattern.is_empty() && PATHLESS.contains(&event.as_str()) {
                return Err(err(format!("{event} has no path to match a pattern")));
            }
            let globs = pattern
                .iter()
                .map(|p| glob_regex(p).map_err(|e| err(e.to_string())))
                .collect::<mlua::Result<_>>()?;
            let r = registry(lua)?;
            let mut reg = r.borrow_mut();
            reg.next_handler += 1;
            let id = reg.next_handler;
            reg.handlers.push(Handler { id, event, group, pattern, globs, once, f });
            Ok(id)
        })?,
    )?;
    vd.set(
        "off",
        lua.create_function(|lua, id: i64| {
            let r = registry(lua)?;
            let mut reg = r.borrow_mut();
            let n = reg.handlers.len();
            reg.handlers.retain(|h| h.id != id);
            Ok(reg.handlers.len() < n)
        })?,
    )?;
    let clear_group = |lua: &Lua, name: &str| -> mlua::Result<()> {
        let r = registry(lua)?;
        r.borrow_mut().handlers.retain(|h| h.group.as_deref() != Some(name));
        Ok(())
    };
    vd.set("clear_group", lua.create_function(move |lua, name: String| clear_group(lua, &name))?)?;
    vd.set(
        "augroup",
        lua.create_function(move |lua, (name, opts): (String, Option<LuaTable>)| {
            let clear = match &opts {
                Some(t) => {
                    check_keys(t, "vd.augroup", &["clear"])?;
                    t.get::<Option<bool>>("clear")?.unwrap_or(true)
                }
                None => true,
            };
            if clear {
                clear_group(lua, &name)?;
            }
            Ok(name)
        })?,
    )?;
    vd.set(
        "handlers",
        lua.create_function(|lua, ()| {
            let r = registry(lua)?;
            let reg = r.borrow();
            let out = lua.create_table()?;
            for (i, h) in reg.handlers.iter().enumerate() {
                let t = lua.create_table()?;
                t.set("id", h.id)?;
                t.set("event", h.event.as_str())?;
                t.set("group", h.group.as_deref())?;
                t.set("pattern", h.pattern.join(" "))?;
                t.set("once", h.once)?;
                out.set(i + 1, t)?;
            }
            Ok(out)
        })?,
    )?;
    vd.set(
        "exec",
        lua.create_function(|lua, cmd: String| {
            let r = registry_in(lua, "vd.exec")?;
            let cmd = cmd.trim().trim_start_matches(':').trim().to_string();
            r.borrow_mut().execs.push(cmd);
            Ok(())
        })?,
    )?;
    vd.set(
        "query",
        lua.create_function(|lua, (sql, f): (String, LuaFunction)| {
            registry_in(lua, "vd.query")?.borrow_mut().queries.push((sql, f));
            Ok(())
        })?,
    )?;
    vd.set(
        "rpcnotify",
        lua.create_function(|_, (name, data): (String, LuaValue)| {
            let data = to_json(&data, 0)
                .map_err(|e| mlua::Error::RuntimeError(format!("vd.rpcnotify: data: {e}")))?;
            Ok(crate::remote::send_event(&name, &data))
        })?,
    )?;
    vd.set(
        "push_sheet",
        lua.create_function(|lua, spec: LuaTable| {
            let r = registry_in(lua, "vd.push_sheet")?;
            check_keys(&spec, "vd.push_sheet", &["name", "columns", "rows"])?;
            let sheet = sheet_from_lua(&spec, "vd.push_sheet")?;
            r.borrow_mut().pushed.push(sheet);
            Ok(())
        })?,
    )?;
    vd.set(
        "register_aggregator",
        lua.create_function(|lua, (name, f, opts): (String, LuaFunction, Option<LuaTable>)| {
            // `{ help = "…" }`: the note in the `+` menu (S-66 §6.2)
            if let Some(t) = &opts {
                check_keys(t, "vd.register_aggregator", &["help"])?;
            }
            let help = opts.map(|t| t.get::<Option<String>>("help")).transpose()?.flatten();
            let r = registry(lua)?;
            let mut reg = r.borrow_mut();
            reg.aggregators.retain(|(n, _, _)| *n != name); // redefining replaces
            reg.aggregators.push((name, f, help.unwrap_or_default()));
            Ok(())
        })?,
    )?;
    vd.set(
        "register_renderer",
        lua.create_function(|lua, spec: LuaTable| {
            check_keys(&spec, "vd.register_renderer", &["column", "dtype", "render"])?;
            let rule = RendererRule {
                column: spec.get("column")?,
                dtype: spec.get("dtype")?,
                render: spec.get("render")?,
            };
            if rule.column.is_none() && rule.dtype.is_none() {
                return Err(mlua::Error::RuntimeError(
                    "vd.register_renderer: give column or dtype".into(),
                ));
            }
            registry(lua)?.borrow_mut().renderers.push(rule);
            Ok(())
        })?,
    )?;
    bars::install(lua, &vd)?;
    vd.set(
        "set_theme",
        lua.create_function(|lua, spec: LuaValue| {
            let err = |m: String| mlua::Error::RuntimeError(format!("vd.set_theme: {m}"));
            // a name alone: that scheme, unpatched (Neovim's `:colorscheme`)
            let (name, patch) = match spec {
                LuaValue::String(s) => (Some(s.to_str()?.to_string()), Vec::new()),
                // S-40 G: `{ base = "light", statusbar_bg = "#24283b", … }`
                LuaValue::Table(t) => (t.get("base")?, super::colors::patch(&t).map_err(err)?),
                _ => return Err(err("a colorscheme name or a table of colours".into())),
            };
            if let Some(name) = name {
                let name = crate::options::check("theme", &name).map_err(err)?;
                super::colors::resolve(lua, &name).map_err(err)?;
                let r = registry(lua)?;
                let mut reg = r.borrow_mut();
                reg.options.apply("theme", &name);
                let from = reg.loading.clone();
                reg.options.from.insert("theme".into(), from);
            }
            registry(lua)?.borrow_mut().options.theme_patch = patch;
            Ok(())
        })?,
    )?;
    vd.set(
        "fake",
        lua.create_function(|lua, (kind, n): (String, Option<usize>)| {
            let err = |m: String| mlua::Error::RuntimeError(format!("vd.fake: {m}"));
            let r = registry(lua)?;
            let (seed, locale) = {
                let mut reg = r.borrow_mut();
                reg.fake_calls += 1;
                let calls = reg.fake_calls.to_string();
                let seed = reg.options.value("fake_seed");
                let seed = match seed.is_empty() {
                    true => crate::fake::seed_of(&[&crate::fake::fresh_seed().to_string(), &calls]),
                    false => crate::fake::seed_of(&[&seed, &calls]),
                };
                (seed, reg.options.value("fake_locale"))
            };
            let c =
                crate::fake::column(&kind, &kind, n.unwrap_or(1), seed, &locale).map_err(err)?;
            let lua_of = |v: AnyValue| -> mlua::Result<LuaValue> {
                Ok(match v {
                    AnyValue::Int64(i) => LuaValue::Integer(i),
                    AnyValue::Float64(f) => LuaValue::Number(f),
                    v => LuaValue::String(lua.create_string(crate::sheet::any_text(&v))?),
                })
            };
            let vals: Vec<LuaValue> = (0..c.len())
                .map(|i| lua_of(c.get(i).map_err(|e| err(e.to_string()))?))
                .collect::<mlua::Result<_>>()?;
            match n {
                None => Ok(vals.into_iter().next().unwrap_or(LuaValue::Nil)),
                Some(_) => Ok(LuaValue::Table(lua.create_sequence_from(vals)?)),
            }
        })?,
    )?;
    vd.set(
        "option",
        lua.create_function(|lua, (name, value): (String, LuaValue)| {
            // `true`, `2` and `"2"` alike: options are text
            let value = match value {
                LuaValue::String(s) => s.to_str()?.to_string(),
                LuaValue::Boolean(b) => b.to_string(),
                v @ (LuaValue::Integer(_) | LuaValue::Number(_)) => v.to_string()?,
                other => {
                    let m = format!(
                        "vd.option: {name} takes text, a boolean or a number, not {}",
                        other.type_name()
                    );
                    return Err(mlua::Error::RuntimeError(m));
                }
            };
            let v = crate::options::check(&name, &value)
                .map_err(|e| mlua::Error::RuntimeError(format!("vd.option: {e}")))?;
            if name == "theme" {
                super::colors::resolve(lua, &v)
                    .map_err(|e| mlua::Error::RuntimeError(format!("vd.option: {e}")))?;
            }
            let r = registry(lua)?;
            let mut reg = r.borrow_mut();
            reg.options.apply(&name, &v);
            let from = reg.loading.clone();
            reg.options.from.insert(name, from);
            Ok(())
        })?,
    )?;
    vd.set(
        "loaders",
        lua.create_function(|lua, ()| {
            let out = lua.create_table()?;
            for (i, l) in registry(lua)?.borrow().loaders.iter().enumerate() {
                let t = lua.create_table()?;
                t.set("name", l.name.clone())?;
                t.set("extensions", l.extensions.clone())?;
                t.set("patterns", l.patterns.clone())?;
                out.set(i + 1, t)?;
            }
            Ok(out)
        })?,
    )?;
    vd.set(
        "reset",
        lua.create_function(|lua, ()| {
            let r = registry(lua)?;
            let mut reg = r.borrow_mut();
            if reg.current.is_some() {
                return Err(mlua::Error::RuntimeError(
                    "vd.reset works at the top level of a config file, not in a function".into(),
                ));
            }
            let loading = std::mem::take(&mut reg.loading);
            *reg = Registry { loading, ..Default::default() };
            Ok(())
        })?,
    )?;
    vd.set(
        "config_dirs",
        lua.create_function(|lua, ()| {
            let t = lua.create_table()?;
            if let Some(d) = lua.app_data_ref::<ConfigDirs>() {
                t.set("global", d.global.as_ref().map(|p| p.display().to_string()))?;
                t.set("project", d.project.as_ref().map(|p| p.display().to_string()))?;
            }
            Ok(t)
        })?,
    )?;
    let api = lua.create_table()?;
    api.set("level", API_LEVEL)?;
    api.set("compatible", API_COMPATIBLE)?;
    vd.set("api", api)?;
    lua.globals().set("vd", vd)?;
    Ok(())
}

/// `vd.command(name, fn, opts?)`: `:name args` calls `fn(args)` ("" without
/// args). Names are `[a-z0-9_-]`, and can't shadow a built-in or an action
/// name. `opts` describes the command (S-66 §6): `help`, `usage`, `args`,
/// `complete`.
pub(super) fn command_fn(
    lua: &Lua,
    (name, f, opts): (String, LuaFunction, Option<LuaTable>),
) -> mlua::Result<()> {
    let ok = !name.is_empty()
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'_');
    if !ok {
        return Err(mlua::Error::RuntimeError(format!(
            "vd.command: bad name {name:?} (use a-z, 0-9, - and _)"
        )));
    }
    if crate::exline::command_names().iter().any(|c| c.replace('-', "_") == name.replace('-', "_"))
    {
        return Err(mlua::Error::RuntimeError(format!("vd.command: :{name} is built in")));
    }
    let spec = opts.map(|t| command_spec(&name, t)).transpose()?.unwrap_or_default();
    let r = registry(lua)?;
    let mut reg = r.borrow_mut();
    reg.callbacks.push(f);
    let id = reg.callbacks.len() - 1;
    reg.commands.retain(|(n, _)| *n != name); // redefining replaces
    reg.commands.push((name.clone(), id));
    reg.command_specs.retain(|(n, _)| *n != name);
    reg.command_specs.push((name, spec));
    Ok(())
}

/// The `opts` table of `vd.command`; an unknown key or argument kind is an error.
fn command_spec(name: &str, t: LuaTable) -> mlua::Result<CommandSpec> {
    let bad = |what: String| mlua::Error::RuntimeError(format!("vd.command {name:?}: {what}"));
    let mut spec = CommandSpec::default();
    for pair in t.pairs::<String, LuaValue>() {
        let (k, v) = pair?;
        match (k.as_str(), v) {
            ("help", LuaValue::String(s)) => spec.help = s.to_str()?.to_string(),
            ("usage", LuaValue::String(s)) => spec.usage = s.to_str()?.to_string(),
            ("complete", LuaValue::Function(f)) => spec.complete = Some(f),
            ("args", LuaValue::Table(args)) => {
                for a in args.sequence_values::<LuaValue>() {
                    spec.args.push(match a? {
                        LuaValue::String(s) => {
                            let s = s.to_str()?.to_string();
                            CommandArg::Kind(arg_kind(&s).ok_or_else(|| {
                                bad(format!(
                                    "unknown argument kind {s:?} ({})",
                                    ARG_KINDS.join(", ")
                                ))
                            })?)
                        }
                        LuaValue::Table(ws) => CommandArg::Words(
                            ws.sequence_values::<String>().collect::<mlua::Result<_>>()?,
                        ),
                        other => {
                            return Err(bad(format!("args: {} isn't a kind", other.type_name())));
                        }
                    });
                }
            }
            (k, v) => {
                return Err(bad(format!(
                    "{k} = {} isn't an option here (help, usage, args, complete)",
                    v.type_name()
                )));
            }
        }
    }
    Ok(spec)
}

/// The argument kind names `vd.command` takes.
const ARG_KINDS: &[&str] = &[
    "column",
    "columns",
    "path",
    "sheet",
    "option",
    "aggregator",
    "expr",
    "type",
    "values",
    "number",
    "text",
];

fn arg_kind(name: &str) -> Option<crate::exline::Arg> {
    use crate::exline::Arg;
    Some(match name {
        "column" => Arg::Column,
        "columns" => Arg::Columns,
        "path" => Arg::Path,
        "sheet" => Arg::Source,
        "option" => Arg::OptionName,
        "aggregator" => Arg::Aggregator,
        "expr" => Arg::Expr,
        "type" => Arg::OneOf(crate::exline::TYPES),
        "values" => Arg::Values,
        "number" => Arg::Number,
        "text" => Arg::Text,
        _ => return None,
    })
}

/// `vd.bind(layer, keys, action, desc?)`
pub(super) fn bind_fn(
    lua: &Lua,
    (layer_s, keys_val, action_v, desc): (String, LuaValue, LuaValue, Option<String>),
) -> mlua::Result<()> {
    let layer = parse_layer(&layer_s, "vd.bind")?;
    let keys = parse_keys(keys_val, "vd.bind")?;
    let action_s = match action_v {
        LuaValue::Function(f) => {
            let id = {
                let r = registry(lua)?;
                let mut reg = r.borrow_mut();
                reg.callbacks.push(f);
                reg.callbacks.len() - 1
            };
            return push_patch(
                lua,
                layer,
                keys,
                Action::Lua(id),
                desc.unwrap_or("lua function".into()),
            );
        }
        LuaValue::String(s) => s.to_str()?.to_string(),
        // A list of steps (S-19 macro): played in order, each after the
        // previous one's background work.
        LuaValue::Table(t) => {
            let steps = t
                .sequence_values::<String>()
                .map(|s| parse_step(lua, &s?))
                .collect::<mlua::Result<Vec<_>>>()?;
            if steps.is_empty() {
                return Err(mlua::Error::RuntimeError("vd.bind: empty action list".into()));
            }
            return push_patch(
                lua,
                layer,
                keys,
                Action::Macro(steps),
                desc.unwrap_or("macro".into()),
            );
        }
        other => {
            return Err(mlua::Error::RuntimeError(format!(
                "vd.bind: action must be a name, \":command\", list or function, not {}",
                other.type_name()
            )));
        }
    };
    let action = parse_step(lua, &action_s)?;
    let desc = desc.unwrap_or(action_s);
    push_patch(lua, layer, keys, action, desc)
}

/// An action name or a `":command"` (validated now so typos fail at load;
/// a `vd.command` must be defined before it is bound).
pub(super) fn parse_step(lua: &Lua, action_s: &str) -> mlua::Result<Action> {
    match action_s.strip_prefix(':') {
        Some(cmd) => {
            let name = cmd.split_whitespace().next().unwrap_or("");
            let lua_cmd = registry(lua)?.borrow().commands.iter().any(|(n, _)| n == name);
            if !lua_cmd {
                crate::exline::parse(cmd).map_err(|e| {
                    mlua::Error::RuntimeError(format!("vd.bind: bad ex-command {action_s}: {e}"))
                })?;
            }
            Ok(Action::ExCommand(cmd.to_string()))
        }
        None => Action::from_name(action_s).ok_or_else(|| {
            mlua::Error::RuntimeError(format!("vd.bind: unknown action: {action_s}"))
        }),
    }
}

pub(super) fn push_patch(
    lua: &Lua,
    layer: Layer,
    on: Vec<Key>,
    action: Action,
    desc: String,
) -> mlua::Result<()> {
    let chord = Chord { on: on.clone(), run: vec![action], desc: desc.into() };
    registry(lua)?.borrow_mut().patches.push(KeymapPatch { layer, on, chord: Some(chord) });
    Ok(())
}

/// `vd.unbind(layer, keys)`: every binding of `keys` so far goes, defaults
/// too, so the keys do nothing (a digit counts again); a later `vd.bind` of
/// them works.
pub(super) fn unbind_fn(lua: &Lua, (layer_s, keys_val): (String, LuaValue)) -> mlua::Result<()> {
    let layer = parse_layer(&layer_s, "vd.unbind")?;
    let on = parse_keys(keys_val, "vd.unbind")?;
    registry(lua)?.borrow_mut().patches.push(KeymapPatch { layer, on, chord: None });
    Ok(())
}

/// `vd.register_loader { name = "...", extensions = {"...", ...}, open = fn(path) end }`
/// (`name` picks the loader for `--format` and `:open path name`).
///
/// `open(path)` returns a path to a file in a format we scan natively (the
/// plugin owns that tempfile), or a `{ columns, rows }` table as `vd.push_sheet`
/// takes. Heavy-dep or huge formats belong in `vdrs-ext-*` Rust crates (S-09).
pub(super) fn register_loader_fn(lua: &Lua, spec: LuaTable) -> mlua::Result<()> {
    check_keys(&spec, "vd.register_loader", &["name", "extensions", "patterns", "open"])?;
    let open: LuaFunction = match spec.get::<LuaValue>("open")? {
        LuaValue::Function(f) => f,
        other => {
            let m =
                format!("vd.register_loader: open must be a function, not {}", other.type_name());
            return Err(mlua::Error::RuntimeError(m));
        }
    };
    let name: Option<String> = spec.get("name")?;
    let list = |key: &str| -> mlua::Result<Vec<String>> {
        match spec.get::<LuaValue>(key)? {
            LuaValue::Nil => Ok(Vec::new()),
            v => strings(v, key),
        }
    };
    let extensions: Vec<String> =
        list("extensions")?.iter().map(|e| e.to_ascii_lowercase()).collect();
    let patterns = list("patterns")?;
    if extensions.is_empty() && patterns.is_empty() && name.is_none() {
        return Err(mlua::Error::RuntimeError(
            "vd.register_loader: give extensions, patterns or a name".into(),
        ));
    }
    let globs = patterns
        .iter()
        .map(|p| glob_regex(p).map_err(|e| mlua::Error::RuntimeError(e.to_string())))
        .collect::<mlua::Result<_>>()?;
    let rule = LoaderRule { name, extensions, patterns, globs, open };
    registry(lua)?.borrow_mut().loaders.push(rule);
    Ok(())
}

/// How deep a table may nest: serde_json reads at most 128 levels.
const JSON_DEPTH: usize = 100;

/// `v` as JSON. An empty table is an object. The error says what JSON can't hold.
fn to_json(v: &LuaValue, depth: usize) -> Result<serde_json::Value, String> {
    use serde_json::{Number, Value};
    let text = |s: &mlua::LuaString| {
        s.to_str().map(|s| s.to_string()).map_err(|_| "text that is not UTF-8".to_string())
    };
    Ok(match v {
        LuaValue::Nil => Value::Null,
        LuaValue::Boolean(b) => Value::Bool(*b),
        LuaValue::Integer(i) => (*i).into(),
        LuaValue::Number(n) => {
            Number::from_f64(*n).map(Value::Number).ok_or_else(|| format!("JSON has no {n}"))?
        }
        LuaValue::String(s) => Value::String(text(s)?),
        LuaValue::Table(_) if depth == JSON_DEPTH => {
            return Err("tables nest too deep; does one contain itself?".into());
        }
        LuaValue::Table(t) => {
            let pairs = t.pairs::<LuaValue, LuaValue>().collect::<mlua::Result<Vec<_>>>();
            let pairs = pairs.map_err(|e| e.to_string())?;
            let keyed = pairs.iter().all(|(k, _)| matches!(k, LuaValue::String(_)));
            if keyed {
                let fields = pairs.iter().map(|(k, v)| match k {
                    LuaValue::String(k) => Ok((text(k)?, to_json(v, depth + 1)?)),
                    _ => Err("a key that is not text".to_string()),
                });
                return fields.collect::<Result<_, _>>().map(Value::Object);
            }
            // as many keys as items, and each index has one: nothing else is in it
            let items = (1..=pairs.len()).map(|i| match t.raw_get::<LuaValue>(i) {
                Ok(LuaValue::Nil) | Err(_) => {
                    Err("a table is a list without holes, or has only text as keys".to_string())
                }
                Ok(v) => to_json(&v, depth + 1),
            });
            Value::Array(items.collect::<Result<_, _>>()?)
        }
        other => return Err(format!("JSON has no {}", other.type_name())),
    })
}

/// Polars value → Lua: numbers stay numbers, null is nil, the rest is text.
pub(super) fn to_lua(lua: &Lua, v: &AnyValue) -> mlua::Result<LuaValue> {
    Ok(match v {
        AnyValue::Null => LuaValue::Nil,
        AnyValue::Boolean(b) => LuaValue::Boolean(*b),
        AnyValue::Int8(_)
        | AnyValue::Int16(_)
        | AnyValue::Int32(_)
        | AnyValue::Int64(_)
        | AnyValue::UInt8(_)
        | AnyValue::UInt16(_)
        | AnyValue::UInt32(_) => LuaValue::Integer(v.extract::<i64>().unwrap_or_default()),
        // an id past 2^53 keeps its digits as an integer
        AnyValue::UInt64(u) if i64::try_from(*u).is_ok() => LuaValue::Integer(*u as i64),
        AnyValue::UInt64(_) | AnyValue::Float32(_) | AnyValue::Float64(_) => {
            LuaValue::Number(v.extract::<f64>().unwrap_or_default())
        }
        AnyValue::String(s) => LuaValue::String(lua.create_string(s)?),
        other => LuaValue::String(lua.create_string(other.to_string())?),
    })
}

/// Length of array `t`: every key an integer 1..=n, with no gaps (`ipairs` and
/// raw length both stop quietly at a gap, losing whatever follows).
pub(super) fn array_len(t: &LuaTable) -> Result<usize, String> {
    let (mut n, mut max) = (0usize, 0i64);
    for pair in t.pairs::<LuaValue, LuaValue>() {
        let (k, _) = pair.map_err(|e| e.to_string())?;
        let Some(i) = k.as_integer().filter(|i| *i >= 1) else {
            return Err(format!("key {k:?} isn't a position"));
        };
        n += 1;
        max = max.max(i);
    }
    if max as usize != n {
        return Err(format!("has gaps (position {max} of {n} values)"));
    }
    Ok(n)
}

/// `{ name?, columns = {…}, rows = { {…}, … } }` → a DataFrame. Per column:
/// all integers → i64, numbers → f64, all booleans → bool, else text; nil = null.
pub(super) fn sheet_from_lua(spec: &LuaTable, who: &str) -> mlua::Result<(String, DataFrame)> {
    let bad = |m: String| mlua::Error::RuntimeError(format!("{who}: {m}"));
    let table = |key: &str| match spec.get::<LuaValue>(key)? {
        LuaValue::Table(t) => Ok(t),
        other => Err(bad(format!("{key} must be a table, not {}", other.type_name()))),
    };
    let text = |v: LuaValue| match v {
        LuaValue::String(s) => Ok(s.to_string_lossy()),
        v @ (LuaValue::Integer(_) | LuaValue::Number(_)) => v.to_string(),
        other => Err(bad(format!("expected text, not {}", other.type_name()))),
    };
    let name = match spec.get::<LuaValue>("name")? {
        LuaValue::Nil => None,
        v => Some(text(v)?),
    };
    let cols = table("columns")?;
    let width = array_len(&cols).map_err(|e| bad(format!("columns {e}")))?;
    let columns: Vec<String> =
        (1..=width).map(|i| text(cols.raw_get(i)?)).collect::<mlua::Result<_>>()?;
    if columns.is_empty() {
        return Err(bad("columns is empty".into()));
    }
    if let Some(d) = columns.iter().enumerate().find(|(i, c)| columns[..*i].contains(c)) {
        return Err(bad(format!("duplicate column {:?}", d.1)));
    }
    let rows = table("rows")?;
    let df = frame_from_rows(&columns, Some(&rows), who)?;
    Ok((name.unwrap_or_else(|| "lua".into()), df))
}

/// `df` as the table that [`sheet_from_lua`] reads: `name`, `columns`, and
/// `rows` with the values by position.
pub(super) fn result_table(lua: &Lua, name: &str, df: &DataFrame) -> mlua::Result<LuaTable> {
    let mut columns: Vec<_> =
        df.columns().iter().map(|c| c.as_materialized_series().iter()).collect();
    let rows = lua.create_table_with_capacity(df.height(), 0)?;
    for r in 1..=df.height() {
        let row = lua.create_table_with_capacity(columns.len(), 0)?;
        for (c, values) in columns.iter_mut().enumerate() {
            if let Some(v) = values.next() {
                row.raw_set(c + 1, to_lua(lua, &v)?)?;
            }
        }
        rows.raw_set(r, row)?;
    }
    let t = lua.create_table()?;
    t.set("name", name)?;
    t.set("columns", df.get_column_names().iter().map(|n| n.as_str()).collect::<Vec<_>>())?;
    t.set("rows", rows)?;
    Ok(t)
}

/// `rows` (a list of rows, values by position) as a frame of `columns`, a
/// type per column as `vd.push_sheet` gives them; None: no rows.
pub(super) fn frame_from_rows(
    columns: &[String],
    rows: Option<&LuaTable>,
    who: &str,
) -> mlua::Result<DataFrame> {
    let bad = |m: String| mlua::Error::RuntimeError(format!("{who}: {m}"));
    columns.iter().try_for_each(|c| crate::sheet::check_column_name(c)).map_err(bad)?;
    let width = columns.len();
    let height = match rows {
        Some(rows) => array_len(rows).map_err(|e| bad(format!("rows {e}")))?,
        None => 0,
    };
    let mut cells: Vec<Vec<Cell>> =
        (0..width).map(|_| (0..height).map(|_| Cell::Null).collect()).collect();
    #[allow(clippy::needless_range_loop)] // `r` also addresses the Lua table
    for r in 0..height {
        let Some(LuaValue::Table(row)) = rows.map(|t| t.raw_get(r + 1)).transpose()? else {
            return Err(bad(format!("row {} isn't a table", r + 1)));
        };
        for pair in row.pairs::<LuaValue, LuaValue>() {
            let (k, v) = pair?;
            let Some(c) = k.as_integer().filter(|c| *c >= 1) else {
                return Err(bad(format!("row {}: values go by position, found key {k:?}", r + 1)));
            };
            let c = c as usize - 1;
            if c >= width {
                return Err(bad(format!("row {} has more values than columns", r + 1)));
            }
            cells[c][r] = match v {
                LuaValue::Nil => Cell::Null,
                LuaValue::Boolean(b) => Cell::Bool(b),
                LuaValue::Integer(i) => Cell::Int(i),
                LuaValue::Number(f) => Cell::Num(f),
                v @ (LuaValue::Table(_) | LuaValue::Function(_)) => {
                    let name = &columns[c];
                    return Err(bad(format!("column {name:?}: can't show a {}", v.type_name())));
                }
                LuaValue::String(s) => Cell::Text(s.to_string_lossy()),
                v => Cell::Text(v.to_string()?),
            };
        }
    }
    let out: Vec<Column> =
        columns.iter().zip(&cells).map(|(name, vals)| cells::column(name, vals)).collect();
    DataFrame::new_infer_height(out).map_err(|e| bad(e.to_string()))
}

pub(super) fn reg(lua: &Lua) -> Option<mlua::AppDataRef<'_, RefCell<Registry>>> {
    lua.app_data_ref::<RefCell<Registry>>()
}

pub(super) fn registry(lua: &Lua) -> mlua::Result<mlua::AppDataRef<'_, RefCell<Registry>>> {
    reg(lua).ok_or_else(|| mlua::Error::RuntimeError("registry missing".into()))
}

/// [`registry`] while a `vd.bind`, `vd.command` or `vd.on` function runs; `f` may only be called
/// then. `App::fire_event` refuses what a `vd.on` function can't ask for.
fn registry_in<'a>(lua: &'a Lua, f: &str) -> mlua::Result<mlua::AppDataRef<'a, RefCell<Registry>>> {
    let r = registry(lua)?;
    if r.borrow().current.is_none() {
        let m = format!("{f} works inside a vd.bind, vd.command or vd.on function");
        return Err(mlua::Error::RuntimeError(m));
    }
    Ok(r)
}

pub(super) fn parse_layer(s: &str, who: &str) -> mlua::Result<Layer> {
    match s {
        "sheet" => Ok(Layer::Sheet),
        "input" => Ok(Layer::Input),
        _ => Err(mlua::Error::RuntimeError(format!("{who}: unknown layer {s:?} (sheet, input)"))),
    }
}

/// A string or a table of strings (`what` names the argument in the error).
pub(super) fn strings(v: LuaValue, what: &str) -> mlua::Result<Vec<String>> {
    match v {
        LuaValue::String(s) => Ok(vec![s.to_str()?.to_string()]),
        LuaValue::Table(t) => t.sequence_values().collect(),
        other => Err(mlua::Error::RuntimeError(format!(
            "{what} must be string or table of strings, got {}",
            other.type_name()
        ))),
    }
}

pub(super) fn parse_keys(v: LuaValue, who: &str) -> mlua::Result<Vec<Key>> {
    strings(v, "keys")?
        .iter()
        .map(|s| s.parse::<Key>())
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| mlua::Error::RuntimeError(format!("{who}: bad key: {e}")))
}

/// `t`'s keys are all in `allowed`: a misspelt option fails at load instead
/// of doing nothing.
pub(super) fn check_keys(t: &LuaTable, who: &str, allowed: &[&str]) -> mlua::Result<()> {
    for pair in t.pairs::<LuaValue, LuaValue>() {
        let (k, _) = pair?;
        let name = match &k {
            LuaValue::String(s) => s.to_string_lossy(),
            other => format!("{other:?}"),
        };
        if !allowed.contains(&name.as_str()) {
            let m = format!("{who}: unknown key {name} ({})", allowed.join(", "));
            return Err(mlua::Error::RuntimeError(m));
        }
    }
    Ok(())
}

/// A renderer's table: `{ text = …, fg = …, bg = …, bold = true, … }`; a bad
/// color is left out (renderers run every frame, an error there can't stop).
pub(super) fn styled(t: &LuaTable) -> Rendered {
    use crate::style::Modifier;
    let color = |k: &str| {
        t.get::<Option<String>>(k).ok().flatten().and_then(|c| crate::theme::parse_color(&c).ok())
    };
    let mut style = Style { fg: color("fg"), bg: color("bg"), ..Style::default() };
    for (k, m) in [
        ("bold", Modifier::BOLD),
        ("italic", Modifier::ITALIC),
        ("underline", Modifier::UNDERLINED),
        ("reverse", Modifier::REVERSED),
    ] {
        if t.get::<Option<bool>>(k).ok().flatten() == Some(true) {
            style = style.add_modifier(m);
        }
    }
    Rendered { text: t.get::<Option<String>>("text").ok().flatten(), style }
}
