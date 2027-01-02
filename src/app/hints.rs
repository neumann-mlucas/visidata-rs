//! What the screen tells the user about keys (S-63): the which-key popup's
//! rows and pages, and the hint line.

use std::sync::LazyLock;

use unicode_width::UnicodeWidthStr;

use crate::key::Key;
use crate::keymap::{Chord, Keymap, Layer, label, menu_path};

static DEFAULTS: LazyLock<Keymap> = LazyLock::new(Keymap::defaults);

/// VisiData's top menus, in its menu bar's order; chords without a menu last.
const GROUPS: &[&str] =
    &["Prefix", "File", "Edit", "View", "Column", "Row", "Data", "Plot", "System", "Help", "Other"];

/// What a prefix does to the verb after it (VisiData's grammar); with the
/// leader on (S-64), the name of the leader group `pending` opens.
pub(super) fn prefix_meaning(pending: &[Key], leader: bool) -> Option<&'static str> {
    if let Some(name) = crate::plugins::leader_group(pending).filter(|_| leader) {
        return Some(name);
    }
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

/// The group of the leader's root popup (S-64), at `<Space>`.
const LEADER_ROOT: &str = "leader";
/// The group of the sub-group rows in a leader popup.
const LEADER_SUBGROUPS: &str = "groups";

/// Rows of the which-key popup for `cands` (the chords `pending` starts):
/// one per next key, the winning chord's, in group order. A next key that
/// only starts longer chords is a `Prefix` row. `leader`: the live sheet
/// chords when the `leader` option is on; under `<Space>` the rows then
/// follow the leader tree (S-64).
pub(super) fn rows(cands: &[Chord], pending: &[Key], leader: Option<&[Chord]>) -> Vec<Row> {
    let space = Key::from(crate::key::KeyCode::Char(' '));
    if let Some(chords) = leader.filter(|_| pending.first() == Some(&space)) {
        return leader_rows(cands, pending, chords);
    }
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
                    Row { group, key: key_label(&k), desc: label(&c.desc).to_string() }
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
                    let what =
                        prefix_meaning(&seq, false).map_or(String::new(), |m| format!("{m}, "));
                    Row {
                        group: "Prefix",
                        key: key_label(&k),
                        desc: format!("{what}{count} more…"),
                    }
                }
            }
        })
        .collect();
    out.sort_by_key(|r| GROUPS.iter().position(|g| *g == r.group));
    out
}

/// [`rows`] under `<Space>` with the leader on: one header, the group's
/// name; leaves in `LEADER_KEYS` order, each with the key that runs it
/// outside the leader (or its ex command); then the sub-groups.
fn leader_rows(cands: &[Chord], pending: &[Key], chords: &[Chord]) -> Vec<Row> {
    use crate::plugins::{LEADER_KEYS, leader_group};
    let n = pending.len();
    let group = leader_group(pending).unwrap_or(LEADER_ROOT);
    let outside: Vec<Chord> =
        chords.iter().filter(|c| c.on.first() != pending.first()).cloned().collect();
    let order = |c: &Chord| {
        let on: Vec<String> = c.on[1..].iter().map(Key::to_string).collect();
        LEADER_KEYS.iter().position(|k| k.on == on.join(" ")).unwrap_or(usize::MAX)
    };
    let mut leaves: Vec<(usize, Row)> = Vec::new();
    let mut groups: Vec<Row> = Vec::new();
    let mut seen: Vec<Key> = Vec::new();
    for c in cands {
        let Some(k) = c.on.get(n).copied().filter(|k| !seen.contains(k)) else { continue };
        seen.push(k);
        let mut seq = pending.to_vec();
        seq.push(k);
        match bound(cands, &seq) {
            Some(leaf) => {
                let action = leaf.run.first();
                let key = action.and_then(|a| key_for(&outside, a)).or_else(|| {
                    let name = crate::action::Action::NAMED.iter().find(|(_, a)| Some(a) == action);
                    name.map(|(n, _)| format!(":{}", n.replace('_', "-")))
                });
                let desc = match key {
                    Some(key) => format!("{}  {key}", label(&leaf.desc)),
                    None => label(&leaf.desc).to_string(),
                };
                leaves.push((order(leaf), Row { group, key: key_label(&k), desc }));
            }
            None => {
                let longer = cands.iter().filter(|c| c.on.len() > n + 1 && c.on.starts_with(&seq));
                let count = longer.map(|c| &c.on).collect::<std::collections::HashSet<_>>().len();
                let what = prefix_meaning(&seq, true).map_or(String::new(), |m| format!("{m}, "));
                groups.push(Row {
                    group: LEADER_SUBGROUPS,
                    key: key_label(&k),
                    desc: format!("{what}{count} more…"),
                });
            }
        }
    }
    leaves.sort_by_key(|(i, _)| *i);
    leaves.into_iter().map(|(_, r)| r).chain(groups).collect()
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

/// The chord `seq` fires in `chords`: the last one bound to it, unless a
/// later chord makes `seq` a prefix (as `Keymap::resolve` decides).
pub(super) fn bound<'a>(chords: &'a [Chord], seq: &[Key]) -> Option<&'a Chord> {
    let exact = chords.iter().rposition(|c| c.on == seq)?;
    let longer = chords.iter().rposition(|c| c.on.len() > seq.len() && c.on.starts_with(seq));
    longer.is_none_or(|l| l < exact).then(|| &chords[exact])
}

