//! Display formats: precision, fmtstrs, validation, casts, and their undo.

use super::*;
use crate::sheet::ColumnFormat;

#[tokio::test(flavor = "multi_thread")]
async fn float_precision_more_less_set_and_columns_sheet() {
    let mut h = csv(b"id,amt\n1,3.14159\n2,2.5\n").await;
    let rows = |h: &Harness| h.screen().lines().nth(2).unwrap_or_default().to_string();
    h.keys("l <A-+>").await;
    assert_eq!(status(&h), "amt: 3 decimals");
    assert!(rows(&h).contains("3.142"), "{}", h.screen());
    h.keys("<A--> <A--> <A--> <A--> <A-->").await;
    assert_eq!(status(&h), "amt: 0 decimals");
    assert!(rows(&h).ends_with(" 3"), "{}", rows(&h));
    h.ex("precision 1").await;
    assert!(rows(&h).contains("3.1") && !rows(&h).contains("3.14"), "{}", rows(&h));
    // display only: the data keeps every digit
    assert_eq!(view_csv(&h), "id,amt\n1,3.14159\n2,2.5\n");
    h.keys("C").await;
    assert!(h.screen().contains("%.1f"), "{}", h.screen());
    h.prompt("q :", "precision").await;
    assert_eq!(status(&h), "amt: default precision");
    assert!(rows(&h).contains("3.14159"), "{}", rows(&h));
    h.keys("h <A-+>").await;
    assert_eq!(status(&h), "precision: id is i (float columns only)");
}

/// S-35 C2: `fmtstr` on a date column (columns sheet `e`, `:fmtstr`) changes
/// its text, `F` groups by that text, and `<CR>` opens the rows that read it.
#[tokio::test(flavor = "multi_thread")]
async fn date_fmtstr_shows_groups_and_dives() {
    let mut h = csv(b"d,v\n2024-01-05,1\n2024-01-20,2\n2024-02-03,3\n").await;
    let rows = |h: &Harness| h.screen().lines().nth(2).unwrap_or_default().to_string();
    h.prompt("@ C l l l e", "%Y-%m").await;
    h.keys("q").await;
    assert!(rows(&h).starts_with("2024-01 "), "{}", h.screen());
    assert_eq!(view_csv(&h), "d,v\n2024-01-05,1\n2024-01-20,2\n2024-02-03,3\n");
    h.keys("F").await;
    assert!(h.screen().contains("2024-01║       2"), "{}", h.screen());
    h.keys("<CR>").await;
    assert!(title(&h).contains("row 1/2"), "{}", title(&h));
    // the dive keys on the fmtstr `F` grouped by, not the parent's now
    h.keys("q").await;
    let Origin::Freq { parent, .. } = h.app.sheets.active().origin.clone() else {
        panic!("not a freq sheet");
    };
    let p = h.app.sheets.find_by_id_mut(parent).unwrap();
    p.set_fmtstr("d", "").unwrap();
    h.keys("<CR>").await;
    assert!(title(&h).contains("row 1/2"), "{}", title(&h));
    // a session can't replay that `F`: it says so
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("s.vdrs");
    crate::session::save(h.app.sheets.iter(), &path).unwrap();
    let script = std::fs::read_to_string(&path).unwrap();
    assert!(script.contains("changed after this sheet was made"), "{script}");
    h.app.sheets.find_by_id_mut(parent).unwrap().set_fmtstr("d", "%Y-%m").unwrap();
    h.prompt("q q :", "fmtstr %Q").await;
    assert_eq!(status(&h), "fmtstr: \"%Q\" isn't a strftime format");
    h.ex("fmtstr").await;
    assert_eq!(status(&h), "d: default format");
    assert!(rows(&h).starts_with("2024-01-05 "), "{}", h.screen());
    h.prompt("l :", "fmtstr %Y").await;
    assert!(status(&h).starts_with("fmtstr: \"%Y\" isn't supported"), "{}", status(&h));
    // a cast to text drops the fmtstr: `F` counts the text
    h.prompt("h :", "fmtstr %Y").await;
    h.keys("~ F").await;
    let df = h.app.sheets.active().view_plan().collect().unwrap();
    assert_eq!(df.height(), 3, "{}", h.screen());
}

