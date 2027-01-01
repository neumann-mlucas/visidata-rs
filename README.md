# visidata-rs

`vdrs` is a terminal data explorer with VisiData's keys and a Polars engine. Open a
CSV, Parquet, JSON, Excel or SQLite file, then sort, count, pivot and join it from the
keyboard.

Alpha: it does the author's daily work on files up to 1 GiB. The Lua API may still
change.

**[Try it in your browser](https://neumann-mlucas.github.io/visidata-rs/workflows.html)** ·
[User guide](https://neumann-mlucas.github.io/visidata-rs/) ·
[Download](https://github.com/neumann-mlucas/visidata-rs/releases) ·
[Speed](#speed)

![Earthquakes of 2024: add a depth layer with SQL, map them by layer, open the ones around Japan and Taiwan, sort them by magnitude, color the magnitudes and draw the depths as bars](docs/screens/quakes.gif)

The 1,507 earthquakes of 2024 with magnitude 5 or more. The map draws while you type the
command, and a box on it opens the rows behind the points.
[Run it in your browser](https://neumann-mlucas.github.io/visidata-rs/workflows.html#wf-quakes).

## What it does

**Drill down.** `F` counts the values of a column, and `Enter` opens the rows behind a
count. Each step is a new sheet, and `q` goes back.

![Irises: count petal lengths in ranges, plot the petals by species, open the flowers where two species touch, count their species, then show the correlations as a heatmap](docs/screens/iris.gif)

**Compute and plot.** `=` and `:derive` add a column from a SQL expression, and `:line` draws
it. `:select` selects the rows where a SQL condition holds.

![US Treasury yields: draw the 2-year and the 10-year yield, subtract them with SQL, draw the spread, select the days above zero and find the first one](docs/screens/curve.gif)

**Leave with a script.** Your steps build a Polars query plan. `:export view.py` writes it
as a Polars script and `:export view.sql` as a DuckDB script, so you can run it again.

Also:

- Pivots that show their result while you type (`:pivot`), SQL queries on open sheets
  (`:sql`), joins and a diff of two files.
- Scatter, line and bar plots, maps, histograms, color scales and data bars.
- Ex commands with ranges and live preview (`:5,20 setcol 0`, `:s/a/b/g`), macros, an
  undo tree, sessions (`:mksession`) and an opt-in vim keymap.
- Lua configuration: key bindings, loaders, aggregators, renderers and themes.
- VisiData command logs replay (`vdrs -p log.vdj`). A Python expression in the log stops
  the replay, because vdrs takes SQL.

## Install

Download the archive for your system from the
[releases page](https://github.com/neumann-mlucas/visidata-rs/releases) and put `vdrs` on your `PATH`.
There are builds for Linux (glibc 2.39 or newer) and macOS, on x86_64 and ARM, and
for Windows on x86_64. The tests run on Linux, and each night on macOS (ARM). Each archive has a `.sha256` file.

Or compile it:

```text
cargo install --git https://github.com/neumann-mlucas/visidata-rs --locked   # installs `vdrs`; needs Rust 1.95+
```

Postgres, S3 and fake data are off by default. To build them in, add
`--features postgres,s3,fake` (any subset).

`cargo install` compiles Polars with release optimizations: expect a long build (about
45 minutes in one test) and over 1 GB of disk while it runs.

## Use

```text
vdrs data.parquet          # TUI
vdrs --headless data.csv   # schema + first rows, no TUI
cat data.csv | vdrs -      # stdin, format sniffed
vdrs data/                 # a directory sheet: Enter opens a file
vdrs -f parquet data/      # every *.parquet in a directory, as one table
vdrs book.xlsx:Sheet2      # one worksheet
vdrs -S monday.vdrs        # restore a session (:mksession)
vdrs -b -S monday.vdrs -o out.csv  # batch: replay a session, save, exit
vdrs -p log.vdj            # replay a VisiData command log (also with -b)
```

vdrs reads:

- CSV, TSV, Parquet, Arrow IPC, JSON, JSON Lines, Excel, ODS and SQLite;
- DuckDB files, through the `duckdb` program;
- fixed width, USV/LSV, YAML, TOML, HTML tables, XML and MessagePack;
- members of zip and tar archives, and files compressed with gzip, zstd, bzip2 or xz;
- `postgres://` and `s3://` URLs, with the cargo features above;
- any other format, through a loader in Lua.

A plain CSV or TSV of 1 GiB or less loads into memory in the background. Bigger ones and
Parquet files stay on disk, and vdrs reads the rows around the cursor. JSON and Excel files
load whole. Edits stay in the sheet until `:save`.

`Ctrl-h` lists the keys. The default keys are VisiData's, with a few
[differences](https://neumann-mlucas.github.io/visidata-rs/#differences).
`vd.option("keymap", "vim")` in `init.lua` switches on the vim meanings.

## Speed

One CSV of 1,000,000 rows. Each time includes the start, the load, the step and the
save of the result.

| Task | vdrs | VisiData | Times faster | vdrs memory | VisiData memory |
|---|---|---|---|---|---|
| First screen (open only) | 0.67 s | 3.53 s | 5.3 | – | – |
| Filter rows | 1.27 s | 13.26 s | 10 | 305 MiB | 605 MiB |
| Frequency table | 1.19 s | 15.90 s | 13 | 310 MiB | 530 MiB |
| Pivot | 1.18 s | 17.09 s | 14 | 325 MiB | 541 MiB |
| Convert (open and save) | 1.29 s | 22.58 s | 18 | 291 MiB | 514 MiB |
| Melt to 2,000,000 rows | 1.55 s | 28.37 s | 18 | 433 MiB | 966 MiB |
| Sort | 1.63 s | 35.23 s | 22 | 327 MiB | 724 MiB |

Measured on 2026-12-28 (commit bfb5481) with VisiData 5f67ff8 (October 2026), on a laptop with an Intel i5-8350U and 15 GiB of RAM. Mean of 3 runs.

The method, the scripts and earlier runs are in
[perf](docs/subsystems/perf.md#visidata-comparison-just-bench-vd). `just bench-vd`
runs the comparison on your machine.

## Why

VisiData is open in one of my terminals most days. Treating everything as a
sheet, with a frequency table one keystroke away, changed how I look at data,
and nothing else in the terminal comes close. visidata-rs is not a fork. It
rebuilds that tool in Rust, with the same keys and different insides.
The tests replay VisiData's own command logs: of the 218 logs with an expected
result, 129 pass, some with SQL in place of a Python expression.
`tests/vd_replay/quarantine.txt` says why each other one does not.

The insides matter because that's where VisiData's open issues pile up:

- **Big files.** Rows are Python objects, read cell by cell; the maintainer
  says a real fix means changing the architecture
  ([#1068](https://github.com/saulpw/visidata/issues/1068)). Here Polars does
  the work, off the UI thread.
- **curses.** The largest share of bug reports: resize crashes
  ([#1454](https://github.com/saulpw/visidata/issues/1454),
  [#2138](https://github.com/saulpw/visidata/issues/2138)), color pairs
  ([#3206](https://github.com/saulpw/visidata/issues/3206)), wide characters
  ([#2416](https://github.com/saulpw/visidata/issues/2416)). Ratatui and
  crossterm own the terminal here.
- **Plugins.** Plugins and `.visidatarc` patch live Python internals, so they
  break on upgrades ([#2084](https://github.com/saulpw/visidata/issues/2084),
  [#2142](https://github.com/saulpw/visidata/issues/2142)). Extensions here go
  through a documented Lua API (loaders, aggregators, renderers, bindings), and
  `init.lua` reloads on save. The API can change until the beta.
- **Python versions.** 3.12 broke expression eval
  ([#2179](https://github.com/saulpw/visidata/issues/2179)). A compiled binary
  doesn't care which Python you have.

What it won't fix: VisiData's 60-odd loaders shrink to a core set plus Lua,
hundreds of commands are still hard to discover, and a Rust codebase doesn't
grow more maintainers. If VisiData does what you need, keep using it. I still do.

## Docs

- [User guide](https://neumann-mlucas.github.io/visidata-rs/). Start with
  [Coming from VisiData](https://neumann-mlucas.github.io/visidata-rs/#from-vd) and
  [Limitations](https://neumann-mlucas.github.io/visidata-rs/#limits).
- [Lua configuration](https://neumann-mlucas.github.io/visidata-rs/#lua): keys, loaders,
  aggregators, renderers and themes.
- [How it works](docs/subsystems/), [project decisions](docs/direction.md) and
  [open work](docs/tasks.md).

## Development

A change is done when `just check` passes. Commands, rules and test switches are in
[`CLAUDE.md`](CLAUDE.md).

Run `just setup` once. It fetches the VisiData checkout CI pins (for the corpus
replay, `src/app/corpus.rs`) and a Python venv with polars (for the golden cases'
exported scripts) into `~/.cache/vdrs`. It also checks that the DuckDB CLI is on
`PATH`. `just check` then runs the same tests as CI, and a missing tool fails it.

- `prek install` once for the pre-commit hooks.
- `just` builds into `~/.cache/vdrs/target`, shared with worktrees.

## License

[GPL-3.0-or-later](LICENSE). Independent project, not affiliated with
[VisiData](https://github.com/saulpw/visidata).