/// Keys as hints write them: `gzy`, `gEnter`, `zC-h`.
pub(super) fn keys_text(on: &[Key]) -> String {
    on.iter().map(key_label).collect()
}

/// One key without the brackets of the `vd.bind` form: `Enter`, `C-s`, `F1`.
pub(super) fn key_label(k: &Key) -> String {
    match k.to_string().as_str() {
        "<CR>" => "Enter".into(),
        s if s.len() > 2 && s.starts_with('<') && s.ends_with('>') => s[1..s.len() - 1].into(),
        s => s.into(),
    }
}

/// The first chord that fires exactly `action`, as text.
pub(super) fn key_for(chords: &[Chord], action: &crate::action::Action) -> Option<String> {
    chords
        .iter()
        .filter(|c| c.run.len() == 1 && c.run[0] == *action)
        .find(|c| bound(chords, &c.on).is_some_and(|b| std::ptr::eq(b, *c)))
        .map(|c| keys_text(&c.on))
}

/// `y copy current row · gy selected rows · zy cell · …`: the forms of the
/// chord `fired` under the other prefixes, when it has any. The first form
/// keeps its description; the others drop the words they share with it.
pub(super) fn siblings(chords: &[Chord], fired: &[Key]) -> Option<String> {
    let (last, _) = fired.split_last()?;
    let g = Key::from(crate::key::KeyCode::Char('g'));
    let z = Key::from(crate::key::KeyCode::Char('z'));
    let forms: Vec<(String, String)> = [vec![], vec![g], vec![z], vec![g, z]]
        .into_iter()
        .filter_map(|mut seq| {
            seq.push(*last);
            bound(chords, &seq).map(|c| (keys_text(&seq), label(&c.desc).to_string()))
        })
        .collect();
    let [(_, base), ..] = forms.as_slice() else { return None };
    const FILLER: &[&str] = &["a", "and", "or", "the", "of", "to", "into", "in", "per", "by"];
    let shared = |w: &str| FILLER.contains(&w) || base.split(' ').any(|b| b == w);
    let parts: Vec<String> = forms
        .iter()
        .enumerate()
        .map(|(i, (k, d))| {
            let own: Vec<&str> = d.split(' ').filter(|w| !shared(w)).collect();
            match (i, own.is_empty()) {
                (0, _) | (_, true) => format!("{k} {}", at_most(d, 32)),
                _ => format!("{k} {}", at_most(&own.join(" "), 32)),
            }
        })
        .collect();
    (parts.len() > 1).then(|| parts.join(" · "))
}

/// `s` cut to `max` cells, the cut marked with `…`.
pub(super) fn at_most(s: &str, max: usize) -> String {
    match s.width() > max {
        true => {
            crate::widget::take_width(s.chars(), max.saturating_sub(1)).collect::<String>() + "…"
        }
        false => s.to_string(),
    }
}

/// `key label` for each action someone binds, `·` between.
fn hint(chords: &[Chord], entries: &[(crate::action::Action, &str)]) -> Option<String> {
    let parts: Vec<String> = entries
        .iter()
        .filter_map(|(a, label)| key_for(chords, a).map(|k| format!("{k} {label}")))
        .collect();
    (!parts.is_empty()).then(|| parts.join(" · "))
}

/// The message for keys `typed` that fire nothing (S-63 §4): up to three
/// bound chords with the same last key under another prefix or case, and
/// the key that lists them all.
pub(super) fn no_binding(chords: &[Chord], typed: &[Key]) -> String {
    use crate::key::KeyCode::Char;
    let Some(last) = typed.last() else { return "no binding".into() };
    let mut lasts = vec![*last];
    if let Char(c) = last.code {
        let other: String =
            if c.is_lowercase() { c.to_uppercase().collect() } else { c.to_lowercase().collect() };
        if let [o] = other.chars().collect::<Vec<_>>()[..]
            && o != c
            && let Ok(k) = o.to_string().parse::<Key>()
        {
            lasts.push(Key { ctrl: last.ctrl, alt: last.alt, ..k });
        }
    }
    let (g, z) = (Key::from(Char('g')), Key::from(Char('z')));
    let mut near: Vec<Vec<Key>> = Vec::new();
    for k in &lasts {
        for mut seq in [vec![], vec![g], vec![z], vec![g, z]] {
            seq.push(*k);
            if seq != typed && bound(chords, &seq).is_some() && !near.contains(&seq) {
                near.push(seq);
            }
        }
    }
    // The typed prefix first: `gX` suggests `gx` before `x`.
    near.sort_by_key(|seq| seq[..seq.len() - 1] != typed[..typed.len() - 1]);
    let near: Vec<String> = near.iter().take(3).map(|seq| keys_text(seq)).collect();
    let help = key_for(chords, &crate::action::Action::HelpCommands)
        .map_or(String::new(), |k| format!(" ({k}: all keys)"));
    match near.as_slice() {
        [] => format!("no binding: {}{help}", keys_text(typed)),
        _ => format!("no binding: {} — did you mean {}?{help}", keys_text(typed), near.join(", ")),
    }
}