/// A fmtstr the column's type can no longer show (`$` made it a number, a
/// time format on a date) doesn't group `F`.
#[tokio::test(flavor = "multi_thread")]
async fn date_fmtstr_the_type_cant_show_is_ignored() {
    let mut h = csv(b"d\n2024-01-05 10:00\n2024-01-20 11:00\n").await;
    h.prompt("@ :", "fmtstr %H").await;
    h.app.sheets.active_mut().set_type_cast("d".into(), DataType::Date).unwrap();
    assert_eq!(h.app.sheets.active().date_fmt("d"), None);
    h.keys("F").await;
    assert!(title(&h).contains("freq(d)"), "{}", h.screen());
    assert!(h.screen().contains("2024-01-05"), "{}", h.screen());
    h.keys("q $").await;
    h.keys("F").await;
    assert!(title(&h).contains("freq(d)"), "{}", h.screen());
}

/// A rebuild of a sorted columns sheet keeps the cursor on its column.
#[tokio::test(flavor = "multi_thread")]
async fn sorted_columns_sheet_rebuild_keeps_cursor() {
    let mut h = csv(b"a,b,c\n1,2,3\n").await;
    h.keys("C").await;
    h.keys("]").await; // name desc: c b a; the cursor follows a down
    h.keys("g g").await;
    h.prompt("e <C-u>", "z").await; // rename c, the cursor row
    let name = h.app.sheets.active().cursor_value("name").map(|v| crate::sheet::any_text(&v));
    assert_eq!(name.as_deref(), Some("z"), "{}", h.screen());
}

/// A date fmtstr left on a column that's now a float (a refresh changed its
/// type) yields to the float's precision.
#[tokio::test(flavor = "multi_thread")]
async fn stale_date_fmtstr_yields_to_float_precision() {
    let mut h = csv(b"x\n1.5\n").await;
    let s = h.app.sheets.active_mut();
    s.view.column_formats.insert("x".into(), ColumnFormat::Fmtstr("%Y".into()));
    h.ex("precision 3").await;
    assert!(h.screen().contains("1.500"), "{}", h.screen());
}

/// S-36 B: a number fmtstr changes the text, `Alt++` its decimals (K2), `F`
/// groups by the text (K3) and `<CR>` opens the rows that read it.
#[tokio::test(flavor = "multi_thread")]
async fn number_fmtstr_shows_steps_groups_and_dives() {
    let mut h = csv(b"x,n\n1234.5,1\n1234.4,2\n7.25,1000\n").await;
    let rows = |h: &Harness| h.screen().lines().nth(2).unwrap_or_default().to_string();
    h.ex("fmtstr {:,.0f}").await;
    assert!(rows(&h).contains("1,234"), "{}", h.screen());
    h.keys("<A-+>").await;
    assert!(rows(&h).contains("1,234.5"), "{}", h.screen());
    assert_eq!(h.app.sheets.active().view.fmtstr_of("x"), Some("{:,.1f}"));
    h.keys("<A-->").await;
    h.keys("F").await;
    assert!(h.screen().contains("1,234 "), "{}", h.screen());
    let df = h.app.sheets.active().view_plan().collect().unwrap();
    assert_eq!(df.height(), 2, "{}", h.screen());
    h.keys("<CR>").await;
    assert!(title(&h).contains("row 1/2"), "{}", title(&h));
    // ints take formats; `d` on a float doesn't fit
    h.prompt("q q :", "fmtstr {:,d}").await;
    assert!(status(&h).contains("is for integers"), "{}", status(&h));
    h.prompt("l :", "fmtstr {:,d} pcs").await;
    assert!(h.screen().contains("1,000 pcs"), "{}", h.screen());
    h.keys("<A-+>").await;
    assert!(status(&h).contains("has no decimals"), "{}", status(&h));
    // a session restores it, and the copy keeps it
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("s.vdrs");
    crate::session::save(h.app.sheets.iter(), &path).unwrap();
    let script = std::fs::read_to_string(&path).unwrap();
    assert!(script.contains("fmtstr {:,d} pcs"), "{script}");
    h.keys("g \"").await;
    assert!(h.screen().contains("1,000 pcs"), "{}", h.screen());
}

