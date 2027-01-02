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
        let right = with_keys(right_sheet, right_keys, keys)?.0;
        let plan = match how {
            JoinHow::Append => append_plan(left, &right)?,
            JoinHow::Concat => concat_plan(left, &right)?,
            _ => keyed_plan(left, &right, keys, how, false)?,
        };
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
        let df = keyed_plan(parent, right, keys, how, true)?
            .select([col(LRID), col(RRID)])
            .collect()
            .map_err(|e| e.to_string())?;
        let ids = |c: &str| -> Result<Vec<Option<u64>>, String> {
            let c = df.column(c).and_then(|c| c.cast(&DataType::UInt64));
            Ok(c.map_err(|e| e.to_string())?.u64().map_err(|e| e.to_string())?.iter().collect())
        };
        let shape = JoinShape::of(parent, right, keys, Some(how))?;
        let left_cols = shape.left.into_iter().map(|c| (c.shown, c.name)).collect();
        let own = |name: String| match renamed.iter().find(|(_, to)| *to == name) {
            Some((own, _)) => own.clone(),
            None => name,
        };
        let right_cols = (shape.right.into_iter())
            .map(|c| match how {
                // folded into the left one, which keeps its name
                JoinHow::Merge if c.suffixed() => (c.renamed, own(c.name)),
                _ => (c.shown, own(c.name)),
            })
            .collect();
        // `g&`'s inner joins carry the result's own id: their cells come
        // from the sheets they joined
        let inner = match parent.id == self.id {
            true => parent.join_sources()?.map(Arc::new),
            false => None,
        };
        Ok(Some(JoinSources {
            left: parent.id,
            right: right.id,
            left_cols,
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

/// The order helpers of a join with keys (also written by `:export`).
pub(crate) const JL: &str = "__vdrs_l";
pub(crate) const JLK: &str = "__vdrs_lk";
pub(crate) const JR: &str = "__vdrs_r";
pub(crate) const JRK: &str = "__vdrs_rk";
/// Right-only keys sort after every left key.
pub(crate) const JOIN_RIGHT_KEYS: i64 = 1 << 40;

/// One column of a side of a join.
pub(crate) struct JoinCol {
    /// Its name on its sheet.
    pub name: String,
    pub dtype: DataType,
    /// The name it takes before the join.
    pub renamed: String,
    /// The name the join gives it: [`Self::renamed`], with Polars' `_right`
    /// on a right column if the left side has that name.
    pub shown: String,
}

impl JoinCol {
    /// Does the left side have its [`Self::renamed`] name too?
    pub fn suffixed(&self) -> bool {
        self.shown != self.renamed
    }
}

/// The columns of a join's two sides, and the names the join gives them. The
/// app's join, its edits and `:export` all read the names here.
pub(crate) struct JoinShape {
    pub left: Vec<JoinCol>,
    pub right: Vec<JoinCol>,
    /// The keys whose type differs between the sides, and the type both take.
    pub casts: Vec<(String, DataType)>,
}

impl JoinShape {
    /// The shape of `left` joined with `right` on same-named `keys`. `how`:
    /// `None` for a row diff, which renames and casts nothing.
    pub fn of(
        left: &Sheet,
        right: &Sheet,
        keys: &[String],
        how: Option<JoinHow>,
    ) -> Result<Self, String> {
        let schema = |s: &Sheet| s.view_plan().collect_schema().map_err(|e| e.to_string());
        let (l, r) = (schema(left)?, schema(right)?);
        if how.is_some_and(|h| !h.stacks()) {
            for (s, own) in [(left, &l), (right, &r)] {
                if let Some(k) = keys.iter().find(|k| !own.contains(k.as_str())) {
                    return Err(format!("{} has no column {k}", file_name(&s.name)));
                }
            }
        }
        let casts = match how {
            Some(how) if !how.stacks() => join_key_casts(&l, &r, keys),
            _ => Vec::new(),
        };
        // the columns of `own` under their names before the join
        let side = |s: &Sheet, own: &Schema, prefixed: &dyn Fn(&str) -> bool| -> Vec<JoinCol> {
            (own.iter())
                .map(|(n, dtype)| {
                    let name = n.to_string();
                    let renamed = match !keys.contains(&name) && prefixed(n) {
                        true => format!("{}_{name}", sheet_prefix(s)),
                        false => name.clone(),
                    };
                    JoinCol { name, dtype: dtype.clone(), shown: renamed.clone(), renamed }
                })
                .collect()
        };
        let named = how.is_some_and(JoinHow::names_both_sides);
        let extend = how == Some(JoinHow::Extend);
        let left = side(left, &l, &|n| named && r.contains(n));
        let mut right = side(right, &r, &|n| extend || (named && l.contains(n)));
        for c in right.iter_mut().filter(|c| !keys.contains(&c.name)) {
            if left.iter().any(|l| l.shown == c.renamed) {
                c.shown = format!("{}_right", c.renamed);
            }
        }
        Ok(Self { left, right, casts })
    }
}

/// The prefix of a column a join names after its sheet, as VisiData: the
/// file name without the extension.
fn sheet_prefix(s: &Sheet) -> &str {
    let name = file_name(&s.name);
    name.split_once('.').map_or(name, |(stem, _)| stem)
}

/// `rows` of `s`, with the `origin_sheet` column of [`JoinHow::Append`].
fn with_origin(rows: LazyFrame, s: &Sheet) -> LazyFrame {
    rows.with_column(lit(s.short_name()).alias("origin_sheet"))
}

/// [`JoinHow::Append`]'s rows.
fn append_plan(left: &Sheet, right: &Sheet) -> Result<LazyFrame, String> {
    let args = UnionArgs { to_supertypes: true, diagonal: true, ..Default::default() };
    let sides = [left, right].map(|s| with_origin(s.view_plan(), s));
    concat(sides, args).map_err(|e| e.to_string())
}

/// [`JoinHow::Concat`]'s rows.
fn concat_plan(left: &Sheet, right: &Sheet) -> Result<LazyFrame, String> {
    let (mut l, mut r) = (left.view_plan(), right.view_plan());
    let names = |p: &mut LazyFrame| column_names(p).map_err(|e| e.to_string());
    let (ln, rn) = (names(&mut l)?, names(&mut r)?);
    if ln.len() != rn.len() {
        return Err(format!(
            "concat: {} has {} columns, {} has {}",
            left.name,
            ln.len(),
            right.name,
            rn.len()
        ));
    }
    let by_position = rn.iter().zip(&ln).map(|(r, l)| col(r.as_str()).alias(l.as_str()));
    let r = r.select(by_position.collect::<Vec<_>>());
    let args = UnionArgs { to_supertypes: true, ..Default::default() };
    concat([with_origin(l, left), with_origin(r, right)], args).map_err(|e| e.to_string())
}

/// The rows of a join with keys. `rids`: plus each side's row id, [`LRID`]
/// and [`RRID`] (S-45 B).
fn keyed_plan(
    left: &Sheet,
    right: &Sheet,
    keys: &[String],
    how: JoinHow,
    rids: bool,
) -> Result<LazyFrame, String> {
    let shape = JoinShape::of(left, right, keys, Some(how))?;
    let on: Vec<Expr> = keys.iter().map(|k| col(k.as_str())).collect();
    // A side ready to join: its keys cast, its columns renamed, its rows
    // numbered (`row`), and each row's key by its first row (`first`).
    let side = |s: &Sheet, cols: &[JoinCol], rid: &str, row: &str, first: &str| {
        let mut p = match rids {
            true => s.view_plan_rid(true).rename([ROW_ID], [rid], true),
            false => s.view_plan(),
        };
        if !shape.casts.is_empty() {
            let casts = shape.casts.iter().map(|(k, t)| col(k.as_str()).cast(t.clone()));
            p = p.with_columns(casts.collect::<Vec<_>>());
        }
        let (from, to): (Vec<&str>, Vec<&str>) = (cols.iter())
            .filter(|c| c.name != c.renamed)
            .map(|c| (c.name.as_str(), c.renamed.as_str()))
            .unzip();
        if !from.is_empty() {
            p = p.rename(from, to, true);
        }
        let min = col(row).cast(DataType::Int64).min();
        let min = min.over(on.clone()).map_err(|e| e.to_string())?;
        Ok::<_, String>(p.with_row_index(row, None).with_column(min.alias(first)))
    };
    let l = side(left, &shape.left, LRID, JL, JLK)?;
    let r = side(right, &shape.right, RRID, JR, JRK)?;
    let mut args = JoinArgs::new(match how {
        JoinHow::Inner => JoinType::Inner,
        JoinHow::Left | JoinHow::Extend => JoinType::Left,
        JoinHow::Full | JoinHow::Merge | JoinHow::Diff => JoinType::Full,
        JoinHow::Append | JoinHow::Concat => unreachable!("{how} takes no keys"),
    })
    .with_coalesce(JoinCoalesce::CoalesceColumns);
    args.maintain_order = MaintainOrderJoin::LeftRight;
    // VisiData reads an empty cell as "", and "" matches "": null keys join
    args.nulls_equal = true;
    let mut joined = l.join(r, on.clone(), on.clone(), args);
    if how == JoinHow::Diff {
        joined = joined.filter(col(JL).is_null().or(col(JR).is_null()));
    }
    // VisiData's order: keys as first seen (left rows, then right-only
    // keys), each key's rows together, left row then right row. Pivots
    // of the join then order their columns the same way every run.
    let joined = joined
        .sort_by_exprs(
            [col(JLK).fill_null(col(JRK) + lit(JOIN_RIGHT_KEYS)), col(JL), col(JR)],
            SortMultipleOptions::default().with_nulls_last(true).with_maintain_order(true),
        )
        .drop(cols([JL, JLK, JR, JRK]));
    Ok(match how {
        JoinHow::Merge => folded(joined, &shape.right),
        _ => joined,
    })
}

/// `joined` with each right column that has a left one's name folded into it:
/// the right's non-null values win.
fn folded(joined: LazyFrame, right: &[JoinCol]) -> LazyFrame {
    let both = || right.iter().filter(|c| c.suffixed());
    let fold = |c: &JoinCol| {
        let (l, r) = (c.renamed.as_str(), c.shown.as_str());
        col(r).fill_null(col(l)).alias(l)
    };
    let drop: Vec<String> = both().map(|c| c.shown.clone()).collect();
    joined.with_columns(both().map(fold).collect::<Vec<_>>()).drop(cols(drop))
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
fn join_key_casts(left: &Schema, right: &Schema, keys: &[String]) -> Vec<(String, DataType)> {
    (keys.iter())
        .filter_map(|k| Some((k, left.get(k.as_str())?, right.get(k.as_str())?)))
        .filter(|(_, l, r)| l != r)
        .map(|(k, l, r)| {
            let to = match (l, r) {
                (l, r) if l.is_integer() && r.is_integer() => DataType::Int64,
                (l, r) if l.is_primitive_numeric() && r.is_primitive_numeric() => DataType::Float64,
                _ => DataType::String,
            };
            (k.clone(), to)
        })
        .collect()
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
