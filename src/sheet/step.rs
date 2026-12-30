//! [`PlanStep`]: an edit baked into the sheet's plan (rename, derive, setcol, …), and how it applies.

use super::columns::{AddcolAgg, Change, RollAgg, Running};
use super::*;

/// A change made to a sheet's base `plan` (as opposed to `View` state).
#[derive(Debug, Clone, PartialEq)]
pub enum PlanStep {
    Rename {
        old: String,
        new: String,
    },
    /// VisiData `$`: strip `[^0-9.-]`, cast to f64. `numeric`: the column
    /// held numbers already, cast as they are: their text may hold an
    /// exponent (`2.5e+20`) that the strip would mangle.
    Currency {
        column: String,
        numeric: bool,
    },
    /// VisiData type-decimal (S-69): `(x)` is `-x`; keep `[0-9.+-]`, cast to
    /// an exact decimal of `scale` digits after the point (read from the data).
    /// `float`: the column was a float column, cast as a number: its text
    /// may hold an exponent (`2.5e20`).
    Decimal {
        column: String,
        scale: usize,
        float: bool,
    },
    /// `:derive name = <sql expr>`; `replaces`: `name` already existed.
    Derive {
        name: String,
        expr: String,
        replaces: bool,
    },
    /// `:setcol`, `e`: `column` := `value` (None = null) on rows `rids`.
    /// `rids` behind `Arc` so undo snapshots share them.
    SetCol {
        column: String,
        value: Option<String>,
        dtype: DataType,
        rids: Arc<[u64]>,
    },
    /// `:setexpr`, `g=`: `column` := SQL `expr` on rows `rids`, cast to the
    /// column's type `dtype` (S-21 B).
    SetExpr {
        column: String,
        expr: String,
        dtype: DataType,
        rids: Arc<[u64]>,
    },
    /// `gzp`: a value per row. `patch` holds `__vdrs_rid` (u64) and
    /// `__vdrs_v` (the column's type); applied as one left join (S-18 §2.1).
    SetCells {
        column: String,
        patch: Arc<DataFrame>,
    },
    /// `d`, `gd`, `x`, `gx`: rows `rids` are gone. Not applied in the step
    /// chain: every step keeps rows, so a row id stays its position in the
    /// base; `filtered_plan` drops these rows after all steps (S-18 §2.3).
    DeleteRows {
        rids: Arc<[u64]>,
    },
    /// `a`, `ga`, `p`, `P`: new rows. `rows` holds [`ROW_ID`] (ids from
    /// [`ADDED_RID`]), [`POS`] (where they go in base order, §2.3) and the
    /// pasted values under the base's column names and types. Kept at the
    /// front of the steps: `rebuild_plan` adds them to the base, so every
    /// later step (derives, edits by id) sees them.
    AddRows {
        rows: Arc<DataFrame>,
    },
    /// `:s`, `*`, `g*` (S-28): regex `pattern` → `replacement` (Rust regex
    /// syntax, `$1`) in text `column`; `all`: every match, else the first.
    /// `rids` `None`: every row.
    Replace {
        column: String,
        pattern: String,
        replacement: String,
        all: bool,
        rids: Option<Arc<[u64]>>,
    },
    /// `:type json` (S-22 C): JSON text in `column` decoded as `dtype`, the
    /// type inferred from every value when typed.
    Json {
        column: String,
        dtype: DataType,
    },
    /// `(` (S-22): struct `column`'s fields as columns right after it.
    /// `fields`: (path into the struct, new column name); a `[i]` in a path
    /// is a list's item `i` (S-53); `after`: the columns that followed
    /// `column` when expanded.
    Expand {
        column: String,
        fields: Vec<(Vec<String>, String)>,
        after: Vec<String>,
    },
    /// `;` (S-31): new struct column `name` holding `pattern`'s capture
    /// groups in `column`'s text, one field per group (its name, else its
    /// number); null where the pattern doesn't match.
    Capture {
        column: String,
        pattern: String,
        name: String,
    },
    /// `:addcol-split` (S-101): new list column `name`, `column`'s text split
    /// at `pattern` at most `max` times (0: no limit).
    Split {
        column: String,
        pattern: String,
        max: usize,
        name: String,
    },
    /// `:lookup` (S-36 A): new column `name` = `table`'s [`LOOKUP_VALUE`]
    /// where its [`LOOKUP_KEY`] (text, unique) equals `key`'s value as text; null without a
    /// match. `link`: where `table` came from, for refreshing it (A4).
    Lookup {
        name: String,
        key: String,
        table: Arc<DataFrame>,
        link: Option<LookupLink>,
    },
    /// `:addcol-aggregate`, `:addcol-rank-sheet`, `w` (S-46 B4, S-94): new
    /// column `name`, computed from `col` within each group of rows sharing
    /// the `by` columns' values (one group when `by` is empty; nulls group
    /// together). A group aggregator ([`columns::agg_of`]) reads no `order`. The others take the rows in the `order`
    /// columns' order, each ascending or (`true`) descending (none: the rows'
    /// own order). `rank` is the dense rank (1, 2, …; ties share one) of the
    /// `order` values, null the smallest; it does not read `col`. `casts`:
    /// the types `col`, `by` and `order` are read as.
    GroupAgg {
        agg: AddcolAgg,
        col: String,
        by: Vec<String>,
        order: Vec<(String, bool)>,
        casts: Vec<(String, DataType)>,
        name: String,
    },
}

/// Column `c` as a [`PlanStep::GroupAgg`] reads it: through its view cast,
/// if it had one.
fn typed(c: &str, casts: &[(String, DataType)]) -> Expr {
    match casts.iter().find(|(n, _)| n == c) {
        Some((_, dt)) => col(c).cast(dt.clone()),
        None => col(c),
    }
}

