//! Plain cells typed as a column, one type per column. `vd.push_sheet` rows
//! and GeoJSON properties (S-96) both type their columns this way.

use polars::prelude::*;

/// One cell of a row-wise table. Plain data: a Lua or JSON value per cell
/// would cost more than the column it becomes.
pub(crate) enum Cell {
    Null,
    Bool(bool),
    Int(i64),
    Num(f64),
    Text(String),
}

impl Cell {
    fn text(&self) -> Option<String> {
        match self {
            Cell::Null => None,
            Cell::Bool(b) => Some(b.to_string()),
            Cell::Int(i) => Some(i.to_string()),
            Cell::Num(f) => Some(format!("{f:?}")),
            Cell::Text(t) => Some(t.clone()),
        }
    }
}

/// `vals` as column `name`: all integers → i64, numbers → f64, all booleans
/// → bool, else text. A null stays null; an all-null column is text.
pub(crate) fn column(name: &str, vals: &[Cell]) -> Column {
    let n = name.into();
    let all = |f: fn(&Cell) -> bool| vals.iter().all(|v| matches!(v, Cell::Null) || f(v));
    let series = if vals.iter().all(|v| matches!(v, Cell::Null)) {
        Series::full_null(n, vals.len(), &DataType::String)
    } else if all(|v| matches!(v, Cell::Int(_))) {
        let int = |v: &Cell| if let Cell::Int(i) = v { Some(*i) } else { None };
        Series::new(n, vals.iter().map(int).collect::<Vec<_>>())
    } else if all(|v| matches!(v, Cell::Int(_) | Cell::Num(_))) {
        let num = |v: &Cell| match v {
            Cell::Int(i) => Some(*i as f64),
            Cell::Num(f) => Some(*f),
            _ => None,
        };
        Series::new(n, vals.iter().map(num).collect::<Vec<_>>())
    } else if all(|v| matches!(v, Cell::Bool(_))) {
        let flag = |v: &Cell| if let Cell::Bool(b) = v { Some(*b) } else { None };
        Series::new(n, vals.iter().map(flag).collect::<Vec<_>>())
    } else {
        Series::new(n, vals.iter().map(Cell::text).collect::<Vec<_>>())
    };
    Column::from(series)
}
