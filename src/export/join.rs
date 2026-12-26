//! `:join` as Python or SQL: one description of the two sides ([`Join`]), then
//! one method per language.

use super::*;

/// A join of sheet `left` with sheet `right`, as `Sheet::join_from`.
pub(super) struct Join<'a> {
    left: &'a Sheet,
    right: &'a Sheet,
    keys: &'a [String],
    how: JoinHow,
    /// One more right column to carry through (row diff).
    flag: Option<&'a str>,
    /// Each side's columns and types.
    left_cols: Vec<(String, DataType)>,
    right_cols: Vec<(String, DataType)>,
    /// Keys of two types meet as one, as `Sheet::join_from`.
    casts: Vec<(String, DataType)>,
    /// Right columns with the name of a left one, not keys: Polars suffixes
    /// them `_right`.
    dups: Vec<String>,
}

impl<'a> Join<'a> {
    pub(super) fn of(
        left: &'a Sheet,
        right: &'a Sheet,
        keys: &'a [String],
        how: JoinHow,
        flag: Option<&'a str>,
    ) -> Result<Self, String> {
        let (left_cols, right_cols) = (columns(left)?, columns(right)?);
        let casts = match how.stacks() || flag.is_some() {
            true => Vec::new(),
            false => crate::sheet::join_key_casts(left, right, keys)?,
        };
        let dups = (right_cols.iter().map(|(n, _)| n))
            .filter(|n| !keys.contains(n) && left_cols.iter().any(|(l, _)| l == *n))
            .cloned()
            .collect();
        Ok(Self { left, right, keys, how, flag, left_cols, right_cols, casts, dups })
    }

    /// The join of view `p` (the left sheet) with view `r` (the right one).
    pub(super) fn code(&self, py: bool, p: &str, r: &str) -> Result<String, String> {
        match py {
            true => Ok(self.py(p, r)),
            false => self.sql(p, r),
        }
    }

    /// inner/left/full: a column on both sides is `<sheet>_<column>` on each,
    /// as `Sheet::join_from` (a diff keeps Polars' `_right`).
    fn prefixed(&self) -> bool {
        self.flag.is_none() && self.how.names_both_sides() && !self.dups.is_empty()
    }