/// `e` within each group of the `by` columns' cast values (all rows: one
/// group).
fn within(e: Expr, by: &[String], casts: &[(String, DataType)]) -> PolarsResult<Expr> {
    match by.is_empty() {
        true => Ok(e),
        false => e.over(by.iter().map(|c| typed(c, casts)).collect::<Vec<_>>()),
    }
}

/// Dense rank of the `order` tuple (see [`PlanStep::GroupAgg`]): sort, count
/// where the tuple changes, then put the counts back in row order.
fn dense_rank(order: &[(String, bool)], casts: &[(String, DataType)]) -> PolarsResult<Expr> {
    let desc: Vec<bool> = order.iter().map(|(_, d)| *d).collect();
    let keys: Vec<Expr> = order.iter().map(|(c, _)| typed(c, casts)).collect();
    let order = arg_sort_by(
        keys.clone(),
        SortMultipleOptions::default()
            .with_order_descending_multi(desc.clone())
            .with_nulls_last_multi(desc)
            .with_maintain_order(true),
    );
    let changed = any_horizontal(
        keys.into_iter()
            .map(|k| {
                let sorted = k.gather(order.clone(), false);
                sorted.clone().neq_missing(sorted.shift(lit(1)))
            })
            .collect::<Vec<_>>(),
    )?;
    let first = int_range(lit(0), len(), 1, DataType::Int64).eq(lit(0));
    let step = (first.or(changed)).cast(DataType::Int64);
    Ok(step.cum_sum(false).gather(order.arg_sort(false, false), false))
}

/// `agg` of `v` over the rows so far, already in order (S-77 §3, S-94). A
/// null value stays null, and the aggregator carries past it.
fn running(agg: Running, v: Expr) -> Expr {
    let f = |e: Expr| e.cast(DataType::Float64);
    match agg {
        Running::Sum => v.cum_sum(false),
        Running::Min => v.cum_min(false),
        Running::Max => v.cum_max(false),
        // cum_count counts the non-null values; a null value's sum is null
        Running::Mean => f(v.clone().cum_sum(false)) / f(v.cum_count(false)),
    }
}

/// The change of `v` from the row above, the rows already in order (S-77 §3,
/// S-94): null when either is null, and for `pct` when the one above is 0.
fn change(how: Change, v: Expr) -> Expr {
    let f = |e: Expr| e.cast(DataType::Float64);
    let prev = v.clone().shift(lit(1));
    match how {
        Change::Delta => v - prev,
        Change::Pct => {
            when(prev.clone().neq(lit(0))).then(f(v) / f(prev) - lit(1.0)).otherwise(lit(NULL))
        }
    }
}

/// Each row's list of `v` from `before` rows above to `after` below (VisiData
/// addcol-window): the shifted columns side by side, sliced to drop the
/// places past the first and last row (a null value inside stays).
fn window_list(v: Expr, before: usize, after: usize) -> PolarsResult<Expr> {
    let (b, a) = (before as i64, after as i64);
    // slot j holds row i − b + j
    let shifted: Vec<Expr> = (-b..=a).map(|k| v.clone().shift(lit(-k))).collect();
    let i = || int_range(lit(0), len(), 1, DataType::Int64);
    let last = len().cast(DataType::Int64) - lit(1i64);
    let first = (lit(b) - i()).clip_min(lit(0i64));
    let end = (i() + lit(a)).clip_max(last) - i() + lit(b);
    Ok(concat_list(shifted)?.list().slice(first.clone(), end - first + lit(1i64)))
}

/// `agg` (S-90) of each row's window of `v`: the row and the `n - 1` above
/// it, fewer at the start. The window skips nulls; a row with a null value,
/// or with no value in its window, gets null (S-94).
fn rolling_agg(v: Expr, agg: RollAgg, n: usize) -> Expr {
    let opts = RollingOptionsFixedWindow { window_size: n, min_periods: 1, ..Default::default() };
    let present = v.clone().is_not_null();
    let r = match agg {
        RollAgg::Sum => v.rolling_sum(opts),
        RollAgg::Mean => v.rolling_mean(opts),
        RollAgg::Min => v.rolling_min(opts),
        RollAgg::Max => v.rolling_max(opts),
        RollAgg::Stdev => v.rolling_std(RollingOptionsFixedWindow {
            fn_params: Some(RollingFnParams::Var(RollingVarParams { ddof: 1 })),
            ..opts
        }),
    };
    when(present).then(r).otherwise(lit(NULL))
}

/// `f` of `v` with the rows in the `order` columns' order (stable; nulls
/// last), the result back in row order. No columns: the rows' own order.
fn in_order(
    f: impl Fn(Expr) -> PolarsResult<Expr>,
    v: Expr,
    order: &[(String, bool)],
    casts: &[(String, DataType)],
) -> PolarsResult<Expr> {
    if order.is_empty() {
        return f(v);
    }
    let keys: Vec<Expr> = order.iter().map(|(c, _)| typed(c, casts)).collect();
    let desc: Vec<bool> = order.iter().map(|(_, d)| *d).collect();
    let opts = SortMultipleOptions::default()
        .with_order_descending_multi(desc)
        .with_nulls_last(true)
        .with_maintain_order(true);
    let idx = arg_sort_by(keys, opts);
    Ok(f(v.gather(idx.clone(), false))?.gather(idx.arg_sort(false, false), false))
}

/// A live lookup's source: `column` of sheet `sheet` by `their_key`, as
/// collected when that sheet's [`Sheet::lookup_stamp`] was `stamp`.
#[derive(Debug, Clone, PartialEq)]
pub struct LookupLink {
    pub sheet: SheetId,
    pub their_key: String,
    pub column: String,
    pub stamp: String,
}

/// First id of an added row; source rows' ids are positions, far below.
pub const ADDED_RID: u64 = 1 << 62;
/// Position key column of added rows (source rows: their id).
pub const POS: &str = "__vdrs_pos";

