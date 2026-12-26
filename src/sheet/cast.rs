//! View casts: `#` `%` `~` `@` and the expressions behind them.

use super::*;

/// Layouts `@` tries, each with the exact shape it applies to.
pub const DATE_LAYOUTS: [(&str, &str); 12] = [
    ("%Y-%m-%d", r"^\d{4}-\d{1,2}-\d{1,2}$"),
    ("%Y/%m/%d", r"^\d{4}/\d{1,2}/\d{1,2}$"),
    ("%m/%d/%Y", r"^\d{1,2}/\d{1,2}/\d{4}$"),
    ("%m/%d/%y", r"^\d{1,2}/\d{1,2}/\d{2}$"),
    ("%d.%m.%Y", r"^\d{1,2}\.\d{1,2}\.\d{4}$"),
    ("%d.%m.%y", r"^\d{1,2}\.\d{1,2}\.\d{2}$"),
    ("%Y%m%d", r"^\d{8}$"),
    ("%d %b %Y", r"^\d{1,2} [A-Za-z]{3} \d{4}$"),
    ("%b %d %Y", r"^[A-Za-z]{3} \d{1,2} \d{4}$"),
    ("%b %d, %Y", r"^[A-Za-z]{3} \d{1,2}, \d{4}$"),
    ("%B %d, %Y", r"^[A-Za-z]+ \d{1,2}, \d{4}$"),
    ("%d %B %Y", r"^\d{1,2} [A-Za-z]+ \d{4}$"),
];
/// A trailing time part, dropped before parsing.
pub const DATE_TIME_PART: &str = r"(T| +)\d{1,2}:\d{2}.*$";
/// The time of day in a [`DATE_TIME_PART`]: hours, minutes, seconds, `a`/`p`
/// (S-38 C). Fractions of a second and time zones are ignored.
pub const TIME_OF_DAY: &str = r"(?:T| +)(\d{1,2}):(\d{2})(?::(\d{2}))?(?:\.\d+)?\s*([aApP])?";

/// What `@` casts to: `Datetime[μs]` when the loaded rows of text `column`
/// hold a time (VisiData's date keeps it, S-38 C), a datetime column stays
/// one, else `Date`. ponytail: decides from the loaded window (dispatch reads
/// nothing more, S-33 D6); a time only in later rows is dropped, and `@` warns
/// when rows weren't all loaded. Scan the view in a job (`scan_edit`) if the
/// warning gets hit.
pub fn date_cast_type(s: &Sheet, column: &str) -> DataType {
    let base = s.plan.clone().collect_schema().ok();
    let base = base.and_then(|b| b.get(column).cloned());
    if let Some(dt @ DataType::Datetime(..)) = base {
        return dt;
    }
    let shown = s.window().and_then(|w| w.column(column).ok());
    let timed = shown
        .and_then(|c| c.str().ok())
        .map(|t| t.contains(DATE_TIME_PART, false).is_ok_and(|m| m.any()));
    let cast = s.view.cast_of(column).map(|t| &t.dtype);
    match (timed, cast) {
        (Some(true), _) => DataType::Datetime(TimeUnit::Microseconds, None),
        (None, Some(dt @ DataType::Datetime(..))) => dt.clone(),
        _ => DataType::Date,
    }
}

/// `z#` (VisiData type-len, S-46 B2): the view cast that shows each value's
/// length ([`len_expr`]). No other cast picks this type: `#` casts to Int64.
pub const LEN_CAST: DataType = DataType::UInt32;

