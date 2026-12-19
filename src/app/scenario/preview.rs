//! S-86: the preview panel for chart, reshape and aggregate-column commands.

use super::*;

/// `bytes` as a CSV on a 120×30 screen, `keys` pressed first (types).
async fn wide(bytes: &[u8], keys: &str) -> Harness {
    let mut h = csv(bytes).await;
    h.term = Terminal::new(ratatui::backend::TestBackend::new(120, 30)).unwrap();
    if !keys.is_empty() {
        h.keys(keys).await;
    }
    h.app.draw(&mut h.term).unwrap();
    h
}

/// The panel's result sheet; panics on a hint or an error.
fn result(h: &Harness) -> &Sheet {
    match h.app.command_preview.as_ref().map(|p| &p.body) {
        Some(Ok(s)) => s,
        other => panic!("no result: {:?}\n{}", other.map(|b| b.as_ref().err()), h.screen()),
    }
}

/// Opens the ex line and types `text`.
async fn typed(h: &mut Harness, text: &str) -> String {
    h.keys("<C-u>").await;
    h.type_no_enter(text).await;
    h.screen()
}

const XY: &[u8] = b"t,v,k,lon,lat\n1,10,a,2.35,48.85\n2,30,b,-0.12,51.5\n3,20,a,13.4,52.5\n";

/// `:melt`: the hint names `<on>`, a half name is no error, an unknown
/// column is, and the result is the melted sample.
#[tokio::test(flavor = "multi_thread")]
async fn melt_previews_its_rows() {
    let mut h = wide(XY, "").await;
    h.keys(":").await;
    let screen = typed(&mut h, "melt ").await;
    assert!(screen.contains("next: <on,…>"), "{screen}");
    let screen = typed(&mut h, "melt v,l").await; // half of lon / lat
    assert!(screen.contains("next: <on,…>"), "{screen}");
    let screen = typed(&mut h, "melt nope").await;
    assert!(screen.contains("unknown column: nope"), "{screen}");
    let screen = typed(&mut h, "melt v,lon index=t").await;
    assert!(screen.contains("melt preview: first 10000 rows"), "{screen}");
    assert_eq!(result(&h).window().unwrap().height(), 6);
    assert!(screen.contains("Variable"), "{screen}");
}

/// `:plot` and `:line`: the numeric columns come first in the hint; the
/// result is the chart, drawn with its legend; the builder's error shows.
#[tokio::test(flavor = "multi_thread")]
async fn plot_and_line_preview_the_chart() {
    let mut h = wide(XY, "# l #").await;
    h.keys(":").await;
    let screen = typed(&mut h, "plot t ").await;
    assert!(screen.contains("next: <y,…>"), "{screen}");
    assert!(screen.contains("numbers: t, v"), "{screen}");
    let screen = typed(&mut h, "plot t v").await;
    assert!(screen.contains("plot preview"), "{screen}");
    assert!(matches!(result(&h).origin, Origin::Plot { .. }));
    let screen = typed(&mut h, "line t v").await;
    assert!(screen.contains("line preview"), "{screen}");
    let screen = typed(&mut h, "plot t k").await;
    assert!(screen.contains("plot: k is str; needs numbers"), "{screen}");
}

/// `:map` previews the points over the map.
#[tokio::test(flavor = "multi_thread")]
async fn map_previews_the_points() {
    let mut h = wide(XY, "l l l % l %").await;
    h.keys(":").await;
    let screen = typed(&mut h, "map lon lat").await;
    assert!(screen.contains("map preview"), "{screen}");
    assert!(matches!(result(&h).origin, Origin::Plot { .. }));
}