/// `:validate` (S-36 D): a failing `e` or `g=` is refused whole and leaves
/// the cells; in warn mode it lands, with a toast and the cell marked.
#[tokio::test(flavor = "multi_thread")]
async fn validate_refuses_then_warns() {
    let mut h = Harness::new(5).await; // amt 1.5, 3, 4.5, 6, 7.5
    h.ex("validate amt amt >= 0").await;
    assert!(status(&h).contains(":select NOT (amt >= 0)"), "{}", status(&h));
    let amts = |h: &Harness| -> Vec<String> {
        let csv = view_csv(h);
        csv.lines().skip(1).map(|l| l.rsplit(',').next().unwrap().to_string()).collect()
    };
    h.prompt("g l e <C-u>", "-1").await;
    assert_eq!(status(&h), "validate: amt fails amt >= 0 on row 1; edit refused");
    assert_eq!(amts(&h)[0], "1.5");
    // one bad row of five refuses the whole g=
    h.prompt("g s g =", "amt - 3").await;
    assert!(status(&h).contains("edit refused"), "{}", status(&h));
    assert_eq!(amts(&h), ["1.5", "3.0", "4.5", "6.0", "7.5"]);
    h.keys("g u").await;
    // warn: the edit lands, the cell is marked
    h.ex("set validation warn").await;
    h.prompt("e <C-u>", "-1").await;
    assert_eq!(status(&h), "validate: 1 amt cells fail amt >= 0");
    assert_eq!(amts(&h)[0], "-1.0");
    assert!(h.app.sheets.active().format_style(0, 0).is_some());
    h.ex("validations").await;
    assert_eq!(status(&h), "amt: amt >= 0");
    h.ex("validate amt").await;
    assert_eq!(status(&h), "amt: no validation");
}

/// S-36 B: `Alt++` / `Alt+-` on a date column steps through VisiData's date
/// formats and wraps around: a datetime from `%Y` to microseconds, a date
/// from `%Y` to the day.
#[tokio::test(flavor = "multi_thread")]
async fn date_precision_cycles_formats() {
    let mut h = csv(b"id,t,d\n1,2024-03-05 14:30:15.25,2024-03-05\n").await;
    let row = |h: &Harness| h.screen().lines().nth(2).unwrap_or_default().to_string();
    h.keys("l <A-+>").await;
    assert_eq!(status(&h), "t: %Y-%m-%d %H");
    assert!(row(&h).contains("2024-03-05 14 "), "{}", h.screen());
    h.keys("<A--> <A-->").await;
    assert_eq!(status(&h), "t: %Y-%m");
    h.keys("<A--> <A-->").await; // past %Y: the finest
    assert_eq!(status(&h), "t: %Y-%m-%d %H:%M:%S%.6f");
    assert!(row(&h).contains("2024-03-05 14:30:15.250000"), "{}", row(&h));
    h.keys("l <A-+>").await; // a date: %Y-%m-%d is the finest
    assert_eq!(status(&h), "d: %Y");
    h.keys("<A-->").await;
    assert_eq!(status(&h), "d: %Y-%m-%d");
    assert!(row(&h).ends_with("2024-03-05"), "{}", row(&h));
}