/// `steps` on top of `plan`. Polars recurses once per plan node, and in a
/// debug build about 30 chained `with_column`s overflow a 2 MiB stack, so a
/// run of column steps goes into one `with_columns`: a step joins the run
/// unless it reads a column the run writes, and an edit of a column the run
/// already writes wraps that column's expression (nested expressions are
/// cheap, 1600 deep is fine).
pub(super) fn apply_steps(mut plan: LazyFrame, steps: &[PlanStep]) -> PolarsResult<LazyFrame> {
    let mut run: Vec<(String, Expr)> = Vec::new();
    let flush = |plan: LazyFrame, run: &mut Vec<(String, Expr)>| match run.is_empty() {
        true => plan,
        false => plan.with_columns(
            std::mem::take(run).into_iter().map(|(n, e)| e.alias(n)).collect::<Vec<_>>(),
        ),
    };
    for step in steps {
        let Some(target) = step.column_target() else {
            plan = step.apply(flush(plan, &mut run))?;
            continue;
        };
        // what it reads apart from the target's value so far, which the run supplies
        let own = step.column_value(col(CURRENT))?;
        let clash = reads(&own).is_none_or(|r| r.iter().any(|c| run.iter().any(|(n, _)| n == c)));
        if clash {
            plan = flush(plan, &mut run);
        }
        let current =
            run.iter().find(|(n, _)| n == target).map_or_else(|| col(target), |(_, e)| e.clone());
        let e = step.column_value(current)?;
        match run.iter_mut().find(|(n, _)| n == target) {
            Some(slot) => slot.1 = e,
            None => run.push((target.to_string(), e)),
        }
    }
    Ok(flush(plan, &mut run))
}

/// Stands for a column step's target in [`apply_steps`]; never a real column.
const CURRENT: &str = "\0vdrs_current";

/// The columns `e` reads; None when it selects them some other way (a pattern).
fn reads(e: &Expr) -> Option<Vec<PlSmallStr>> {
    let mut out = Vec::new();
    for node in e {
        match node {
            Expr::Column(n) => out.push(n.clone()),
            Expr::Selector(_) => return None,
            _ => {}
        }
    }
    Some(out)
}

/// The digits [`PlanStep::Decimal`] keeps of a cell's text (`[0-9.+-]`),
/// with a leading `-` when they were in parentheses (an accounting
/// negative: `(12.34)`, `$(12.34)`).
pub(crate) fn decimal_digits(current: Expr) -> Expr {
    let kept =
        current.cast(DataType::String).str().replace_all(lit(r"[^0-9.+\-()]"), lit(""), false);
    let paren =
        kept.clone().str().starts_with(lit("(")).and(kept.clone().str().ends_with(lit(")")));
    let digits = kept.str().replace_all(lit("[()]"), lit(""), false);
    when(paren).then(concat_str([lit("-"), digits.clone()], "", false)).otherwise(digits)
}

/// A float column's values as text without an exponent (`2.5e20` →
/// `250000000000000000000`): the digits after the point give the scale.
fn float_text(current: Expr) -> Expr {
    current.map(
        |c| {
            let f = c.cast(&DataType::Float64)?;
            let out: StringChunked = f.f64()?.iter().map(|v| v.map(|v| format!("{v}"))).collect();
            Ok(out.with_name(c.name().clone()).into_column())
        },
        |_, field| Ok(Field::new(field.name().clone(), DataType::String)),
    )
}

/// [`PlanStep::Decimal`]'s value as `Decimal(38, scale)`: a float column's
/// number, else the digits of the text (VisiData's rule); null where they
/// don't read as a number. A float goes through its text: Polars' (and
/// DuckDB's) float-to-decimal cast is off in the last digits (`2.5e20`
/// gives `249999999999999989577.99…`), the text cast is exact.
fn decimal_value(current: Expr, scale: usize, float: bool) -> Expr {
    let d = DataType::Decimal(38, scale);
    match float {
        true => current.cast(DataType::String).cast(d),
        false => decimal_digits(current).cast(d),
    }
}

/// A list or struct column takes only the length type: Polars casts it to
/// nothing else, where VisiData shows an error in each cell.
pub(crate) fn refuse_nested(schema: &Schema, column: &str) -> PolarsResult<()> {
    if schema.get(column).is_some_and(DataType::is_nested) {
        polars_bail!(InvalidOperation: "{column} holds lists or structs: only the length type fits");
    }
    Ok(())
}

/// `$` / `:type currency` on `column`: its step.
pub fn currency_step(mut plan: LazyFrame, column: &str) -> PolarsResult<PlanStep> {
    let schema = plan.collect_schema()?;
    refuse_nested(&schema, column)?;
    let numeric = schema.get(column).is_some_and(|t| t.is_primitive_numeric());
    Ok(PlanStep::Currency { column: column.into(), numeric })
}

/// `:type decimal` on `column`: its step. The scale is the most digits any
/// cell has after the point, at most [`DECIMAL_SCALE_MAX`]. A float column
/// counts its shortest text: trailing zeros of the file are gone.
pub(crate) fn decimal_step(plan: LazyFrame, column: &str) -> PolarsResult<PlanStep> {
    let schema = plan.clone().collect_schema()?;
    refuse_nested(&schema, column)?;
    let float = schema.get(column).is_some_and(|t| t.is_float());
    let text = match float {
        true => float_text(col(column)),
        false => decimal_digits(col(column)),
    };
    let after = text.str().extract(lit(r"\.(\d+)"), 1).str().len_chars();
    let df = plan.select([after.max().alias("s")]).collect()?;
    let s = df.column("s")?.cast(&DataType::UInt64)?.u64()?.get(0).unwrap_or(0) as usize;
    let scale = s.min(DECIMAL_SCALE_MAX);
    Ok(PlanStep::Decimal { column: column.into(), scale, float })
}

/// 18 digits after the point leave 20 before it in a 38-digit decimal.
pub(crate) const DECIMAL_SCALE_MAX: usize = 18;

