//! What the screen tells the user about keys (S-63): the which-key popup's
//! rows and pages.

use std::sync::LazyLock;

use unicode_width::UnicodeWidthStr;

use crate::key::Key;
use crate::keymap::{Chord, Keymap, Layer, menu_path};

static DEFAULTS: LazyLock<Keymap> = LazyLock::new(Keymap::defaults);

/// VisiData's top menus, in its menu bar's order; chords without a menu last.
const GROUPS: &[&str] =
    &["Prefix", "File", "Edit", "View", "Column", "Row", "Data", "Plot", "System", "Help", "Other"];

/// What a prefix does to the verb after it (VisiData's grammar).
pub(super) fn prefix_meaning(pending: &[Key]) -> Option<&'static str> {
    let s: Vec<String> = pending.iter().map(|k| k.to_string()).collect();
    match s.join(" ").as_str() {
        "g" => Some("all / selected rows"),
        "z" => Some("cell, or ask for a number"),
        "g z" => Some("column of selected rows"),
        _ => None,
    }
}

/// One popup row: the next key and what it does.
#[derive(Debug, PartialEq)]
pub(super) struct Row {
    pub group: &'static str,
    pub key: String,
    pub desc: String,
}

/// Rows of the which-key popup for `cands` (the chords `pending` starts):
/// one per next key, the winning chord's, in group order. A next key that
/// only starts longer chords is a `Prefix` row.
pub(super) fn rows(cands: &[Chord], pending: &[Key]) -> Vec<Row> {
    let n = pending.len();
    let mut next: Vec<Key> = Vec::new();
    for c in cands {
        if let Some(k) = c.on.get(n)
            && !next.contains(k)
        {
            next.push(*k);
        }
    }
    let mut out: Vec<Row> = next
        .into_iter()
        .map(|k| {
            let starts = |c: &&Chord| c.on.get(n) == Some(&k);
            let exact = cands.iter().rposition(|c| c.on.len() == n + 1 && starts(&c));
            let longer = cands.iter().rposition(|c| c.on.len() > n + 1 && starts(&c));
            match exact.filter(|e| longer.is_none_or(|l| l < *e)) {
                Some(i) => {
                    let c = &cands[i];
                    let stock = DEFAULTS
                        .chords(Layer::Sheet)
                        .iter()
                        .any(|d| d.on == c.on && d.run == c.run);
                    let group = menu_path(&c.on)
                        .filter(|_| stock)
                        .and_then(|p| p.split(" > ").next())
                        .and_then(|g| GROUPS.iter().find(|x| **x == g).copied())
                        .unwrap_or("Other");
                    Row { group, key: k.to_string(), desc: c.desc.to_string() }
                }
                None => {
                    let mut seq = pending.to_vec();
                    seq.push(k);
                    let count = cands
                        .iter()
                        .filter(|c| c.on.len() > n + 1 && starts(c))
                        .map(|c| &c.on)
                        .collect::<std::collections::HashSet<_>>()
                        .len();
                    let what = prefix_meaning(&seq).map_or(String::new(), |m| format!("{m}, "));
                    Row {
                        group: "Prefix",
                        key: k.to_string(),
                        desc: format!("{what}{count} more…"),
                    }
                }
            }
        })
        .collect();
    out.sort_by_key(|r| GROUPS.iter().position(|g| *g == r.group));
    out
}

/// A screen line of the popup: a group header or a row.
#[derive(Debug, PartialEq)]
pub(super) enum Cell<'a> {
    Header(&'static str),
    Entry(&'a Row),
}

/// `rows` flowed into columns of at most `height` lines: a group's header
/// starts it, and never ends a column.
pub(super) fn columns(rows: &[Row], height: usize) -> Vec<Vec<Cell<'_>>> {
    let height = height.max(2);
    let mut cols: Vec<Vec<Cell>> = Vec::new();
    let mut col: Vec<Cell> = Vec::new();
    let mut group = None;
    for r in rows {
        let header = group != Some(r.group);
        if col.len() + if header { 2 } else { 1 } > height {
            cols.push(std::mem::take(&mut col));
        }
        // A column carried over repeats its group's name.
        if header || col.is_empty() {
            col.push(Cell::Header(r.group));
        }
        col.push(Cell::Entry(r));
        group = Some(r.group);
    }
    cols.push(col);
    cols
}