    fn py(&self, p: &str, r: &str) -> String {
        let cast = |t: &str| match self.casts.is_empty() {
            true => t.to_string(),
            false => {
                let to: Vec<String> = (self.casts.iter())
                    .map(|(k, to)| format!("pl.col({}).cast({})", py_str(k), py_dtype(to)))
                    .collect();
                format!("{t}.with_columns({})", to.join(", "))
            }
        };
        let (p, r) = (cast(p), cast(r));
        let origin = |t: &str, s: &Sheet| {
            let name = py_str(&s.short_name());
            format!("{t}.with_columns(pl.lit({name}).alias(\"origin_sheet\"))")
        };
        let how = match self.how {
            JoinHow::Append => {
                return format!(
                    "pl.concat([{}, {}], how=\"diagonal_relaxed\")",
                    origin(&p, self.left),
                    origin(&r, self.right)
                );
            }
            JoinHow::Concat => {
                let by_pos: Vec<String> = (self.right_cols.iter().zip(&self.left_cols))
                    .map(|((r, _), (l, _))| format!("pl.col({}).alias({})", py_str(r), py_str(l)))
                    .collect();
                let r = format!("{r}.select([{}])", by_pos.join(", "));
                return format!(
                    "pl.concat([{}, {}], how=\"vertical_relaxed\")",
                    origin(&p, self.left),
                    origin(&r, self.right)
                );
            }
            JoinHow::Inner => "inner",
            JoinHow::Left | JoinHow::Extend => "left",
            JoinHow::Full | JoinHow::Merge | JoinHow::Diff => "full",
        };
        // `names` of side `s` with its sheet's prefix
        let renamed = |t: &str, s: &Sheet, names: &mut dyn Iterator<Item = &String>| {
            let pairs: Vec<String> =
                names.map(|n| format!("{}: {}", py_str(n), py_str(&prefixed(s, n)))).collect();
            format!("{t}.rename({{{}}})", pairs.join(", "))
        };
        let (p, r) = match self.prefixed() {
            true => (
                renamed(&p, self.left, &mut self.dups.iter()),
                renamed(&r, self.right, &mut self.dups.iter()),
            ),
            false => (p, r),
        };
        let r = match self.how {
            JoinHow::Extend => {
                let mut names =
                    self.right_cols.iter().map(|(n, _)| n).filter(|n| !self.keys.contains(n));
                renamed(&r, self.right, &mut names)
            }
            _ => r,
        };
        let on: Vec<String> = self.keys.iter().map(|k| py_str(k)).collect();
        let on = on.join(", ");
        // VisiData's order, as `Sheet::join_from` (a diff orders itself).
        // Not `with_row_index`: Python Polars 2.1 pushes it into the scan,
        // and two scans of one file then clash in a join.
        let numbered = |t: &str, row: &str, first: &str| match self.flag {
            Some(_) => t.to_string(),
            None => format!(
                "{t}.with_columns(pl.int_range(pl.len(), dtype=pl.Int64).alias(\"{row}\")).with_columns(pl.col(\"{row}\").min().over([{on}]).alias(\"{first}\"))"
            ),
        };
        let mut e = format!(
            "{}.join({}, on=[{on}], how={}, coalesce=True, nulls_equal=True, maintain_order=\"left_right\")",
            numbered(&p, JL, JLK),
            numbered(&r, JR, JRK),
            py_str(how)
        );
        if self.how == JoinHow::Diff {
            e += &format!(".filter(pl.col(\"{JL}\").is_null() | pl.col(\"{JR}\").is_null())");
        }
        if self.flag.is_none() {
            e += &format!(
                ".sort([pl.col(\"{JLK}\").fill_null(pl.col(\"{JRK}\") + {JOIN_RIGHT_KEYS}), \"{JL}\", \"{JR}\"], \
                 nulls_last=True, maintain_order=True).drop([\"{JL}\", \"{JLK}\", \"{JR}\", \"{JRK}\"])"
            );
        }
        if self.how == JoinHow::Merge && !self.dups.is_empty() {
            let suffixed = |b: &str| py_str(&format!("{b}_right"));
            let fold: Vec<String> = (self.dups.iter())
                .map(|b| {
                    format!(
                        "pl.col({}).fill_null(pl.col({b})).alias({b})",
                        suffixed(b),
                        b = py_str(b)
                    )
                })
                .collect();
            let drop: Vec<String> = self.dups.iter().map(|b| suffixed(b)).collect();
            e += &format!(".with_columns([{}]).drop([{}])", fold.join(", "), drop.join(", "));
        }
        e
    }

