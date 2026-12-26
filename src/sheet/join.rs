//! `:join`: the joined rows, and each joined row's source rows (S-45 B).

use super::*;

/// Which rows and columns a `:join` keeps.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JoinHow {
    /// The rows whose keys are on both sides.
    Inner,
    /// Every left row.
    Left,
    /// Every row of both sides.
    Full,
    /// [`Self::Full`], with one column for a name on both sides: the right's
    /// non-null values win.
    Merge,
    /// [`Self::Left`], with the right's columns named after its sheet.
    Extend,
    /// Stacked rows, with the union of the columns by name. A hidden
    /// `origin_sheet` names each row's sheet.
    Append,
    /// [`Self::Append`], with the columns paired by position under the left's names.
    Concat,
    /// The rows of [`Self::Full`] that one side lacks.
    Diff,
}

impl JoinHow {
    /// In the order completion offers them.
    pub const ALL: [Self; 8] = [
        Self::Inner,
        Self::Left,
        Self::Full,
        Self::Merge,
        Self::Extend,
        Self::Append,
        Self::Concat,
        Self::Diff,
    ];
    /// [`Self::name`] of each of [`Self::ALL`].
    pub const NAMES: [&'static str; Self::ALL.len()] = {
        let mut names = [""; Self::ALL.len()];
        let mut i = 0;
        while i < names.len() {
            names[i] = Self::ALL[i].name();
            i += 1;
        }
        names
    };

    /// The join type `name` means. `outer` is VisiData's name for [`Self::Left`].
    pub fn parse(name: &str) -> Option<Self> {
        match name {
            "outer" => Some(Self::Left),
            _ => Self::ALL.into_iter().find(|h| h.name() == name),
        }
    }

    /// The name `:join` takes and a session writes.
    pub const fn name(self) -> &'static str {
        match self {
            Self::Inner => "inner",
            Self::Left => "left",
            Self::Full => "full",
            Self::Merge => "merge",
            Self::Extend => "extend",
            Self::Append => "append",
            Self::Concat => "concat",
            Self::Diff => "diff",
        }
    }

    /// Does it put the right rows below the left ones? Then it takes no keys.
    pub fn stacks(self) -> bool {
        matches!(self, Self::Append | Self::Concat)
    }

    /// Does it show a column both sides have twice, each named after its
    /// sheet? (`merge` folds the two, `extend` prefixes the right one.)
    pub fn names_both_sides(self) -> bool {
        match self {
            Self::Inner | Self::Left | Self::Full | Self::Diff => true,
            Self::Merge | Self::Extend | Self::Append | Self::Concat => false,
        }
    }
}

impl std::fmt::Display for JoinHow {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str(self.name())
    }
}

impl Sheet {
    /// `:join`: `left`'s view joined with `right` on same-named `keys`.
    pub fn join_from(
        left: &Sheet,
        id: SheetId,
        right_sheet: &Sheet,
        keys: &[String],
        how: JoinHow,
    ) -> Result<Self, String> {
        Self::join_on(left, id, right_sheet, keys, keys, how)
    }

    /// This sheet's names of the join's `keys`: its own keys in order, as
    /// VisiData pairs them, or `keys` if it has fewer.
    pub fn own_join_keys(&self, keys: &[String]) -> Vec<String> {
        self.view.keys.get(..keys.len()).unwrap_or(keys).to_vec()
    }

    /// [`Self::join_from`], with `keys` named `right_keys` on the right sheet.
    /// The join shows them as `keys`; another column of the right sheet with
    /// one of those names becomes `<name>_1`.
    pub fn join_on(
        left: &Sheet,
        id: SheetId,
        right_sheet: &Sheet,
        keys: &[String],
        right_keys: &[String],
        how: JoinHow,
    ) -> Result<Self, String> {
        let plan = join_plan(left, &with_keys(right_sheet, right_keys, keys)?.0, keys, how, false)?;
        let right_name = right_sheet.name.as_str();
        let mut joined = Sheet::child(
            left,
            id,
            format!("{}&{} ({how})", left.name, file_name(right_name)),
            plan,
            Origin::Join { left: left.id },
        )
        .derived(
            left,
            Derivation::Join {
                right: Box::new(right_sheet.clone()),
                keys: keys.to_vec(),
                right_keys: right_keys.to_vec(),
                how,
            },
        );
        if how.stacks() {
            // VisiData's `origin_sheet` starts at width 0; `g-` shows it.
            joined.view.hidden.insert("origin_sheet".into());
        } else {
            joined.view.keys = keys.to_vec();
        }
        Ok(joined)
    }