/// `vals` as the new values of one `replace_strict`, for every row. Polars
/// reads a bare list series as a pattern per row.
fn one_pattern(vals: Series) -> Expr {
    // a scalar, not a series: `Sheet::plan_key` needs the values in the plan's text
    lit(Scalar::new(DataType::List(Box::new(vals.dtype().clone())), AnyValue::List(vals)))
}

impl PlanStep {
    /// The one column a column step sets, from the columns before it: such a
    /// step is `with_column(column_value(col(target)))`.
    fn column_target(&self) -> Option<&str> {
        match self {
            PlanStep::Currency { column, .. }
            | PlanStep::Decimal { column, .. }
            | PlanStep::SetCol { column, .. }
            | PlanStep::SetExpr { column, .. }
            | PlanStep::SetCells { column, .. }
            | PlanStep::Replace { column, .. }
            | PlanStep::Json { column, .. } => Some(column),
            PlanStep::Derive { name, .. }
            | PlanStep::Capture { name, .. }
            | PlanStep::Split { name, .. }
            | PlanStep::Lookup { name, .. }
            | PlanStep::GroupAgg { name, .. } => Some(name),
            PlanStep::Rename { .. }
            | PlanStep::DeleteRows { .. }
            | PlanStep::AddRows { .. }
            | PlanStep::Expand { .. } => None,
        }
    }

    /// A column step's new value of its target, whose value so far is `current`.
    fn column_value(&self, current: Expr) -> PolarsResult<Expr> {
        let on_rows =
            |rids: &[u64], v: Expr, current: Expr| when(rid_in(rids)).then(v).otherwise(current);
        Ok(match self {
            PlanStep::Currency { numeric: true, .. } => current.cast(DataType::Float64),
            PlanStep::Currency { numeric: false, .. } => current
                .cast(DataType::String)
                .str()
                .replace_all(lit(r"[^0-9.\-]"), lit(""), false)
                .cast(DataType::Float64),
            PlanStep::Decimal { scale, float, .. } => decimal_value(current, *scale, *float),
            PlanStep::Derive { expr, .. } => crate::sqlexpr::parse(expr)?,
            PlanStep::SetCol { value, dtype, rids, .. } => on_rows(
                rids,
                match value {
                    Some(v) if *dtype == DataType::Boolean => lit(v == "true"),
                    Some(v) => lit(v.to_string()).strict_cast(dtype.clone()),
                    None => lit(Null {}).cast(dtype.clone()),
                },
                current,
            ),
            PlanStep::SetExpr { expr, dtype, rids, .. } => {
                on_rows(rids, crate::sqlexpr::parse(expr)?.cast(dtype.clone()), current)
            }
            // A value lookup, not a join: a join per pasted or numbered
            // column nests the plan until collecting it overflows the stack.
            PlanStep::SetCells { patch, .. } => {
                let rids = patch.column(ROW_ID)?.as_materialized_series().clone();
                let vals = patch.column(PATCH_VAL)?.as_materialized_series().clone();
                let dtype = vals.dtype().clone();
                col(ROW_ID).replace_strict(lit(rids), one_pattern(vals), Some(current), Some(dtype))
            }
            PlanStep::Replace { pattern, replacement, all, rids, .. } => {
                let s = current.clone().str();
                let (p, r) = (lit(pattern.as_str()), lit(replacement.as_str()));
                let v = match all {
                    true => s.replace_all(p, r, false),
                    false => s.replace(p, r, false),
                };
                match rids {
                    Some(rids) => on_rows(rids, v, current),
                    None => v,
                }
            }
            PlanStep::Json { dtype, .. } => current.str().json_decode(dtype.clone()),
            PlanStep::Lookup { key, table, .. } => {
                let keys = table.column(LOOKUP_KEY)?.as_materialized_series().clone();
                let vals = table.column(LOOKUP_VALUE)?.as_materialized_series().clone();
                let dtype = vals.dtype().clone();
                super::lookup::lookup_key(col(key.as_str())).replace_strict(
                    lit(keys),
                    one_pattern(vals),
                    Some(lit(NULL).cast(dtype.clone())),
                    Some(dtype),
                )
            }
            PlanStep::Capture { column, pattern, .. } => {
                let text = col(column.as_str()).cast(DataType::String);
                let fields = capture_fields(pattern)?.into_iter().enumerate().map(|(i, f)| {
                    let p = lit(pattern.as_str());
                    text.clone().str().extract(p, i + 1).alias(f)
                });
                when(text.clone().str().contains(lit(pattern.as_str()), true))
                    .then(as_struct(fields.collect()))
                    .otherwise(lit(NULL))
            }
            PlanStep::Split { column, pattern, max, .. } => {
                let text = col(column.as_str()).cast(DataType::String);
                let items = text.clone().str().split_regex(lit(pattern.as_str()), true);
                if *max == 0 {
                    return Ok(items);
                }
                let max = u32::try_from(*max).unwrap_or(u32::MAX);
                // the text after the last split, its matches included
                let pieces = text.str().split_regex_inclusive(lit(pattern.as_str()), true);
                let rest = pieces.list().slice(lit(max), lit(NULL)).list().join(lit(""), true);
                when(items.clone().list().len().gt(lit(max).cast(DataType::UInt64) + lit(1u64)))
                    .then(concat_list([items.clone().list().head(lit(max)), rest])?)
                    .otherwise(items)
            }
            PlanStep::GroupAgg { agg, col: c, by, order, casts, .. } => {
                let v = typed(c, casts);
                let e = match *agg {
                    AddcolAgg::Rank => dense_rank(order, casts)?,
                    AddcolAgg::Group(a) => columns::agg_of(v, a),
                    AddcolAgg::Running(r) => in_order(|v| Ok(running(r, v)), v, order, casts)?,
                    AddcolAgg::Change(how) => in_order(|v| Ok(change(how, v)), v, order, casts)?,
                    AddcolAgg::Rolling { agg, rows } => {
                        in_order(|v| Ok(rolling_agg(v, agg, rows.get())), v, order, casts)?
                    }
                    AddcolAgg::Window { before, after } => {
                        in_order(|v| window_list(v, before, after), v, order, casts)?
                    }
                };
                within(e, by, casts)?
            }
            PlanStep::Rename { .. }
            | PlanStep::DeleteRows { .. }
            | PlanStep::AddRows { .. }
            | PlanStep::Expand { .. } => unreachable!("not a column step"),
        })
    }

