//! SQL expressions (`:derive`, `:select`, `:filter-expr`, `g=`; S-21) and
//! how they differ between engines. The app and the Python export parse them
//! with Polars ([`for_polars`]); the SQL export hands them to DuckDB
//! ([`for_duckdb`]). Both rewrites keep VisiData's results.

use polars::prelude::{AnyValue, DataType, Expr, PolarsError, PolarsResult, Schema};
use sqlparser::ast::{BinaryOperator as B, CastKind, DataType as T, Expr as E, UnaryOperator as U};
use std::ops::ControlFlow;

/// Polars SQL functions that return an unsigned count.
const UNSIGNED: [&str; 7] = [
    "length",
    "char_length",
    "character_length",
    "octet_length",
    "bit_length",
    "strpos",
    "array_length",
];

/// `expr` as a Polars expression ([`for_polars`] first).
pub fn parse(expr: &str) -> PolarsResult<Expr> {
    polars::sql::sql_expr(for_polars(expr))
}

/// [`parse`] of an expression a user typed, over the columns of `schema`.
/// Arithmetic on a list or struct column is an error: Polars panics there,
/// and VisiData's Python raises a `TypeError`.
pub fn parse_on(expr: &str, schema: &Schema) -> PolarsResult<Expr> {
    use sqlparser::{dialect::GenericDialect, parser::Parser};
    let ast = Parser::new(&GenericDialect).try_with_sql(expr).and_then(|mut p| p.parse_expr());
    let nested = |e: &E| {
        let mut e = e;
        while let E::Nested(inner) = e {
            e = inner;
        }
        let E::Identifier(i) = e else { return None };
        schema.get(i.value.as_str()).filter(|t| t.is_nested()).map(|_| i.value.clone())
    };
    if let Ok(ast) = ast {
        let found = sqlparser::ast::visit_expressions(&ast, |e| {
            let hit = match e {
                E::BinaryOp {
                    left,
                    op: B::Plus | B::Minus | B::Multiply | B::Divide | B::Modulo,
                    right,
                } => nested(left).or_else(|| nested(right)),
                E::UnaryOp { op: U::Minus | U::Plus, expr } => nested(expr),
                _ => None,
            };
            match hit {
                Some(c) => ControlFlow::Break(c),
                None => ControlFlow::Continue(()),
            }
        });
        if let ControlFlow::Break(c) = found {
            polars::prelude::polars_bail!(InvalidOperation: "no arithmetic on {c}: it holds lists or structs");
        }
    }
    parse(expr)
}

/// Why a typed `expr` fails, in one line: Polars' error without its plan and
/// the columns vdrs adds, and how SQL says what Python habits say.
pub fn explain(expr: &str, e: &PolarsError) -> String {
    let text = e.to_string();
    let line = text.lines().next().unwrap_or_default();
    if let Some((name, columns)) = line
        .split_once("unable to find column \"")
        .and_then(|(_, rest)| rest.split_once("\"; valid columns: ["))
    {
        if expr.contains(&format!("\"{name}\"")) {
            return format!("no column {name}; text takes single quotes: '{name}'");
        }
        let mut columns: Vec<&str> = (columns.trim_end_matches(']').split(", "))
            .map(|c| c.trim_matches('"'))
            .filter(|c| !c.starts_with("__vdrs_"))
            .collect();
        let more = if columns.len() > 8 { ", …" } else { "" };
        columns.truncate(8);
        return format!("no column {name}; columns: {}{more}", columns.join(", "));
    }
    match e {
        // a bad number or an open quote says enough
        PolarsError::SQLSyntax(_) | PolarsError::SQLInterface(_) if !line.contains("literal") => {
            format!("{line}; expressions are SQL: length(a), a AND b, CASE WHEN a THEN b END")
        }
        _ => line.to_string(),
    }
}

/// `expr` for Polars: a function that counts (`length`, `strpos`, …) gives
/// a signed number, so `length(x) - 12` goes below 0 as in VisiData, not
/// round to 4294967288. Unchanged when nothing needs it.
pub fn for_polars(expr: &str) -> String {
    rewrite(expr, |e| {
        let E::Function(f) = e else { return false };
        let name = f.name.to_string().to_lowercase();
        if !UNSIGNED.contains(&name.as_str()) {
            return false;
        }
        *e = bigint(e.clone());
        true
    })
}

