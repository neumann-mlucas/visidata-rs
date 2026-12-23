use super::*;

/// The guide's vd.bind section lists every action name.
#[test]
fn user_guide_lists_every_action_name() {
    let html = include_str!("../../docs/index.html");
    for (name, _) in Action::NAMED {
        assert!(html.contains(&format!("<code>{name}</code>")), "docs/index.html misses {name}");
    }
}

/// The command log (S-103) writes a named action by its ex form.
#[test]
fn logged_names_have_an_ex_form() {
    for (name, a) in Action::NAMED {
        if a.logged() != Logged::No {
            assert!(a.to_ex().is_some(), "{name}");
        }
    }
}

/// Text the ex syntax can't spell has no ex form (S-57).
#[test]
fn unspellable_text_has_no_ex_form() {
    let s = |v: &str| v.to_string();
    for a in [
        Action::Hits { needle: s("trail ") },
        Action::Sql { query: s("") },
        Action::RenameCol { new_name: s("a\nb") },
        Action::Color { column: Some(s("*")), pred: s("x > 1"), style: s("red") },
        // S-85: a list item with a comma or blanks at an end, a repeated one
        Action::Line { x: s("d"), ys: vec![s("a,b")], by: vec![], top: 6 },
        Action::Map { lon: s("x"), lat: s("y"), by: vec![s(" g")] },
        Action::Plot { x: s("d"), ys: vec![s("v"), s("v")], by: vec![], top: 6 },
    ] {
        assert_eq!(a.to_ex(), None, "{a:?}");
    }
}

