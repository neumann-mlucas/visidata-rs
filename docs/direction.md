# Direction

This document holds the decisions in force: what vdrs is, and what it leaves out.
Specs and code comments cite them by number, so a number never changes. The
[original plan](research/2026-10-08-original-direction.md) of 2026-10-08 has the first
reasons and the superseded texts. For what ships today, read the
[user guide](index.html). For open work, read [tasks](tasks.md).

## Product

- **1. Scope**: vdrs is a new product with VisiData's shape: the modal flow, the `g` and
  `z` prefixes and the command vocabulary. Decision 15 sets how much of VisiData it covers.
- **2. Audience**: the primary user is a heavy VisiData user, the author. Other people who
  work with data in a terminal come second. The default keymap must feel like VisiData
  from the first keystroke.
- **6. Name**: the project is `visidata-rs`, and the program is `vdrs`.
- **14. Alpha** (2026-12-15) has two stages. [S-82](specs/S-82-alpha-finish-line.md) holds
  their exit checks, the scope rule and the results.
  - **Daily-driver alpha**: vdrs replaces VisiData and routine notebook work for the
    author, on files up to 1 GiB. Every workflow of the frozen corpus passes, and the
    big-file gate (`just bench-big`) passes.
  - **Public alpha**: other people can install and try vdrs. The specs it requires have
    shipped. Its exit checks (decided 2026-12-29) are in S-82. The `v0.1.0` tag marks
    the stage.
  - **Release** (changed 2026-12-24): a `v*` tag publishes prebuilt binaries as a GitHub
    prerelease. crates.io waits for the public alpha.
  - **Positioning**: vdrs does VisiData's job, with VisiData's keys. It aims to differ in
    speed on big files, a stable Lua API, and explorations that export as scripts.
- **15. Parity** (2026-12-22): the goal after the alpha is feature parity with VisiData
  3.5.1, without its Python commands (decision 18). The
  [parity report](research/2026-12-22-visidata-parity.md) holds the gaps and the order.

## Keys and editing

- **7. Keymap**: the default keymap matches VisiData's bindings. Other vim or terminal
  meanings go in the opt-in vim profile (`vd.option("keymap", "vim")`), never in the
  default. Rules R-a to R-e are in [keys](subsystems/keys.md#default-key-policy-s-26-0).
- **8. Editing**: the sheet is editable and has a clipboard. Edits stay in the sheet until
  `:save`.

## Engine and expressions

- **3. Engine**: Polars only. A DuckDB backend returns only if a user hits a limit of Polars
  that vdrs can't work around. The external `duckdb` program reads `.duckdb` files, and
  DuckDB SQL is an `:export` target.
- **10. Expressions**: VisiData's expression keys (`=`, `g=`, `z/`, `z|`) take Polars SQL.
- **18. SQL only**: VisiData's Python commands are a non-goal. vdrs has no Python
  expressions, not even as a subset translated to SQL. It has no `exec-python`,
  `import-python`, Python prompt or Python object sheets.
  - A value that SQL can't compute comes from a program, through the shell column
    ([S-99](subsystems/analysis.md)).
  - A `.vd`, `.vdj` or `.vdx` replay stops at a Python expression with an error.

## Configuration, files and formats

- **4. Config**: `init.lua` only. There is no TOML or KDL layer.
- **9. Options**: `vd.option(name, value)` is flat and global. VisiData's four levels of
  options are out.
- **5. VisiData state**: vdrs does not import `.visidatarc` or read VisiData's state files.
  Command logs are the exception (decision 16).
- **16. Command logs**: vdrs replays `.vd`, `.vdj` and `.vdx` files and does not save them. Its
  own sessions are ex scripts.
- **17. Loaders**: a missing format uses the Polars reader if Polars has one, else a Lua
  loader outside the core. Readers already in the core stay.

## Closed

- Decision 11 brought nested data, plots and sessions back into scope. All three shipped.
- Decision 12 was the first alpha rule. Decision 14 replaced it.
- Decision 13 set the order of S-18 to S-30, which shipped. [Tasks](tasks.md) holds the
  order now.
