use super::*;

#[test]
fn replacement_backrefs_and_dollars() {
    let re = regex::Regex::new(r"(\d+)").unwrap();
    for (text, literal, out) in [
        (r"$\1", false, "$42"),
        ("<$1>", false, "<42>"),
        (r"\\\1\10", false, r"\42420"),
        ("$5.00", true, "$5.00"),
        (r"$\1", true, "$42"),
    ] {
        let r = vim_backrefs(text, literal);
        assert_eq!(re.replace("42", r.as_str()), out, "{text}");
    }
}

#[test]
fn ranged_text_reads_back() {
    use Addr::*;
    for (rows, cmd) in [
        (Rows::Span(Line(5), Line(5)), ""),
        (Rows::Span(Cursor, Offset(2)), "cut-row"),
        (Rows::Span(Offset(-1), Last), "setcol 0"),
        (Rows::Span(VisualStart, VisualEnd), "y"),
        (Rows::All, "d"),
        (Rows::Match { pattern: "a/b".into(), invert: true }, "d"),
        (Rows::Where("x > 1".into()), ""),
    ] {
        let text = ranged_text(&rows, cmd);
        assert_eq!(ranged(&text).unwrap().unwrap(), (rows, cmd.to_string()), "{text}");
    }
}

#[test]
fn ranges_parse() {
    let r = |s| ranged(s).unwrap().unwrap();
    use Addr::*;
    assert_eq!(r(":5,20 setcol 0"), (Rows::Span(Line(5), Line(20)), "setcol 0".into()));
    assert_eq!(r(".,$d"), (Rows::Span(Cursor, Last), "d".into()));
    assert_eq!(r("% y"), (Rows::All, "y".into()));
    assert_eq!(r("3 d"), (Rows::Span(Line(3), Line(3)), "d".into()));
    assert_eq!(r("5,9"), (Rows::Span(Line(5), Line(9)), String::new()));
    assert_eq!(r("'<,'>d"), (Rows::Span(VisualStart, VisualEnd), "d".into()));
    assert_eq!(r(".,.+2 y"), (Rows::Span(Cursor, Offset(2)), "y".into()));
    assert_eq!(r(".-1,. y"), (Rows::Span(Offset(-1), Cursor), "y".into()));
    let m = |p: &str, invert| Rows::Match { pattern: p.into(), invert };
    assert_eq!(r("g/^n/d"), (m("^n", false), "d".into()));
    assert_eq!(r("v/a\\/b/ y"), (m("a/b", true), "y".into()));
    assert_eq!(r("g/x"), (m("x", false), String::new()));
    assert_eq!(r("g{amt > 1} d"), (Rows::Where("amt > 1".into()), "d".into()));
    assert!(ranged("12").is_none(), "bare row number: goto");
    assert!(ranged("sort x").is_none());
    assert!(ranged("g//").unwrap().is_err());
    assert!(ranged("5,x d").unwrap().is_err());
    assert!(ranged("g{} d").unwrap().is_err());
}