    fn sql(&self, p: &str, r: &str) -> Result<String, String> {
        let origin = |t: &str, s: &Sheet| {
            format!("SELECT *, {} AS origin_sheet FROM {t}", q_str(&s.short_name()))
        };
        // DuckDB's `UNION` picks other types than the app, and can't cast some
        let stacked = |by_pos: bool, union: &str| {
            let (p, r) = union_sides((p, &self.left_cols), (r, &self.right_cols), by_pos)?;
            Ok(format!("{}\n{union}\n{}", origin(&p, self.left), origin(&r, self.right)))
        };
        let how = match self.how {
            JoinHow::Append => return stacked(false, "UNION ALL BY NAME"),
            // UNION ALL already pairs columns by position, names from the left
            JoinHow::Concat => return stacked(true, "UNION ALL"),
            JoinHow::Inner => "INNER",
            JoinHow::Left | JoinHow::Extend => "LEFT",
            JoinHow::Full | JoinHow::Merge | JoinHow::Diff => "FULL OUTER",
        };
        let cast = |t: &str, cols: &[(String, DataType)]| match self.casts.is_empty() {
            true => t.to_string(),
            false => {
                let to: Vec<String> = (self.casts.iter())
                    .map(|(k, to)| {
                        let q = q_ident(k);
                        let v = match to {
                            DataType::String => sql_text(&q, &type_in(cols, k)),
                            to => format!("CAST({q} AS {})", sql_dtype(to)),
                        };
                        format!("{v} AS {q}")
                    })
                    .collect();
                format!("(SELECT * REPLACE ({}) FROM {t})", to.join(", "))
            }
        };
        let (p, r) = (cast(p, &self.left_cols), cast(r, &self.right_cols));
        let p = match self.prefixed() {
            true => {
                let ren: Vec<String> = (self.dups.iter())
                    .map(|n| format!("{} AS {}", q_ident(n), q_ident(&prefixed(self.left, n))))
                    .collect();
                format!("(SELECT * RENAME ({}) FROM {p})", ren.join(", "))
            }
            false => p,
        };
        let numbers = match self.flag {
            Some(_) => Vec::new(),
            None => vec![JR.to_string(), JRK.to_string()],
        };
        let right_cols: Vec<String> = (self.right_cols.iter())
            .map(|(n, _)| match self.sql_right_name(n) {
                Some(to) => format!("{} AS {}", q_ident(n), q_ident(&to)),
                None => q_ident(n),
            })
            .chain(self.flag.map(q_ident))
            .chain(numbers)
            .collect();
        let using: Vec<String> = self.keys.iter().map(|k| q_ident(k)).collect();
        let part = using.join(", ");
        // VisiData's order, as `Sheet::join_from` (a diff orders itself)
        let numbered = |t: &str, row: &str, first: &str| match self.flag {
            Some(_) => t.to_string(),
            None => format!(
                "(SELECT *, min({row}) OVER (PARTITION BY {part}) AS {first} \
                 FROM (SELECT *, row_number() OVER () AS {row} FROM {t}))"
            ),
        };
        // VisiData reads an empty cell as "", and "" matches "": null keys
        // join, as `Sheet::join_from`. `USING` never matches a null, so
        // the keys match by `IS NOT DISTINCT FROM` and coalesce as `USING`.
        let merged: Vec<String> =
            using.iter().map(|k| format!("coalesce(__l.{k}, __r.{k}) AS {k}")).collect();
        let matched: Vec<String> =
            using.iter().map(|k| format!("__l.{k} IS NOT DISTINCT FROM __r.{k}")).collect();
        let mut q = format!(
            "SELECT __l.* REPLACE ({}), __r.* EXCLUDE ({part}) FROM {} __l {how} JOIN (SELECT {} FROM {}) __r ON {}",
            merged.join(", "),
            numbered(&p, JL, JLK),
            right_cols.join(", "),
            numbered(&r, JR, JRK),
            matched.join(" AND "),
        );
        let unmatched = match self.how == JoinHow::Diff {
            true => format!(" WHERE {JL} IS NULL OR {JR} IS NULL"),
            false => String::new(),
        };
        if self.flag.is_none() {
            q = format!(
                "SELECT * EXCLUDE ({JL}, {JLK}, {JR}, {JRK}) FROM ({q}{unmatched} \
                 ORDER BY coalesce({JLK}, {JRK} + {JOIN_RIGHT_KEYS}), {JL} NULLS LAST, {JR} NULLS LAST)"
            );
        }
        if self.how == JoinHow::Merge && !self.dups.is_empty() {
            let suffixed = |b: &str| q_ident(&format!("{b}_right"));
            let fold: Vec<String> = (self.dups.iter())
                .map(|b| {
                    let (l, r) = (type_in(&self.left_cols, b), type_in(&self.right_cols, b));
                    let (to, q) = (merged_type(&l, &r), q_ident(b));
                    format!(
                        "coalesce({}, {}) AS {q}",
                        sql_supertype(&suffixed(b), &r, &to),
                        sql_supertype(&q, &l, &to)
                    )
                })
                .collect();
            let drop: Vec<String> = self.dups.iter().map(|b| suffixed(b)).collect();
            q = format!(
                "SELECT * EXCLUDE ({}) FROM (SELECT * REPLACE ({}) FROM ({q}))",
                drop.join(", "),
                fold.join(", ")
            );
        }
        Ok(q)
    }