/// `:bar`: alone on a table it waits for `<x>`; on a frequency table it
/// previews the bars; with columns it previews them.
#[tokio::test(flavor = "multi_thread")]
async fn bar_previews_the_bars() {
    let mut h = wide(XY, "l #").await;
    h.keys(":").await;
    let screen = typed(&mut h, "bar").await;
    assert!(screen.contains("next: <x>"), "{screen}");
    let screen = typed(&mut h, "bar k v").await;
    assert!(screen.contains("bar preview"), "{screen}");
    assert!(matches!(result(&h).origin, Origin::Bars { .. }));
    h.keys("<Esc> l F").await;
    h.keys(":").await;
    let screen = typed(&mut h, "bar").await;
    assert!(screen.contains("bar preview"), "{screen}");
}

/// `:addcol-aggregate`: a half-typed aggregator is no error, an unknown one
/// is, and the result shows the column it reads and the new one.
#[tokio::test(flavor = "multi_thread")]
async fn addcol_aggregate_previews_the_new_columns() {
    let mut h = wide(XY, "l #").await;
    h.keys(":").await;
    let screen = typed(&mut h, "addcol-aggregate cumm").await;
    assert!(screen.contains("next: <agg> …"), "{screen}");
    assert!(screen.contains("aggregators: group:"), "{screen}");
    let screen = typed(&mut h, "addcol-aggregate bogus").await;
    assert!(screen.contains("no aggregator \"bogus\""), "{screen}");
    typed(&mut h, "addcol-aggregate cumsum by=k").await;
    let df = result(&h).window().unwrap().clone();
    let names: Vec<&str> = df.get_column_names().iter().map(|n| n.as_str()).collect();
    assert_eq!(names, ["k", "v", "v_cumsum"]);
    let sums: Vec<i64> =
        df.column("v_cumsum").unwrap().i64().unwrap().into_no_null_iter().collect();
    assert_eq!(sums, [10, 30, 30]);
}

/// A preview changes nothing: `<Esc>` leaves the stack, the columns and the
/// undo list as they were; `<CR>` runs the command on every row.
#[tokio::test(flavor = "multi_thread")]
async fn a_preview_changes_nothing_and_enter_runs_on_every_row() {
    let mut h = Harness::new(20_000).await;
    h.term = Terminal::new(ratatui::backend::TestBackend::new(120, 30)).unwrap();
    let (depth, undo) = (h.app.sheets.len(), h.app.sheets.active().state.undo.current());
    h.keys(":").await;
    typed(&mut h, "melt amt index=id").await;
    // the sample: the first 10,000 view rows
    assert_eq!(result(&h).window().unwrap().height(), 10_000);
    h.keys("<Esc>").await;
    assert!(h.app.command_preview.is_none());
    assert_eq!(h.app.sheets.len(), depth);
    assert_eq!(h.app.sheets.active().state.undo.current(), undo);
    assert_eq!(view_csv(&h).lines().next(), Some("id,name,grp,amt"));
    h.keys(":").await;
    h.type_("melt amt index=id").await;
    assert_eq!(h.app.sheets.len(), depth + 1);
    assert_eq!(h.app.sheets.active().view_plan().collect().unwrap().height(), 20_000);
}

/// A result for text the ex line no longer holds is dropped.
#[tokio::test(flavor = "multi_thread")]
async fn a_stale_result_is_dropped() {
    let mut h = wide(XY, "").await;
    h.keys(":").await;
    typed(&mut h, "melt v").await;
    let stale = Box::new(result(&h).clone());
    typed(&mut h, "melt nope").await;
    h.app.on_command_preview("melt v".into(), Ok(stale));
    let body = &h.app.command_preview.as_ref().unwrap().body;
    assert!(body.as_ref().is_err_and(|e| e.contains("unknown column: nope")));
}

/// The panel title says how many bars fit when some don't.
#[tokio::test(flavor = "multi_thread")]
async fn bar_preview_names_the_bars_that_fit() {
    let mut rows = String::from("label,v\n");
    for i in 1..=200 {
        rows.push_str(&format!("b{i},{i}\n"));
    }
    let mut h = wide(rows.as_bytes(), "l #").await;
    h.keys(":").await;
    let screen = typed(&mut h, "bar label v").await;
    assert!(screen.contains("of 200 bars"), "{screen}");
}