    /// A join's source rows (S-45 B), from its lineage: for each of its rows,
    /// the left and right sheets' row ids, and which of their columns it
    /// shows. `None` for an append or concat, or a sheet that isn't a join.
    pub(super) fn join_sources(&self) -> Result<Option<JoinSources>, String> {
        let Some(Lineage {
            parent, how: Derivation::Join { right, keys, right_keys, how }, ..
        }) = self.state.lineage.as_deref()
        else {
            return Ok(None);
        };
        let how = *how;
        if how.stacks() {
            return Ok(None);
        }
        let (right, renamed) = &with_keys(right, right_keys, keys)?;
        let df = join_plan(parent, right, keys, how, true)?
            .select([col(LRID), col(RRID)])
            .collect()
            .map_err(|e| e.to_string())?;
        let ids = |c: &str| -> Result<Vec<Option<u64>>, String> {
            let c = df.column(c).and_then(|c| c.cast(&DataType::UInt64));
            Ok(c.map_err(|e| e.to_string())?.u64().map_err(|e| e.to_string())?.iter().collect())
        };
        let names = |s: &Sheet| -> Result<Vec<String>, String> {
            let schema = s.view_plan().collect_schema().map_err(|e| e.to_string())?;
            Ok(schema.iter_names().map(|n| n.to_string()).collect())
        };
        let both = join_collisions(parent, right, keys, how)?;
        let shown = |s: &Sheet| -> Result<Vec<(String, String)>, String> {
            Ok(names(s)?
                .into_iter()
                .map(|n| match both.contains(&n) {
                    true => (format!("{}_{n}", extend_prefix(s)), n),
                    false => (n.clone(), n),
                })
                .collect())
        };
        let mut right_cols = shown(right)?;
        if how == JoinHow::Extend {
            let prefix = extend_prefix(right);
            for (shown, n) in &mut right_cols {
                if !keys.contains(n) {
                    *shown = format!("{prefix}_{n}");
                }
            }
        }
        for (_, n) in &mut right_cols {
            if let Some((own, _)) = renamed.iter().find(|(_, to)| to == n) {
                *n = own.clone();
            }
        }
        // `g&`'s inner joins carry the result's own id: their cells come
        // from the sheets they joined
        let inner = match parent.id == self.id {
            true => parent.join_sources()?.map(Arc::new),
            false => None,
        };
        Ok(Some(JoinSources {
            left: parent.id,
            right: right.id,
            left_cols: shown(parent)?,
            right_cols,
            rows: ids(LRID)?.into_iter().zip(ids(RRID)?).collect(),
            inner,
        }))
    }
}

/// `right` with its columns `right_keys` named `keys`, and each renamed
/// column's `(own name, name in the join)`.
pub(crate) fn with_keys(
    right: &Sheet,
    right_keys: &[String],
    keys: &[String],
) -> Result<(Sheet, Vec<(String, String)>), String> {
    let mut named = right.clone();
    let renamed =
        named.rename_keys(right_keys, keys).map_err(|e| format!("{}: {e}", right.name))?;
    Ok((named, renamed))
}

/// `join_from` order helpers (also written by `:export`).
pub(crate) const JL: &str = "__vdrs_l";
pub(crate) const JLK: &str = "__vdrs_lk";
pub(crate) const JR: &str = "__vdrs_r";
pub(crate) const JRK: &str = "__vdrs_rk";
/// Right-only keys sort after every left key.
pub(crate) const JOIN_RIGHT_KEYS: i64 = 1 << 40;

