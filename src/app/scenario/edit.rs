//! Edits, undo, clipboard, columns sheet, column builders.

use super::*;

#[tokio::test(flavor = "multi_thread")]
async fn prompt_line_editing_and_quoted_args() {
    let mut h = Harness::new(5).await;
    // type "ort -id", jump home, fix the typo, submit
    h.keys(":").await;
    for c in "ort -id".chars() {
        h.app.on_key(Key::from(KeyCode::Char(c)));
    }
    h.prompt("<Home>", "s").await;
    assert_eq!(first_cell(&h), "5");
    h.ex(r#"filter "name" ^name_[12]$"#).await;
    assert!(title(&h).contains("row 1/2"), "{}", title(&h));
}

#[tokio::test(flavor = "multi_thread")]
async fn derive_setcol_and_undo_redo() {
    let mut h = Harness::new(5).await;
    h.ex("derive dbl = amt * 2").await;
    let names = |h: &Harness| h.screen().lines().nth(1).unwrap().to_string();
    assert!(names(&h).contains("dbl"), "{}", h.screen());
    h.keys("U").await;
    assert!(!names(&h).contains("dbl"), "{}", h.screen());
    h.keys("R").await;
    assert!(names(&h).contains("dbl"), "{}", h.screen());
    h.ex("derive bad = nosuch + 1").await;
    assert!(status(&h).starts_with("derive:"), "{}", status(&h));
    // setcol on selected rows, type-checked
    h.prompt("s s 0 :", "setcol 42").await;
    assert_eq!(status(&h), "set id on 2 rows");
    let ids: Vec<_> = h
        .app
        .sheets
        .active()
        .view_plan()
        .collect()
        .unwrap()
        .column("id")
        .unwrap()
        .i64()
        .unwrap()
        .iter()
        .collect();
    assert_eq!(ids, [Some(42), Some(42), Some(3), Some(4), Some(5)]);
    h.ex("setcol abc").await;
    assert!(status(&h).contains("doesn't fit id"), "{}", status(&h));
    h.keys("U U").await; // undo setcol, then the second selection
    assert!(title(&h).contains("sel 1"), "{}", title(&h));
    assert_eq!(first_cell(&h), "1");
}

#[tokio::test(flavor = "multi_thread")]
async fn sql_describe_pivot_uniform_copy() {
    let mut h = Harness::new(5000).await;
    h.ex("sql SELECT grp, count(*) AS n FROM self GROUP BY grp ORDER BY grp").await;
    assert!(title(&h).contains("sql:") || title(&h).contains("row 1/7"), "{}", title(&h));
    assert!(title(&h).contains("row 1/7"), "{}", title(&h));
    // GROUP BY order isn't fixed by Polars: collected once so row ids hold
    let plan = h.app.sheets.active().plan.describe_plan().unwrap();
    assert!(plan.starts_with("DF "), "{plan}");
    h.keys("q I").await;
    assert!(title(&h).contains("describe") && title(&h).contains("row 1/4"), "{}", title(&h));
    let d = h.app.sheets.active().view_plan().collect().unwrap();
    assert_eq!(d.column("distinct").unwrap().get(2).unwrap().extract::<u64>(), Some(7)); // grp
    assert_eq!(d.column("max").unwrap().get(0).unwrap().get_str(), Some("5000")); // id
    h.keys("q l l W").await; // no key cols → one row, a column per grp value
    let p = h.app.sheets.active().view_plan().collect().unwrap();
    assert_eq!(p.shape(), (1, 7));
    h.keys("q h !").await; // key on name… then W on grp → 5000 rows
    h.keys("l W").await;
    assert!(title(&h).contains("row 1/5000"), "{}", title(&h));
    h.prompt("q :", "derive k = 1").await;
    h.ex("uniform").await;
    assert_eq!(status(&h), "hid 1 uniform columns");
    h.keys("g \"").await;
    assert!(title(&h).contains("copy of"), "{}", title(&h));
}

#[tokio::test(flavor = "multi_thread")]
async fn derive_over_the_filtered_column_recounts() {
    let mut h = csv(b"n\n1\n1\n2\n").await;
    h.prompt("g z |", "^1$").await;
    assert!(title(&h).contains("row 1/2"), "{}", title(&h));
    h.ex("derive n = n + 1").await;
    assert!(title(&h).contains("row 0/0"), "{}", title(&h));
}

/// S-21 A: `z/`, `z|`, `z\`, `:select`, `=`.
#[tokio::test(flavor = "multi_thread")]
async fn expression_keys_search_select_and_derive() {
    let mut h = csv(b"qty,price\n1,10\n5,2\n3,4\n").await;
    h.prompt("z /", "qty * price >= 12").await;
    assert_eq!(h.app.sheets.active().view.row_cursor, 2);
    h.keys("n").await; // the only match: wraps back to it
    assert_eq!(h.app.sheets.active().view.row_cursor, 2);

    h.prompt("z |", "qty > 1").await;
    assert_eq!(h.app.sheets.active().view.selected.len(), 2);
    h.prompt("z \\", "price = 2").await;
    assert_eq!(h.app.sheets.active().view.selected.len(), 1);
    let undo_depth = h.app.sheets.active().state.undo.depth();
    h.ex("select qty + 1").await;
    assert_eq!(h.app.sheets.active().state.undo.depth(), undo_depth); // no empty undo step
    assert!(h.app.toast.as_deref().unwrap_or("").contains("not a boolean"));
    assert_eq!(h.app.sheets.active().view.selected.len(), 1);

    h.prompt("=", "qty * price").await;
    assert!(h.app.sheets.active().has_column("qty * price"));
    h.prompt("=", "total = qty * price").await;
    assert!(h.app.sheets.active().has_column("total"));
    h.prompt("=", "qty = 5").await; // qty exists: the whole text is the expression
    let df = h.app.sheets.active().view_plan().collect().unwrap();
    assert_eq!(df.column("qty = 5").unwrap().dtype(), &DataType::Boolean);
    assert_eq!(df.column("qty").unwrap().dtype(), &DataType::Int64);
}

/// S-18 A: `y` `gy` `zy` `gzy` fill the register, typed, in view order.
#[tokio::test(flavor = "multi_thread")]
async fn copy_to_register_rows_and_cells() {
    let mut h = csv(b"id,x,note\n1,1.5,a\n2,,b\n3,0.5,c\n").await;
    h.keys("g y").await; // nothing selected
    assert_eq!(h.app.toast.as_deref(), Some("no rows selected"));
    assert!(h.app.registers.unnamed.is_none());

    h.keys("j y").await; // row 2: x is null
    let r = h.app.registers.unnamed.clone().unwrap();
    assert_eq!(r.kind, RegisterKind::Rows);
    assert_eq!(r.df.height(), 1);
    assert_eq!(r.df.column("x").unwrap().dtype(), &DataType::Float64);
    assert_eq!(r.df.column("x").unwrap().null_count(), 1);
    assert_eq!(h.app.toast.as_deref(), Some("copied 1 row"));

    // hidden columns stay in the register; selection in view order after a sort
    h.keys("g l -").await; // hide note
    h.keys("g h s j s").await; // select rows 2 and 3
    h.keys("]").await; // sort id desc: 3, 2, 1
    h.keys("g y").await;
    let r = h.app.registers.unnamed.clone().unwrap();
    assert_eq!(r.df.get_column_names(), ["id", "x", "note"]);
    let ids: Vec<i64> = r.df.column("id").unwrap().i64().unwrap().into_no_null_iter().collect();
    assert_eq!(ids, vec![3, 2]);
    assert_eq!(h.app.toast.as_deref(), Some("copied 2 rows"));

    h.keys("l g z y").await; // current column (x) of the selected rows
    let r = h.app.registers.unnamed.clone().unwrap();
    assert_eq!(r.kind, RegisterKind::Cells);
    assert_eq!(r.df.get_column_names(), ["x"]);
    assert_eq!(r.df.height(), 2);

    h.keys("g g z y").await; // cursor cell: x of id 3
    let r = h.app.registers.unnamed.clone().unwrap();
    assert_eq!(r.df.shape(), (1, 1));
    assert_eq!(r.df.column("x").unwrap().f64().unwrap().get(0), Some(0.5));
    assert_eq!(h.app.toast.as_deref(), Some("copied 1 cell"));

    // the register is per app: it survives opening and closing sheets
    h.keys("F q").await;
    assert_eq!(h.app.registers.unnamed.as_ref().unwrap().df.shape(), (1, 1));
}

#[tokio::test(flavor = "multi_thread")]
async fn syscopy_sends_tsv_and_lines_to_the_clipboard() {
    use crate::clipboard::Clipboard;
    let mut h = csv(b"id,x,note\n1,1.5,a\tb\n2,,c\n3,0.5,d\n").await;
    let Clipboard::Memory(sink) = h.app.clipboard.clone() else {
        panic!("tests must use the memory sink");
    };
    let sent = |n: usize| sink.lock().unwrap().get(n).cloned();
    h.keys("g Y").await;
    assert_eq!(h.app.toast.as_deref(), Some("no rows selected"));

    h.keys("Y").await; // header + row; tab inside a value as U+001F
    assert_eq!(sent(0).as_deref(), Some("id\tx\tnote\n1\t1.5\ta\u{1f}b\n"));
    assert_eq!(h.app.toast.as_deref(), Some("copied 1 row to clipboard"));
    assert!(h.app.registers.unnamed.is_none(), "Y leaves the register alone");

    h.keys("g l - g h s s").await; // hide note; select rows 1, 2
    h.keys("g Y").await; // visible columns only, null empty
    assert_eq!(sent(1).as_deref(), Some("id\tx\n1\t1.5\n2\t\n"));
    h.keys("l g z Y").await;
    assert_eq!(sent(2).as_deref(), Some("1.5\n\n"));
    assert_eq!(h.app.toast.as_deref(), Some("copied 2 cells to clipboard"));
    h.keys("g g z Y").await;
    assert_eq!(sent(3).as_deref(), Some("1.5"));

    let name = h.current_column();
    h.ex("syscopy-colname").await;
    assert_eq!(h.app.toast, Some(format!("copied {name} to clipboard")));
    assert_eq!(sink.lock().unwrap().last(), Some(&name));
    h.app.clipboard = Clipboard::Command(vec!["vdrs-no-such-clip-cmd".into()]);
    h.keys("Y").await;
    let toast = h.app.toast.clone().unwrap();
    assert!(toast.contains("vdrs-no-such-clip-cmd not found"), "{toast}");
}

#[tokio::test(flavor = "multi_thread")]
async fn edit_cell_prompt_undo_redo_and_types() {
    let mut h = csv(b"id,qty,price\n1,2,1.5\n2,3,2.0\n3,,4.0\n").await;
    h.keys("l e").await; // prefilled with the cell
    assert_eq!(h.app.prompt.input.as_ref().unwrap().1.text(), "2");
    h.prompt("<C-u>", "5").await;
    assert_eq!(view_csv(&h), "id,qty,price\n1,5,1.5\n2,3,2.0\n3,,4.0\n");
    assert_eq!((h.app.sheets.active().view.row_cursor, h.current_column()), (0, "qty".into()));

    h.keys("e <C-u> 9 <Esc>").await; // Esc changes nothing
    assert!(view_csv(&h).contains("1,5,1.5"));
    h.keys("U").await;
    assert!(view_csv(&h).contains("1,2,1.5"));
    h.keys("R").await;
    assert!(view_csv(&h).contains("1,5,1.5"));

    h.prompt("e <C-u>", "abc").await;
    assert_eq!(status(&h), r#""abc" doesn't fit qty (i64)"#);
    h.keys("j e <C-u> <CR>").await; // empty = null
    assert_eq!(view_csv(&h), "id,qty,price\n1,5,1.5\n2,,2.0\n3,,4.0\n");

    // the value must fit the column as displayed too: `#` on price
    h.keys("l #").await;
    h.ex("edit 2.5").await;
    assert!(status(&h).contains("doesn't fit price"), "{}", status(&h));
    h.ex("edit 7").await;
    assert!(view_csv(&h).contains("2,,7"), "{}", view_csv(&h));
}

#[tokio::test(flavor = "multi_thread")]
async fn edit_goes_before_derives_that_read_it_and_follows_its_row() {
    let mut h = csv(b"id,qty,price\n1,2,1.5\n2,3,2.0\n3,1,4.0\n").await;
    h.keys("g l :").await; // total goes after the cursor column
    h.type_("derive total = qty * price").await;
    h.keys("g h l e <C-u>").await; // qty of id 1
    h.type_("10").await;
    let v = view_csv(&h);
    assert!(v.contains("1,10,1.5,15.0"), "{v}");
    // the derived column itself: the cell is pinned
    h.prompt("g l e <C-u>", "0").await;
    assert!(view_csv(&h).contains("1,10,1.5,0.0"), "{}", view_csv(&h));
    // sort/filter later: the edit stays on its row
    h.keys("g h l ]").await; // qty desc
    assert!(view_csv(&h).starts_with("id,qty,price,total\n1,10,1.5,0.0\n"));
    h.keys("j :").await; // id 2 is second
    h.type_("edit 4").await;
    h.keys("[").await;
    assert_eq!(view_csv(&h), "id,qty,price,total\n3,1,4.0,4.0\n2,4,2.0,8.0\n1,10,1.5,0.0\n");
    // ge = setcol prompt on the selected rows
    h.prompt("g h s s g e", "7").await;
    assert!(view_csv(&h).starts_with("id,qty,price,total\n7,1,4.0,4.0\n7,4,2.0,8.0\n"));
}

/// S-18 F: `a` `ga` add blank rows after the cursor and move there; `p` `P`
/// paste copied rows; inserted rows keep their place under a sort.
#[tokio::test(flavor = "multi_thread")]
async fn add_and_paste_rows() {
    let mut h = csv(b"id,v\n1,a\n2,b\n3,c\n").await;
    h.keys("a").await;
    assert_eq!(view_csv(&h), "id,v\n1,a\n,\n2,b\n3,c\n");
    assert_eq!(h.app.sheets.active().view.row_cursor, 1);
    h.prompt("e", "7").await;
    h.prompt("g a", "2").await;
    assert_eq!(view_csv(&h), "id,v\n1,a\n7,\n,\n,\n2,b\n3,c\n");
    assert_eq!(h.app.sheets.active().view.row_cursor, 2);
    h.keys("U").await;
    assert_eq!(view_csv(&h), "id,v\n1,a\n7,\n2,b\n3,c\n");

    // sort, then clear it: the added row is back where it was put
    h.keys("]").await;
    assert!(view_csv(&h).starts_with("id,v\n7,\n3,c\n"), "{}", view_csv(&h));
    h.ex("unsort").await;
    assert_eq!(view_csv(&h), "id,v\n1,a\n7,\n2,b\n3,c\n");

    // p / P paste copied rows by column name
    h.keys("g g y").await;
    h.keys("G p").await;
    assert_eq!(status(&h), "pasted 1 row");
    assert_eq!(view_csv(&h), "id,v\n1,a\n7,\n2,b\n3,c\n1,a\n");
    h.keys("g g P").await;
    assert_eq!(view_csv(&h), "id,v\n1,a\n1,a\n7,\n2,b\n3,c\n1,a\n");
    h.keys("z y").await;
    h.keys("p").await;
    assert_eq!(status(&h), "p pastes rows: copy with y or gy");
}

/// `A`: a new empty sheet; add a row, type in it, save, reopen.
#[tokio::test(flavor = "multi_thread")]
async fn open_new_add_edit_save() {
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("x.csv");
    let mut h = csv(b"id\n1\n").await;
    h.keys("A").await;
    h.keys("a").await;
    h.prompt("e", "hello").await;
    h.keys("a").await;
    h.prompt("e", "world").await;
    assert_eq!(view_csv(&h), "A\nhello\nworld\n");
    h.ex(&format!("save {}", out.display())).await;
    assert_eq!(std::fs::read_to_string(&out).unwrap(), "A\nhello\nworld\n");
}

/// S-18 D: `zp` `gzp` paste copied cells, `zx` `gzx` cut them.
#[tokio::test(flavor = "multi_thread")]
async fn paste_and_cut_cells() {
    let mut h = csv(b"id,qty,note\n1,2,a\n2,3,b\n3,,c\n4,5,d\n").await;
    h.keys("l z p").await;
    assert_eq!(status(&h), "nothing copied");
    h.keys("y").await;
    h.keys("z p").await;
    assert_eq!(status(&h), "zp pastes cells: copy with zy or gzy");

    h.keys("z y").await;
    h.keys("j z p").await; // qty 2 into id 2
    assert_eq!(view_csv(&h), "id,qty,note\n1,2,a\n2,2,b\n3,,c\n4,5,d\n");
    h.keys("U").await;
    assert!(view_csv(&h).contains("2,3,b"));

    // gzp cycles the copied cells over the selected rows in view order
    h.keys("g g s s g z y").await; // copy qty of ids 1, 2: [2, 3]
    h.keys("g u g g j s s s h ]").await; // select ids 2..4; sort id desc
    h.keys("l g z p").await; // view order 4, 3, 2 gets 2, 3, 2
    assert_eq!(status(&h), "pasted into qty on 3 rows");
    h.keys("h [").await;
    assert_eq!(view_csv(&h), "id,qty,note\n1,2,a\n2,2,b\n3,3,c\n4,2,d\n");
    h.keys("U U h [").await; // undo the sort and the paste; sort asc again
    assert!(view_csv(&h).contains("2,3,b"), "{}", view_csv(&h));

    // a value that doesn't fit refuses the whole paste
    h.keys("g g l l z y").await;
    h.keys("h g z p").await; // note "a" into qty
    assert_eq!(status(&h), r#"paste: "a" doesn't fit qty (i64)"#);

    // zx: cell to the register, then null
    h.keys("g g z x").await;
    assert!(view_csv(&h).starts_with("id,qty,note\n1,,a\n"), "{}", view_csv(&h));
    let r = h.app.registers.unnamed.clone().unwrap();
    assert_eq!(r.df.column("qty").unwrap().i64().unwrap().get(0), Some(2));
    h.keys("g z x").await; // selected rows
    assert_eq!(h.app.registers.unnamed.as_ref().unwrap().df.height(), 3);
    assert_eq!(view_csv(&h), "id,qty,note\n1,,a\n2,,b\n3,,c\n4,,d\n");
    h.keys("U U").await;
    assert!(view_csv(&h).starts_with("id,qty,note\n1,2,a\n2,3,b\n"), "{}", view_csv(&h));

    // zd / gzd: empty without touching the register
    h.keys("g g z d").await;
    assert!(view_csv(&h).starts_with("id,qty,note\n1,,a\n"), "{}", view_csv(&h));
    assert_eq!(h.app.registers.unnamed.as_ref().unwrap().df.height(), 3);
    h.keys("g z d").await;
    assert_eq!(view_csv(&h), "id,qty,note\n1,,a\n2,,b\n3,,c\n4,,d\n");
}

/// S-18 E: `d` `gd` `x` `gx` delete rows; edits after a delete still hit
/// their rows; `U` brings rows back in place.
#[tokio::test(flavor = "multi_thread")]
async fn delete_and_cut_rows() {
    let mut h = csv(b"id,v\n1,a\n2,b\n3,c\n4,d\n5,e\n").await;
    h.keys("g d").await;
    assert_eq!(status(&h), "no rows selected");
    h.keys("j d").await; // id 2; the cursor stays on the row that moved up
    assert_eq!(view_csv(&h), "id,v\n1,a\n3,c\n4,d\n5,e\n");
    assert_eq!(status(&h), "deleted 1 row");
    assert_eq!(h.app.sheets.active().view.row_cursor, 1);
    h.keys("l e <C-u>").await; // id 3 now under the cursor
    h.type_("C").await;
    assert_eq!(view_csv(&h), "id,v\n1,a\n3,C\n4,d\n5,e\n");

    // gd on a sorted view drops the selection's rows and their selection
    h.keys("h ]").await;
    h.keys("g g s s").await; // id desc: 5, 4 selected
    h.keys("g d").await;
    assert_eq!(view_csv(&h), "id,v\n3,C\n1,a\n");
    assert!(h.app.sheets.active().view.selected.is_empty());
    h.keys("[").await;
    h.keys("g g x").await; // cut id 1 into the register
    let r = h.app.registers.unnamed.clone().unwrap();
    assert_eq!((r.kind, r.df.height()), (RegisterKind::Rows, 1));
    assert_eq!(view_csv(&h), "id,v\n3,C\n");

    // undo: x, [, gd (with its selection), then the edit stays
    h.keys("U").await;
    assert_eq!(view_csv(&h), "id,v\n1,a\n3,C\n");
    h.keys("U U").await;
    assert_eq!(view_csv(&h), "id,v\n5,e\n4,d\n3,C\n1,a\n");
    assert_eq!(h.app.sheets.active().view.selected.len(), 2);
    h.keys("g x").await;
    assert_eq!(h.app.registers.unnamed.as_ref().unwrap().df.height(), 2);
    assert_eq!(view_csv(&h), "id,v\n3,C\n1,a\n");
}

#[tokio::test(flavor = "multi_thread")]
async fn derived_sheets_refuse_edits_but_copy() {
    let mut h = csv(b"id,g\n1,a\n2,b\n3,a\n").await;
    h.keys("l F").await;
    for keys in ["e", "s g e", "g =", "z =", "z x", "g z x", "z d", "g z d", "d", "g d", "x", "g x"]
    {
        h.keys(keys).await;
        assert!(status(&h).starts_with("read-only: "), "{keys}: {}", status(&h));
        assert!(h.app.prompt.input.is_none());
    }
    h.ex("edit x").await;
    assert!(status(&h).contains("is derived from"), "{}", status(&h));
    h.ex("setcol x").await;
    assert!(status(&h).contains("read-only: "), "{}", status(&h));
    h.ex("setexpr 1").await;
    assert!(status(&h).contains("read-only: "), "{}", status(&h));
    assert!(h.app.sheets.active().state.steps.is_empty());
    h.keys("y").await;
    assert_eq!(status(&h), "copied 1 row");
}

#[tokio::test(flavor = "multi_thread")]
async fn quit_guard_asks_about_unsaved_edits() {
    let mut h = csv(b"id,g\n1,a\n2,b\n").await;
    h.prompt("l e <C-u>", "z").await;
    h.keys("F").await; // a child sheet has no edits: q just pops
    h.keys("q").await;
    assert_eq!(h.app.sheets.len(), 1);
    h.keys("q").await;
    let ask = format!("discard 1 edit to {}? y/N", h.app.sheets.active().name);
    assert!(status(&h).contains(&ask), "{}", status(&h));
    h.keys("n").await;
    assert_eq!(status(&h), "kept the edits");
    assert!(!h.app.quit);
    h.keys("g q").await;
    assert!(status(&h).contains("quit and discard 1 edit? y/N"), "{}", status(&h));
    h.keys("<Esc>").await;
    assert!(!h.app.quit);
    // saved: no question
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("out.csv");
    h.ex(&format!("save {}", out.display())).await;
    assert_eq!(std::fs::read_to_string(&out).unwrap(), "id,g\n1,z\n2,b\n");
    h.keys("q").await;
    assert!(h.app.quit);
}

#[tokio::test(flavor = "multi_thread")]
async fn quit_guard_y_and_bang_skip() {
    let mut h = csv(b"id\n1\n").await;
    h.prompt("e <C-u>", "2").await;
    h.keys("q y").await;
    assert!(h.app.quit);
    let mut h = csv(b"id\n1\n").await;
    h.ex("edit 2").await;
    h.ex("q!").await;
    assert!(h.app.quit);
}

#[tokio::test(flavor = "multi_thread")]
async fn quit_guard_sees_a_new_edit_after_save_and_undo() {
    let mut h = csv(b"id\n1\n2\n").await;
    let dir = tempfile::tempdir().unwrap();
    h.ex("edit 5").await;
    h.ex(&format!("save {}", dir.path().join("o.csv").display())).await;
    h.keys("U j :").await; // undo the saved edit, make another: same count, different edit
    h.type_("edit 6").await;
    assert_eq!(h.app.sheets.active().unsaved_edits(), 2);
    h.keys("q").await;
    assert!(status(&h).contains("discard 2 edits"), "{}", status(&h));
    // a job finishing meanwhile doesn't hide the question
    h.app.toast = Some("saved 2 rows".into());
    h.app.draw(&mut h.term).unwrap();
    assert!(status(&h).contains("discard 2 edits"), "{}", status(&h));
    h.keys("n").await;
    assert!(!h.app.quit);
}

#[tokio::test(flavor = "multi_thread")]
async fn filter_expr_shows_in_the_title_undoes_and_unfilters() {
    let mut h = csv(b"id,v\n1,10\n2,20\n3,30\n").await;
    h.ex("filter-expr v > 15").await;
    assert!(title(&h).contains("filter v > 15") && title(&h).contains("row 1/2"), "{}", title(&h));
    h.ex("filter-expr v || 'x'").await;
    assert!(status(&h).contains("not a boolean"), "{}", status(&h));
    assert!(title(&h).contains("row 1/2"), "{}", title(&h));
    h.keys("U").await;
    assert!(!title(&h).contains("filter") && title(&h).contains("row 1/3"), "{}", title(&h));
    h.ex("filter-expr v > 15").await;
    h.ex("unfilter").await;
    assert!(title(&h).contains("row 1/3"), "{}", title(&h));
}

/// S-18 G: a terminal paste fills the register (header or not, TSV or CSV)
/// and types into prompts; `zP` `gzP` write the pasted lines into cells,
/// adding rows past the end; one `U` undoes it.
#[tokio::test(flavor = "multi_thread")]
async fn terminal_paste_and_syspaste_cells() {
    let mut h = csv(b"id,v,w\n1,a,x\n2,b,y\n3,c,z\n").await;
    h.paste("v\tid\nq\t9\n").await;
    assert_eq!(status(&h), "clipboard: 1 row × 2 cols");
    h.keys("p").await;
    assert_eq!(view_csv(&h), "id,v,w\n1,a,x\n9,q,\n2,b,y\n3,c,z\n");
    h.keys("U").await;
    h.paste("\"5\",\"r, s\"\r\n").await; // CSV, no header: by position
    h.keys("G p").await;
    assert_eq!(view_csv(&h), "id,v,w\n1,a,x\n2,b,y\n3,c,z\n5,\"r, s\",\n");
    h.keys("U").await;
    h.paste("7\n8\n").await; // one column: cells for zp/gzp
    h.keys("g g z p").await;
    assert_eq!(view_csv(&h), "id,v,w\n7,a,x\n2,b,y\n3,c,z\n");
    h.keys("U").await;

    // zP: from the cursor cell, rightwards and down; past the end adds rows
    h.paste("m\tn\textra\no\n\tp\n").await;
    h.keys("j l z P").await;
    assert_eq!(status(&h), "pasted 5 cells");
    assert_eq!(view_csv(&h), "id,v,w\n1,a,x\n2,m,n\n3,o,z\n,\"\",p\n");
    h.keys("U").await;
    assert_eq!(view_csv(&h), "id,v,w\n1,a,x\n2,b,y\n3,c,z\n");

    // gzP: into the selected rows, in view order; a bad value refuses all
    h.paste("40\n10\n").await;
    h.keys("g g s j s h h g z P").await;
    assert_eq!(view_csv(&h), "id,v,w\n40,a,x\n2,b,y\n10,c,z\n");
    h.paste("11\nnope\n").await;
    h.keys("g z P").await;
    assert_eq!(status(&h), "paste: \"nope\" doesn't fit id (i64)");
    assert_eq!(view_csv(&h), "id,v,w\n40,a,x\n2,b,y\n10,c,z\n");

    // in a prompt: the first line is typed in
    h.keys("g g l /").await;
    h.paste("c\nignored").await;
    h.keys("<CR>").await;
    assert_eq!(h.app.sheets.active().view.row_cursor, 2);

    // with a paste command, zP reads its output in the background
    h.app.paste_cmd = Some(vec!["printf".into(), "z1\\tz2\\n".into()]);
    h.keys("z P").await;
    h.pump().await;
    assert_eq!(view_csv(&h), "id,v,w\n40,a,x\n2,b,y\n10,z1,z2\n");
}

/// S-20: a change after `U` keeps the undone branch; `:undotree` lists the
/// states and `Enter` goes back to one; `:earlier` / `:later` walk them.
#[tokio::test(flavor = "multi_thread")]
async fn undo_tree_keeps_branches() {
    let mut h = csv(b"id,v\n1,a\n2,b\n").await;
    h.prompt("l e <C-u>", "x").await; // state 1
    h.keys("U").await;
    h.keys("-").await; // state 2: hide v, a branch beside 1
    assert_eq!(view_csv(&h), "id\n1\n2\n");
    h.ex("undotree").await;
    h.pump().await;
    let screen = h.screen();
    for want in ["opened", "  edit v = x", "  hide v"] {
        assert!(screen.contains(want), "{want}\n{screen}");
    }
    assert_eq!(h.app.sheets.active().view.row_cursor, 2, "on the current state");
    h.keys("k <CR>").await; // state 1
    assert_eq!(status(&h), "at state 1");
    assert_eq!(view_csv(&h), "id,v\n1,x\n2,b\n");
    h.ex("later").await;
    assert_eq!(view_csv(&h), "id\n1\n2\n");
    h.ex("earlier 9").await;
    assert_eq!(view_csv(&h), "id,v\n1,a\n2,b\n");
    h.ex("earlier").await;
    assert_eq!(status(&h), "at the oldest state");
}

#[tokio::test(flavor = "multi_thread")]
async fn expand_and_contract_a_struct_column() {
    let mut tmp = tempfile::Builder::new().suffix(".jsonl").tempfile().unwrap();
    writeln!(
        tmp,
        r#"{{"id":1,"user":{{"name":"ann","geo":{{"lat":1.5,"lon":2}}}},"tags":["a","b"]}}"#
    )
    .unwrap();
    writeln!(tmp, r#"{{"id":2,"user":{{"name":"bob","geo":{{"lat":3.0,"lon":4}}}},"tags":[]}}"#)
        .unwrap();
    tmp.flush().unwrap();
    let loaded = crate::reader::open(tmp.path().as_os_str(), None).unwrap();
    let mut h = Harness::with_source(loaded, tmp).await;
    let header = |h: &Harness| h.screen().lines().nth(1).unwrap().to_string();
    assert!(h.screen().contains("{name: ann, geo: {…}}"), "{}", h.screen());
    assert!(h.screen().contains("[a, b] (2)"), "{}", h.screen());
    assert!(header(&h).contains("user struct"), "{}", header(&h));
    h.keys("l (").await;
    assert_eq!(h.current_column(), "user.name");
    assert!(header(&h).contains("user.geo") && !header(&h).contains("user "), "{}", header(&h));
    assert!(h.screen().contains("{lat: 1.5, lon: 2}"), "{}", h.screen());
    h.keys("l )").await; // from user.geo: back to user
    assert_eq!(h.current_column(), "user");
    assert!(!header(&h).contains("user.name"), "{}", header(&h));
    h.keys("U").await; // the fold undone
    assert_eq!(h.current_column(), "user.geo");
    h.keys("U").await; // and the expansion
    assert!(!header(&h).contains("user.name"), "{}", header(&h));
    h.prompt("z (", "2").await;
    assert!(header(&h).contains("user.geo.lat"), "{}", header(&h));
    h.keys("g (").await; // the list: a column per item, empty past the end
    assert_eq!(status(&h), "expanded 1 column");
    assert!(header(&h).contains("tags[1]"), "{}", header(&h));
    h.keys("g (").await;
    assert_eq!(status(&h), "expanded 0 columns");
    // `z)`: from user.geo.lat, two levels up; `g)`: every expansion one level
    h.keys("0 l").await;
    while h.current_column() != "user.geo.lat" {
        h.keys("l").await;
    }
    h.prompt("z )", "2").await;
    assert_eq!(h.current_column(), "user", "{}", header(&h));
    assert!(!header(&h).contains("user."), "{}", header(&h));
    h.keys("U").await;
    h.keys("g )").await;
    assert_eq!(status(&h), "contracted into 2 columns");
    assert!(header(&h).contains("tags") && !header(&h).contains("tags["), "{}", header(&h));
    assert!(header(&h).contains("user") && !header(&h).contains("user."), "{}", header(&h));
    h.keys("U").await;
    h.ex("contract 0").await;
    assert!(!header(&h).contains("user."), "{}", header(&h));
    h.keys("0").await;
    h.ex("contract").await;
    assert_eq!(status(&h), "id is not an expanded column");
}

#[tokio::test(flavor = "multi_thread")]
async fn unfurl_pushes_an_editable_sheet_of_items() {
    let mut tmp = tempfile::Builder::new().suffix(".jsonl").tempfile().unwrap();
    writeln!(tmp, r#"{{"id":1,"tags":["a","b"]}}"#).unwrap();
    writeln!(tmp, r#"{{"id":2,"tags":["a"]}}"#).unwrap();
    writeln!(tmp, r#"{{"id":3,"tags":[]}}"#).unwrap();
    tmp.flush().unwrap();
    let loaded = crate::reader::open(tmp.path().as_os_str(), None).unwrap();
    let mut h = Harness::with_source(loaded, tmp).await;
    h.keys("l z M").await;
    assert!(title(&h).contains("unfurl(tags)") && title(&h).contains("row 1/3"), "{}", title(&h));
    assert_eq!(h.current_column(), "tags_value");
    h.keys("F").await; // counts per tag
    assert_eq!(first_cell(&h), "a", "{}", h.screen());
    assert!(h.screen().contains(" 2 "), "{}", h.screen());
    h.keys("q e <C-u>").await; // its rows are its own (S-45 A)
    h.type_("z").await;
    assert_eq!(first_cell(&h), "1");
    assert!(view_csv(&h).contains("1,0,z\n"), "{}", view_csv(&h));
    h.keys("q y").await;
    assert!(title(&h).contains("row 1/3") && !title(&h).contains("unfurl"), "{}", title(&h));
    assert_eq!(h.current_column(), "tags");
}

/// S-42 C: under `unfurl_empty`, an empty list keeps its row, key and value empty.
#[tokio::test(flavor = "multi_thread")]
async fn unfurl_empty_keeps_empty_lists() {
    let mut tmp = tempfile::Builder::new().suffix(".jsonl").tempfile().unwrap();
    writeln!(tmp, r#"{{"id":1,"tags":["a","b"]}}"#).unwrap();
    writeln!(tmp, r#"{{"id":2,"tags":[]}}"#).unwrap();
    tmp.flush().unwrap();
    let loaded = crate::reader::open(tmp.path().as_os_str(), None).unwrap();
    let mut h = Harness::with_source(loaded, tmp).await;
    h.ex("set unfurl_empty true").await;
    h.keys("l z M").await;
    assert!(title(&h).contains("row 1/3"), "{}", title(&h));
    let last = h.screen().lines().nth(4).unwrap().to_string();
    assert!(last.trim_start().starts_with('2') && !last.contains('a'), "{}", h.screen());
}

#[tokio::test(flavor = "multi_thread")]
async fn columns_sheet_writes_back_to_its_sheet() {
    let mut h = Harness::new(5).await;
    let header = |h: &Harness| h.screen().lines().nth(1).unwrap().to_string();
    h.keys("l C").await; // cursor on `name`: the columns sheet starts on its row
    assert!(title(&h).contains("_columns") && title(&h).contains("row 2/4"), "{}", title(&h));
    assert!(h.screen().contains("name_1"), "{}", h.screen()); // the cursor row's value
    h.keys("d").await; // hide `name`
    h.keys("j s k g !").await; // key `grp`
    h.prompt("e <C-u>", "group").await; // rename it
    assert!(h.screen().contains("group"), "{}", h.screen());
    h.keys("q").await;
    let hd = header(&h);
    assert!(hd.trim_start().starts_with("group") && !hd.contains("name"), "{hd}");
    h.keys("C g g").await; // `group`, the key, comes first
    h.keys("U").await; // undoes the rename, on the sheet
    assert!(h.screen().lines().any(|l| l.starts_with("grp ")), "{}", h.screen());
    h.keys("<CR>").await; // freq of grp
    assert!(title(&h).contains("freq(grp)"), "{}", title(&h));
    h.keys("q g g s s l g e").await; // back on C: ge on `width` of grp, id hides both
    h.type_("0").await;
    h.keys("q").await;
    let hd = header(&h);
    assert!(!hd.contains("id") && !hd.contains("grp"), "{hd}");
    h.keys("g #").await;
    assert_eq!(status(&h), "only on the columns sheet (C)");
}

#[tokio::test(flavor = "multi_thread")]
async fn aggregators_add_freq_columns_and_memo() {
    let mut h = Harness::new(5).await;
    h.prompt("l +", "sum").await;
    assert!(status(&h).contains("name isn't numeric"), "{}", status(&h));
    h.prompt("l l +", "sum mean").await;
    h.prompt("z +", "sum").await;
    assert_eq!(status(&h), "amt_sum=22.5");
    h.keys("h F").await;
    let hd = h.screen().lines().nth(1).unwrap().to_string();
    assert!(hd.contains("amt_sum") && hd.contains("amt_mean") && !hd.contains("percent"), "{hd}");
    h.keys("q C").await;
    assert!(h.screen().contains("sum mean"), "{}", h.screen());
    h.keys("g +").await; // nothing selected: every visible non-key column
    h.type_("count").await;
    assert!(h.screen().contains("sum mean count"), "{}", h.screen());
    h.keys("q F").await;
    let hd = h.screen().lines().nth(1).unwrap().to_string();
    assert!(hd.contains("id_count") && hd.contains("amt_count"), "{hd}");
    h.keys("q U F").await; // the columns sheet's g+ is one undo step on the sheet
    let hd = h.screen().lines().nth(1).unwrap().to_string();
    assert!(hd.contains("amt_mean") && !hd.contains("id_count"), "{hd}");
}

#[tokio::test(flavor = "multi_thread")]
async fn all_columns_undo_touches_only_the_sheet_it_wrote() {
    let mut h = Harness::new(5).await;
    h.keys("F [").await; // a freq sheet with its own (sort) change
    // all_columns: hide the first sheet's first column; the last sheet is on top
    h.keys("g C g j k k k d").await;
    let hidden = |h: &Harness| {
        let s = h.app.sheets.iter().find(|s| !s.name.contains('(')).unwrap();
        s.view.hidden.len()
    };
    assert_eq!(hidden(&h), 1);
    h.keys("U").await;
    assert_eq!(hidden(&h), 0);
    let freq = h.app.sheets.iter().find(|s| s.name.starts_with("freq(")).unwrap();
    assert!(!freq.view.sort.is_empty(), "the freq sheet's sort stays");
    h.keys("R").await;
    assert_eq!(hidden(&h), 1);
    h.keys("U U").await;
    assert_eq!(status(&h), "nothing to undo");
}

#[tokio::test(flavor = "multi_thread")]
async fn rejected_or_columns_sheet_edits_leave_no_empty_undo_state() {
    let mut h = Harness::new(5).await;
    let depth = |h: &Harness| {
        let s = h.app.sheets.iter().find(|s| !s.name.contains("_columns"));
        s.unwrap().state.undo.depth()
    };
    h.prompt("l +", "sum").await; // name isn't numeric: refused
    assert_eq!(depth(&h), 0);
    h.prompt("l l +", "sum").await;
    assert_eq!(depth(&h), 1);
    h.keys("g g C").await;
    h.keys("l l l l e <C-u>").await; // `value` of the cursor column, `id`
    h.type_("9").await;
    assert_eq!(depth(&h), 2, "one state for one edit");
}

#[tokio::test(flavor = "multi_thread")]
async fn substitute_on_selection_new_column_and_read_only() {
    let mut h = csv(b"id,name\n1,a  \n2,b \n3,c\n").await;
    h.keys("l s").await; // rows 1 selected, cursor on row 2
    h.ex("s/ +$//").await;
    assert_eq!(status(&h), "replaced / +$/ in name on 1 selected rows");
    assert_eq!(view_csv(&h), "id,name\n1,a\n2,b \n3,c\n");
    h.keys("U").await;
    assert_eq!(view_csv(&h), "id,name\n1,a  \n2,b \n3,c\n");
    h.prompt("g u :", "s/ //g").await; // nothing selected: every row
    assert_eq!(view_csv(&h), "id,name\n1,a\n2,b\n3,c\n");
    h.prompt("*", "(.)/<\\1>").await;
    assert_eq!(status(&h), "added name_re");
    assert_eq!(view_csv(&h), "id,name,name_re\n1,a,<a>\n2,b,<b>\n3,c,<c>\n");
    h.keys("U").await; // one undo step for derive + replace
    assert_eq!(view_csv(&h), "id,name\n1,a\n2,b\n3,c\n");
    h.prompt("s g *", "b/B").await;
    assert_eq!(view_csv(&h), "id,name\n1,a\n2,B\n3,c\n");
    // gz*: text columns of the data; `~` on int `id` is a view cast, skipped
    h.prompt("h ~ l g z *", "[B2]/x").await;
    assert!(status(&h).starts_with("replaced in 1 columns"), "{}", status(&h));
    assert_eq!(view_csv(&h), "id,name\n1,a\n2,x\n3,c\n");
    h.keys("F *").await;
    assert!(status(&h).starts_with("read-only"), "{}", status(&h));
}

#[tokio::test(flavor = "multi_thread")]
async fn notes_on_key_columns_and_refused_on_derived_sheets() {
    let mut h = csv(b"id,name\n1,alpha\n2,beta\n").await;
    h.keys("! l j :").await; // key `id`
    h.type_("note by key").await;
    h.ex("notes").await;
    let t = csv_text(h.app.sheets.active(), b'|');
    assert!(t.contains("2|2|name|by key|false|"), "{t}");
    h.keys("q F z n").await;
    assert_eq!(status(&h), "notes: only on sheets read from a file");
}

/// S-44 A: a JSON line that isn't an object is an error row: `#ERR` in each
/// cell on screen, its own `#ERR` group in `F`, and `#ERR` cells on `:save`.
#[tokio::test(flavor = "multi_thread")]
async fn json_lines_error_row() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("bad.jsonl");
    std::fs::write(
        &path,
        "{\"k\": \"a\", \"n\": 1}\n{\"k\": \"a\", oops}\n# note\n{\"k\": \"b\", \"n\": 2}\n",
    )
    .unwrap();
    let mut h = Harness::new(5).await;
    h.ex(&format!("open {}", path.display())).await;
    assert!(title(&h).contains("row 1/3"), "{}", title(&h));
    assert!(h.screen().contains("#ERR"), "{}", h.screen());
    let out = dir.path().join("out.csv");
    h.ex(&format!("save {}", out.display())).await;
    assert_eq!(std::fs::read_to_string(&out).unwrap(), "k,n,\"\"\na,1,\n#ERR,#ERR,#ERR\nb,2,\n");
    h.keys("F").await;
    assert!(view_csv(&h).contains("#ERR,1,"), "{}", view_csv(&h));
}

/// S-45: a join takes edits. A cell edit shows on every join row with the
/// same source row and goes back to the source sheet (one undo step there);
/// a pivot keeps its edits; freq stays read-only.
#[tokio::test(flavor = "multi_thread")]
async fn edits_on_a_join_write_back() {
    let dir = tempfile::tempdir().unwrap();
    let other = dir.path().join("o.csv");
    std::fs::write(&other, "id,w\n1,x\n1,y\n2,z\n").unwrap();
    let mut h = csv(b"id,v\n1,a\n2,b\n").await;
    h.ex(&format!("join {} id inner", other.display())).await;
    assert_eq!(view_csv(&h), "id,v,w\n1,a,x\n1,a,y\n2,b,z\n");
    h.prompt("l e <C-u>", "A").await;
    assert_eq!(view_csv(&h), "id,v,w\n1,A,x\n1,A,y\n2,b,z\n");
    h.ex("export out.py").await;
    assert!(status(&h).contains("was edited"), "{}", status(&h));
    h.keys("q").await; // its edits are the join's own too: asks
    assert!(status(&h).starts_with("discard 1 edit"), "{}", status(&h));
    h.keys("y").await;
    assert_eq!(view_csv(&h), "id,v\n1,A\n2,b\n");
    h.keys("U").await;
    assert_eq!(view_csv(&h), "id,v\n1,a\n2,b\n");
    h.keys("l F e").await;
    assert!(status(&h).starts_with("read-only"), "{}", status(&h));
}

/// S-91: a column that names no rows (`:addcol-aggregate`) goes on a melted
/// sheet's plan without copying its rows: `:export` writes it and a refresh
/// keeps it. A cell edit then copies the rows, and `:export` refuses.
#[tokio::test(flavor = "multi_thread")]
async fn row_free_column_on_a_derived_sheet_exports() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = csv(b"g,a,b\nx,1,2\ny,3,5\n").await;
    h.keys("! M").await;
    h.ex("addcol-aggregate sum:2 col=Value by=Variable order=g name=s").await;
    let s = h.app.sheets.active();
    assert!(s.state.memory_base.is_none(), "{}", status(&h));
    let csv_of = |h: &Harness| {
        let mut rows: Vec<String> = view_csv(h).lines().map(String::from).collect();
        rows.sort();
        rows.join("\n")
    };
    let want = "g,Variable,Value,s\nx,a,1,1\nx,b,2,2\ny,a,3,4\ny,b,5,7";
    assert_eq!(csv_of(&h), want);
    let out = dir.path().join("out.py");
    h.ex(&format!("export {}", out.display())).await;
    assert!(std::fs::read_to_string(&out).unwrap().contains("rolling_sum(2"), "{}", status(&h));
    h.keys("<C-r>").await;
    assert_eq!(csv_of(&h), want);
    h.prompt("e <C-u>", "9").await;
    h.ex(&format!("export {}", out.display())).await;
    assert!(status(&h).contains("was edited"), "{}", status(&h));
}

/// Whether `:export` and a session both hold the active sheet. They agree.
async fn replays(h: &mut Harness) -> bool {
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("out.py");
    h.ex(&format!("export {}", out.display())).await;
    let session = crate::session::script(h.app.sheets.iter(), None);
    let noted = session.contains("not saved: an edited sheet");
    assert_eq!(out.exists(), !noted, "{}\n{session}", status(h));
    assert_eq!(status(h).contains("was edited"), noted, "{}", status(h));
    !noted
}

/// A melted sheet counts as edited only while its edits are there (#37).
#[tokio::test(flavor = "multi_thread")]
async fn a_melt_without_its_edits_replays_again() {
    let plain = "id,Variable,Value\n1,a,10\n1,b,20\n2,a,30\n2,b,40\n";
    let edited = plain.replace("10", "9");
    let mut h = csv(b"id,a,b\n1,10,20\n2,30,40\n").await;
    h.ex("melt a,b index=id").await;
    assert_eq!(view_csv(&h), plain);
    h.prompt("l l e <C-u>", "9").await;
    assert_eq!(view_csv(&h), edited);
    assert!(!replays(&mut h).await);

    h.keys("U").await;
    assert_eq!(view_csv(&h), plain);
    assert!(replays(&mut h).await, "after undo");
    h.keys("R").await;
    assert_eq!(view_csv(&h), edited);
    assert!(!replays(&mut h).await, "after redo");

    h.ex("refresh").await;
    assert_eq!(view_csv(&h), plain);
    assert!(replays(&mut h).await, "after refresh");
    h.keys("U").await;
    assert_eq!(view_csv(&h), edited);
    assert!(!replays(&mut h).await, "after the refresh is undone");
}

/// Undo of a melt's first edit brings back the steps made before it, which
/// the copy holds as rows (#37).
#[tokio::test(flavor = "multi_thread")]
async fn a_melt_keeps_its_steps_when_its_edit_is_undone() {
    let mut h = csv(b"id,a,b\n1,10,20\n2,30,40\n").await;
    h.ex("melt a,b index=id").await;
    h.ex("derive d = Value * 2").await;
    let derived = view_csv(&h);
    h.ex("cursor 1 Value").await;
    h.ex("1 setcol 9").await;
    h.keys("U").await;
    assert_eq!(view_csv(&h), derived);
    assert!(replays(&mut h).await);
    let session = crate::session::script(h.app.sheets.iter(), None);
    assert!(session.contains("derive"), "{session}");
    h.keys("U").await;
    assert_eq!(view_csv(&h), "id,Variable,Value\n1,a,10\n1,b,20\n2,a,30\n2,b,40\n");
}

/// A refresh of an edited melt drops the edit and keeps the step made before
/// it, which the copy holds as rows (#37).
#[tokio::test(flavor = "multi_thread")]
async fn a_refreshed_melt_keeps_the_steps_before_its_edit() {
    let mut h = csv(b"id,a,b\n1,10,20\n2,30,40\n").await;
    h.ex("melt a,b index=id").await;
    h.ex("derive d = Value * 2").await;
    let derived = view_csv(&h);
    h.ex("cursor 1 Value").await;
    h.ex("1 setcol 9").await;
    let edited = view_csv(&h);
    h.ex("refresh").await;
    assert_eq!(view_csv(&h), derived);
    assert!(replays(&mut h).await);
    let session = crate::session::script(h.app.sheets.iter(), None);
    assert!(session.contains("derive"), "{session}");
    h.keys("U").await;
    assert_eq!(view_csv(&h), edited);
    assert!(!replays(&mut h).await);
}

/// A melt saved over the file it comes from keeps its own rows, never edited
/// or with its edit undone (#37).
#[tokio::test(flavor = "multi_thread")]
async fn a_melt_saved_over_its_source_keeps_its_rows() {
    for undone in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("t.csv");
        std::fs::write(&path, "id,a,b\n1,10,20\n2,30,40\n").unwrap();
        let mut h = Harness::new(5).await;
        h.ex(&format!("open {}", path.display())).await;
        h.ex("melt a,b index=id").await;
        let melt = view_csv(&h);
        if undone {
            h.ex("cursor 1 Value").await;
            h.ex("1 setcol 9").await;
            h.keys("U").await;
        }
        h.ex(&format!("save {}", path.display())).await;
        h.keys("y").await;
        assert_eq!(std::fs::read_to_string(&path).unwrap(), melt, "{}", status(&h));
        assert_eq!(view_csv(&h), melt, "undone: {undone}");
        assert!(h.app.sheets.active().state.memory_base.is_none(), "undone: {undone}");
    }
}

/// Each branch of the undo tree edits its own copy of a melt's rows: an edit
/// after `:earlier` keeps the column that only the first copy has (#37).
#[tokio::test(flavor = "multi_thread")]
async fn an_edit_after_earlier_stays_on_its_copy() {
    let mut h = csv(b"id,a,b\n1,10,20\n2,30,40\n").await;
    h.ex("melt a,b index=id").await;
    h.ex("derive d = Value * 2").await;
    h.ex("cursor 1 Value").await;
    h.ex("1 setcol 9").await;
    let first = view_csv(&h);
    h.keys("U U").await;
    h.ex("cursor 1 Value").await;
    h.ex("2 setcol 8").await;
    assert_eq!(view_csv(&h), "id,Variable,Value\n1,a,10\n1,b,8\n2,a,30\n2,b,40\n");
    h.ex("earlier").await;
    assert_eq!(view_csv(&h), first);
    h.ex("3 setcol 7").await;
    let want = "id,d,Variable,Value\n1,20,a,9\n1,40,b,20\n2,60,a,7\n2,80,b,40\n";
    assert_eq!(view_csv(&h), want, "{}", status(&h));
}

/// A join's edits still reach its source sheet after undo and redo, on a
/// first copy and on a second one (#37).
#[tokio::test(flavor = "multi_thread")]
async fn a_join_writes_back_after_undo_and_redo() {
    let dir = tempfile::tempdir().unwrap();
    let other = dir.path().join("o.csv");
    std::fs::write(&other, "id,w\n1,x\n2,z\n").unwrap();
    let mut h = csv(b"id,v\n1,a\n2,b\n").await;
    h.ex(&format!("join {} id inner", other.display())).await;
    h.prompt("l e <C-u>", "A").await;
    h.keys("U R j").await;
    h.prompt("e <C-u>", "B").await;
    assert_eq!(view_csv(&h), "id,v,w\n1,A,x\n2,B,z\n");
    h.keys("U U j").await; // undo moves the cursor back too
    h.prompt("e <C-u>", "C").await;
    h.keys("q y").await;
    assert_eq!(view_csv(&h), "id,v\n1,A\n2,C\n");
}

/// `:qa!` and `:quit!` quit without asking about unsaved edits.
#[tokio::test(flavor = "multi_thread")]
async fn force_quit_skips_the_quit_guard() {
    for cmd in ["qa!", "quit!"] {
        let mut h = csv(b"id\n1\n").await;
        h.ex("edit 2").await;
        h.ex(cmd).await;
        assert!(h.app.quit, ":{cmd}");
    }
}

/// S-68: `z=` sets only the cursor cell, from its own row; `U` undoes it.
#[tokio::test(flavor = "multi_thread")]
async fn setcell_expr_sets_the_cursor_cell_from_its_row() {
    let mut h = csv(b"qty,total\n2,0\n3,0\n").await;
    h.keys("j l").await;
    h.prompt("z =", "qty * 10").await;
    assert_eq!(view_csv(&h), "qty,total\n2,0\n3,30\n", "{}", status(&h));
    h.prompt("z =", "nosuchcol + 1").await;
    assert!(status(&h).starts_with("setcell-expr: "), "{}", status(&h));
    h.keys("U").await;
    assert_eq!(view_csv(&h), "qty,total\n2,0\n3,0\n");
}

/// S-69: `zU` undoes a `|` select and opens `|` again with the old regex.
#[tokio::test(flavor = "multi_thread")]
async fn undo_redo_input_reopens_the_prompt_with_its_text() {
    let mut h = csv(b"k\napple\nbanana\napricot\n").await;
    h.prompt("|", "^b").await; // typo: meant ^ap
    assert_eq!(h.app.sheets.active().view.selected.len(), 1);
    h.keys("z U").await;
    assert!(h.app.sheets.active().view.selected.is_empty());
    assert_eq!(h.app.prompt.input.as_ref().map(|(_, l)| l.text()), Some("^b"));
    h.keys("<C-u>").await;
    h.type_("^ap").await;
    assert_eq!(h.app.sheets.active().view.selected.len(), 2);
    h.keys("g u z U").await; // the last change was gu, not a prompt
    assert!(h.app.prompt.input.is_none());
    assert_eq!(status(&h), "no input to edit: the change didn't come from a prompt");
    // a search changes nothing: `zU` after a later key change finds no prompt
    h.prompt("/", "apple").await;
    h.keys("s z U").await;
    assert!(h.app.prompt.input.is_none());
}

/// S-70: `setcol-fake` fills the selected rows, equal values with equal
/// fakes; `:fake-mask` needs `fake_seed`, then repeats across runs.
#[tokio::test(flavor = "multi_thread")]
async fn setcol_fake_and_fake_mask() {
    let mut h = csv(b"who,n\nann,1\nbob,2\nann,3\n,4\n").await;
    h.ex("fake-mask name").await;
    assert!(status(&h).starts_with("fake-mask: set fake_seed first"), "{}", status(&h));
    h.ex("setcol-fake name").await;
    assert_eq!(status(&h), "fake: no rows selected");
    h.keys("g s").await;
    h.ex("setcol-fake nosuch").await;
    assert!(status(&h).starts_with("fake: no kind \"nosuch\""), "{}", status(&h));
    h.ex("setcol-fake name").await;
    assert_eq!(status(&h), "who: 4 fake values");
    let cells = |h: &Harness| -> Vec<String> {
        view_csv(h).lines().skip(1).map(|l| l.rsplit_once(',').unwrap().0.to_string()).collect()
    };
    let faked = cells(&h);
    assert_eq!(faked[0], faked[2]);
    assert_ne!(faked[0], "ann");
    assert_eq!(faked[3], "");
    h.keys("U").await;
    assert_eq!(cells(&h), ["ann", "bob", "ann", ""]);
    h.ex("set fake_seed s1").await;
    h.ex("fake-mask city").await;
    let once = cells(&h);
    h.keys("U").await;
    h.ex("fake-mask city").await;
    assert_eq!(cells(&h), once);
    h.ex("setcol-fake int").await; // an int into a text column: its text
    assert!(cells(&h)[1].parse::<i64>().is_ok(), "{:?}", cells(&h));
}

/// S-70: fakes replace base values: selected rows the filter hides and
/// cells a view cast shows empty get them too; `:fake-mask` masks every row.
#[tokio::test(flavor = "multi_thread")]
async fn fakes_reach_hidden_rows_and_uncast_text() {
    let mut h = csv(b"v,k\n1,a\nabc,b\n3,a\n").await;
    h.keys("# g s").await; // v as int: `abc` shows empty
    h.ex("filter-expr k = 'a'").await; // hides the abc row
    let ints = |h: &Harness| {
        let base = h.app.sheets.active().base_texts("v", None).unwrap().1;
        assert_eq!(base.len(), 3);
        base.iter().all(|t| t.as_deref().is_some_and(|t| t.parse::<i64>().is_ok()))
    };
    h.ex("setcol-fake int").await;
    assert!(ints(&h), "{}", status(&h));
    h.keys("U").await;
    assert!(!ints(&h));
    h.ex("set fake_seed s").await;
    h.keys("g u").await;
    h.ex("fake-mask int").await;
    assert!(ints(&h), "{}", status(&h));
}

/// S-101: `g Ctrl+O` asks for a format and opens the selected rows in
/// `$EDITOR` (the test plays the editor); only the changed cells are set, in
/// one undo step.
#[tokio::test(flavor = "multi_thread")]
async fn sysedit_selected_edits_the_rows_in_the_editor() {
    let mut h = csv(b"id,name,price,zip\n1,a,1.5,007\n2,b,2.0,010\n3,c,,x\n4,d,4.0,\n").await;
    h.keys("g <C-o>").await;
    assert_eq!(status(&h), "no rows selected");
    h.keys("s j s s ] g <C-o>").await;
    assert!(h.screen().contains("sysedit-selected tsv"), "{}", h.screen());
    h.keys("<CR>").await;
    // in view order, sorted descending by id
    let mut edit = h.rows_edit().expect("the editor opens");
    let text = std::fs::read_to_string(&edit.file.path).unwrap();
    assert_eq!(text, "id\tname\tprice\tzip\n4\td\t4\t\n3\tc\t\tx\n1\ta\t1.5\t007\n");
    // a changed text, a number, a null filled, a cell emptied; the other
    // zips keep their zeros though the column now reads as numbers
    let new = "id\tname\tprice\tzip\n4\tD\t4\t\n3\tc\t3\t012\n1\t\t1.5\t007\n";
    std::fs::write(&edit.file.path, new).unwrap();
    let file = edit.file.path.to_path_buf();
    h.app.sysedit_rows_done(edit);
    h.pump().await;
    assert_eq!(status(&h), "4 cells changed");
    assert!(!file.exists(), "the file goes with the edit");
    let want = "id,name,price,zip\n4,D,4.0,\n3,c,3.0,012\n2,b,2.0,010\n1,,1.5,007\n";
    assert_eq!(view_csv(&h), want);
    h.keys("U").await;
    let sorted = "id,name,price,zip\n4,d,4.0,\n3,c,,x\n2,b,2.0,010\n1,a,1.5,007\n";
    assert_eq!(view_csv(&h), sorted, "one undo step");

    // nothing changed; another number of rows; a value that doesn't fit
    for (new, says) in [
        (None, "no cells changed"),
        (Some("id\tname\n4\tX\n"), "the file has 1 rows, not 3; nothing changed"),
        (Some("name\tid\nX\t4\nc\tno\na\t1\n"), "\"no\" doesn't fit id"),
    ] {
        h.ex("sysedit-selected tsv").await;
        edit = h.rows_edit().unwrap();
        if let Some(new) = new {
            std::fs::write(&edit.file.path, new).unwrap();
        }
        h.app.sysedit_rows_done(edit);
        h.pump().await;
        assert!(status(&h).contains(says), "{}", status(&h));
        assert_eq!(view_csv(&h), sorted);
    }
}

/// S-101: each format of `:sysedit-selected` gives back unchanged rows as
/// they were, and hidden columns stay out of the file.
#[tokio::test(flavor = "multi_thread")]
async fn sysedit_selected_reads_each_format_back() {
    let rows = b"n,text,when,hid\n1.50,\" a,\"\"b\"\"\",2024-01-02,h\n2,\"x\ty\",,h\n";
    let mut h = csv(rows).await;
    h.prompt("c", "^hid$").await;
    h.keys("- g s").await;
    let start = view_csv(&h);
    for format in crate::sheet::EDIT_FORMATS {
        h.ex(&format!("sysedit-selected {format}")).await;
        let edit = h.rows_edit().unwrap_or_else(|| panic!("{format}: {}", status(&h)));
        let text = std::fs::read_to_string(&edit.file.path).unwrap();
        assert!(!text.contains("hid"), "{format}: {text}");
        h.app.sysedit_rows_done(edit);
        h.pump().await;
        assert_eq!(status(&h), "no cells changed", "{format}");
        h.ex(&format!("sysedit-selected {format}")).await;
        let edit = h.rows_edit().unwrap();
        std::fs::write(&edit.file.path, text.replace("2024-01-02", "2024-01-05")).unwrap();
        h.app.sysedit_rows_done(edit);
        h.pump().await;
        assert_eq!(status(&h), "1 cell changed", "{format}");
        assert_eq!(view_csv(&h), start.replace("2024-01-02", "2024-01-05"), "{format}");
        h.keys("U").await;
        assert_eq!(view_csv(&h), start, "{format}");
    }
    h.ex("sysedit-selected xlsx").await;
    assert!(status(&h).contains(":sysedit-selected <tsv|csv"), "{}", status(&h));
    // a frequency table can't be edited
    h.keys("F s g <C-o>").await;
    assert!(status(&h).starts_with("read-only: freq("), "{}", status(&h));
}

/// S-78 §1: `Ctrl+O` opens the cursor cell in `$EDITOR` (the test plays
/// the editor); a changed text, trailing newlines trimmed, edits the cell
/// and undoes; the same text changes nothing.
#[tokio::test(flavor = "multi_thread")]
async fn sysedit_cell_edits_the_cell_in_the_editor() {
    let mut h = csv(b"name,note\na,short\nb,\n").await;
    h.keys("l <C-o>").await;
    let edit = h.cell_edit().expect("Ctrl+O asks for the editor");
    assert_eq!(std::fs::read_to_string(&edit.file).unwrap(), "short");
    std::fs::write(&edit.file, "long\nline two\n\n").unwrap();
    h.app.sysedit_done(edit);
    h.pump().await;
    assert_eq!(view_csv(&h), "name,note\na,\"long\nline two\"\nb,\n");
    h.keys("U").await;
    assert_eq!(view_csv(&h), "name,note\na,short\nb,\n");
    // a null cell opens empty; saved as it was, nothing changes
    h.keys("j <C-o>").await;
    let edit = h.cell_edit().unwrap();
    let file = edit.file.to_path_buf();
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "");
    std::fs::write(&file, "\n").unwrap();
    h.app.sysedit_done(edit);
    h.pump().await;
    assert!(!file.exists(), "the file goes with the edit");
    assert_eq!(view_csv(&h), "name,note\na,short\nb,\n");
    h.keys("U").await; // nothing to undo but the first edit's undo
    assert_eq!(view_csv(&h), "name,note\na,short\nb,\n");
    // a file gone before the editor closed: said, the cell kept
    h.keys("k <C-o>").await;
    let edit = h.cell_edit().unwrap();
    std::fs::remove_file(&edit.file).unwrap();
    h.app.sysedit_done(edit);
    h.pump().await;
    assert!(status(&h).starts_with("sysedit-cell: "), "{}", status(&h));
    assert_eq!(view_csv(&h), "name,note\na,short\nb,\n");
    // a sheet that can't be edited says so
    h.keys("F <C-o>").await;
    assert!(h.app.terminal_requests.is_empty());
    assert!(status(&h).starts_with("read-only: freq(note)"), "{}", status(&h));
}

/// A refused `setcol` (no rows selected) leaves a derived sheet's steps as
/// they were, so a session still replays its rename.
#[tokio::test(flavor = "multi_thread")]
async fn refused_setcol_keeps_the_steps() {
    let mut h = csv(b"k,n\na,1\nb,2\n").await;
    h.ex("melt").await;
    h.ex("cursor 1 Value").await;
    h.ex("rename v").await;
    h.ex("setcol 0").await;
    let steps = &h.app.sheets.active().state.steps;
    assert!(steps.iter().any(|s| matches!(s, crate::sheet::PlanStep::Rename { .. })), "{steps:?}");
}

/// B17: a huge count adds nothing and says why, instead of exhausting memory.
#[tokio::test(flavor = "multi_thread")]
async fn huge_counts_are_refused() {
    let mut h = csv(b"a\n1\n").await;
    h.prompt("g a", "99999999999").await;
    assert_eq!(status(&h), "add rows: at most 1,000,000 at once");
    h.ex("addcol-bulk 99999999999").await;
    assert_eq!(status(&h), "addcol-bulk: add columns: at most 1000 at once");
    assert_eq!(view_csv(&h), "a\n1\n");
}

/// Two edits of a list column merge into one patch of list cells: Polars must
/// not read it as a pattern per row.
#[tokio::test(flavor = "multi_thread")]
async fn list_cells_take_two_edits() {
    let mut h = csv(b"a\n1\n2\n3\n").await;
    h.ex("addcol-window 0 1").await;
    h.keys("l s s").await; // rows 1 and 2
    h.ex("setcol 7").await;
    h.ex("setcol 8").await;
    let t = csv_text(h.app.sheets.active(), b'|');
    assert_eq!(t, "a|a_window\n1|[8]\n2|[8]\n3|[3]\n", "{}", status(&h));
}

/// `:lookup` of a list column: the same patch shape as two merged edits.
#[tokio::test(flavor = "multi_thread")]
async fn lookup_of_a_list_column() {
    let mut h = csv(b"id\n2\n1\n9\n").await;
    let mut other = tempfile::Builder::new().suffix(".jsonl").tempfile().unwrap();
    other.write_all(b"{\"id\":1,\"v\":[1,2]}\n{\"id\":2,\"v\":[3]}\n").unwrap();
    h.ex(&format!("lookup {} id v", other.path().display())).await;
    let t = csv_text(h.app.sheets.active(), b'|');
    assert_eq!(t, "id|v\n2|[3]\n1|[1, 2]\n9|\n", "{}", status(&h));
}

/// S-107: a second request for the terminal waits for the first.
#[tokio::test(flavor = "multi_thread")]
async fn two_terminal_requests_run_in_order() {
    let mut h = csv(b"a\n1\n").await;
    h.keys("<C-o> <C-o>").await;
    for (request, text) in h.app.terminal_requests.iter().zip(["2", "3"]) {
        let TerminalRequest::EditCell(edit) = request else { panic!("not a cell edit") };
        std::fs::write(&edit.file, text).unwrap();
    }
    assert!(h.app.run_terminal_requests(&mut h.term));
    h.pump().await;
    assert_eq!(view_csv(&h), "a\n3\n");
    h.keys("U").await;
    assert_eq!(view_csv(&h), "a\n2\n");
    assert!(!h.app.run_terminal_requests(&mut h.term), "each runs once");
}
