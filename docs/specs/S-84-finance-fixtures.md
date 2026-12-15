# S-84: Finance fixtures

* **Author:** neumann-mlucas
* **Status:** Approved
* **Date:** 2026-12-15
* **Scope:** W-01…W-07

--------------------------------------------------------------------------------

## Overview

The daily-driver corpus of [S-82](S-82-alpha-finish-line.md) has seven
finance workflows, W-01 to W-07. This spec defines their data: two committed
CSV files under `docs/fixtures/`, each with a `SOURCE.md` entry.

## Sources

S-82 Goals item 2 names three candidate sources. The license check on
2026-12-15 kept two of them:

* **US Treasury daily par yield curve rates.** A US government work, so it is
  in the public domain. Kept.
* **OpenML "5-years-historical-stock-quotes"** (dataset 43497). OpenML marks it
  CC0, but its description says only "Data was pulled using an api", and it
  names no original source. S-82 fails an unknown upstream. Dropped.
* **Synthetic prices from DuckDB `hash()`.** Kept. They now cover every stock
  workflow, as S-82 Risks plans for this case.

## Design

### `docs/fixtures/treasury.csv`

* The daily par yield curve for 2023 and 2024, as the Treasury publishes it:
  one row per business day, newest first, `Date` as `MM/DD/YYYY`, and one
  column per maturity (`1 Mo` … `30 Yr`), in percent.
* The file joins the two yearly downloads with one header. Nothing else
  changes, so the real shapes stay: US dates, newest-first order and column
  names with spaces.
* 500 rows and 38 KB.

### `docs/fixtures/quotes.csv`

* Columns `date` (ISO), `ticker`, `close`. Long format, sorted by `date`
  then `ticker`.
* Tickers: `INDEX`, `AAA`, `BBB`, `CCC`. Weekdays from 2023-01-02 to
  2024-12-31 without US market holidays: 502 per ticker.
* Daily returns, from uniform values of `hash()` through the Box–Muller
  transform:
  * `INDEX`: mean 0.0003, standard deviation 0.010.
  * Each stock: `beta × INDEX return + noise`. `AAA` has beta 1.2 and noise
    0.008. `BBB` has beta 0.6 and noise 0.006. `CCC` has beta 1.0 and noise
    0.015.
* `close` starts at 100 and compounds the returns, rounded to 2 decimals.
* Real-data shapes that synthetic data lacks (S-82 Alternative K):
  * `CCC` has no rows for 5 weekdays in 2024-03 (a trading halt).
  * The weekdays of the main US market holidays have no rows for any
    ticker.
* 2,003 rows and 43 KB.

### `docs/fixtures/SOURCE.md`

* One entry per file: URL or command, license, origin, date fetched, and the
  DuckDB version for `quotes.csv` (`hash()` may change across versions).
* The committed CSV is the fixture. The command only documents how it was
  made.

### The workflows

| ID | Case | Fixture | Columns | Key columns | Window |
|---|---|---|---|---|---|
| W-01 | `docs-wf-returns` | `quotes.csv` | `close` → return | `ticker` | 1 row (previous close) |
| W-02 | `docs-wf-volatility` | `quotes.csv` | return → rolling stdev | `ticker` | 20 rows |
| W-03 | `docs-wf-drawdown` | `quotes.csv` | running max of `close`, `close / max - 1` | `ticker` | from the first row |
| W-04 | `docs-wf-var` | `quotes.csv` | 5th percentile of return | `ticker`, then none | all rows |
| W-05 | `docs-wf-corr` | `quotes.csv` | return, pivoted per ticker | `date` | all rows |
| W-06 | `docs-wf-beta` | `quotes.csv` | cov(stock, `INDEX`) / var(`INDEX`) | `ticker` | all rows |
| W-07 | `docs-wf-yields` | `treasury.csv` | daily change and rolling stdev per maturity | maturity | 1 row, then 20 rows |

* The return of a row is `delta` of `close` divided by the previous `close`,
  inside each ticker, in date order.
* W-06 can be checked against the betas above. Each estimate must be within
  3 standard errors of the true beta: `3 × noise / (0.010 × √n)`, where `n`
  is the number of returns. On the committed file the estimates are 1.151,
  0.553 and 1.129, against limits of 0.11, 0.08 and 0.20.
* The keys of each case come from the case itself (Phase 3 of S-82). If a
  workflow needs a missing feature, it stays planned in tasks.md, and the
  feature gets a spec with `Scope: W-NN`.

## Verification Plan

* `docs/fixtures/SOURCE.md` has an entry for both files.
* Each file is under 500 KB.
* `duckdb` reads `quotes.csv`: 4 tickers, no null `close`, `CCC` has 5 fewer
  weekdays than `INDEX`.
* A DuckDB query on `quotes.csv` gives each stock's beta within 3 standard
  errors of its true value (see "The workflows").
* `just check-fast` exits 0 (the fixtures are byte-exact; the hooks skip
  them).

## Alternatives Considered

### Alternative A: Treasury data in long format

* **Pros**: W-07 needs no melt.
* **Cons**: It is not the shape the Treasury publishes.
* **Reason for Rejection**: Melting the wide file is part of the real
  workflow.

### Alternative B: Random prices without a market factor

* **Pros**: A simpler query.
* **Cons**: Beta and correlation would all be about 0.
* **Reason for Rejection**: W-05 and W-06 need returns that move together.