/// `:fmtstr` on a datetime column shows its cells in that format (a
/// materialized datetime cell is Polars' `DatetimeOwned`).
#[tokio::test(flavor = "multi_thread")]
async fn datetime_fmtstr_shows() {
    let mut h = csv(b"id,t\n1,2024-03-05 14:30:15.25\n").await;
    h.prompt("l :", "fmtstr %d/%m %Hh").await;
    let row = h.screen().lines().nth(2).unwrap_or_default().to_string();
    assert!(row.ends_with("05/03 14h"), "{}", h.screen());
}

/// S-36: `U` undoes a format change (`Alt++`, `:precision`, `:fmtstr`, a
/// date's `Alt++`) and `R` redoes it; a refused one makes no undo step.
#[tokio::test(flavor = "multi_thread")]
async fn format_changes_undo_and_redo() {
    let mut h = csv(b"k,amt,d\na,3.14159,2024-03-05\n").await;
    let fmts = |h: &Harness| -> Vec<String> {
        let formats = &h.app.sheets.active().view.column_formats;
        formats.iter().map(|(c, f)| format!("{c} {f}")).collect()
    };
    h.keys("l <A-+>").await;
    assert_eq!(fmts(&h), ["amt %.3f"]);
    h.ex("fmtstr {:,.1f}").await;
    assert_eq!(fmts(&h), ["amt {:,.1f}"]);
    h.keys("U").await;
    assert_eq!(fmts(&h), ["amt %.3f"]);
    h.keys("U").await;
    assert!(fmts(&h).is_empty());
    h.keys("R").await;
    assert_eq!(fmts(&h), ["amt %.3f"]);
    h.keys("U l <A-+>").await;
    assert_eq!(fmts(&h), ["d %Y"]);
    h.keys("h h <A-+>").await; // k is text: refused, no undo step
    assert!(status(&h).contains("float columns only"), "{}", status(&h));
    h.keys("U").await;
    assert!(fmts(&h).is_empty(), "U undid the date format, not the refusal");
}

/// S-109: a column has one format, a cast that isn't to a date drops only a
/// `fmtstr`, and a session gives each kind of format back.
#[tokio::test(flavor = "multi_thread")]
async fn a_column_has_one_format_and_a_session_keeps_it() {
    let mut h = csv(b"d,e,n,p\n2024-01-05,1,1234.5,1.25\n").await;
    let fmts = |h: &Harness| -> Vec<String> {
        let formats = &h.app.sheets.active().view.column_formats;
        formats.iter().map(|(c, f)| format!("{c} {f}")).collect()
    };
    h.keys("g l").await; // p: each kind replaces the one before
    for (ex, want) in [
        ("fmtstr {:,.2f}", "p {:,.2f}"),
        ("precision 3", "p {:,.3f}"),
        ("setcol-format-enum 1.25=low", "p 1.25=low"),
        ("fmtstr {:,.2f}", "p {:,.2f}"),
        ("setcol-format-enum 1.25=low", "p 1.25=low"),
        ("fmtstr %.1f", "p %.1f"),
    ] {
        h.ex(ex).await;
        assert_eq!(fmts(&h), [want], "{ex}");
    }
    h.keys("h").await;
    h.ex("fmtstr {:,.1f}").await;
    h.keys("h").await;
    h.ex("setcol-format-enum 1=low").await;
    h.keys("h").await;
    h.ex("fmtstr %Y").await;
    let all = ["d %Y", "e 1=low", "n {:,.1f}", "p %.1f"];
    assert_eq!(fmts(&h), all);

    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("s.vdrs");
    crate::session::save(h.app.sheets.iter(), &path).unwrap();
    let mut back = csv(b"x\n1\n").await;
    back.ex(&format!("source {}", path.display())).await;
    back.pump().await;
    assert_eq!(fmts(&back), all, "{}", std::fs::read_to_string(&path).unwrap());

    for column in ["d", "e", "n", "p"] {
        h.app.sheets.active_mut().set_type_cast(column.into(), DataType::String).unwrap();
    }
    assert_eq!(fmts(&h), ["e 1=low", "p %.1f"]);
}