impl super::App {
    /// The hint line (S-63 §3): the last chord's other forms, else the main
    /// keys of this sheet and cursor. `None` with `disp_hints` off.
    pub(super) fn hint_line(&self) -> Option<String> {
        use crate::action::Action::*;
        use crate::sheet::Origin;
        if !self.theme.hints {
            return None;
        }
        let chords = self.keymap.chords(Layer::Sheet);
        let s = self.sheets.active();
        // A command that opened or closed a sheet: that sheet's hints instead.
        if let Some((id, fired)) = &self.hint_chord
            && *id == s.id
            && let Some(line) = siblings(chords, fired)
        {
            return Some(line);
        }
        let help = (HelpCommands, "keys");
        let entries = match &s.origin {
            Origin::Freq { .. } => vec![
                (SubmitRow, "rows of bin"),
                (SubmitSelected, "rows of selected"),
                (OpenCell, "rows outside"),
                (PopSheet, "back"),
            ],
            Origin::Bars { .. } => vec![(SubmitRow, "rows of bar"), (PopSheet, "back"), help],
            Origin::Columns { .. } => vec![
                (SelectRow, "select"),
                (KeySelected { on: true }, "key selected"),
                (TypeSelected { name: "int" }, "int"),
                (TypeSelected { name: "str" }, "text"),
                (TypeSelected { name: "date" }, "date"),
                (PopSheet, "back"),
            ],
            Origin::SheetSwitcher { .. } => vec![(SubmitRow, "open"), (PopSheet, "back")],
            Origin::Options => vec![
                (StartEditInput, "edit"),
                (DeleteRow, "default"),
                (CommitSheet, "save"),
                (PopSheet, "back"),
            ],
            Origin::CommandLog { .. } => {
                vec![(CutRow, "run"), (CutSelected, "run all"), (PopSheet, "back")]
            }
            Origin::Memos => {
                vec![(StartEditInput, "edit"), (DeleteRow, "remove"), (PopSheet, "back")]
            }
            Origin::Describe { .. } => {
                vec![(SelectBefore, "select the cell's rows"), (PopSheet, "back")]
            }
            _ if s.row_count() == Some(0) => {
                vec![(AddRow, "add row"), (ExPrompt { cmd: "open" }, "open"), help]
            }
            _ if self.cursor_nested() => vec![
                (ExpandCol { depth: 1 }, "expand"),
                (StartExpandDepthInput { all: false }, "depth"),
                (UnfurlCol, "unfurl"),
            ],
            // Before the first command only: S-54 took a fixed hint off every screen.
            _ if self.last_cmd.is_empty() => vec![
                (OpenFreqTable, "freq"),
                (SortAsc, "sort"),
                (StartSearchInput { all_columns: false, backward: false }, "search"),
                (SelectRow, "select"),
                (StartDeriveInput, "new column"),
                help,
            ],
            _ => return None,
        };
        hint(chords, &entries)
    }

    /// The cursor column holds structs or lists.
    fn cursor_nested(&self) -> bool {
        use polars::prelude::DataType;
        let s = self.sheets.active();
        let name = self.current_column_name();
        let dtype = name.and_then(|n| s.window()?.column(&n).ok().map(|c| c.dtype().clone()));
        matches!(dtype, Some(DataType::Struct(_) | DataType::List(_)))
    }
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
        let rows = rows(&after(&km, &g), &g, None);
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
        let rows = rows(&after(&km, &g), &g, None);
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

    #[test]
    fn siblings_name_each_prefix_form_by_what_differs() {
        let km = Keymap::defaults();
        let chords = km.chords(Layer::Sheet);
        assert_eq!(
            siblings(chords, &[key("g"), key("y")]).unwrap(),
            "y copy current row · gy selected rows · zy cell · gzy column selected rows"
        );
        assert_eq!(siblings(chords, &[key("<C-f>")]), None, "no g^F, z^F");
        assert!(siblings(chords, &[key("j")]).unwrap().contains("zj scroll"));
    }

    #[test]
    fn no_binding_suggests_other_prefixes_and_case() {
        let km = Keymap::defaults();
        let chords = km.chords(Layer::Sheet);
        assert_eq!(
            no_binding(chords, &[key("g"), key("X")]),
            "no binding: gX — did you mean gx, x, zx? (zC-h: all keys)"
        );
        assert_eq!(
            no_binding(chords, &[key("z"), key("<F7>")]),
            "no binding: zF7 (zC-h: all keys)"
        );
    }
}