    /// This edit on top of `plan`. The one definition: edits run through here
    /// when made and again when `:tail` swaps in a grown base table.
    pub(super) fn apply(&self, plan: LazyFrame) -> PolarsResult<LazyFrame> {
        if let Some(t) = self.column_target() {
            return Ok(plan.with_column(self.column_value(col(t))?.alias(t)));
        }
        Ok(match self {
            PlanStep::Rename { old, new } => plan.rename([old.as_str()], [new.as_str()], true),
            PlanStep::Expand { column, fields, after } => {
                let kids = (fields.iter())
                    .map(|(path, name)| path_expr(column, path).alias(name.as_str()));
                let head = all().exclude_cols(after.clone()).as_expr();
                let tail = cols(after.clone()).as_expr();
                plan.select(std::iter::once(head).chain(kids).chain([tail]).collect::<Vec<_>>())
            }
            _ => plan, // DeleteRows, AddRows: see their docs
        })
    }
}

impl PlanStep {
    /// The column this step writes, if any (S-18 §2.2).
    pub(super) fn writes(&self) -> Option<&str> {
        match self {
            PlanStep::Rename { new, .. } => Some(new),
            _ => self.column_target(),
        }
    }

    /// The address of the row ids or rows this step holds. A step never
    /// changes them and its copies share them, so of two sheets alive at the
    /// same time, steps with one address hold the same.
    pub(super) fn held(&self) -> Option<usize> {
        match self {
            PlanStep::SetCol { rids, .. }
            | PlanStep::SetExpr { rids, .. }
            | PlanStep::DeleteRows { rids }
            | PlanStep::Replace { rids: Some(rids), .. } => Some(rids.as_ptr() as usize),
            PlanStep::SetCells { patch: rows, .. }
            | PlanStep::AddRows { rows }
            | PlanStep::Lookup { table: rows, .. } => Some(Arc::as_ptr(rows) as usize),
            _ => None,
        }
    }

    /// The rows an edit writes; `None`: every row (or not an edit).
    fn edited_rids(&self) -> PolarsResult<Option<Vec<u64>>> {
        Ok(match self {
            PlanStep::SetCol { rids, .. } | PlanStep::SetExpr { rids, .. } => Some(rids.to_vec()),
            PlanStep::Replace { rids, .. } => rids.as_deref().map(<[u64]>::to_vec),
            PlanStep::SetCells { patch, .. } => Some(rid_values(patch)?),
            _ => None,
        })
    }

    pub fn is_edit(&self) -> bool {
        matches!(
            self,
            PlanStep::SetCol { .. }
                | PlanStep::SetExpr { .. }
                | PlanStep::Replace { .. }
                | PlanStep::SetCells { .. }
                | PlanStep::DeleteRows { .. }
                | PlanStep::AddRows { .. }
        )
    }

    /// A literal edit (`SetCol`, `SetCells`) as its `__vdrs_rid`/`__vdrs_v` patch.
    fn patch(&self) -> Option<PolarsResult<DataFrame>> {
        Some(match self {
            PlanStep::SetCells { patch, .. } => Ok((**patch).clone()),
            PlanStep::SetCol { value, dtype, rids, .. } => {
                let n = rids.len();
                let v = match value {
                    Some(v) if *dtype == DataType::Boolean => {
                        Ok(Series::new(PATCH_VAL.into(), vec![v == "true"; n]))
                    }
                    Some(v) => {
                        Series::new(PATCH_VAL.into(), vec![v.as_str(); n]).strict_cast(dtype)
                    }
                    None => Ok(Series::full_null(PATCH_VAL.into(), n, dtype)),
                };
                v.and_then(|v| {
                    DataFrame::new_infer_height(vec![
                        Column::new(ROW_ID.into(), &rids[..]),
                        v.into_column(),
                    ])
                })
            }
            _ => return None,
        })
    }

    /// `self` then `next`, both literal edits of one column, as one
    /// `SetCells`: `next`'s rows win. Keeps the plan one join deep however
    /// many cells are typed in.
    fn merged(&self, next: &PlanStep) -> Option<PolarsResult<PlanStep>> {
        let column = self.writes()?;
        if next.writes() != Some(column) {
            return None;
        }
        let (old, new) = (self.patch()?, next.patch()?);
        Some((|| {
            let (old, new) = (old?, new?);
            let ids = lit(new.column(ROW_ID)?.as_materialized_series().clone()).implode(false);
            let kept = old.lazy().filter(col(ROW_ID).is_in(ids, false).not()).collect()?;
            Ok(PlanStep::SetCells {
                column: column.to_string(),
                patch: Arc::new(kept.vstack(&new)?),
            })
        })())
    }

