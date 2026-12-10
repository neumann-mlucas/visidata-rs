//! Number formats against their oracles. The app, the Python export and the
//! SQL export must show a number the same way: `NumFmt::float`/`int` must
//! equal Python's `str.format`/`%` and DuckDB's `format`/`printf` of `sql`.
//! Each oracle runs once per test on a batch of cases.

use std::process::Command;

use proptest::prelude::*;
use proptest::strategy::ValueTree;
use proptest::test_runner::TestRunner;

use super::*;

/// A format `parse` accepts: Python's brace style or C's `%` style.
fn format() -> impl Strategy<Value = String> {
    // a format that starts with `%` is C style, as in VisiData's `numericFormatter`
    let prefix = || proptest::sample::select(&["", "$", "€ ", "("][..]);
    let affix = || proptest::sample::select(&["", " kg", ")", "%"][..]);
    let digits =
        proptest::option::of(0..=15u8).prop_map(|d| d.map_or(String::new(), |d| format!(".{d}")));
    let brace = (
        prefix(),
        proptest::sample::select(&["", ",", "_"][..]),
        digits.clone(),
        proptest::sample::select(&["f", "e", "%", "d", ""][..]),
        affix(),
    )
        .prop_map(|(p, g, d, t, s)| match t {
            "d" | "" => format!("{p}{{:{g}{t}}}{s}"), // no decimals on an integer
            _ => format!("{p}{{:{g}{d}{t}}}{s}"),
        });
    let c = (digits, proptest::sample::select(&["f", "e", "d", "i"][..]), affix()).prop_map(
        |(d, t, s)| match t {
            "d" | "i" => format!("%{t}{}", s.replace('%', "")),
            _ => format!("%{d}{t}{}", s.replace('%', "")),
        },
    );
    prop_oneof![3 => brace, 1 => c]
}

#[derive(Debug, Clone, Copy)]
enum Value {
    Float(f64),
    Int(i64),
}

fn value() -> impl Strategy<Value = Value> {
    prop_oneof![
        3 => proptest::sample::select(
            &[0.0, -0.0, 0.5, 1.5, 2.5, -0.005, 0.125, 2.675, 1e-7, 123456.789, 1e15, 9.3e18, 1e21, -1.5e30, -1e300][..]
        )
        .prop_map(Value::Float),
        3 => (-1e7..1e7f64).prop_map(Value::Float),
        1 => proptest::sample::select(&[f64::NAN, f64::INFINITY, f64::NEG_INFINITY][..])
            .prop_map(Value::Float),
        2 => prop_oneof![Just(0i64), Just(-1), Just(1000), Just(i64::MIN), Just(i64::MAX), any::<i64>()]
            .prop_map(Value::Int),
    ]
}

/// A case the app formats: an integer type takes integers only, as
/// `fits_float` says, and Python raises on `%d` of a NaN or an infinity.
fn case() -> impl Strategy<Value = (NumFmt, Value)> {
    (format(), value()).prop_map(|(f, v)| (NumFmt::parse(&f).unwrap(), v)).prop_filter(
        "Python has no text for it",
        |(f, v)| match v {
            Value::Float(x) => f.fits_float() && (f.kind != Kind::Int || x.is_finite()),
            Value::Int(_) => true,
        },
    )
}

impl NumFmt {
    fn show(&self, v: Value) -> String {
        match v {
            Value::Float(x) => self.float(x),
            Value::Int(n) => self.int(n),
        }
    }
}

/// `n` cases, the same in every run; `PROPTEST_CASES` scales them.
fn cases(n: usize) -> Vec<(NumFmt, Value)> {
    let n = std::env::var("PROPTEST_CASES").ok().and_then(|c| c.parse().ok()).unwrap_or(n);
    let mut runner = TestRunner::deterministic();
    let strategy = case();
    (0..n).map(|_| strategy.new_tree(&mut runner).unwrap().current()).collect()
}