/// Polars SQL list functions DuckDB names otherwise (S-77 §2: a moving
/// average is `array_mean` of a window column).
const LIST_FNS: [(&str, &str); 5] = [
    ("array_get", "list_extract"),
    ("array_mean", "list_avg"),
    ("array_sum", "list_sum"),
    ("array_lower", "list_min"),
    ("array_upper", "list_max"),
];

/// `expr` for DuckDB: a Boolean column in arithmetic counts as 0 or 1, as in
/// Polars and VisiData's Python; DuckDB refuses `BOOLEAN - BIGINT`. Polars'
/// list functions take DuckDB's names ([`LIST_FNS`]).
/// `schema`: the columns the expression reads. Unchanged when nothing needs it.
pub fn for_duckdb(expr: &str, schema: &Schema) -> String {
    rewrite(expr, |e| {
        if let E::Function(f) = e {
            let name = f.name.to_string().to_lowercase();
            if let Some((_, to)) = LIST_FNS.iter().find(|(from, _)| *from == name) {
                f.name = sqlparser::ast::ObjectName::from(vec![sqlparser::ast::Ident::new(*to)]);
                return true;
            }
        }
        let mut changed = false;
        let mut num = |e: &mut E| {
            let E::Identifier(i) = e else { return };
            if schema.get(i.value.as_str()) == Some(&DataType::Boolean) {
                *e = bigint(e.clone());
                changed = true;
            }
        };
        match e {
            E::BinaryOp {
                left,
                op: B::Plus | B::Minus | B::Multiply | B::Divide | B::Modulo,
                right,
            } => {
                num(left);
                num(right);
            }
            E::UnaryOp { op: U::Minus | U::Plus, expr } => num(expr),
            _ => {}
        }
        changed
    })
}

/// `expr` with each name `value` knows replaced by its value, a [`literal`].
/// Unchanged when it has none.
pub fn with_values(expr: &str, value: impl Fn(&str) -> Option<E>) -> String {
    rewrite(expr, |e| {
        let E::Identifier(i) = e else { return false };
        let Some(v) = value(&i.value) else { return false };
        *e = v;
        true
    })
}

/// `v` as SQL that Polars and DuckDB read alike; `None` for a type without
/// one (lists, durations, a time stamp with a zone).
pub fn literal(v: &AnyValue) -> Option<E> {
    use sqlparser::{dialect::GenericDialect, parser::Parser};
    let dtype = v.dtype();
    let text = crate::sheet::any_text(v);
    let quoted = || format!("'{}'", text.replace('\'', "''"));
    let sql = match &dtype {
        _ if v.is_null() => "NULL".to_string(),
        DataType::Boolean => text,
        DataType::Float32 | DataType::Float64 if !v.extract::<f64>()?.is_finite() => {
            format!("CAST({} AS DOUBLE)", quoted())
        }
        // `4` would be an integer
        DataType::Float32 | DataType::Float64 if !text.contains(['.', 'e', 'E']) => {
            format!("({text}.0)")
        }
        // `a -rate` must not become `a --2`, a comment
        t if t.is_numeric() => match text.starts_with('-') {
            true => format!("({text})"),
            false => text,
        },
        DataType::Date => format!("CAST({} AS DATE)", quoted()),
        DataType::Datetime(_, None) => format!("CAST({} AS TIMESTAMP)", quoted()),
        DataType::String | DataType::Categorical(..) | DataType::Enum(..) => quoted(),
        _ => return None,
    };
    Parser::new(&GenericDialect).try_with_sql(&sql).and_then(|mut p| p.parse_expr()).ok()
}

fn bigint(e: E) -> E {
    E::Cast {
        kind: CastKind::Cast,
        expr: Box::new(e),
        data_type: T::BigInt(None),
        array: false,
        format: None,
    }
}