    /// A few words for `:undotree`.
    pub fn summary(&self) -> String {
        let rows = |n: usize| format!("{n} row{}", if n == 1 { "" } else { "s" });
        match self {
            PlanStep::Rename { old, new } => format!("rename {old} → {new}"),
            PlanStep::Currency { column, .. } => format!("type {column} currency"),
            PlanStep::Decimal { column, .. } => format!("type {column} decimal"),
            PlanStep::Json { column, .. } => format!("type {column} json"),
            PlanStep::Derive { name, expr, .. } => format!("derive {name} = {expr}"),
            PlanStep::SetCol { column, value, rids, .. } => match (rids.len(), value) {
                (1, Some(v)) => format!("edit {column} = {v}"),
                (n, Some(v)) => format!("setcol {column} = {v} on {}", rows(n)),
                (n, None) => format!("empty {column} on {}", rows(n)),
            },
            PlanStep::SetExpr { column, expr, rids, .. } => {
                format!("setexpr {column} = {expr} on {}", rows(rids.len()))
            }
            PlanStep::SetCells { column, patch } => {
                format!("paste into {column} on {}", rows(patch.height()))
            }
            PlanStep::Replace { column, pattern, replacement, rids, .. } => match rids {
                Some(r) => format!("s/{pattern}/{replacement}/ in {column} on {}", rows(r.len())),
                None => format!("s/{pattern}/{replacement}/ in {column}"),
            },
            PlanStep::DeleteRows { rids } => format!("delete {}", rows(rids.len())),
            PlanStep::AddRows { rows: r } => format!("add {}", rows(r.height())),
            PlanStep::Expand { column, .. } => format!("expand {column}"),
            PlanStep::Capture { column, pattern, .. } => format!("capture {column} {pattern}"),
            PlanStep::Split { column, pattern, .. } => format!("split {column} {pattern}"),
            PlanStep::Lookup { name, key, .. } => format!("lookup {name} by {key}"),
            PlanStep::GroupAgg { name, agg, .. } => format!("add {name} ({agg})"),
        }
    }

    /// Columns this step reads besides the one it writes.
    fn reads(&self) -> Vec<String> {
        match self {
            PlanStep::SetExpr { expr, .. } => crate::sqlexpr::parse(expr)
                .map(|e| e.meta().root_names().iter().map(|n| n.to_string()).collect())
                .unwrap_or_default(),
            PlanStep::Lookup { key, .. } => vec![key.clone()],
            PlanStep::GroupAgg { col, by, order, .. } => std::iter::once(col)
                .chain(by)
                .chain(order.iter().map(|(c, _)| c))
                .cloned()
                .collect(),
            _ => Vec::new(),
        }
    }
}

/// A list item in an [`PlanStep::Expand`] path: `[3]` → 3.
pub fn list_index(step: &str) -> Option<i64> {
    step.strip_prefix('[')?.strip_suffix(']')?.parse().ok()
}

/// `column`'s value down `path`: struct fields, `[i]` list items (null past
/// the end).
pub fn path_expr(column: &str, path: &[String]) -> Expr {
    path.iter().fold(col(column), |e, f| match list_index(f) {
        Some(i) => e.list().get(lit(i), true),
        None => e.struct_().field_by_name(f),
    })
}

/// Whether `:addcol-split` can split at `pattern`: a regex that never matches
/// empty text (engines disagree on where such a match splits).
pub(super) fn check_split(pattern: &str) -> Result<(), String> {
    let re = regex::Regex::new(pattern).map_err(|e| format!("bad regex: {e}"))?;
    match ["", "a "].iter().any(|t| re.find_iter(t).any(|m| m.is_empty())) {
        true => Err(format!("addcol-split: {pattern} matches empty text")),
        false => Ok(()),
    }
}

/// `;`'s struct fields: each group's name, else its index from 0 (VisiData
/// expands a match tuple as `col[0]`, `col[1]`…). A pattern without a group is
/// refused with VisiData's message.
pub fn capture_fields(pattern: &str) -> PolarsResult<Vec<String>> {
    let re = regex::Regex::new(pattern).map_err(|e| polars_err!(ComputeError: "bad regex: {e}"))?;
    let names: Vec<String> = re
        .capture_names()
        .skip(1)
        .enumerate()
        .map(|(i, n)| n.map_or_else(|| i.to_string(), str::to_string))
        .collect();
    polars_ensure!(!names.is_empty(), ComputeError: "specify a capture group using parentheses");
    Ok(names)
}

/// Where an edit of `column` goes: right after the last step that writes it,
/// so later derives that read `column` see the edit (S-18 §2.2).
pub(super) fn insert_point(steps: &[PlanStep], column: &str) -> usize {
    steps
        .iter()
        .rposition(|s| match s {
            // `(` makes its field columns: their edits go after it
            PlanStep::Expand { fields, .. } => fields.iter().any(|(_, n)| n == column),
            s => s.writes() == Some(column),
        })
        .map_or(0, |i| i + 1)
}

/// A column with an edit of named rows ([`Sheet::edited_columns`]).
pub(super) struct EditedColumn {
    /// Its name after every step.
    pub shown: String,
    /// Its name at `end`, before later renames.
    pub name: String,
    /// The place after the last step that sets its values.
    pub end: usize,
}

impl Sheet {
    /// The table `state.steps` apply to: rows read so far, or the reopened source.
    pub(super) fn base_rows(&self) -> PolarsResult<LazyFrame> {
        match &self.state.tail {
            Some(live) => Ok(live.lock().rows()?.lazy()),
            None => Ok(self.state.memory_base.clone().unwrap_or_else(|| self.source.lazy.clone())),
        }
    }

    /// Plan = the base (tail rows, in-memory copy, or source) + this sheet's edits.
    pub(super) fn rebuild_plan(&mut self) -> PolarsResult<()> {
        self.plan = apply_steps(self.steps_base()?, &self.state.steps)?;
        Ok(())
    }

    /// What the steps make of `rows`, the frame of an `AddRows` step, without
    /// the rows around them.
    pub(super) fn steps_on(&self, rows: &DataFrame) -> PolarsResult<DataFrame> {
        let mut base = (*with_rids(self.base_rows()?).collect_schema()?).clone();
        for s in &self.state.steps {
            if let PlanStep::AddRows { rows } = s {
                for (n, d) in rows.schema().iter().filter(|(n, _)| *n != POS) {
                    if !base.contains(n) {
                        base.insert(n.clone(), d.clone());
                    }
                }
            }
        }
        let empty = DataFrame::empty_with_schema(&base).lazy();
        let args = UnionArgs { diagonal: true, ..Default::default() };
        let rows = concat([empty, rows.clone().lazy().drop(cols([POS]))], args)?;
        apply_steps(rows, &self.state.steps)?.collect()
    }