/// [`Sheet::join_from`]'s rows. `rids`: plus each side's row id, [`LRID`]
/// and [`RRID`] (S-45 B).
fn join_plan(
    left: &Sheet,
    right_sheet: &Sheet,
    keys: &[String],
    how: JoinHow,
    rids: bool,
) -> Result<LazyFrame, String> {
    let side = |s: &Sheet, rid: &str| match rids {
        true => s.view_plan_rid(true).rename([ROW_ID], [rid], true),
        false => s.view_plan(),
    };
    let l = side(left, LRID);
    let (right, right_name) = (side(right_sheet, RRID), right_sheet.name.as_str());
    let tag = |p: LazyFrame, name: &str| p.with_column(lit(name.to_string()).alias("origin_sheet"));
    let jt = match how {
        JoinHow::Append => {
            let args = UnionArgs { to_supertypes: true, diagonal: true, ..Default::default() };
            return concat(
                [tag(l, &left.short_name()), tag(right, &right_sheet.short_name())],
                args,
            )
            .map_err(|e| e.to_string());
        }
        JoinHow::Concat => {
            let names = |p: &LazyFrame| -> Result<Vec<String>, String> {
                let schema = p.clone().collect_schema().map_err(|e| e.to_string())?;
                Ok(schema.iter_names().map(|n| n.to_string()).collect())
            };
            let (ln, rn) = (names(&l)?, names(&right)?);
            if ln.len() != rn.len() {
                return Err(format!(
                    "concat: {} has {} columns, {right_name} has {}",
                    left.name,
                    ln.len(),
                    rn.len()
                ));
            }
            let renamed = right.select(
                rn.iter()
                    .zip(&ln)
                    .map(|(r, l)| col(r.as_str()).alias(l.as_str()))
                    .collect::<Vec<_>>(),
            );
            let args = UnionArgs { to_supertypes: true, ..Default::default() };
            return concat(
                [tag(l, &left.short_name()), tag(renamed, &right_sheet.short_name())],
                args,
            )
            .map_err(|e| e.to_string());
        }
        JoinHow::Inner => JoinType::Inner,
        JoinHow::Left | JoinHow::Extend => JoinType::Left,
        JoinHow::Full | JoinHow::Merge | JoinHow::Diff => JoinType::Full,
    };
    let on: Vec<Expr> = keys.iter().map(|k| col(k.as_str())).collect();
    let mut args = JoinArgs::new(jt).with_coalesce(JoinCoalesce::CoalesceColumns);
    args.maintain_order = MaintainOrderJoin::LeftRight;
    // VisiData reads an empty cell as "", and "" matches "": null keys join
    args.nulls_equal = true;
    // VisiData's order: keys as first seen (left rows, then right-only
    // keys), each key's rows together, left row then right row. Pivots
    // of the join then order their columns the same way every run.
    let numbered = |p: LazyFrame, row: &str, first: &str| -> Result<LazyFrame, String> {
        let min = col(row).cast(DataType::Int64).min();
        let min = min.over(on.clone()).map_err(|e| e.to_string())?;
        Ok(p.with_row_index(row, None).with_column(min.alias(first)))
    };
    let right = if how == JoinHow::Extend {
        let names: Vec<String> = right
            .clone()
            .collect_schema()
            .map_err(|e| e.to_string())?
            .iter_names()
            .filter(|n| !keys.iter().any(|k| k == n.as_str()) && n.as_str() != RRID)
            .map(|n| n.to_string())
            .collect();
        let to: Vec<String> =
            names.iter().map(|n| format!("{}_{n}", extend_prefix(right_sheet))).collect();
        right.rename(names, to, true)
    } else {
        right
    };
    let casts = join_key_casts(left, right_sheet, keys)?;
    let cast = |p: LazyFrame| {
        p.with_columns(casts.iter().map(|(k, t)| col(k).cast(t.clone())).collect::<Vec<_>>())
    };
    let (l, right) = if casts.is_empty() { (l, right) } else { (cast(l), cast(right)) };
    // a non-key column on both sides: `<sheet>_<column>` on each, as VisiData
    let both = join_collisions(left, right_sheet, keys, how)?;
    let (l, right) = match both.is_empty() {
        true => (l, right),
        false => {
            let named = |p: &Sheet| -> Vec<String> {
                both.iter().map(|c| format!("{}_{c}", extend_prefix(p))).collect()
            };
            (l.rename(&both, named(left), true), right.rename(&both, named(right_sheet), true))
        }
    };
    let l = numbered(l, JL, JLK)?;
    let right = numbered(right, JR, JRK)?;
    let mut joined = l.join(right, on.clone(), on, args);
    if how == JoinHow::Diff {
        joined = joined.filter(col(JL).is_null().or(col(JR).is_null()));
    }
    let mut joined = joined
        .sort_by_exprs(
            [col(JLK).fill_null(col(JRK) + lit(JOIN_RIGHT_KEYS)), col(JL), col(JR)],
            SortMultipleOptions::default().with_nulls_last(true).with_maintain_order(true),
        )
        .drop(cols([JL, JLK, JR, JRK]));
    if how == JoinHow::Merge {
        // Polars suffixes colliding right columns `_right`; fold them in.
        let names: Vec<String> = joined
            .collect_schema()
            .map_err(|e| e.to_string())?
            .iter_names()
            .map(|n| n.to_string())
            .collect();
        let dups: Vec<&str> = names
            .iter()
            .filter_map(|n| n.strip_suffix("_right"))
            .filter(|base| names.iter().any(|n| n == base))
            .collect();
        let merged: Vec<Expr> = dups
            .iter()
            .map(|b| {
                let r = format!("{b}_right");
                col(r.as_str()).fill_null(col(*b)).alias(*b)
            })
            .collect();
        let drop: Vec<String> = dups.iter().map(|b| format!("{b}_right")).collect();
        joined = joined.with_columns(merged).drop(cols(drop));
    }
    Ok(joined)
}

