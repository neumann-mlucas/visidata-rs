//! Memos (S-101).

use super::*;

/// `Alt+M` stores the typed cell; expressions read it by name, and hold the
/// value: a later change of the memo leaves the column as it is.
#[tokio::test(flavor = "multi_thread")]
async fn a_memo_is_a_value_in_expressions() {
    let mut h = csv(b"item,price,when\na,1.5,2024-01-02\nb,-2.0,2024-01-05\nit's,4.0,\n").await;
    h.prompt("c", "^price$").await;
    h.keys("j <A-m>").await;
    assert!(h.screen().contains("memo-cell"), "{}", h.screen());
    h.type_("rate").await;
    assert_eq!(status(&h), "memo rate = -2.0");
    // the preview reads it too
    h.keys("=").await;
    h.type_no_enter("x = price - rate").await;
    assert!(h.screen().contains("→ 0.0, 6.0"), "{}", h.screen());
    h.keys("<CR>").await;
    let with_x = "item,price,x,when\na,1.5,3.5,2024-01-02\nb,-2.0,0.0,2024-01-05\nit's,4.0,6.0,\n";
    assert_eq!(view_csv(&h), with_x);
    h.keys("j").await;
    h.prompt("c", "^price$").await;
    h.ex("memo-cell rate").await;
    assert_eq!(status(&h), "memo rate = 4.0");
    assert_eq!(view_csv(&h), with_x, "the column keeps the old value");
    // text with a quote, a date; a name with a blank takes quotes
    h.prompt("c", "^item$").await;
    h.ex("memo-cell the item").await;
    h.ex("select item = \"the item\"").await;
    assert_eq!(h.app.sheets.active().view.selected.len(), 1, "{}", status(&h));
    h.prompt("c", "^when$").await;
    h.keys("k").await;
    h.ex("memo-cell day").await;
    h.ex("filter-expr \"when\" < day").await;
    assert_eq!(view_csv(&h), "item,price,x,when\na,1.5,3.5,2024-01-02\n", "{}", status(&h));
}

/// A column wins over a memo of its name; a memo works in the other
/// expression commands, ranges and `z/` too.
#[tokio::test(flavor = "multi_thread")]
async fn a_column_wins_over_a_memo() {
    let mut h = csv(b"n,m\n1,10\n2,20\n3,30\n").await;
    h.keys("j").await;
    h.ex("memo-cell m").await;
    h.ex("memo-cell k").await;
    h.ex("derive a = m * k").await;
    assert_eq!(view_csv(&h), "n,a,m\n1,20,10\n2,40,20\n3,60,30\n", "{}", status(&h));
    // the range sets `a` in two rows; `a` in the first reads the edited `m`
    h.ex("2,3 setexpr n * k").await;
    h.prompt("c", "^m$").await;
    h.keys("g g").await;
    h.keys("z =").await;
    h.type_("k").await;
    assert_eq!(view_csv(&h), "n,a,m\n1,4,2\n2,4,20\n3,6,30\n", "{}", status(&h));
    h.prompt("z /", "n = k + 1").await;
    assert_eq!(h.app.sheets.active().view.row_cursor, 2, "{}", status(&h));
    h.ex("select n = nope").await;
    assert!(status(&h).contains("no column nope"), "{}", status(&h));
}

/// The memos sheet: `e` changes a value or a name, `d` removes a memo.
#[tokio::test(flavor = "multi_thread")]
async fn the_memos_sheet_edits_memos() {
    let mut h = csv(b"n,zip\n5,007\n6,x\n").await;
    h.ex("memo-cell a").await;
    h.prompt("c", "^zip$").await;
    h.ex("memo-cell z").await;
    h.keys("<A-S-m>").await;
    assert!(title(&h).contains("memos"), "{}", title(&h));
    assert_eq!(view_csv(&h), "name,value\na,5\nz,007\n");
    h.prompt("c", "^value$").await;
    h.keys("e <C-u>").await;
    h.type_("6").await;
    h.keys("j e").await;
    h.type_("1").await;
    assert_eq!(view_csv(&h), "name,value\na,6\nz,0071\n");
    h.prompt("c", "^name$").await;
    h.keys("e").await;
    h.type_("ip").await;
    h.keys("e <C-u>").await;
    h.type_("a").await;
    assert_eq!(status(&h), "memos: a memo named a exists");
    assert_eq!(view_csv(&h), "name,value\na,6\nzip,0071\n");
    h.keys("d").await;
    assert_eq!(view_csv(&h), "name,value\na,6\n");
    h.keys("q").await;
    h.ex("select n = a").await; // the edited memo is still a number
    assert_eq!(h.app.sheets.active().view.selected.len(), 1, "{}", status(&h));
}

/// A macro holds the value the memo had when it was recorded.
#[tokio::test(flavor = "multi_thread")]
async fn a_macro_holds_the_memo_value() {
    let mut h = csv(b"n\n1\n2\n").await;
    h.ex("memo-cell k").await;
    h.keys("m").await;
    h.ex("derive a = n + k").await;
    let steps = &h.app.recording.as_ref().unwrap().steps;
    assert_eq!(steps, &[":derive a = n + 1"]);
}

/// Every type a memo holds reads the same in Polars and in the exported
/// Python and SQL scripts.
#[tokio::test(flavor = "multi_thread")]
async fn memo_values_export() {
    let mut h = csv(b"n,f,neg,b,d,t,s\n1,2.0,-3,true,2024-01-02,2024-01-02T03:04:05,it's\n").await;
    for c in ["n", "f", "neg", "b", "d", "t", "s"] {
        h.prompt("c", &format!("^{c}$")).await;
        h.ex(&format!("memo-cell m_{c}")).await;
        assert!(status(&h).starts_with(&format!("memo m_{c} = ")), "{}", status(&h));
        h.ex(&format!("derive x_{c} = m_{c}")).await;
    }
    h.ex("derive y = f - m_neg").await;
    h.ex("filter-expr t = m_t AND d = m_d AND b = m_b AND s = m_s AND f / m_f = 1").await;
    let want = view_csv(&h);
    assert_eq!(want.lines().count(), 2, "{want} {}", status(&h));
    let mut fails = Vec::new();
    crate::app::golden::roundtrip(&h, "memos", (true, true), &want, &mut fails);
    assert!(fails.is_empty(), "{}", fails.join("\n"));
}

/// A value without an SQL literal is refused, and so is no name.
#[tokio::test(flavor = "multi_thread")]
async fn a_memo_refuses_a_list() {
    let mut h = csv(b"s\na b\n").await;
    h.ex("derive l = string_to_array(s, ' ')").await;
    h.prompt("c", "^l$").await;
    h.ex("memo-cell k").await;
    assert!(status(&h).starts_with("memo-cell: a memo can't hold"), "{}", status(&h));
}