    /// The schema each of `state.steps` reads, in step order: `:export`
    /// writes SQL for the types a step sees.
    pub(crate) fn step_schemas(&self) -> PolarsResult<Vec<SchemaRef>> {
        let mut plan = match &self.state.lineage {
            Some(l) if self.state.memory_base.is_none() => l.rows.clone(),
            _ => self.steps_base()?,
        };
        let mut out = Vec::with_capacity(self.state.steps.len());
        for step in &self.state.steps {
            out.push(plan.collect_schema()?);
            plan = step.apply(plan)?;
        }
        Ok(out)
    }

    /// The plan the steps apply to: the base plus its added rows.
    fn steps_base(&self) -> PolarsResult<LazyFrame> {
        let first = self.state.tail.as_ref().map_or(0, |l| l.lock().first_rid());
        let mut plan = with_rids_from(self.base_rows()?, first);
        let added: Vec<LazyFrame> = self
            .state
            .steps
            .iter()
            .filter_map(|s| match s {
                PlanStep::AddRows { rows } => Some((**rows).clone().lazy()),
                _ => None,
            })
            .collect();
        if !added.is_empty() {
            // B25: the base is in POS order already (ids ascend), so the added
            // rows, sorted, merge into it; only they are sorted, not the base.
            // Each side gets the other's columns (null) in one order first.
            let base = plan.with_column(col(ROW_ID).cast(DataType::Float64).alias(POS));
            let args = UnionArgs { diagonal: true, ..Default::default() };
            let rows = std::iter::once(base.clone().limit(0)).chain(added.iter().cloned());
            let rows = concat(rows.collect::<Vec<_>>(), args)?
                .sort([POS], SortMultipleOptions::default().with_maintain_order(true));
            let empty = added.into_iter().map(|a| a.limit(0));
            let base = concat(std::iter::once(base).chain(empty).collect::<Vec<_>>(), args)?;
            plan = base.merge_sorted(rows, [POS], true)?.drop(cols([POS]));
        }
        // Deleted rows leave before any step reads them: an aggregate,
        // rank or window column must not count them.
        let deleted = self.deleted_rids();
        if !deleted.is_empty() {
            plan = plan.filter(rid_in(&deleted).not());
        }
        Ok(plan)
    }

    /// A column name that, lower-cased, two columns share at some step of
    /// the plan: DuckDB folds the case of identifiers, so its export can't
    /// hold both. A rename moves a name; other steps add what they write
    /// (the same name again is the same column).
    pub fn case_clash(&self) -> Option<String> {
        let schema = self.source.lazy.clone().collect_schema().ok()?;
        let mut names: Vec<String> = Vec::new();
        let add = |names: &mut Vec<String>, n: &str| -> Option<String> {
            if names.iter().any(|m| m == n) {
                return None;
            }
            let low = n.to_lowercase();
            if names.iter().any(|m| m.to_lowercase() == low) {
                return Some(low);
            }
            names.push(n.to_string());
            None
        };
        for n in schema.iter_names() {
            if let Some(c) = add(&mut names, n) {
                return Some(c);
            }
        }
        for step in &self.state.steps {
            let added: Vec<&str> = match step {
                PlanStep::Rename { old, new } => {
                    names.retain(|n| n != old);
                    vec![new]
                }
                PlanStep::Expand { fields, .. } => fields.iter().map(|(_, n)| n.as_str()).collect(),
                s => s.writes().into_iter().collect(),
            };
            for n in added {
                if let Some(c) = add(&mut names, n) {
                    return Some(c);
                }
            }
        }
        None
    }

    /// Put an edit of `column` at its [`insert_point`] and rebuild the plan.
    /// Unchanged on error; the undo step is the caller's.
    /// An expression edit also goes after the last writer of each column it reads.
    pub(super) fn insert_edit(&mut self, column: &str, step: PlanStep) -> PolarsResult<()> {
        self.check_writable(column).map_err(|e| PolarsError::ComputeError(e.into()))?;
        let rids = step.edited_rids()?;
        let at = std::iter::once(column.to_string())
            .chain(step.reads())
            .map(|c| insert_point(&self.state.steps, &c))
            .max()
            .unwrap_or(0);
        let undo = self.place_edit(at, step)?;
        let checked = self.rebuild_plan().and_then(|()| {
            self.check_edit(&[column], rids.as_deref())
                .map_err(|e| PolarsError::ComputeError(e.into()))
        });
        if let Err(e) = checked {
            match undo {
                Some(prev) => self.state.steps[at - 1] = prev,
                None => drop(self.state.steps.remove(at)),
            }
            self.rebuild_plan()?;
            return Err(e);
        }
        self.invalidate(Reason::Rows);
        Ok(())
    }

    /// The columns with an edit of named rows, in step order.
    pub(super) fn edited_columns(&self) -> PolarsResult<Vec<EditedColumn>> {
        let mut out: Vec<EditedColumn> = Vec::new();
        for (i, s) in self.state.steps.iter().enumerate() {
            if let PlanStep::Rename { old, new } = s {
                for c in out.iter_mut().filter(|c| c.shown == *old) {
                    c.shown.clone_from(new);
                }
                continue;
            }
            let Some(name) = s.writes() else { continue };
            let known = out.iter().position(|c| c.shown == name);
            if known.is_none() && s.edited_rids()?.is_none() {
                continue;
            }
            if let Some(k) = known {
                out.remove(k);
            }
            out.push(EditedColumn { shown: name.into(), name: name.into(), end: i + 1 });
        }
        Ok(out)
    }

