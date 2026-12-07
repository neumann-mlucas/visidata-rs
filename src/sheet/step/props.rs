//! `$` and `:type decimal` against amounts the test knows: each cell is an
//! amount in cents, written as money text. The expected value comes from
//! the cents, not from the app or its exports, so a bug both share fails.

use std::io::Write;

use polars::prelude::*;
use proptest::prelude::*;

use crate::sheet::Sheet;

/// How a cell writes its amount. `Parens` is negative for `:type decimal`
/// only: `$` keeps `[0-9.-]` as VisiData, so `(1.50)` reads as 1.5.
#[derive(Clone, Copy, Debug)]
enum Form {
    Plain,  // -1234.50
    Dollar, // -$1,234.50
    Suffix, // -1234.50 USD
    Parens, // (1,234.50) when negative
}

fn grouped(n: u64) -> String {
    let d = n.to_string();
    let mut out = String::new();
    for (i, c) in d.chars().enumerate() {
        if i > 0 && (d.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// `cents` as an unsigned `1234.50`.
fn digits(cents: i64) -> String {
    format!("{}.{:02}", cents.unsigned_abs() / 100, cents.unsigned_abs() % 100)
}

fn written(cents: i64, form: Form) -> String {
    let (whole, frac) = (cents.unsigned_abs() / 100, cents.unsigned_abs() % 100);
    let minus = if cents < 0 { "-" } else { "" };
    match form {
        Form::Plain => format!("{minus}{}", digits(cents)),
        Form::Dollar => format!("{minus}${}.{frac:02}", grouped(whole)),
        Form::Suffix => format!("{minus}{} USD", digits(cents)),
        Form::Parens if cents < 0 => format!("({}.{frac:02})", grouped(whole)),
        Form::Parens => format!("{}.{frac:02}", grouped(whole)),
    }
}

/// `12.50` → `12.5`, `3.00` → `3`.
fn trimmed(n: &str) -> &str {
    if n.contains('.') { n.trim_end_matches('0').trim_end_matches('.') } else { n }
}

fn form() -> impl Strategy<Value = Form> {
    prop_oneof![Just(Form::Plain), Just(Form::Dollar), Just(Form::Suffix), Just(Form::Parens)]
}

/// Up to ten billion, either sign: well inside what a float holds exactly
/// as cents.
fn amounts() -> impl Strategy<Value = Vec<(i64, Form)>> {
    proptest::collection::vec((-1_000_000_000_000i64..1_000_000_000_000, form()), 1..12)
}

/// A sheet whose column `m` holds `cells`, read from a CSV.
fn sheet(cells: &[String]) -> (Sheet, tempfile::NamedTempFile) {
    let mut tmp = tempfile::Builder::new().suffix(".csv").tempfile().unwrap();
    writeln!(tmp, "k,m").unwrap();
    for (i, c) in cells.iter().enumerate() {
        writeln!(tmp, "{i},\"{c}\"").unwrap();
    }
    tmp.flush().unwrap();
    let loaded = crate::reader::open(tmp.path().as_os_str(), None).unwrap();
    (Sheet::from_source(0, loaded), tmp)
}

fn floats(s: &Sheet) -> Vec<Option<f64>> {
    let df = s.view_plan().collect().unwrap();
    df.column("m").unwrap().f64().unwrap().iter().collect()
}

proptest! {
    /// `$`: the float Rust parses from the amount's digits.
    #[test]
    fn currency_reads_each_amount(rows in amounts()) {
        let cells: Vec<String> = rows.iter().map(|&(c, f)| written(c, f)).collect();
        let (mut s, _tmp) = sheet(&cells);
        s.cast_column("m", "currency").unwrap();
        for ((&(cents, form), cell), got) in rows.iter().zip(&cells).zip(floats(&s)) {
            let negative = cents < 0 && !matches!(form, Form::Parens);
            let want: f64 = format!("{}{}", if negative { "-" } else { "" }, digits(cents)).parse().unwrap();
            prop_assert_eq!(got, Some(want), "{:?}", cell);
        }
    }

    /// `:type decimal`: the exact cents, `(x)` negative. Compared without
    /// trailing zeros: a column of plain numbers loads as floats, so `.00`
    /// is gone before the cast and the scale can be less than 2.
    #[test]
    fn decimal_reads_each_amount_exactly(rows in amounts()) {
        let cells: Vec<String> = rows.iter().map(|&(c, f)| written(c, f)).collect();
        let (mut s, _tmp) = sheet(&cells);
        s.cast_column("m", "decimal").unwrap();
        let df = s.view_plan().collect().unwrap();
        let got = df.column("m").unwrap().cast(&DataType::String).unwrap();
        let got: Vec<Option<&str>> = got.str().unwrap().iter().collect();
        for ((&(cents, _), cell), got) in rows.iter().zip(&cells).zip(got) {
            let want = format!("{}{}", if cents < 0 { "-" } else { "" }, digits(cents));
            prop_assert_eq!(got.map(trimmed), Some(trimmed(&want)), "{:?}", cell);
        }
    }

    /// `$` on a column of numbers keeps each value, bit for bit, however
    /// the file writes it (`2.5e20`, `1e-7`).
    #[test]
    fn currency_keeps_a_number_column(vals in proptest::collection::vec(
        prop_oneof![-1e300f64..1e300, -1e-3f64..1e-3, any::<i32>().prop_map(f64::from)], 1..12)
    ) {
        let cells: Vec<String> = vals.iter().map(|v| format!("{v:e}")).collect();
        let (mut s, _tmp) = sheet(&cells);
        s.cast_column("m", "currency").unwrap();
        for (v, got) in vals.iter().zip(floats(&s)) {
            prop_assert_eq!(got.map(f64::to_bits), Some(v.to_bits()), "{:e}", v);
        }
    }
}
