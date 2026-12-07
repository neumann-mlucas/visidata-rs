# S-73 — Replay: VisiData's Python expressions as SQL

Status: **built 2026-12-06**.
Depends on: S-21 (SQL expressions), S-26 (`vd_replay`).

## 1. Why

`vd_replay` marks a corpus file UNTESTABLE when it uses `addcol-expr`, `setcol-expr`,
`select-expr` or `unselect-expr`. Their payload is a Python expression, and vdrs has no
Python runtime (direction §9.5). Before this spec, 18 files stopped there.

Most payloads are simple: a column name, a comparison, a product, a string constant.
vdrs's `=`, `g=` and `z|` take SQL expressions that do the same work. The replay can
translate these payloads without adding Python to vdrs.

## 2. Translation table

`PY_SQL` in `tests/vd_replay.rs` maps a payload to SQL:

- The key is the exact payload text. The replay doesn't parse Python.
- A payload that is not in the table stays UNTESTABLE. The replay never guesses.
- `{curcol}` in the SQL is the cursor column, quoted (VisiData's `curcol`).
- `addcol-expr` names the new column with the Python text, as VisiData does.
- `setcol-expr` acts on the selected rows only (VisiData batch mode). With no selection,
  it does nothing.

Payloads left out on purpose:

| File | Payload | Reason |
|---|---|---|
| `empty-unfurl`, `empty-unfurl-2` | `list(key2.strip())` | a list of characters has no SQL form |
| `error-passthru` | `Quantity.foo` | the case tests Python's attribute error |
| `date_add` | `Date+1`, `Date+15*minutes` | VisiData date arithmetic; open |
| `bulk-rename-cols` | `f"feature_{name}"` | `g=` on the columns sheet renames columns; open |

## 3. Result

PASS 108 → 112: `histogram`, `issue2476`, `issue2524-curcol`, `rows-select-expr`.

Other translated files now stop at their real blocker, which `triage.txt` names:

- `prefer-visible-col` is quarantined. `Units` adds a second column named `Units`.
  Polars column names are unique, so vdrs replaces the first column.
- `curcol` adds two columns with the same name and stops for the same reason.
- `freq-error`, `remove-errors`, `issue2396` need VisiData's error cells: a product of
  two strings, a string set into an integer column, decimal sums.
- `describe-through`, `freq-summary`, `gMelt`, `issue350` stop at a missing longname.