/// Every payload action with an ex form parses back to itself (S-19).
/// A new payload action adds an entry here.
#[test]
fn to_ex_round_trips_through_the_ex_parser() {
    use Action::*;
    let s = |v: &str| v.to_string();
    let cases = [
        JoinAll { how: s("full") },
        JoinSheetsCols { how: s("left") },
        TypeCustomDateSelected { fmt: s("%d/%m/%Y") },
        AddColAggr { agg: s("sum mean"), column: Some(s("a b")) },
        AddColAggr { agg: s("sum"), column: None },
        CopyFiles { selected: true, dir: s("a dir") },
        SysEditRows { format: s("csv") },
        MemoCell { name: s("my rate") },
        SaveSelected { path: s("out dir/") },
        AddColAggregate { aggs: vec![s("sum"), s("rank")], params: Default::default() },
        AddColAggregate {
            aggs: vec![s("stdev:20")],
            params: crate::sheet::AggParams {
                col: Some(s("close pct")),
                by: Some(vec![s("ticker"), s("by=x")]),
                order: Some(vec![(s("date"), false), (s("vol"), true)]),
                name: Some(s("vol 20")),
                casts: Some(vec![(s("q ty"), s("int"))]),
            },
        },
        // a name that starts with a sign, as `:sort` takes it
        AddColAggregate {
            aggs: vec![s("cumsum")],
            params: crate::sheet::AggParams {
                col: Some(s("x")),
                order: Some(vec![(s("-x"), false), (s("+y"), true), (s("z"), false)]),
                ..Default::default()
            },
        },
        AddColAggregate {
            aggs: vec![s("a=b")],
            params: crate::sheet::AggParams { col: Some(s("x")), ..Default::default() },
        },
        ColorFromCol { row: false, from: s("tint col") },
        ColorFromCol { row: true, from: s("tint") },
        Color { column: None, pred: s("true"), style: s("@tint") },
        OpenSysPaste { format: s("csv") },
        SaveAll { path: s("out dir/") },
        SetColFake { kind: s("email") },
        FakeMask { kind: s("first_name") },
        CursorDown { count: Some(3) },
        CursorUp { count: Some(1) },
        CursorLeft { count: Some(2) },
        CursorRight { count: Some(10) },
        SlideCol { by: 3 },
        Line { x: s("day"), ys: vec![s("lo w"), s("hi")], by: vec![], top: 6 },
        Plot { x: s("day"), ys: vec![s("v")], by: vec![s("grp x")], top: 6 },
        Line { x: s("day"), ys: vec![s("v")], by: vec![s("store"), s("model")], top: 2 },
        // S-85: a positional column that looks like a named argument
        Plot { x: s("a=b"), ys: vec![s("eating out"), s("c=d")], by: vec![], top: 6 },
        Line { x: s("d"), ys: vec![s("v")], by: vec![s("eating out"), s("k")], top: 6 },
        Bin { edges: vec![] },
        AddColWindow { before: 2, after: 0 },
        Bin { edges: vec![s("5")] },
        Bin { edges: vec![s("-1.5"), s("0"), s("10")] },
        Map { lon: s("lon"), lat: s("lat"), by: vec![] },
        Map { lon: s("lon"), lat: s("lat"), by: vec![s("air port"), s("g")] },
        BarColumns {
            label: s("name"),
            values: vec![s("a"), s("b c")],
            agg: None,
            by: vec![],
            top: 6,
        },
        BarColumns {
            label: s("name"),
            values: vec![s("a"), s("sum")],
            agg: Some(s("sum")),
            by: vec![s("g")],
            top: 3,
        },
        SlideCol { by: -2 },
        TypeCastDateAs { time: true },
        TypeCastDateAs { time: false },
        RenameCol { new_name: s("new name") },
        RenameCol { new_name: s("q\"uote") },
        SetFilter { column: s("my col"), regex: s("^n.*\\d") },
        // S-57: a quote inside a quoted first argument
        SetFilter { column: s("q\"t"), regex: s("x") },
        Validate { column: s("a \"b\""), pred: Some(s("x > 1")) },
        SetSort { column: s("amt"), descending: true },
        GoRow { n: -3 },
        TypeCastCustomDate { fmt: s("%d %b %Y %H:%M") },
        AddColsBulk { n: 4 },
        SelectRandom { n: 4 },
        SelectAround { n: 2 },
        RandomRows { n: 10 },
        AddColIncrStep { step: -2 },
        SetColIncrStep { step: 10 },
        SetSort { column: s("-odd"), descending: false },
        Pivot { index: vec![s("a")], on: s("b c"), values: s("v"), agg: s("mean") },
        Pivot { index: vec![s("a"), s("b c")], on: s("k=v"), values: s("v"), agg: s("sum") },
        Unpivot { on: vec![s("x"), s("y")], index: vec![] },
        Unpivot { on: vec![s("x")], index: vec![s("id"), s("k")] },
        MeltRegex { regex: s("(.*)_(.*)") },
        Diff { path: s("other file.csv"), keys: vec![] },
        Diff { path: s("b.csv"), keys: vec![s("id"), s("k")] },
        Tail { path: s("log.csv"), follow: true },
        Tail { path: s("log.csv"), follow: false },
        ShowSidebar { page: SidebarPage::PlanOpt },
        ShowSidebar { page: SidebarPage::Lua(s("atoms")) },
        SelectExpr { expr: s("amt > 3"), unselect: false },
        SelectExpr { expr: s("amt > 3"), unselect: true },
        TimeWalk { n: 2 },
        TimeWalk { n: -3 },
        Save { path: s("out dir/x.csv") },
        Export { path: s("x.py") },
        Join { source: s("b.csv"), keys: vec![s("id")], how: s("left") },
        Join { source: s("b.csv"), keys: vec![], how: s("append") },
        Derive { name: s("dbl"), expr: s("amt * 2") },
        Lookup {
            source: s("b.csv"),
            key: s("id"),
            their_key: s("id"),
            cols: vec![(s("price"), s("price"))],
        },
        Lookup {
            source: s("other sheet"),
            key: s("sku"),
            their_key: s("item id"),
            cols: vec![(s("price"), s("unit price")), (s("qty"), s("qty"))],
        },
        Derive { name: s("two words"), expr: s("1") },
        Sql { query: s("SELECT * FROM self") },
        ExecSql { sql: s("DELETE FROM t") },
        SetExpr { expr: s("amt + 1") },
        AddColShell { command: s("echo $a | wc -c"), delay_ms: 0 },
        AddColShell { command: s("delay=1 env"), delay_ms: 0 },
        AddColShell { command: s("curl ${two words}"), delay_ms: 1250 },
        SetCellExpr { expr: s("qty * 2") },
        SetFilterExpr { expr: Some(s("amt > 1")) },
        SetFilterExpr { expr: None },
        Color { column: Some(s("a b")), pred: s("amt > 100"), style: s("bg=yellow,bold") },
        Color { column: None, pred: s("x = 'a b'"), style: s("red") },
        Scale { column: s("a b"), colors: None },
        Scale { column: s("amt"), colors: Some((s("white"), s("#ff0000"))) },
        DataBar { column: s("amt") },
        NoColor { column: None },
        Trust { arg: None },
        Trust { arg: Some(s("view")) },
        Validate { column: s("qty"), pred: Some(s("qty >= 0")) },
        Validate { column: s("two words"), pred: None },
        NoColor { column: Some(s("*")) },
        SetCol { value: s("") },
        SetCol { value: s("a b") },
        EditCell { value: s("") },
        EditCell { value: s("x\\y") },
        ExpandCol { depth: 1 },
        KeySelected { on: false },
        Open { path: s("data/a b.csv"), format: None },
        Open { path: s("blocks.txt"), format: Some(s("cvsv")) },
        SetCursor { row: 12, column: Some(s("amount")) },
        SetCursor { row: 1, column: None },
        Source { path: s("s.vdrs") },
        SelectIds { ids: vec![3, 7] },
        SaveCommandLog { path: s("my log.vdrs") },
        MkSession { path: None },
        MkSession { path: Some(s("my session.vdrs")) },
        AggregateCol { names: s("sum mean") },
        HideNamed { column: s("a b") },
        AddCol { name: s("new col") },
        SetPrecision { digits: Some(3) },
        OnPlot(PlotCmd::Set { what: PlotArg::RangeX, text: s("2024-01-31 2024-02-05T10:00") }),
        OnPlot(PlotCmd::Set { what: PlotArg::RangeY, text: s("-1.5 9") }),
        PlotArg::Aspect.ask(),
        OnPlot(PlotCmd::Set {
            what: PlotArg::DrawLines(crate::sheet::PlotAxis::X),
            text: s("2024-01-31 2024-02-05"),
        }),
        OnPlot(PlotCmd::EraseLines(crate::sheet::PlotAxis::Y)),
        OnPlot(PlotCmd::Toggle(9)),
        SetPrecision { digits: None },
        SetWidth { width: 7, all: false },
        SetWidth { width: 12, all: true },
        SetRowHeight { height: 3 },
        SetFmtstr { fmt: s("%Y-%m %d") },
        SetFmtstr { fmt: s("") },
        SetFormatEnum { map: s("1=low 2=high") },
        SetFormatEnum { map: s("") },
        AddColSplit { pattern: s(",\\s*") },
        JumpSheetNamed { name: s("my data") },
        RenameSheet { name: s("my data") },
        SaveCols { path: s("my col.csv"), keys: false },
        SaveCols { path: s("a.csv"), keys: true },
        SetOption { name: s("numeric_binning"), value: Some(s("true")) },
        SetOption { name: s("histogram_bins"), value: None },
        SetOption { name: s("null_value"), value: Some(s("")) },
        SetOption { name: s("csv_escapechar"), value: Some(s("\\")) },
        Capture { pattern: s("(?P<y>\\d{4})-(\\d+)") },
        Patch { column: None, path: s("/x/s.vdrs.d/0-1.parquet") },
        Patch { column: Some(s("my col")), path: s("p.parquet") },
        ExpandCol { depth: 3 },
        Order { columns: vec![s("a,b"), s(" x "), s(""), s("y -- z"), s("q\"t")] },
        Hits { needle: s("foo bar") },
        Substitute { pattern: s("a/b +$"), replacement: s("${1}x$$${2}0"), all: true },
        Substitute { pattern: s("x"), replacement: s(""), all: false },
        Substitute { pattern: s(r"\d"), replacement: s(r"a\1"), all: false },
    ];
    for a in cases {
        let ex = a.to_ex().unwrap_or_else(|| panic!("no ex form: {a:?}"));
        let back = crate::exline::parse(&ex).unwrap_or_else(|e| panic!("{ex}: {e}"));
        assert_eq!(back, vec![a], "{ex}");
    }
    for none in [SelectByRegex { regex: s("x"), unselect: false, all: false }, Lua(0)] {
        assert_eq!(none.to_ex(), None, "{none:?}");
    }
}

/// A count past `i64` slides as far as it can, the way it was going.
#[test]
fn slide_count_saturates() {
    let slide = |by, n| Action::SlideCol { by }.with_count(Some(n));
    assert_eq!(slide(1, usize::MAX), Action::SlideCol { by: i64::MAX });
    assert_eq!(slide(-1, 1 << 63), Action::SlideCol { by: -i64::MAX });
    assert_eq!(slide(-1, 3), Action::SlideCol { by: -3 });
}

#[test]
fn repeatable_excludes_quit() {
    assert!(!Action::Quit.repeatable());
    assert!(Action::CursorDown { count: None }.repeatable());
}

#[test]
fn affects_data_distinguishes() {
    assert!(!Action::CursorDown { count: None }.affects_data());
    assert!(Action::ClearFilter.affects_data());
}
