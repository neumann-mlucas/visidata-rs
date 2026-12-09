//! The engine rewrites only add casts and rename list functions: the
//! rewritten text parses back to the expression as written, so printing the
//! AST keeps precedence, quoting and literals.

use proptest::prelude::*;
use sqlparser::{dialect::GenericDialect, parser::Parser};

use super::*;

/// A small SQL expression grammar over the columns of [`schema`].
fn expr() -> impl Strategy<Value = String> {
    let leaf = prop_oneof![
        proptest::sample::select(&["f", "n", "x", "\"f\"", "\"x y\"", "l"][..])
            .prop_map(String::from),
        proptest::sample::select(&["1", "-2", "0.5", "'a'", "'it''s'", "NULL", "TRUE"][..])
            .prop_map(String::from),
    ];
    leaf.prop_recursive(4, 24, 3, |inner| {
        let bin =
            proptest::sample::select(&["+", "-", "*", "/", "%", "<", "=", "AND", "OR", "||"][..]);
        prop_oneof![
            (inner.clone(), bin, inner.clone()).prop_map(|(a, op, b)| format!("{a} {op} {b}")),
            inner.clone().prop_map(|a| format!("({a})")),
            inner.clone().prop_map(|a| format!("-{a}")),
            inner.clone().prop_map(|a| format!("NOT {a}")),
            (proptest::sample::select(&UNSIGNED[..]), inner.clone())
                .prop_map(|(f, a)| format!("{f}({a})")),
            (proptest::sample::select(&LIST_FNS[..]), inner.clone())
                .prop_map(|((f, _), a)| format!("{f}({a})")),
            (proptest::sample::select(&["upper", "abs", "coalesce"][..]), inner)
                .prop_map(|(f, a)| format!("{f}({a})")),
        ]
    })
}

fn schema() -> Schema {
    Schema::from_iter([
        ("f".into(), DataType::Boolean),
        ("n".into(), DataType::Int64),
        ("x".into(), DataType::String),
    ])
}

/// `e` parsed, with every cast to BIGINT taken off and DuckDB's list
/// function names put back to Polars' ones.
fn undone(e: &str) -> Option<E> {
    let mut ast = Parser::new(&GenericDialect).try_with_sql(e).ok()?.parse_expr().ok()?;
    let _ = sqlparser::ast::visit_expressions_mut(&mut ast, |e| {
        if let E::Cast { data_type: T::BigInt(None), expr, .. } = e {
            *e = (**expr).clone();
        }
        if let E::Function(f) = e {
            let name = f.name.to_string().to_lowercase();
            if let Some((from, _)) = LIST_FNS.iter().find(|(_, to)| *to == name) {
                f.name = sqlparser::ast::ObjectName::from(vec![sqlparser::ast::Ident::new(*from)]);
            }
        }
        ControlFlow::<()>::Continue(())
    });
    Some(ast)
}

proptest! {
    #[test]
    fn rewrites_only_add_casts_and_rename(e in expr()) {
        let Some(want) = undone(&e) else { return Ok(()) };
        for (engine, got) in [("polars", for_polars(&e)), ("duckdb", for_duckdb(&e, &schema()))] {
            prop_assert_eq!(undone(&got), Some(want.clone()), "{} wrote {:?}", engine, got);
        }
    }

    #[test]
    fn any_text_rewrites_without_panicking(s in "\\PC{0,24}") {
        let _ = for_polars(&s);
        let _ = for_duckdb(&s, &schema());
        let _ = parse(&s);
    }
}