/// `cmd`'s stdout with `input` on its stdin (argv holds 128 KB at most), or
/// `None` when the tool is missing and not required.
fn run(cmd: &mut Command, input: String) -> Option<String> {
    use std::io::Write;
    use std::process::Stdio;
    let child = cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn();
    let mut child = match child {
        Ok(c) => c,
        Err(e) => {
            assert!(
                std::env::var_os("VDRS_REQUIRE_TOOLS").is_none(),
                "VDRS_REQUIRE_TOOLS: {cmd:?}: {e}"
            );
            return None;
        }
    };
    // a thread writes, so a full stdout pipe can't stall the child
    let mut stdin = child.stdin.take().unwrap();
    let writer = std::thread::spawn(move || stdin.write_all(input.as_bytes()));
    let out = child.wait_with_output().unwrap();
    writer.join().unwrap().unwrap();
    assert!(out.status.success(), "{cmd:?}: {}", String::from_utf8_lossy(&out.stderr));
    Some(String::from_utf8(out.stdout).unwrap())
}

/// Each mismatch as a line; the test fails when there is one.
fn compare(cases: &[(NumFmt, Value)], oracle: &str, got: Vec<String>) {
    assert_eq!(got.len(), cases.len(), "{oracle} printed one line per case");
    let bad: Vec<String> = cases
        .iter()
        .zip(got)
        .filter(|((f, v), want)| f.show(*v) != *want)
        .map(|((f, v), want)| {
            format!("{:?} of {v:?}: vdrs {:?}, {oracle} {want:?}", f.text(), f.show(*v))
        })
        .collect();
    assert!(bad.is_empty(), "{} of {} cases differ:\n{}", bad.len(), cases.len(), bad.join("\n"));
}

proptest! {
    #[test]
    fn any_text_parses_without_panicking(s in "\\PC{0,12}|[%{].{0,8}") {
        let _ = NumFmt::parse(&s);
    }

    #[test]
    fn text_parses_back_to_the_format(f in format()) {
        let f = NumFmt::parse(&f).unwrap();
        prop_assert_eq!(NumFmt::parse(&f.text()), Ok(f.clone()), "{}", f.text());
    }
}

#[test]
fn formats_as_python_does() {
    let cases = cases(512);
    let python = std::env::var("VDRS_PYTHON").unwrap_or_else(|_| "python3".into());
    let lines: Vec<String> = cases
        .iter()
        .map(|(f, v)| {
            let v = match v {
                Value::Float(x) => serde_json::json!(format!("{x:?}")),
                Value::Int(n) => serde_json::json!(n),
            };
            serde_json::json!([f.text(), f.c_style, v]).to_string()
        })
        .collect();
    let script = "import json, sys\n\
        for line in sys.stdin:\n\
        \x20   f, c, v = json.loads(line)\n\
        \x20   v = float(v) if isinstance(v, str) else v\n\
        \x20   print(json.dumps(f % v if c else f.format(v)))\n";
    let Some(out) = run(Command::new(python).args(["-c", script]), lines.join("\n")) else {
        return;
    };
    compare(&cases, "python", out.lines().map(|l| serde_json::from_str(l).unwrap()).collect());
}

#[test]
fn sql_formats_as_the_app_does() {
    // Where DuckDB differs from the app and Python, which write every digit:
    // a fixed or percent format of 1e17 and more gets inexact digits past
    // the 17th, and so does `%d` of a float past HUGEINT (1.7e38).
    let fits = |(f, v): &(NumFmt, Value)| {
        let x = match *v {
            Value::Float(x) => x,
            Value::Int(n) => n as f64,
        };
        let scaled = if f.kind == Kind::Percent { x * 100.0 } else { x };
        let exact_below = if f.kind == Kind::Int { 1.7e38 } else { 1e17 };
        match (f.kind, v) {
            (Kind::Exp, _) | (Kind::Int, Value::Int(_)) => true,
            _ => scaled.is_nan() || scaled.abs() < exact_below,
        }
    };
    let cases: Vec<_> = cases(512).into_iter().filter(fits).collect();
    let rows: Vec<String> = cases
        .iter()
        .enumerate()
        .map(|(i, (f, v))| {
            let v = match v {
                Value::Float(x) => format!("CAST('{x:?}' AS DOUBLE)"),
                Value::Int(n) => format!("CAST({n} AS BIGINT)"),
            };
            format!("SELECT {i} AS i, {} AS s FROM (SELECT {v} AS v)", f.sql("v"))
        })
        .collect();
    let sql = format!("{} ORDER BY i", rows.join(" UNION ALL "));
    let Some(out) = run(Command::new("duckdb").arg("-json"), sql + ";") else { return };
    let rows: Vec<serde_json::Value> = serde_json::from_str(&out).unwrap();
    compare(&cases, "duckdb", rows.iter().map(|r| r["s"].as_str().unwrap().to_string()).collect());
}
