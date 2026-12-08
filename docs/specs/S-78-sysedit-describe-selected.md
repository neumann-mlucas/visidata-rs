# S-78 — `Ctrl+O` sysedit-cell; `gI` on the sheets list

Status: **built 2026-12-08**.
Depends on: S-18 C (`e`, `EditCell`), S-68 (`gO`, `gI` describe-all).

## 1. `Ctrl+O`, sysedit-cell

- VisiData's `Ctrl+O` (`sysedit-cell`, `features/sysedit.py`) opens the cursor cell in `$EDITOR`.
  A long text, a JSON value or a cell with newlines is easier to edit there than in the prompt.
- vdrs writes the cell's text (as `e` prefills it; a null is empty) to a temporary file.
  The run loop then runs `$VISUAL` or `$EDITOR` (default `vi`) on it, as `gO` does.
- When the editor exits, vdrs reads the file and trims the trailing newlines, as VisiData does.
- If the text differs from the cell's, vdrs dispatches `EditCell`, so the edit undoes, records and replays as `e`.
- If the text is the same, nothing changes and no undo step is added.
- The sheets `e` refuses (derived sheets, listings) refuse `Ctrl+O` with the same message.
- The temporary file is deleted when the edit ends.
- Not built: `gCtrl+O` (`sysedit-selected`), which edits the selected rows as a file.

## 2. `gI` on the sheets list

- VisiData binds `gI` on its sheets list to `describe-selected`: `I` of the selected sheets only.
- On the `S` / `gS` list, vdrs's `gI` describes the selected sheets that are still on the stack.
  A quit sheet listed by `gS` has no rows to describe and is skipped.
- If no sheet is selected, vdrs says `describe-selected: select sheets on the stack first (s)`.
- On other sheets `gI` stays describe-all (S-68).

## 3. Tests

- Harness: `sysedit_cell_edits_the_cell_in_the_editor` (the test plays the editor through
  `App::sysedit`), `describe_selected_sheets_from_the_sheets_list`.