    /// Put an edit at `at`, or merge it into the edit before that. The step
    /// it was merged into, as it was.
    pub(super) fn place_edit(
        &mut self,
        at: usize,
        step: PlanStep,
    ) -> PolarsResult<Option<PlanStep>> {
        let saved = |s: &PlanStep| self.state.saved_edits.contains(s);
        let merge = match at.checked_sub(1).map(|i| &self.state.steps[i]) {
            Some(prev) if !saved(prev) => prev.merged(&step).transpose()?,
            _ => None,
        };
        Ok(match merge {
            Some(m) => Some(std::mem::replace(&mut self.state.steps[at - 1], m)),
            None => {
                self.state.steps.insert(at, step);
                None
            }
        })
    }

    /// Added rows go after the ones already added, before every other step.
    /// The new step's index.
    pub(super) fn insert_added_rows(&mut self, rows: Arc<DataFrame>) -> usize {
        let steps = &mut self.state.steps;
        let at = steps.iter().take_while(|s| matches!(s, PlanStep::AddRows { .. })).count();
        steps.insert(at, PlanStep::AddRows { rows });
        at
    }

    /// `:patch` (S-29 sessions): pasted cells into `column`, or (`None`)
    /// added rows, as `:mksession` saved their step's data.
    pub fn restore_patch(&mut self, column: Option<&str>, df: DataFrame) -> Result<(), String> {
        self.make_editable()?;
        let df = Arc::new(df);
        match column {
            Some(c) => self
                .insert_edit(c, PlanStep::SetCells { column: c.to_string(), patch: df })
                .map_err(|e| e.to_string()),
            None => {
                let at = self.insert_added_rows(df);
                if let Err(e) = self.rebuild_plan() {
                    self.state.steps.remove(at);
                    return Err(e.to_string());
                }
                self.invalidate(Reason::Rows);
                Ok(())
            }
        }
    }

    /// Bake `step` into the plan and remember it for `:export` and `:tail`.
    pub fn apply_step(&mut self, step: PlanStep) -> PolarsResult<()> {
        match self.rebuilds() {
            // rebuilt so the step joins the run of column steps before it
            true => {
                self.state.steps.push(step);
                if let Err(e) = self.rebuild_plan() {
                    self.state.steps.pop();
                    return Err(e);
                }
            }
            false => {
                self.plan = step.apply(self.plan.clone())?;
                self.state.steps.push(step);
            }
        }
        self.invalidate(Reason::Rows); // a filter on the column may match differently
        Ok(())
    }
}

#[cfg(test)]
mod props;

#[cfg(test)]
mod tests {
    use super::*;

    /// Hundreds of column steps collect on a 2 MiB stack in a debug build,
    /// and the batched plan gives what applying them one by one gives.
    #[test]
    fn many_column_steps_batch_into_few_nodes() {
        let set = |c: &str, v: &str, r: u64| PlanStep::SetCol {
            column: c.into(),
            value: Some(v.into()),
            dtype: DataType::String,
            rids: Arc::from([r]),
        };
        let derive =
            |n: &str, e: &str| PlanStep::Derive { name: n.into(), expr: e.into(), replaces: false };
        let mut steps = vec![
            derive("c", "n + 1"),
            set("name", "x", 0),
            derive("d", "c * 2"), // reads c: a new run
            set("name", "y", 0),
            PlanStep::Replace {
                column: "name".into(),
                pattern: "y".into(),
                replacement: "z".into(),
                all: true,
                rids: None,
            },
            PlanStep::Rename { old: "d".into(), new: "e".into() },
            set("name", "w", 1),
        ];
        for i in 0..200 {
            steps.push(derive(&format!("k{i}"), "n"));
            steps.push(set("name", &format!("v{i}"), 2));
        }
        let base = || {
            df!("name" => ["a", "b", "c"], "n" => [1i64, 2, 3], ROW_ID => [0u64, 1, 2])
                .unwrap()
                .lazy()
        };
        let one_by_one = steps.iter().try_fold(base(), |p, s| s.apply(p)).unwrap();
        let batched = apply_steps(base(), &steps).unwrap();
        let got = std::thread::Builder::new()
            .stack_size(2 << 20)
            .spawn(move || batched.collect().unwrap())
            .unwrap()
            .join()
            .unwrap();
        let want = std::thread::Builder::new()
            .stack_size(64 << 20)
            .spawn(move || one_by_one.collect().unwrap())
            .unwrap()
            .join()
            .unwrap();
        assert_eq!(got, want);
        let names: Vec<_> = got.column("name").unwrap().str().unwrap().iter().collect();
        assert_eq!(names, [Some("z"), Some("w"), Some("v199")]);
        assert_eq!(got.column("e").unwrap().i64().unwrap().get(0), Some(4));
    }

    #[test]
    fn insert_point_follows_the_last_writer() {
        let set = |c: &str| PlanStep::SetCol {
            column: c.into(),
            value: None,
            dtype: DataType::String,
            rids: Arc::from([0u64]),
        };
        let derive =
            |n: &str| PlanStep::Derive { name: n.into(), expr: "qty * 2".into(), replaces: false };
        let rename = PlanStep::Rename { old: "a".into(), new: "qty".into() };
        assert_eq!(insert_point(&[], "qty"), 0);
        // no writer: front, so `total = qty * 2` sees the edit
        assert_eq!(insert_point(&[derive("total")], "qty"), 0);
        assert_eq!(insert_point(&[rename.clone(), derive("total")], "qty"), 1);
        assert_eq!(insert_point(&[set("qty"), derive("total")], "qty"), 1);
        // a derived column itself: after its Derive (pins the cell)
        assert_eq!(insert_point(&[derive("total"), set("x")], "total"), 1);
        let cur = PlanStep::Currency { column: "qty".into(), numeric: false };
        assert_eq!(insert_point(&[cur, derive("total"), set("qty")], "qty"), 3);
    }
}
