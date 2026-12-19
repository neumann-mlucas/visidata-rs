//! S-64: the leader profile, a menu of plain letters behind `<Space>`.

use super::*;

/// A 5-row sheet on a 120×30 screen with `init` as init.lua.
async fn with_init(init: &str) -> Harness {
    let mut h = Harness::new(5).await;
    h.term = Terminal::new(ratatui::backend::TestBackend::new(120, 30)).unwrap();
    h.app.plugins = Some(crate::plugins::Plugins::load_from_source(init).unwrap());
    (h.app.keymap, h.app.theme) = keymap_and_theme(h.app.plugins.as_ref());
    h.pump().await;
    h
}

/// CUJ 1: the popup names the groups, then each leaf with its default key;
/// the leaf runs the command.
#[tokio::test(flavor = "multi_thread")]
async fn leader_popup_names_groups_and_teaches_the_keys() {
    let mut h = with_init(r#"vd.option("leader", "true")"#).await;
    h.keys("<Space>").await;
    let root = h.screen();
    for group in ["columns", "rows", "cells", "file", "sheets", "view", "help"] {
        assert!(root.contains(group), "{group}: {root}");
    }
    h.keys("c").await;
    let cols = h.screen();
    assert!(cols.contains("= columns"), "{cols}");
    assert!(cols.contains("rename current column  ^"), "{cols}");
    assert!(cols.contains("types, "), "the sub-group comes last: {cols}");
    h.keys("r").await;
    assert!(h.app.input.is_some(), "the rename prompt opens");
    h.keys("<Esc>").await;
    h.keys("<Space> <Space>").await;
    assert!(matches!(h.app.input, Some((crate::app::Prompt::Ex, _))), "<Space><Space> is :");
}

/// CUJ 2: an uppercase leaf is the `g` form: the selected columns.
#[tokio::test(flavor = "multi_thread")]
async fn leader_uppercase_acts_on_the_selection() {
    let mut h = with_init(r#"vd.option("leader", "true")"#).await;
    h.keys("C").await; // columns sheet: id, name, grp, amt
    h.keys("s j s").await; // id and grp (s moves down)
    h.keys("<Space> c t F").await;
    h.keys("q").await;
    let df = h.app.sheets.active().window().unwrap().clone();
    assert_eq!(df.column("id").unwrap().dtype(), &DataType::Float64, "{}", h.screen());
    assert_eq!(df.column("grp").unwrap().dtype(), &DataType::Float64);
}

/// CUJ 5: under the vim profile a leaf names the vim key: vim `#` searches,
/// so `type_cast_int` is `z#`.
#[tokio::test(flavor = "multi_thread")]
async fn leader_with_vim_names_the_vim_key() {
    let mut h = with_init(r#"vd.option("keymap", "vim") vd.option("leader", "true")"#).await;
    h.keys("<Space> c t").await;
    let screen = h.screen();
    assert!(screen.contains("= types"), "{screen}");
    assert!(screen.contains("type: integer  z#"), "{screen}");
}

/// With `leader` off, a user's own `<Space>` chord shows the usual popup.
#[tokio::test(flavor = "multi_thread")]
async fn without_leader_a_space_bind_keeps_the_usual_popup() {
    let mut h =
        with_init(r#"vd.bind("sheet", {"<Space>", "f"}, "open_file", "open a file")"#).await;
    h.keys("<Space>").await;
    let screen = h.screen();
    assert!(screen.contains("Other") && screen.contains("open a file"), "{screen}");
    assert!(!screen.contains("open a file  o"), "no key column: {screen}");
}

/// `p b` and `p m` open the ex line on `:bar` and `:map`; `p l` plots a line.
#[tokio::test(flavor = "multi_thread")]
async fn leader_plot_leaves_prefill_the_chart_commands() {
    let mut h = with_init(r#"vd.option("leader", "true")"#).await;
    h.keys("<Space> p b").await;
    assert!(h.screen().lines().any(|l| l.trim() == ":bar"), "{}", h.screen());
    h.keys("<Esc> <Space> p m").await;
    assert!(h.screen().lines().any(|l| l.trim() == ":map"), "{}", h.screen());
    h.keys("<Esc> <Space> p").await;
    assert!(
        h.screen().contains("line_column") || h.screen().contains("line-column"),
        "{}",
        h.screen()
    );
}

/// The first-run `init.lua` shows how to add a leaf: its indented example
/// `vd.bind` line, uncommented, binds a chord under `<Space>` that runs.
#[tokio::test(flavor = "multi_thread")]
async fn init_lua_leader_example_binds_a_leaf() {
    let init = crate::plugins::default_init_lua();
    let example = (init.lines())
        .find_map(|l| l.strip_prefix("--   vd.bind("))
        .unwrap_or_else(|| panic!("no example vd.bind line:\n{init}"));
    let mut h = with_init(&format!("vd.option(\"leader\", \"true\")\nvd.bind({example}")).await;
    h.keys("<Space> c m").await;
    assert!(status(&h).starts_with("added "), "{}", status(&h));
}