/// A type cast of `name` (loaded as `base`) to `dt`; text dates parse
/// leniently, [`LEN_CAST`] gives lengths. `parse` (`z%`, `z@`) reads text its way.
pub(crate) fn cast_expr(
    name: &str,
    dt: &DataType,
    base: Option<&DataType>,
    parse: Option<&TextParse>,
) -> Expr {
    let text = base == Some(&DataType::String);
    // `is_numeric` holds a decimal (`:type decimal`), which `cast(Date)` refuses
    let number = base.is_some_and(|t| t.is_numeric() || *t == DataType::Boolean);
    match (parse, dt) {
        (Some(TextParse::Si), _) if text => return si_float(name),
        (Some(TextParse::Date(fmt)), DataType::Date | DataType::Datetime(..)) if text => {
            return date_as(name, fmt, dt);
        }
        _ => {}
    }
    match dt {
        dt if *dt == LEN_CAST => len_expr(name, base).alias(name),
        DataType::Date if text => lenient_date(name),
        DataType::Datetime(..) if text => lenient_datetime(name),
        DataType::Date | DataType::Datetime(..) if number => epoch_seconds(name, dt),
        _ => col(name).cast(dt.clone()).alias(name),
    }
}

/// VisiData `si_prefixes`: suffix, multiplier (`1000 ** i`, as Python rounds
/// it). `.` is VisiData's no-op one.
pub const SI_PREFIXES: [(&str, f64); 12] = [
    ("p", 1e-12),
    ("n", 1e-9),
    ("u", 1e-6),
    ("m", 1e-3),
    (".", 1.0),
    ("k", 1e3),
    ("K", 1e3),
    ("M", 1e6),
    ("G", 1e9),
    ("T", 1e12),
    ("P", 1e15),
    ("Q", 1e18),
];

/// `z%` (VisiData floatsi): text as a float, a last-character SI suffix
/// multiplying it (`1.2k` → 1200). Text that isn't a number is null.
fn si_float(name: &str) -> Expr {
    let s = col(name).str().strip_chars(lit(NULL));
    let last = s.clone().str().tail(lit(1i64));
    let mult = SI_PREFIXES.iter().rev().fold(lit(NULL).cast(DataType::Float64), |rest, (p, e)| {
        when(last.clone().eq(lit(*p))).then(lit(*e)).otherwise(rest)
    });
    let head = s.clone().str().head(lit(-1i64)).cast(DataType::Float64);
    when(mult.clone().is_not_null())
        .then(head * mult)
        .otherwise(s.cast(DataType::Float64))
        .alias(name)
}

/// Whether strftime format `fmt` holds a time of day: `z@` then makes a
/// datetime, not a date.
pub fn fmt_has_time(fmt: &str) -> bool {
    ["%H", "%I", "%M", "%S", "%p", "%P", "%T", "%R", "%r", "%c", "%s", "%f", "%X", "%k", "%l", "%+"]
        .iter()
        .any(|d| fmt.contains(d))
}

/// `z@` (VisiData customdate): text parsed with `fmt` as `dt` (a date or a
/// datetime[μs]); text that doesn't match is null.
fn date_as(name: &str, fmt: &str, dt: &DataType) -> Expr {
    let opts =
        StrptimeOptions { format: Some(fmt.into()), strict: false, exact: true, cache: true };
    let s = col(name).str().strip_chars(lit(NULL));
    let e = match dt {
        DataType::Date => s.str().to_date(opts),
        _ => s.str().to_datetime(Some(TimeUnit::Microseconds), None, opts, lit("raise")),
    };
    e.cast(dt.clone()).alias(name)
}

/// VisiData `vlen`: a list's item count, a struct's non-null field count (a
/// dict's key count: a JSON Lines key a row lacks reads as a null field), else
/// the length of the value's text. Null stays null.
// ponytail: a key whose value is null doesn't count, where VisiData counts it
pub(super) fn len_expr(name: &str, base: Option<&DataType>) -> Expr {
    match base {
        Some(DataType::List(_)) => col(name).list().len().cast(LEN_CAST),
        Some(DataType::Struct(fields)) => {
            let set = (fields.iter()).map(|f| {
                let v = col(name).struct_().field_by_name(f.name());
                v.is_not_null().cast(LEN_CAST)
            });
            let keys = set.reduce(|a, b| a + b).unwrap_or(lit(0u32));
            when(col(name).is_not_null()).then(keys).otherwise(lit(NULL).cast(LEN_CAST))
        }
        _ => col(name).cast(DataType::String).str().len_chars(),
    }
}

