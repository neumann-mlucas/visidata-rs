//! Lua: bindings, commands, hooks, renderers, `:source`.

use super::*;

#[tokio::test(flavor = "multi_thread")]
async fn lua_aggregator_renderer_and_select_equal() {
    let mut h = Harness::new(20).await;
    h.load_lua(r#"vd.register_aggregator("n", function(vs) return #vs end)
               vd.register_renderer { column = "name", render = function(v) return string.upper(v) end }"#);
    h.pump().await;
    assert!(h.screen().contains("NAME_1 "), "{}", h.screen()); // renderer applied
    h.ex("pivot grp name id agg=n").await; // custom aggregator: rows per cell
    let df = h.app.sheets.active().view_plan().collect().unwrap();
    assert_eq!(df.shape(), (7, 21)); // grp + one column per name
    let total: f64 = df.columns()[1..].iter().map(|c| c.f64().unwrap().sum().unwrap_or(0.0)).sum();
    assert_eq!(total, 20.0);
    h.keys("q l l ,").await; // grp of row 1 is 1 → ids 1, 8, 15
    assert!(title(&h).contains("sel 3"), "{}", title(&h));
}

#[tokio::test(flavor = "multi_thread")]
async fn lua_function_binding_sees_the_cursor_and_toasts() {
    let mut h = Harness::new(5).await;
    h.load_lua(r#"vd.bind("sheet", "X", function()
                 local s = vd.sheet()
                 vd.toast(s.column .. "=" .. s.value .. " @" .. s.cursor.row .. "/" .. #s.column_names)
               end, "show cell")
               vd.bind("sheet", "E", function() error("boom") end)"#);
    h.keys("j l X").await;
    assert!(status(&h).contains("name=name_2 @2/"), "{}", status(&h));
    h.keys("E").await;
    assert!(status(&h).contains("boom"), "{}", status(&h));
    // vd.toast outside a binding is a load error, not a silent queue
    let err = crate::plugins::Plugins::load_from_source(r#"vd.toast("hi")"#);
    assert!(err.is_err());
}

#[tokio::test(flavor = "multi_thread")]
async fn every_named_action_is_an_ex_command() {
    let mut h = Harness::new(30).await;
    h.ex("select-all").await;
    assert_eq!(h.app.sheets.active().view.selected.len(), 30);
    h.ex("unselect_all").await; // snake case, as in vd.bind
    assert!(h.app.sheets.active().view.selected.is_empty());
    // :N → row N
    h.ex("25").await;
    assert!(title(&h).contains("row 25/30"), "{}", title(&h));
    // a named action takes no arguments
    h.ex("select-all now").await;
    assert!(h.screen().contains(":select-all takes no arguments"), "{}", h.screen());
    assert!(h.app.sheets.active().view.selected.is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn lua_commands_complete_as_they_describe() {
    let mut h = Harness::new(5).await;
    h.load_lua(r#"vd.command("tag", function(a) end, {
                 help = "tag the row", usage = ":tag <label>", args = { { "urgent", "later" } } })
               vd.command("boom", function(a) end, { complete = function() error("no list") end })"#);
    h.keys(":").await;
    h.type_no_enter("tag").await; // `ta` also starts :tail
    h.keys("<Tab>").await;
    assert_eq!(h.app.prompt.input.as_ref().unwrap().1.text(), "tag ");
    assert!(h.screen().contains(":tag <label> — tag the row"), "{}", h.screen());
    h.type_no_enter("u").await;
    h.keys("<Tab>").await;
    assert_eq!(h.app.prompt.input.as_ref().unwrap().1.text(), "tag urgent ");
    // a failing complete function: a toast, no menu
    h.keys("<C-u>").await;
    h.type_no_enter("boom ").await;
    h.keys("<Tab>").await;
    assert!(h.app.prompt.completion.is_none());
    assert!(h.screen().contains("no list"), "{}", h.screen());
}

#[tokio::test(flavor = "multi_thread")]
async fn ex_menu_notes_say_what_commands_do() {
    let mut h = Harness::new(5).await;
    h.keys(":").await;
    h.type_no_enter("hi").await;
    h.keys("<Tab>").await; // hide, hide-uniform, hits: each with its help (S-66 §3)
    let menu = h.screen();
    assert!(menu.contains("a sheet of the search hits"), "{menu}");
    h.keys("<C-u>").await;
    h.type_no_enter("addcol-in").await;
    h.keys("<Tab>").await; // a built-in with a default key names it (S-80)
    let menu = h.screen();
    assert!(menu.contains("i · number the rows"), "{menu}");
    h.keys("<C-u>").await;
    h.type_no_enter("trus").await; // :trust was missing from completion before S-66
    h.keys("<Tab>").await;
    assert_eq!(h.app.prompt.input.as_ref().unwrap().1.text(), "trust ");
    h.keys("<Tab>").await; // its argument: one of two words
    let menu = h.screen();
    assert!(menu.contains("view") && menu.contains("off"), "{menu}");
}

#[tokio::test(flavor = "multi_thread")]
async fn tab_completes_ex_command_names() {
    let mut h = Harness::new(5).await;
    h.keys(":").await;
    h.type_no_enter("dedu").await;
    h.keys("<Tab>").await;
    assert_eq!(h.app.prompt.input.as_ref().unwrap().1.text(), "dedupe-rows ");
    h.keys("<C-u>").await;
    h.type_no_enter("unselect-").await;
    h.keys("<Tab>").await; // unselect-after, -all, -before, … → common prefix
    assert_eq!(h.app.prompt.input.as_ref().unwrap().1.text(), "unselect-");
    // S-63 §5: a menu of the candidates and their keys; Tab cycles, S-Tab back.
    let menu = h.screen();
    // VisiData's longnames too: unselect-expr, unselect-rows
    for (name, key) in [
        ("unselect-after", "gzu"),
        ("unselect-all", "gu"),
        ("unselect-before", "zu"),
        ("unselect-expr", "z\\"),
        ("unselect-row", "u"),
        ("unselect-rows", "gu"),
    ] {
        let row = format!("{name:<19} {key} ");
        assert!(menu.contains(&row), "{row}: {menu}");
    }
    let text = |h: &Harness| h.app.prompt.input.as_ref().unwrap().1.text().to_string();
    h.keys("<Tab>").await;
    assert_eq!(text(&h), "unselect-after");
    h.keys("<Tab> <Tab> <Tab>").await;
    assert_eq!(text(&h), "unselect-col-regex");
    h.keys("<Tab> <Tab> <Tab> <Tab> <Tab>").await;
    assert_eq!(text(&h), "unselect-rows");
    h.keys("<Tab> <Tab> <S-Tab>").await; // Tab wraps to the first, S-Tab back to the last
    assert_eq!(text(&h), "unselect-visible");
    h.keys("x").await; // any other key closes the menu
    assert!(h.app.prompt.completion.is_none() && text(&h) == "unselect-visiblex");
    h.keys("<BS>").await;
    assert!(!h.screen().contains("unselect-before"), "{}", h.screen());
    // S-26 A8: no prefix match → letters in order
    h.keys("<C-u>").await;
    h.type_no_enter("dedrw").await;
    h.keys("<Tab>").await;
    assert_eq!(h.app.prompt.input.as_ref().unwrap().1.text(), "dedupe-rows ");
    h.keys("<C-u>").await;
    h.type_no_enter("qzx").await;
    h.keys("<Tab>").await;
    assert!(h.screen().contains("no command matches \"qzx\""), "{}", h.screen());
    h.keys("<Esc>").await;
}

/// The guide's `vd.command` and `<F3>` examples do what the guide says.
#[tokio::test(flavor = "multi_thread")]
async fn guide_lua_examples_run() {
    let html = crate::guide::HTML;
    let block = |start: &str| {
        let b = html.split(&format!("<pre><code>{start}")).nth(1).unwrap();
        let b = b.split("</code></pre>").next().unwrap();
        format!("{start}{b}").replace("&lt;", "<").replace("&gt;", ">").replace("&amp;", "&")
    };
    let src = block("vd.command(\"hello\"") + "\n" + &block("vd.bind(\"sheet\", \"&lt;F3&gt;\"");
    let mut h = Harness::new(3).await;
    h.load_lua(&src);
    h.ex("hello world").await;
    assert_eq!(status(&h), "hello world");
    h.keys("<F3>").await;
    assert!(h.screen().contains(" columns "), "{}", h.screen());
    assert!(view_csv(&h).starts_with("n,name,length\n1,id,2\n"), "{}", view_csv(&h));
}

#[tokio::test(flavor = "multi_thread")]
async fn lua_command_runs_with_its_arguments() {
    let mut h = Harness::new(5).await;
    h.load_lua(r#"vd.command("hello", function(args) vd.toast("hi " .. args .. " on " .. vd.sheet().column) end)
               vd.bind("sheet", "X", ":hello key")"#);
    h.keys(":").await;
    h.type_no_enter("hell").await;
    h.keys("<Tab>").await; // Lua commands complete too
    h.type_("you").await;
    assert!(h.screen().contains("hi you on id"), "{}", h.screen());
    h.keys("X").await;
    assert!(h.screen().contains("hi key on id"), "{}", h.screen());
    // a Lua command can't shadow a built-in
    let err =
        crate::plugins::Plugins::load_from_source(r#"vd.command("select-all", function() end)"#);
    assert!(err.is_err());
}

#[tokio::test(flavor = "multi_thread")]
async fn lua_push_sheet_opens_a_sheet() {
    let mut h = Harness::new(5).await;
    h.load_lua(
        r#"vd.bind("sheet", "X", function()
                 local rows = {}
                 for i, c in ipairs(vd.sheet().column_names) do rows[#rows + 1] = { i, c } end
                 vd.push_sheet { name = "cols", columns = { "n", "name" }, rows = rows }
               end)"#,
    );
    h.keys("X").await;
    assert!(title(&h).contains("cols"), "{}", title(&h));
    assert_eq!(first_cell(&h), "1");
    h.keys("q").await;
    assert!(!title(&h).contains("cols"));
}

#[tokio::test(flavor = "multi_thread")]
async fn renderer_output_sets_width_and_runs_once_per_value() {
    let mut h = Harness::new(3).await;
    // `calls` grows on every Lua call: memoized output never changes
    h.load_lua(
        r#"calls = 0
               vd.register_renderer { column = "id", render = function(v)
                 calls = calls + 1
                 return "id-" .. v .. "-rendered-wide#" .. calls end }"#,
    );
    h.pump().await;
    let first = h.screen();
    assert!(first.contains("id-1-rendered-wide#1 "), "{first}"); // not cut to the i64 width
    h.keys("j k").await;
    // The status line names the last command; the table is the same.
    let table = |s: &str| s.lines().take(5).collect::<Vec<_>>().join("\n");
    assert_eq!(table(&h.screen()), table(&first));
}

#[tokio::test(flavor = "multi_thread")]
async fn lua_bound_digit_and_input_function_fire() {
    let mut h = csv(b"a\n1\n2\n3\n").await;
    h.load_lua(
        r#"vd.bind("sheet", "1", function() vd.toast("one") end)
               vd.bind("input", "<C-t>", function() vd.toast("hi") end)"#,
    );
    h.keys("1").await;
    assert_eq!(h.app.toast.as_deref(), Some("one"));
    h.keys("2 j").await; // unbound digits still count
    assert!(title(&h).contains("row 3/3"), "{}", title(&h));
    h.keys(": <C-t>").await;
    assert_eq!(h.app.toast.as_deref(), Some("hi"));
}

/// `vd.unbind` makes a default key do nothing; the other keys keep working.
#[tokio::test(flavor = "multi_thread")]
async fn lua_unbound_key_does_nothing() {
    let mut h = csv(b"a\n1\n2\n3\n").await;
    h.load_lua(r#"vd.unbind("sheet", "j")"#);
    h.keys("j").await;
    assert!(title(&h).contains("row 1/3"), "{}", title(&h));
    h.keys("<Down> 2 <Down>").await;
    assert!(title(&h).contains("row 3/3"), "{}", title(&h));
}

#[tokio::test(flavor = "multi_thread")]
async fn open_hook_runs_ex_commands_on_the_new_sheet() {
    let h = with_lua(
        30,
        r#"vd.on("open", function(s)
            if s.path:match("%.csv$") and s.format == "csv" then vd.exec(":sort -id") end
        end)"#,
    )
    .await;
    assert_eq!(first_cell(&h), "30", "{}", h.screen());
}

#[tokio::test(flavor = "multi_thread")]
async fn failing_hook_toasts_and_the_rest_still_run() {
    let h = with_lua(
        5,
        r#"vd.on("open", function(s) error("boom") end)
           vd.on("open", function(s) vd.toast("cols " .. #s.column_names) end)"#,
    )
    .await;
    let st = status(&h);
    assert!(st.contains("vd.on open") && st.contains("boom"), "{st}");
    assert!(st.ends_with("cols 4"), "{st}");
    assert_eq!(first_cell(&h), "1");
}

#[tokio::test(flavor = "multi_thread")]
async fn push_hook_sees_the_origin_and_cannot_loop() {
    let mut h = with_lua(
        30,
        r#"vd.on("push", function(s)
            vd.toast(s.origin)
            if s.origin == "freq" then vd.exec("open_freq_table") end
        end)"#,
    )
    .await;
    assert_eq!(status(&h), "file");
    h.keys("l l F").await;
    // the hook's own freq sheet fires nothing: two freq sheets, then quiet
    assert_eq!(h.app.sheets.len(), 3, "{}", h.screen());
    assert!(title(&h).contains("freq(grp) › freq(grp) "), "{}", title(&h));
}

#[tokio::test(flavor = "multi_thread")]
async fn save_hook_gets_path_and_rows_and_bind_functions_exec() {
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("out.csv");
    let mut h = with_lua(
        5,
        r#"vd.on("save", function(s) vd.toast(s.rows .. " " .. s.path) end)
           vd.bind("sheet", "<F9>", function() vd.exec(":sort -id"); vd.exec("goto_bottom") end)"#,
    )
    .await;
    h.ex(&format!("save {}", out.display())).await;
    assert_eq!(status(&h), format!("5 {}", out.display()));
    h.keys("<F9>").await;
    assert_eq!(first_cell(&h), "5");
    assert!(title(&h).contains("row 5/5"), "{}", title(&h));
}

#[tokio::test(flavor = "multi_thread")]
async fn source_runs_an_ex_script_step_by_step() {
    let dir = tempfile::tempdir().unwrap();
    let other = dir.path().join("other file.csv");
    std::fs::write(&other, "id,name\n1,a\n2,b\n3,b\n").unwrap();
    let script = dir.path().join("s.vdrs");
    std::fs::write(
        &script,
        format!(
            "# a session\n:open \"{}\"\n:sort -id\n:cursor 2 name\nopen_freq_table\n:open {}/gone.csv\n:sort -x\n",
            other.display(),
            dir.path().display()
        ),
    )
    .unwrap();
    let mut h = Harness::new(3).await;
    h.ex(&format!("source {}", script.display())).await;
    assert!(
        title(&h).contains("› freq(name) ") && title(&h).contains("other file.csv"),
        "{}",
        h.screen()
    );
    assert_eq!(title(&h).matches(" › ").count(), 2, "{}", title(&h));
    assert!(status(&h).contains("skipped (missing)") && status(&h).contains("gone.csv"));
    h.keys("q").await;
    assert_eq!(first_cell(&h), "3");
    assert_eq!(h.current_column(), "name");
}

/// A failed step stops the script: the steps after it would land on the
/// wrong column or sheet.
/// A command that can't run (nothing to undo, no rows selected, a bad
/// regex) fails as VisiData's `vd.fail` does: the steps after it don't run.
#[tokio::test(flavor = "multi_thread")]
async fn source_stops_at_a_refused_step() {
    let dir = tempfile::tempdir().unwrap();
    let script = dir.path().join("s.vdrs");
    for (step, error) in
        [("undo", "nothing to undo"), ("dupsel", "dup: no rows selected"), ("hits [", "bad regex")]
    {
        std::fs::write(&script, format!(":{step}\n:sort -id\n")).unwrap();
        let mut h = Harness::new(3).await;
        let first = first_cell(&h);
        h.ex(&format!("source {}", script.display())).await;
        assert!(status(&h).starts_with(error), "{step}: {}", status(&h));
        let toast = h.app.toast.clone().unwrap_or_default();
        assert!(toast.ends_with("; stopped, 1 steps not run"), "{step}: {toast}");
        assert_eq!(first_cell(&h), first, "{step}: the sort didn't run");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn source_stops_at_a_failed_step() {
    let dir = tempfile::tempdir().unwrap();
    let script = dir.path().join("s.vdrs");
    std::fs::write(&script, ":cursor 1 nope\n:sort -id\n").unwrap();
    let mut h = Harness::new(3).await;
    let first = first_cell(&h);
    h.ex(&format!("source {}", script.display())).await;
    assert_eq!(status(&h), "no column: nope; stopped, 1 steps not run");
    assert_eq!(first_cell(&h), first, "the sort didn't run");
    h.ex("bogus").await;
    h.ex("sort -id").await;
    assert_ne!(first_cell(&h), first, "a typed error doesn't stop later commands");
}

#[tokio::test(flavor = "multi_thread")]
async fn open_hook_cannot_open_again() {
    let h = with_lua(3, r#"vd.on("open", function(s) vd.exec(":open " .. s.path) end)"#).await;
    assert_eq!(h.app.sheets.len(), 1);
    assert!(status(&h).contains(":open would open again"), "{}", status(&h));
}

/// S-27 C: a renderer's table gives text and style; the style shows under
/// a `:color` rule and never over the cursor row.
#[tokio::test(flavor = "multi_thread")]
async fn lua_renderer_styles_cells_under_color_rules() {
    use ratatui::style::{Color, Modifier};
    let mut h = csv(b"id,amount\n1,-5\n2,7\n3,-2\n").await;
    h.load_lua(
        r#"vd.register_renderer { column = "amount", render = function(v)
                 if v < 0 then return { text = "(" .. -v .. ")", fg = "red", bold = true } end
               end }"#,
    );
    h.pump().await;
    let neg = cell_at(&h, "(2)");
    assert_eq!(neg.fg, Color::Red, "{}", h.screen());
    assert!(neg.modifier.contains(Modifier::BOLD));
    assert_ne!(cell_at(&h, "7").fg, Color::Red);
    assert_ne!(cell_at(&h, "(5)").fg, Color::Red, "the cursor row keeps its colors");
    h.ex("color amount id = 3 blue").await;
    let ruled = cell_at(&h, "(2)");
    assert_eq!(ruled.fg, Color::Blue, ":color wins");
    assert!(ruled.modifier.contains(Modifier::BOLD), "the renderer's bold stays");
}

/// S-39 A: a loader returns rows; `F` runs on them in a job, a session reopens
/// the file through the loader, and `:export` refuses with a reason.
#[tokio::test(flavor = "multi_thread")]
async fn loader_rows_open_freq_and_session_reopen() {
    let dir = tempfile::tempdir().unwrap();
    let pods = dir.path().join("x.pods");
    std::fs::write(&pods, "").unwrap();
    let lua = r#"vd.register_loader { extensions = "pods", open = function(p)
        return { columns = {"name", "ready"}, rows = { {"api", true}, {"db", false}, {"web", true} } }
      end }"#;
    let mut h = Harness::new(1).await;
    h.load_lua(lua);
    h.ex(&format!("open {}", pods.display())).await;
    assert!(title(&h).contains("x.pods") && title(&h).contains("row 1/3"), "{}", title(&h));
    h.keys("l F").await;
    let df = h.app.sheets.active().view_plan().collect().unwrap();
    assert_eq!(df.height(), 2, "{}", h.screen());
    h.prompt("q :", &format!("export {}", dir.path().join("x.py").display())).await;
    assert!(status(&h).contains("Lua loader"), "{}", status(&h));
    let path = dir.path().join("s.vdrs");
    crate::session::save(h.app.sheets.iter(), &path).unwrap();
    let script = std::fs::read_to_string(&path).unwrap();
    assert!(script.contains(&format!("open {}", pods.display())), "{script}");
    let mut r = Harness::new(1).await;
    r.load_lua(lua);
    r.app.source(&path.display().to_string(), false);
    r.pump().await;
    assert!(title(&r).contains("x.pods") && title(&r).contains("row 1/3"), "{}", r.screen());
}

/// S-40 A: `enter` fires when a sheet comes back on top (`q` to the parent),
/// `loaded` once per new sheet with its row count; `:handlers` lists them.
#[tokio::test(flavor = "multi_thread")]
async fn enter_and_loaded_events_and_handlers_sheet() {
    let mut h = with_lua(
        4,
        r#"
        vd.on("enter", function(s) vd.toast("enter " .. s.name) end)
        vd.on("loaded", { once = true }, function(s) vd.toast("rows " .. s.rows) end)
        "#,
    )
    .await;
    let base = h.app.sheets.active().name.clone();
    h.app.link_seen = None; // the harness's first pump saw it before the VM
    h.pump().await;
    assert_eq!(status(&h), format!("enter {base}"));
    h.keys("l F").await;
    h.keys("q").await;
    assert_eq!(status(&h), format!("enter {base}"));
    h.ex("handlers").await;
    let t = csv_text(h.app.sheets.active(), b'|');
    assert!(t.contains("|enter|") && t.ends_with("|false\n"), "{t}");
    assert!(!t.contains("loaded"), "once: gone after it ran\n{t}");
}

/// S-40 B: an untrusted `.vdrs.lua` doesn't run and says so; `:trust` runs
/// it (its key works); an edit makes it untrusted again on hot reload.
#[tokio::test(flavor = "multi_thread")]
async fn project_config_needs_trust() {
    let dir = tempfile::tempdir().unwrap();
    let project = dir.path().join(".vdrs.lua");
    let config = r#"vd.bind("sheet", "<F9>", function() vd.toast("project key") end)
        vd.option("validation", "warn")"#;
    std::fs::write(&project, config).unwrap();
    let mut h = Harness::new(3).await;
    let (p, warn) = crate::plugins::Plugins::load_with(None, Some(project.clone()));
    assert!(warn.unwrap().contains("not trusted"));
    h.app.plugins = Some(p);
    h.app.keymap = keymap_and_theme(h.app.plugins.as_ref()).0;
    h.keys("<F9>").await;
    assert_ne!(status(&h), "project key");
    h.ex("trust").await;
    assert!(status(&h).ends_with("trusted and run"), "{}", status(&h));
    h.keys("<F9>").await;
    assert_eq!(status(&h), "project key");
    assert!(h.app.sheets.active().state.validation_warn, "a reload applies its options (S-106)");
    h.ex("trust view").await;
    assert!(csv_text(h.app.sheets.active(), b'|').contains("vd.bind"));
    h.keys("q").await;
    std::fs::write(&project, "-- edited\n").unwrap();
    let later = std::time::SystemTime::now() + std::time::Duration::from_secs(5);
    std::fs::File::options().write(true).open(&project).unwrap().set_modified(later).unwrap();
    h.app.reload_plugins_if_changed();
    h.pump().await;
    assert!(status(&h).contains("not trusted: :trust"), "{}", status(&h));
}

/// S-40 C1: a loader's parts open on a list; `<CR>` opens one, `F` works on it.
#[tokio::test(flavor = "multi_thread")]
async fn loader_parts_list_and_dive() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("blocks.cvsv");
    std::fs::write(&file, "## a\nk\n1\n1\n## b\nk\n2\n## c\nk\n3\n").unwrap();
    let mut h = with_lua(
        2,
        r#"vd.register_loader { name = "cvsv", extensions = "cvsv", open = function(path)
          local parts, cur = {}, nil
          for line in io.lines(path) do
            local name = line:match("^## (.+)$")
            if name then cur = { name = name, columns = nil, rows = {} }; table.insert(parts, cur)
            elseif cur.columns == nil then cur.columns = { line }
            else table.insert(cur.rows, { tonumber(line) }) end
          end
          return { parts = parts }
        end }"#,
    )
    .await;
    h.ex(&format!("open {}", file.display())).await;
    let t = csv_text(h.app.sheets.active(), b',');
    assert_eq!(t, "part\na\nb\nc\n");
    h.keys("<CR>").await;
    assert!(
        h.app.sheets.active().name.ends_with("blocks.cvsv:a"),
        "{}",
        h.app.sheets.active().name
    );
    h.keys("F").await;
    assert_eq!(
        csv_text(h.app.sheets.active(), b',').lines().nth(1).map(|l| l.starts_with("1,2,")),
        Some(true)
    );
}

/// S-40 G: `vd.set_theme { statusbar_bg = … }` colours the status line.
#[tokio::test(flavor = "multi_thread")]
async fn theme_table_colours_the_status_line() {
    let h = with_lua(3, r##"vd.set_theme { statusbar_bg = "#102030" }"##).await;
    let (_, theme) = keymap_and_theme(h.app.plugins.as_ref());
    let mut h = h;
    h.app.theme = theme;
    h.pump().await;
    let buf = h.term.backend().buffer();
    let last = buf.area.height - 1;
    assert_eq!(buf[(0, last)].bg, ratatui::style::Color::Rgb(16, 32, 48));
}

/// Option `theme`: `theme-input` lists the schemes, the one picked colours
/// the screen now, `theme-default` goes back to `dark`. An unknown name is
/// refused and the colours stay.
#[tokio::test(flavor = "multi_thread")]
async fn theme_input_switches_the_colorscheme_now() {
    use crate::theme::{Theme, builtin};
    let mut h = Harness::new(3).await;
    let status_bg = |h: &Harness| {
        let buf = h.term.backend().buffer();
        buf[(0, buf.area.height - 1)].bg
    };
    h.ex("theme-input").await;
    assert_eq!(h.app.prompt.input.as_ref().unwrap().1.text(), "set theme ");
    let menu = h.app.prompt.completion.as_ref().unwrap();
    assert!(menu.items.iter().any(|c| c.text == "solarized-light"));
    h.keys("<C-u>").await;
    h.type_no_enter("set theme nord").await;
    h.keys("<CR>").await;
    let nord = builtin("nord").unwrap();
    assert_eq!(status_bg(&h), nord.statusbar_bg.into());
    // a plain row, and the empty screen below the rows
    let buf = h.term.backend().buffer();
    for y in [4, buf.area.height - 2] {
        assert_eq!(buf[(buf.area.width - 1, y)].bg, nord.bg.into(), "row {y}");
    }
    h.ex("set theme nope").await;
    assert!(h.screen().contains("unknown colorscheme nope"), "{}", h.screen());
    assert_eq!(status_bg(&h), nord.statusbar_bg.into());
    h.ex("theme-default").await;
    assert_eq!(status_bg(&h), Theme::dark().statusbar_bg.into());
}

/// S-40 D: a `vd.statusline` draws the idle line (selection count after `s`);
/// a prompt still owns it. `vd.titlebar` draws the title.
#[tokio::test(flavor = "multi_thread")]
async fn lua_statusline_and_titlebar() {
    let mut h = with_lua(
        3,
        r#"vd.statusline(function(ctx)
             return { left = { "SEL ", ctx.selected }, right = { ctx.mode } }
           end)
           vd.titlebar(function(ctx)
             return { left = { "T:", ctx.sheet.name }, right = vd.bar.titlebar(ctx).right }
           end)"#,
    )
    .await;
    h.keys("s").await;
    let screen = h.screen();
    let lines: Vec<&str> = screen.lines().collect();
    let last = lines.last().unwrap();
    assert!(last.starts_with("SEL 1") && last.trim_end().ends_with("normal"), "{last}");
    assert!(lines[0].starts_with("T:") && lines[0].contains("row 2/3"), "{}", lines[0]);
    h.keys(":").await;
    assert!(!h.screen().lines().last().unwrap().starts_with("SEL"));
}

/// S-40 E: `<C-g>` reaches a `vd.register_page` page after the built-in
/// ones; it shows the cursor cell and follows the cursor.
#[tokio::test(flavor = "multi_thread")]
async fn lua_sidebar_page() {
    let mut h = with_lua(
        3,
        r#"vd.register_page { name = "atoms", render = function(ctx)
             return { "cell=" .. ctx.cell, { text = "warn", fg = "red" }, { "row ", ctx.row } }
           end }"#,
    )
    .await;
    h.keys("l <C-g> <C-g> <C-g> <C-g>").await;
    assert_eq!(h.app.sidebar, Some(SidebarPage::Plan));
    h.keys("<C-g>").await;
    let scr = h.screen();
    assert!(scr.contains(" atoms ") && scr.contains("cell=name_1"), "{scr}");
    assert!(scr.contains("warn") && scr.contains("row 1"), "{scr}");
    h.keys("j").await;
    assert!(h.screen().contains("cell=name_2"), "{}", h.screen());
    h.keys("<C-g>").await; // back to the first page
    assert_eq!(h.app.sidebar, Some(SidebarPage::Column));
    h.ex("sidebar atoms").await;
    assert_eq!(h.app.sidebar, Some(SidebarPage::Lua("atoms".into())));
    h.ex("sidebar nope").await;
    assert!(status(&h).contains("plan-opt, atoms)"), "{}", status(&h));
}

/// S-59: the guide's "title in the status line" config. `vd.titlebar(false)`
/// gives row 0 to the header; the status line shows the crumbs, the last
/// command and the position; a prompt still owns it; a split keeps its
/// pane titles.
#[tokio::test(flavor = "multi_thread")]
async fn lua_title_in_the_status_line() {
    let html = crate::guide::HTML;
    let start = "vd.titlebar(false)\nvd.statusline";
    let src = html.split(&format!("<pre><code>{start}")).nth(1).unwrap();
    let src = format!("{start}{}", src.split("</code></pre>").next().unwrap());
    let mut h = with_lua(3, &src).await;
    (h.app.keymap, h.app.theme) = keymap_and_theme(h.app.plugins.as_ref());
    h.keys("j").await;
    let screen = h.screen();
    let lines: Vec<&str> = screen.lines().collect();
    assert!(lines[0].trim_start().starts_with("id"), "{screen}");
    assert!(lines[1].chars().all(|c| c == '─'), "{screen}");
    let name = h.app.sheets.active().name.clone();
    let file = std::path::Path::new(&name).file_name().unwrap().to_string_lossy();
    let last = status(&h);
    assert!(
        last.contains(file.as_ref()) && last.contains("cursor_down") && last.contains("row 2/3"),
        "{last}"
    );
    h.keys(":").await;
    assert!(!status(&h).contains("row 2/3"), "{}", status(&h));
    // The crumbs name the file once, by file name, and keep the active
    // sheet in sight beside the last command.
    let dir = std::path::Path::new(&name).parent().unwrap().to_string_lossy();
    h.keys("<Esc> F").await;
    let last = status(&h);
    assert!(last.contains(&format!("{file} › freq(id)")) && !last.contains(dir.as_ref()), "{last}");
    h.keys("Z").await;
    assert!(h.screen().lines().next().unwrap().contains("row "), "{}", h.screen());
}

/// S-59: every guide bar example draws without breaking its bar, through
/// moves, a selection, a freq sheet, a split and a prompt.
#[tokio::test(flavor = "multi_thread")]
async fn guide_bar_examples_draw() {
    let html = crate::guide::HTML;
    let blocks: Vec<String> = html
        .split("<pre><code>")
        .skip(1)
        .filter_map(|b| b.split("</code></pre>").next())
        .filter(|b| b.contains("vd.titlebar(") || b.contains("vd.statusline("))
        .map(|b| b.replace("&lt;", "<").replace("&gt;", ">").replace("&amp;", "&"))
        .collect();
    assert!(blocks.len() >= 7, "{}", blocks.len());
    for src in blocks {
        let mut h = with_lua(3, &src).await;
        h.keys("j s F Z g").await;
        h.keys(":").await;
        h.keys("<Esc>").await;
        let toast = h.app.toast.clone().unwrap_or_default();
        assert!(!toast.contains("built-in bar back"), "{toast}\n{src}");
    }
}

/// `<CR>` on an archive member a Lua loader claims runs that loader on the
/// member's bytes, as `:open` of the file on its own would.
#[tokio::test(flavor = "multi_thread")]
async fn archive_member_opens_through_its_lua_loader() {
    use std::io::Write;
    let dir = tempfile::tempdir().unwrap();
    let zip = dir.path().join("a.zip");
    {
        let mut z = ::zip::ZipWriter::new(std::fs::File::create(&zip).unwrap());
        z.start_file("d/x.pods", ::zip::write::SimpleFileOptions::default()).unwrap();
        z.write_all(b"api\ndb\nweb\n").unwrap();
        z.finish().unwrap();
    }
    let mut h = with_lua(
        2,
        r#"vd.register_loader { extensions = "pods", open = function(path)
          local rows = {}
          for line in io.lines(path) do table.insert(rows, { line }) end
          return { columns = { "pod" }, rows = rows }
        end }"#,
    )
    .await;
    h.ex(&format!("open {}", zip.display())).await;
    assert!(title(&h).contains("members"), "{}", title(&h));
    h.keys("<CR>").await;
    let s = h.app.sheets.active();
    assert!(s.name.ends_with("a.zip:d/x.pods"), "{}", s.name);
    assert_eq!(csv_text(s, b','), "pod\napi\ndb\nweb\n");
}

/// `vd.query` (S-16): a function reads the sheet as its view shows it, and its
/// result opens as a sheet, a null included.
#[tokio::test(flavor = "multi_thread")]
async fn lua_queries_the_sheet() {
    let mut h = csv(b"k,n\na,1\nb,\na,3\n").await;
    h.load_lua(
        r#"vd.command("share", function()
             local c = vd.sheet().column
             vd.query('SELECT SUM("' .. c .. '") FROM self', function(r, err)
               vd.toast(err or vd.sheet().name .. " " .. c .. "=" .. r.rows[1][1])
             end)
           end)
           vd.command("double", function()
             vd.query("SELECT n, k FROM self", function(r)
               for _, row in ipairs(r.rows) do row[1] = row[1] and row[1] * 2 end
               vd.push_sheet(r)
             end)
           end)
           vd.command("both", function(arg)
             vd.query("SELECT COUNT(*) FROM s" .. arg, function(a)
               vd.query("SELECT COUNT(*) FROM self", function(b)
                 vd.toast("counts " .. a.rows[1][1] .. " " .. b.rows[1][1])
               end)
             end)
           end)
           local rows
           vd.command("query-then-filter", function()
             vd.query("SELECT COUNT(*) FROM self", function(r) rows = r.rows[1][1] end)
             vd.exec("filter k b")
           end)
           vd.command("rows", function() vd.toast("query read " .. rows) end)"#,
    );
    h.keys("l").await;
    h.ex("share").await;
    assert!(status(&h).contains(" n=4"), "{}", status(&h));
    h.ex("filter k a").await;
    let source = h.app.sheets.iter().next().unwrap().id;
    h.ex("double").await;
    assert_eq!(view_csv(&h), "n,k\n2,a\n6,a\n");
    assert!(title(&h).contains("sql: SELECT n k FROM self"), "{}", title(&h));
    h.keys("q").await;
    h.ex("both 99").await;
    assert!(status(&h).contains("attempt to index a nil value"), "{}", status(&h));
    h.keys("h F").await;
    h.ex(&format!("both {source}")).await;
    assert!(status(&h).contains("counts 2 1"), "{}", status(&h));
    h.keys("q").await;
    h.ex("query-then-filter").await;
    assert_eq!(view_csv(&h), "k,n\nb,\n");
    h.ex("rows").await;
    assert!(status(&h).contains("query read 2"), "{}", status(&h));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_null_in_a_lua_query_is_nil() {
    let mut h = csv(b"k,n\na,1\nb,\n").await;
    h.load_lua(
        r#"vd.command("same", function()
             vd.query("SELECT n, k FROM self", function(r)
               vd.toast(tostring(r.rows[2][1]) .. " of " .. #r.rows)
               vd.push_sheet(r)
             end)
           end)"#,
    );
    h.ex("same").await;
    assert!(status(&h).contains("nil of 2"), "{}", status(&h));
    assert_eq!(view_csv(&h), "n,k\n1,a\n,b\n");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_failed_lua_query_gives_its_error() {
    let mut h = Harness::new(5).await;
    h.load_lua(
        r#"vd.command("ask", function(sql)
             vd.query(sql, function(r, err) vd.toast(tostring(r) .. ": " .. tostring(err)) end)
           end)"#,
    );
    h.ex("ask SELECT nope FROM self").await;
    assert!(status(&h).contains("nil: ") && status(&h).contains("nope"), "{}", status(&h));
    let err = crate::plugins::Plugins::load_from_source(r#"vd.query("SELECT 1", print)"#);
    assert!(err.is_err_and(|e| e.to_string().contains("vd.query works inside")));
    // as `vd.push_sheet`: an event handler can't
    h.load_lua(r#"vd.on("push", function() vd.query("SELECT 1", function() end) end)"#);
    h.keys("F").await;
    assert!(status(&h).contains("vd.query works in vd.bind"), "{}", status(&h));
}

/// A result over the limit is an error, not the first rows.
#[tokio::test(flavor = "multi_thread")]
async fn a_lua_query_refuses_too_many_rows() {
    let max = crate::plugins::QUERY_ROWS as usize;
    let mut h = Harness::new(max + 1).await;
    h.load_lua(
        r#"vd.command("rows", function(tail)
             vd.query("SELECT id FROM self " .. tail, function(r, err) vd.toast(err or "got " .. #r.rows) end)
           end)"#,
    );
    h.ex("rows").await;
    assert!(status(&h).contains("add a LIMIT"), "{}", status(&h));
    h.ex(&format!("rows LIMIT {max}")).await;
    assert!(status(&h).contains(&format!("got {max}")), "{}", status(&h));
}

/// A cancel or a reload while the query runs: its function is not called.
#[tokio::test(flavor = "multi_thread")]
async fn a_dropped_lua_query_calls_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let init = dir.path().join("init.lua");
    let lua = r#"vd.command("n", function()
                   vd.query("SELECT COUNT(*) FROM self", function(r) vd.exec("freq-col") end)
                 end)"#;
    std::fs::write(&init, lua).unwrap();
    let mut h = Harness::new(5).await;
    h.app.plugins = Some(crate::plugins::Plugins::load_with(Some(init.clone()), None).0);
    let start = |h: &mut Harness| {
        for c in ":n\n".chars() {
            let code = if c == '\n' { KeyCode::Enter } else { KeyCode::Char(c) };
            h.app.on_key(Key::from(code));
        }
        assert_eq!(h.app.busy.len(), 1);
    };
    start(&mut h);
    h.keys("<C-c>").await;
    assert!(status(&h).contains("cancelled 1 job"), "{}", status(&h));
    assert_eq!(h.app.sheets.len(), 1);
    start(&mut h);
    std::fs::write(&init, format!("{lua}\n-- changed")).unwrap();
    let later = std::time::SystemTime::now() + Duration::from_secs(5);
    std::fs::File::options().write(true).open(&init).unwrap().set_modified(later).unwrap();
    h.app.reload_plugins_if_changed();
    assert!(h.app.busy.is_empty());
    h.pump().await;
    assert_eq!(h.app.sheets.len(), 1);
    h.ex("n").await;
    assert_eq!(h.app.sheets.len(), 2, "{}", status(&h));
}