    /// The name right column `n` takes in the SQL join; `None`: its own.
    fn sql_right_name(&self, n: &String) -> Option<String> {
        if self.how == JoinHow::Extend && !self.keys.contains(n) {
            let to = prefixed(self.right, n);
            // a name the left has already: Polars' suffix, as the app
            return Some(match self.left_cols.iter().any(|(l, _)| *l == to) {
                true => format!("{to}_right"),
                false => to,
            });
        }
        self.dups.contains(n).then(|| match self.prefixed() {
            true => prefixed(self.right, n),
            false => format!("{n}_right"),
        })
    }
}

/// `<sheet>_<column>`, the name of a column that both sides have.
fn prefixed(s: &Sheet, column: &str) -> String {
    format!("{}_{column}", crate::sheet::extend_prefix(s))
}

fn type_in(cols: &[(String, DataType)], name: &str) -> DataType {
    cols.iter().find(|(c, _)| c == name).map_or(DataType::String, |(_, t)| t.clone())
}

/// The type a merged column takes: the app's `fill_null` casts both sides to
/// their supertype (a Boolean and a Float column fold into Float).
fn merged_type(l: &DataType, r: &DataType) -> DataType {
    use polars::prelude::{IntoLazy, Schema, col};
    let pair = Schema::from_iter([("l".into(), l.clone()), ("r".into(), r.clone())]);
    let mut fold =
        DataFrame::empty_with_schema(&pair).lazy().select([col("r").fill_null(col("l"))]);
    fold.collect_schema().ok().and_then(|s| s.get("r").cloned()).unwrap_or(DataType::String)
}

/// A table's SQL and its columns.
type Side<'a> = (&'a str, &'a [(String, DataType)]);

/// The two sides of an append or a concat (`by_pos`), with each column that
/// they share cast to the type the app's `concat` gives it.
fn union_sides(l: Side, r: Side, by_pos: bool) -> Result<(String, String), String> {
    use polars::prelude::{IntoLazy, Schema, UnionArgs, concat};
    // a concat pairs by position: the right columns take the left names
    let named = |i: usize, own: &str| match by_pos {
        true => l.1.get(i).map_or_else(|| own.to_string(), |(n, _)| n.clone()),
        false => own.to_string(),
    };
    let right: Vec<(String, DataType)> =
        r.1.iter().enumerate().map(|(i, (n, t))| (named(i, n), t.clone())).collect();
    let empty = |cs: &[(String, DataType)]| {
        let schema = Schema::from_iter(cs.iter().map(|(n, t)| (n.as_str().into(), t.clone())));
        DataFrame::empty_with_schema(&schema).lazy()
    };
    let args = UnionArgs { to_supertypes: true, diagonal: !by_pos, ..Default::default() };
    let schema = concat([empty(l.1), empty(&right)], args)
        .and_then(|mut p| p.collect_schema())
        .map_err(|e| e.to_string())?;
    let side = |(t, own): Side, names: &[(String, DataType)]| {
        let casts: Vec<String> = (own.iter().zip(names))
            .filter_map(|((n, from), (name, _))| {
                let (to, q) = (schema.get(name)?, q_ident(n));
                // a nested type has no name in `sql_dtype`
                (from != to && !to.is_nested())
                    .then(|| format!("{} AS {q}", sql_supertype(&q, from, to)))
            })
            .collect();
        match casts.is_empty() {
            true => t.to_string(),
            false => format!("(SELECT * REPLACE ({}) FROM {t})", casts.join(", ")),
        }
    };
    Ok((side(l, l.1), side(r, &right)))
}