/// S-109: a refused format leaves the one the column has, and no undo state.
#[tokio::test(flavor = "multi_thread")]
async fn a_refused_format_keeps_the_old_one() {
    let mut h = csv(b"x,d\n1234.5,2024-01-05\n").await;
    h.ex("fmtstr {:,.2f}").await;
    let mark = h.app.sheets.active().undo_mark();
    for bad in ["{:,d}", "%Y"] {
        h.ex(&format!("fmtstr {bad}")).await;
        assert!(status(&h).starts_with("fmtstr: "), "{}", status(&h));
        assert!(h.screen().contains("1,234.50"), "{bad}: {}", h.screen());
    }
    h.keys("l").await;
    h.ex("fmtstr %Y/%m").await;
    h.ex("fmtstr %Q").await;
    assert!(h.screen().contains("2024/01"), "{}", h.screen());
    h.keys("U U").await;
    assert!(h.app.sheets.active().undo_mark() < mark, "refusals made undo states");
}

/// S-109: `F` groups by the decimals, so a session says when they changed after it.
#[tokio::test(flavor = "multi_thread")]
async fn a_session_notes_decimals_changed_after_a_freq() {
    let mut h = csv(b"x\n1.21\n1.22\n").await;
    h.ex("precision 1").await;
    h.keys("F").await;
    assert_eq!(h.app.sheets.active().view_plan().collect().unwrap().height(), 1);
    let Origin::Freq { parent, .. } = h.app.sheets.active().origin.clone() else {
        panic!("not a freq sheet");
    };
    h.app.sheets.find_by_id_mut(parent).unwrap().set_fmtstr("x", "").unwrap();
    let script = crate::session::script(h.app.sheets.iter(), None);
    assert!(script.contains("changed after this sheet was made"), "{script}");
}

/// `:setcol-format-enum` (S-101): a value shows as its text; the data stays.
#[tokio::test(flavor = "multi_thread")]
async fn format_enum_shows_texts_for_values() {
    let mut h = csv(b"id,level\na,1\nb,2\nc,3\nd,\n").await;
    let cell = |h: &Harness, row: usize| {
        let line = h.screen().lines().nth(1 + row).unwrap_or_default().to_string();
        line.split_whitespace().last().unwrap_or_default().to_string()
    };
    h.keys("l").await;
    h.ex("setcol-format-enum low").await;
    assert_eq!(status(&h), "setcol-format-enum: \"low\" isn't value=text");
    h.ex("setcol-format-enum 1=low 2=high").await;
    assert_eq!([cell(&h, 1), cell(&h, 2), cell(&h, 3)], ["low", "high", "3"], "{}", h.screen());
    assert_eq!(view_csv(&h), "id,level\na,1\nb,2\nc,3\nd,\n");
    // sort and copies use, and keep, the real value and the map
    h.keys("]").await;
    assert!(view_csv(&h).starts_with("id,level\nc,3\nb,2\n"), "{}", view_csv(&h));
    h.keys("U '").await;
    assert_eq!(h.current_column(), "level_frozen");
    assert_eq!(cell(&h, 2), "high", "{}", h.screen());
    h.keys("U g h l").await;
    // the columns sheet shows the map; decimals wait until it is cleared
    h.keys("C").await;
    assert!(h.screen().contains("1=low 2=high"), "{}", h.screen());
    h.keys("q").await;
    h.ex("precision 1").await;
    assert!(status(&h).contains("clear it first"), "{}", status(&h));
    h.ex("rename lvl").await;
    assert_eq!(cell(&h, 1), "low", "{}", h.screen());
    h.ex("setcol-format-enum").await;
    assert_eq!(status(&h), "lvl: default format");
    assert_eq!(cell(&h, 1), "1", "{}", h.screen());
    h.keys("U").await;
    assert_eq!(cell(&h, 1), "low", "{}", h.screen());
}