/// Width of one popup column for `rows`: the widest row, kept in 24..=32,
/// so three columns fit 100 cells.
pub(super) fn column_width(rows: &[Row]) -> usize {
    let w = rows.iter().map(|r| r.key.width().max(3) + r.desc.width() + 3).max().unwrap_or(0);
    w.clamp(24, 32)
}

/// The fewest lines per column (up to `max`) that fit `rows` in `per_page`
/// columns, so a short list gets a short popup.
pub(super) fn fit_height(rows: &[Row], per_page: usize, max: usize) -> usize {
    (2..=max.max(2)).find(|h| columns(rows, *h).len() <= per_page.max(1)).unwrap_or(max.max(2))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(s: &str) -> Key {
        s.parse().unwrap()
    }

    fn after(km: &Keymap, prefix: &[Key]) -> Vec<Chord> {
        km.chords(Layer::Sheet)
            .iter()
            .filter(|c| c.on.len() > prefix.len() && c.on.starts_with(prefix))
            .cloned()
            .collect()
    }

    #[test]
    fn g_rows_group_by_menu_and_list_each_next_key_once() {
        let km = Keymap::defaults();
        let g = [key("g")];
        let rows = rows(&after(&km, &g), &g);
        let keys: Vec<&str> = rows.iter().map(|r| r.key.as_str()).collect();
        let mut uniq = keys.clone();
        uniq.sort();
        uniq.dedup();
        assert_eq!(uniq.len(), keys.len(), "{keys:?}");
        let z = rows.iter().find(|r| r.key == "z").unwrap();
        assert_eq!(z.group, "Prefix");
        assert!(z.desc.starts_with("column of selected rows, "), "{}", z.desc);
        let gd = rows.iter().find(|r| r.key == "d").unwrap();
        assert_eq!((gd.group, gd.desc.as_str()), ("Edit", "delete selected rows"));
        // Group order follows VisiData's menu bar.
        let groups: Vec<usize> =
            rows.iter().map(|r| GROUPS.iter().position(|g| *g == r.group).unwrap()).collect();
        assert!(groups.is_sorted(), "{groups:?}");
    }

    #[test]
    fn a_rebound_chord_wins_and_leaves_the_menu() {
        let mut km = Keymap::defaults();
        km.append(
            Layer::Sheet,
            Chord {
                on: vec![key("g"), key("d")],
                run: vec![crate::action::Action::Undo],
                desc: "mine".into(),
            },
        );
        let g = [key("g")];
        let rows = rows(&after(&km, &g), &g);
        let gd: Vec<&Row> = rows.iter().filter(|r| r.key == "d").collect();
        assert_eq!(gd.len(), 1);
        assert_eq!((gd[0].group, gd[0].desc.as_str()), ("Other", "mine"));
    }

    #[test]
    fn columns_never_end_on_a_header_and_repeat_a_carried_group() {
        let row = |g, k: &str| Row { group: g, key: k.into(), desc: "x".into() };
        let rows = [row("File", "a"), row("File", "b"), row("Edit", "c"), row("Edit", "d")];
        let cols = columns(&rows, 3);
        assert_eq!(cols.len(), 2, "{cols:?}");
        assert_eq!(
            cols[0],
            vec![Cell::Header("File"), Cell::Entry(&rows[0]), Cell::Entry(&rows[1])]
        );
        assert_eq!(
            cols[1],
            vec![Cell::Header("Edit"), Cell::Entry(&rows[2]), Cell::Entry(&rows[3])]
        );
        let cols = columns(&rows[..3], 4);
        // `Edit` would start on the last line: it moves to the next column.
        assert_eq!(cols.len(), 2, "{cols:?}");
        assert_eq!(fit_height(&rows, 1, 20), 6);
        assert_eq!(fit_height(&rows, 2, 20), 3);
    }
}