/// `expr` with `f` applied to each node, children first; `f` says whether
/// it changed the node. The text as written when nothing changed or it
/// doesn't parse (Polars then reports the error).
fn rewrite(expr: &str, mut f: impl FnMut(&mut E) -> bool) -> String {
    use sqlparser::{dialect::GenericDialect, parser::Parser};
    let parsed = Parser::new(&GenericDialect) // as `polars::sql::sql_expr`
        .try_with_sql(expr)
        .and_then(|mut p| p.parse_expr());
    let Ok(mut ast) = parsed else {
        return expr.to_string();
    };
    let mut changed = false;
    let _ = sqlparser::ast::visit_expressions_mut(&mut ast, |e| {
        changed |= f(e);
        ControlFlow::<()>::Continue(())
    });
    match changed {
        true => ast.to_string(),
        false => expr.to_string(),
    }
}

#[cfg(test)]
mod props;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn errors_name_columns_and_sql() {
        let why = |expr: &str| {
            let df = polars::df!("__vdrs_rid" => [1], "a" => ["x"], "b" => [1]).unwrap();
            let e = parse_on(expr, df.schema())
                .and_then(|e| polars::prelude::IntoLazy::lazy(df).select([e]).collect())
                .unwrap_err();
            explain(expr, &e)
        };
        assert_eq!(why("nope + 1"), "no column nope; columns: a, b");
        assert_eq!(why("a = \"x\""), "no column x; text takes single quotes: 'x'");
        for python in ["len(a)", "a if b else 1"] {
            assert!(why(python).contains("expressions are SQL"), "{}", why(python));
        }
        let e = why("a + b");
        assert!(e.contains("arithmetic") && !e.contains('\n'), "{e}");
    }

    #[test]
    fn polars_counts_are_signed() {
        assert_eq!(for_polars("length(x) - 12"), "CAST(length(x) AS BIGINT) - 12");
        assert_eq!(for_polars("STRPOS(x, 'a')"), "CAST(STRPOS(x, 'a') AS BIGINT)");
        assert_eq!(for_polars("upper(x)  || 'a'"), "upper(x)  || 'a'");
        let df = polars::df!("x" => ["NULL"]).unwrap();
        let out = polars::prelude::IntoLazy::lazy(df)
            .select([parse("length(x) - 12").unwrap()])
            .collect()
            .unwrap();
        assert_eq!(out.columns()[0].get(0).unwrap().extract::<i64>(), Some(-8));
    }

    /// DuckDB has no `BOOLEAN - BIGINT`: a Boolean column in arithmetic is
    /// cast, as Polars reads it (0 or 1); other expressions stay as written.
    #[test]
    fn duckdb_casts_booleans_in_arithmetic() {
        let schema =
            Schema::from_iter([("f".into(), DataType::Boolean), ("n".into(), DataType::Int64)]);
        let e = |x: &str| for_duckdb(x, &schema);
        assert_eq!(e("f - 1"), "CAST(f AS BIGINT) - 1");
        assert_eq!(e("-\"f\" * n"), "-CAST(\"f\" AS BIGINT) * n");
        assert_eq!(e("f AND  n > 1"), "f AND  n > 1");
        assert_eq!(e("n  - 1"), "n  - 1");
    }

    #[test]
    fn memos_become_literals() {
        let e =
            |x: &str, v: AnyValue| with_values(x, |n| (n == "k").then(|| literal(&v)).flatten());
        assert_eq!(e("a  -k", AnyValue::Int64(-5)), "a - (-5)");
        assert_eq!(e("-k", AnyValue::Int64(-5)), "-(-5)");
        assert_eq!(e("k", AnyValue::Float64(4.0)), "4.0");
        assert_eq!(e("\"k\"", AnyValue::String("it's")), "'it''s'");
        assert_eq!(e("k", AnyValue::Float64(f64::NAN)), "CAST('NaN' AS DOUBLE)");
        assert_eq!(e("coalesce(a, k)", AnyValue::Null), "coalesce(a, NULL)");
        assert_eq!(e("a  + t.k", AnyValue::Int64(1)), "a  + t.k");
        assert_eq!(e("a  = 'k'", AnyValue::Int64(1)), "a  = 'k'");
        assert_eq!(e("k", AnyValue::Duration(1, polars::prelude::TimeUnit::Microseconds)), "k");
    }
}