/// A join row's left and right source row ids (S-45 B).
pub(crate) const LRID: &str = "__vdrs_lrid";
pub(crate) const RRID: &str = "__vdrs_rrid";

/// What [`Sheet::join_sources`] finds.
#[derive(Debug, Clone)]
pub struct JoinSources {
    pub left: SheetId,
    pub right: SheetId,
    /// `(shown in the join, name in the source)`
    pub left_cols: Vec<(String, String)>,
    pub right_cols: Vec<(String, String)>,
    pub rows: Vec<(Option<u64>, Option<u64>)>,
    /// The left side is `g&`'s join of the sheets before (no live sheet).
    pub inner: Option<Arc<JoinSources>>,
}

impl JoinSources {
    /// The source cells behind cell (`rid`, `column`), as `(sheet, row id,
    /// column)`: a key's on both sides, another column's on the side that
    /// has it, through `g&`'s inner joins.
    pub fn cells(&self, rid: u64, column: &str) -> Vec<(SheetId, u64, String)> {
        let Some(&(l, r)) = self.rows.get(rid as usize) else {
            return Vec::new();
        };
        let name = |cols: &[(String, String)]| {
            let c = cols.iter().find(|(shown, _)| shown == column)?;
            Some(c.1.clone())
        };
        let left = match (l, name(&self.left_cols)) {
            (Some(l), Some(n)) => match &self.inner {
                Some(inner) => inner.cells(l, &n),
                None => vec![(self.left, l, n)],
            },
            _ => Vec::new(),
        };
        let right = r.zip(name(&self.right_cols)).map(|(r, n)| (self.right, r, n));
        left.into_iter().chain(right).collect()
    }
}

/// The `keys` whose type differs between the two views, and the type both take
/// for the join. VisiData matches keys by the text they show, so a text `7`
/// meets a number `7`; two number types meet as numbers.
pub(crate) fn join_key_casts(
    left: &Sheet,
    right: &Sheet,
    keys: &[String],
) -> Result<Vec<(String, DataType)>, String> {
    let schema = |s: &Sheet| s.view_plan().collect_schema().map_err(|e| e.to_string());
    let (l, r) = (schema(left)?, schema(right)?);
    Ok((keys.iter())
        .filter_map(|k| Some((k, l.get(k.as_str())?, r.get(k.as_str())?)))
        .filter(|(_, l, r)| l != r)
        .map(|(k, l, r)| {
            let to = match (l, r) {
                (l, r) if l.is_integer() && r.is_integer() => DataType::Int64,
                (l, r) if l.is_primitive_numeric() && r.is_primitive_numeric() => DataType::Float64,
                _ => DataType::String,
            };
            (k.clone(), to)
        })
        .collect())
}

/// Non-key columns both sides of a [`JoinHow::names_both_sides`] join show: VisiData
/// names each `<sheet>_<column>` (merge folds them, extend prefixes the right).
fn join_collisions(
    left: &Sheet,
    right: &Sheet,
    keys: &[String],
    how: JoinHow,
) -> Result<Vec<String>, String> {
    if !how.names_both_sides() {
        return Ok(Vec::new());
    }
    let names = |s: &Sheet| -> Result<Vec<String>, String> {
        let schema = s.view_plan().collect_schema().map_err(|e| e.to_string())?;
        Ok(schema.iter_names().map(|n| n.to_string()).collect())
    };
    let r = names(right)?;
    Ok(names(left)?.into_iter().filter(|n| !keys.contains(n) && r.contains(n)).collect())
}

#[cfg(test)]
mod tests {
    use super::JoinHow;

    #[test]
    fn a_join_type_is_read_by_the_name_it_writes() {
        for how in JoinHow::ALL {
            assert_eq!(JoinHow::parse(how.name()), Some(how));
        }
        assert_eq!(JoinHow::parse("outer"), Some(JoinHow::Left));
        assert_eq!(JoinHow::parse("sideways"), None);
    }
}