/// A number as seconds since 1970, in UTC, as VisiData's `date` reads it
/// (`datetime.fromtimestamp`, local time there). `:export` writes the same.
pub(super) fn epoch_seconds(name: &str, dt: &DataType) -> Expr {
    let us = TimeUnit::Microseconds;
    (col(name).cast(DataType::Float64) * lit(1e6))
        .floor()
        .cast(DataType::Int64)
        .cast(DataType::Datetime(us, None))
        .cast(dt.clone())
        .alias(name)
}

/// [`lenient_date`] plus the time of day ([`TIME_OF_DAY`]); midnight
/// without one.
pub(super) fn lenient_datetime(name: &str) -> Expr {
    let t = col(name).str().strip_chars(lit(NULL));
    let part = |i| t.clone().str().extract(lit(TIME_OF_DAY), i);
    let num = |i| part(i).cast(DataType::Int64).fill_null(lit(0i64));
    let (h, ap) = (num(1), part(4).str().to_lowercase());
    let h = when(ap.clone().eq(lit("p")).and(h.clone().lt(lit(12i64))))
        .then(h.clone() + lit(12i64))
        .when(ap.eq(lit("a")).and(h.clone().eq(lit(12i64))))
        .then(lit(0i64))
        .otherwise(h);
    let secs = h * lit(3600i64) + num(2) * lit(60i64) + num(3);
    let us = TimeUnit::Microseconds;
    let day = lenient_date(name).cast(DataType::Datetime(us, None));
    (day + (secs * lit(1_000_000i64)).cast(DataType::Duration(us))).alias(name)
}

/// Text → Date trying common layouts in turn; a trailing time part is ignored
/// (`7/3/2018 1:47p` → 2018-07-03). Unparsable values become null.
/// chrono's `%Y` takes any digit count, so numeric layouts only apply to
/// strings of their exact shape (regex guard): `7/3/18` isn't year 7.
pub(super) fn lenient_date(name: &str) -> Expr {
    // drop a time part: "2018-07-03T10:00", "7/3/2018 1:47p"
    let day =
        col(name).str().strip_chars(lit(NULL)).str().replace(lit(DATE_TIME_PART), lit(""), false);
    let tries: Vec<Expr> = DATE_LAYOUTS
        .iter()
        .map(|(layout, shape)| {
            let parsed = day.clone().str().to_date(StrptimeOptions {
                format: Some((*layout).into()),
                strict: false,
                exact: true,
                cache: true,
            });
            when(day.clone().str().contains(lit(*shape), true))
                .then(parsed)
                .otherwise(lit(NULL).cast(DataType::Date))
        })
        .collect();
    coalesce(&tries).alias(name)
}

/// Short dtype label: the header badge, the columns sheet's `type`, Lua's `dtype`.
pub fn dtype_badge(dt: &DataType) -> String {
    match dt {
        DataType::Boolean => "bool".into(),
        DataType::Int8 | DataType::Int16 | DataType::Int32 | DataType::Int64 => "i".into(),
        DataType::UInt8 | DataType::UInt16 | DataType::UInt32 | DataType::UInt64 => "u".into(),
        DataType::Float32 | DataType::Float64 => "f".into(),
        DataType::Decimal(..) => "dec".into(),
        DataType::String => "str".into(),
        DataType::Date => "date".into(),
        DataType::Datetime(_, _) => "dt".into(),
        DataType::Duration(_) => "dur".into(),
        DataType::Time => "time".into(),
        DataType::List(_) => "list".into(),
        DataType::Struct(_) => "struct".into(),
        DataType::Null => "null".into(),
        other => format!("{other:?}").chars().take(5).collect(),
    }
}