#[test]
fn substitute_parses_delimiters_flags_and_backrefs() {
    let sub = |p: &str, r: &str, all: bool| {
        vec![Action::Substitute { pattern: p.into(), replacement: r.into(), all }]
    };
    assert_eq!(parse(":s/ +$//").unwrap(), sub(" +$", "", false));
    assert_eq!(parse("s/ +$/").unwrap(), sub(" +$", "", false));
    assert_eq!(parse("s#a/b#c#gi").unwrap(), sub("(?i)a/b", "c", true));
    assert_eq!(parse(r"s/(\w)x/\1y\\/g").unwrap(), sub(r"(\w)x", r"${1}y\", true));
    assert_eq!(parse(r"s/\/x/y/").unwrap(), sub("/x", "y", false));
    assert_eq!(parse("s/a b/c d/").unwrap(), sub("a b", "c d", false));
    for bad in ["s//x/", "s/a/b/q"] {
        assert!(matches!(parse(bad), Err(ExError::Usage(_))), "{bad}");
    }
    // other commands starting with s still parse as themselves
    assert_eq!(
        parse("sort -x").unwrap()[0],
        Action::SetSort { column: "x".into(), descending: true }
    );
    assert!(matches!(parse("select-ids 1").unwrap()[0], Action::SelectIds { .. }));
}

/// Every command `parse` matches by name has a signature (S-66 §3), so it
/// completes its arguments and shows its help.
#[test]
fn every_parsed_command_has_a_signature() {
    let src = include_str!("../exline.rs");
    let body = &src[src.find("fn command(").unwrap()..src.find("// Any named action").unwrap()];
    let arm =
        regex::Regex::new(r#"(?m)^        ((?:"[^"]+"(?: \| )?)+)(?: if [^=]*)? =>"#).unwrap();
    let name = regex::Regex::new(r#""([^"]+)""#).unwrap();
    let mut n = 0;
    for a in arm.captures_iter(body) {
        for c in name.captures_iter(&a[1]) {
            assert!(signature(&c[1]).is_some(), ":{} has no signature", &c[1]);
            n += 1;
        }
    }
    assert!(n > 80, "the arm pattern found only {n} names");
}

/// `commands()` (what Tab completes) names only commands `parse` knows.
#[test]
fn listed_commands_exist() {
    for c in commands() {
        assert!(!matches!(parse(c), Err(ExError::Unknown(_))), ":{c}");
    }
    for n in command_names() {
        assert!(!matches!(parse(&n), Err(ExError::Unknown(_))), ":{n}");
    }
}

#[test]
fn parses_quit() {
    assert!(matches!(parse(":q").unwrap_or_default().as_slice(), [Action::PopSheet]));
    assert!(matches!(parse("quit").unwrap_or_default().as_slice(), [Action::PopSheet]));
    assert!(matches!(parse("qa").unwrap_or_default().as_slice(), [Action::Quit]));
}

#[test]
fn parses_filter() {
    let a = parse("filter name ^a.*").unwrap();
    match &a[0] {
        Action::SetFilter { column, regex } => {
            assert_eq!(column, "name");
            assert_eq!(regex, "^a.*");
        }
        other => panic!("wrong action: {other:?}"),
    }
}

#[test]
fn parses_sort_signed() {
    let a = parse("sort -age").unwrap();
    assert!(matches!(&a[0], Action::SetSort { column, descending: true } if column == "age"));
    let b = parse("sort +age").unwrap();
    assert!(matches!(&b[0], Action::SetSort { column, descending: false } if column == "age"));
    let c = parse("sort age").unwrap();
    assert!(matches!(&c[0], Action::SetSort { column, descending: false } if column == "age"));
}

#[test]
fn rejects_unknown() {
    assert!(matches!(parse("blargh"), Err(ExError::Unknown(_))));
}

#[test]
fn parses_save() {
    let a = parse("save out.parquet").unwrap();
    assert!(matches!(&a[0], Action::Save { path } if path == "out.parquet"));
    let b = parse(":w /tmp/x.tsv").unwrap();
    assert!(matches!(&b[0], Action::Save { path } if path == "/tmp/x.tsv"));
    assert!(matches!(parse("save"), Err(ExError::Usage(_))));
}

#[test]
fn tail_and_diff_refuse_stdin() {
    // reading stdin inside the TUI would block on the terminal forever
    assert!(matches!(parse("tail -"), Err(ExError::Usage(_))));
    assert!(matches!(parse("diff - id"), Err(ExError::Usage(_))));
}

#[test]
fn quoted_args_allow_spaces() {
    let a = parse(r#"filter "unit price" ^1\d+$"#).unwrap();
    assert!(matches!(&a[0], Action::SetFilter { column, regex }
        if column == "unit price" && regex == r"^1\d+$"));
    let a = parse(r#"sort -"my col""#).unwrap();
    assert!(matches!(&a[0], Action::SetSort { column, descending: true } if column == "my col"));
    let a = parse(r#"tail '/tmp/a b.jsonl' -f"#).unwrap();
    assert!(matches!(&a[0], Action::Tail { path, follow: true } if path == "/tmp/a b.jsonl"));
    let a = parse(r#"rename "new name""#).unwrap();
    assert!(matches!(&a[0], Action::RenameCol { new_name } if new_name == "new name"));
    assert!(matches!(parse(r#"sort "open"#), Err(ExError::Usage(_))));
    assert_eq!(split_args(r#"a\ b "" c"#, "").unwrap(), vec!["a b", "", "c"]);
}

#[test]
fn parses_new_commands() {
    let a = parse("join other.csv id,day left").unwrap();
    assert!(matches!(&a[0], Action::Join { source, keys, how }
        if source == "other.csv" && keys == &["id", "day"] && *how == JoinHow::Left));
    let a = parse("join more.csv").unwrap();
    assert!(matches!(&a[0], Action::Join { how, .. } if *how == JoinHow::Append));
    assert!(matches!(parse("join x.csv id sideways"), Err(ExError::Usage(_))));
    let a = parse("derive total = qty * price").unwrap();
    assert!(
        matches!(&a[0], Action::Derive { name, expr } if name == "total" && expr == "qty * price")
    );
    assert!(matches!(&parse("sql SELECT * FROM self").unwrap()[0], Action::Sql { .. }));
    assert!(matches!(
        &parse("exec-sql DROP TABLE t; SELECT 1").unwrap()[0],
        Action::ExecSql { sql } if sql == "DROP TABLE t; SELECT 1"
    ));
    assert!(matches!(&parse("export out.py").unwrap()[0], Action::Export { .. }));
    assert!(matches!(&parse("setcol 0").unwrap()[0], Action::SetCol { value } if value == "0"));
    for (cmd, want) in [
        ("uniform", Action::HideUniform),
        ("dup", Action::DupSheet),
        ("describe", Action::Describe),
        ("undo", Action::Undo),
        ("redo", Action::Redo),
    ] {
        assert_eq!(parse(cmd).unwrap(), vec![want]);
    }
}

/// Every command the guide documents (`data-ex="…"`) exists.
#[test]
fn user_guide_commands_exist() {
    let html = crate::guide::HTML;
    let documented: Vec<&str> =
        html.split("data-ex=\"").skip(1).filter_map(|s| s.split('"').next()).collect();
    assert!(documented.len() >= 25, "{documented:?}");
    for cmd in documented {
        assert!(!matches!(parse(cmd), Err(ExError::Unknown(_))), "documented :{cmd} doesn't exist");
    }
}

/// Every concrete `<code>:command</code>` example in the guide
/// parses: no unknown command, no usage error. Syntax lines with
/// placeholders (`regex`, `[bins]`, `col|*`, `…`) are skipped.
#[test]
fn user_guide_examples_parse() {
    let html = crate::guide::HTML;
    let placeholder = |e: &str| {
        ["…", "[", "|", "regex", "&lt;", "replacement", " path", " pred", " name"]
            .iter()
            .any(|p| e.contains(p))
            || e == "name"
    };
    let examples: Vec<String> = html
        .split("<code>:")
        .skip(1)
        .filter_map(|s| s.split("</code>").next())
        .filter(|e| !placeholder(e))
        .map(|e| e.replace("&gt;", ">").replace("&amp;", "&"))
        .collect();
    assert!(examples.len() >= 100, "{}", examples.len());
    let mut bad = vec![];
    for e in &examples {
        let got = match ranged(e) {
            // `:5,20 normal keys` is run by the app, not parsed
            Some(Ok((_, cmd))) if cmd.is_empty() || cmd.starts_with("normal ") => Ok(vec![]),
            Some(Ok((_, cmd))) => parse(&cmd),
            Some(Err(err)) => Err(err),
            None => parse(e),
        };
        // a bare name in prose (`:derive`) only has to exist
        let bare = !e.trim().contains(' ');
        let ok = match &got {
            Err(ExError::Usage(_) | ExError::Empty) => bare,
            Err(_) => false,
            Ok(_) => true,
        };
        if !ok {
            bad.push(format!(":{e} → {got:?}"));
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

#[test]
fn rejects_bad_usage() {
    assert!(matches!(parse("filter justone"), Err(ExError::Usage(_))));
    assert!(matches!(parse("sort"), Err(ExError::Usage(_))));
}

#[test]
fn join_append_needs_no_key_argument() {
    let [Action::Join { keys, how, .. }] = &parse("join b.csv append").unwrap()[..] else {
        panic!("not a join");
    };
    assert!(keys.is_empty());
    assert_eq!(*how, JoinHow::Append);
}

#[test]
fn type_usage_names_every_type_and_each_parses() {
    let usage = signature("type").unwrap().usage;
    for t in TYPES {
        assert!(usage.contains(t), "{t} missing from {usage}");
        let line = match *t {
            "customdate" => "type customdate %Y".to_string(),
            t => format!("type {t}"),
        };
        assert!(parse(&line).is_ok(), "{line}");
    }
}

/// S-85: the forms the argument grammar removed fail with the rule they break.
#[test]
fn removed_chart_and_reshape_forms_name_their_error() {
    let msg = |line: &str| match parse(line) {
        Err(ExError::Bind { msg, .. }) => msg,
        other => panic!("{line}: {other:?}"),
    };
    assert_eq!(msg("plot x y z"), "too many arguments: z");
    assert_eq!(msg("bar label a b"), "too many arguments: b");
    assert_eq!(msg("bar region amount sum"), "too many arguments: sum");
    assert_eq!(msg("map lon lat group"), "too many arguments: group");
    assert_eq!(msg("line x y by=g top=0"), "top takes a number from 1 to 50");
    assert_eq!(msg("line x y top=3"), "top needs by");
}

/// `:open` completes each format that `--format` takes, and only those.
#[test]
fn open_completes_every_format() {
    for f in signatures::FORMATS {
        assert!(crate::plugins::builtin_format(f).is_some(), "{f}");
    }
    use clap::ValueEnum;
    for kind in crate::reader::SourceKind::value_variants() {
        let Some(value) = kind.to_possible_value() else { continue };
        assert!(signatures::FORMATS.contains(&value.get_name()), "{}", value.get_name());
    }
}
